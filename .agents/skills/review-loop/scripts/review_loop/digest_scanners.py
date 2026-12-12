"""Multi-language signature, import, governance, constant, workflow, and roadmap scanners."""

import ast
import io
import re
import sys
import tokenize
from collections.abc import Sequence
from pathlib import Path

from review_loop.git_diff import DiffBundle, is_test_path, read_base_blob, read_target_blob


MAX_DIGEST_ITEMS = 28
HALF_DIGEST_ITEMS = MAX_DIGEST_ITEMS // 2
MAX_ROADMAP_PHASE_LINES = 18
MAX_CONST_VALUE_LEN = 72
MAX_SIG_LEN = 110
MAX_SIG_RETURN_LEN = 40
MIN_CONST_NAME_LEN = 3
MIN_ROADMAP_PHASES = 2
ALLOWED_BOUNDARY_DECODER_PATHS = frozenset(
  {
    ".agents/skills/git-workflow/scripts/git_guard.py",
    ".agents/skills/review-loop/scripts/review_loop/decoders.py",
    ".agents/skills/socratic-qa/scripts/ask_guard.py",
    "tools/ci/decoders.py",
  }
)

READING_ORDER_PREFIXES: tuple[tuple[str, int], ...] = (
  ("crates/fractal_core/", 0),
  ("crates/fractal_engine/", 1),
  ("crates/fractal_state/", 2),
  ("crates/fractal_server/", 3),
  ("fractal-explorer-ui/src/worker/", 4),
  ("fractal-explorer-ui/", 5),
  ("tools/", 6),
  (".github/", 6),
  (".agents/", 6),
)
ROOT_BUILD_FILES = frozenset(
  {
    "Cargo.toml",
    "deny.toml",
    "justfile",
    "knip.json",
    "mise.toml",
    "package.json",
    "pyproject.toml",
    "rust-toolchain.toml",
  }
)
SOURCE_EXTENSIONS = (".rs", ".ts", ".py", ".css", ".html", ".wgsl")
ORIGIN_MARKERS = (" (renamed from ", " (copied from ")
_TOKENIZE_ERRORS = (tokenize.TokenError, IndentationError)

# Temporary pre-SG-2b Rust/TS diff regexes (retired in SG-2b by tools/repo-lint syn + oxc_parser).
NON_PY_PUB_SIG_RE = re.compile(
  r"^\s*(?:"
  r"pub(?:\((?:crate|super)\))?\s+(?:const\s+|async\s+|unsafe\s+)*(?:fn|struct|enum|trait|type|mod|use)\s+[^;{]+"
  r"|export\s+(?:default\s+)?(?:async\s+)?(?:function|class|interface|type|const)\s+[^;{=]+"
  r")"
)
NON_PY_IMPORT_EDGE_RE = re.compile(
  r"^\s*(?:"
  r"use\s+(?:crate|super|fractal_[a-z_]+)::[^;]+"
  r"|import\s+(?:type\s+)?[^;]+?\s+from\s+[\"'][^\"']+[\"']"
  r")"
)
NON_PY_CONST_DEF_RE = re.compile(
  r"^\s*(?:pub(?:\([^)]+\))?\s+)?(?:export\s+)?const\s+([A-Z][A-Z0-9_]{2,})(?:\s*:[^=]+)?\s*=\s*(.+)$"
)
LIFETIME_RE = re.compile(r"<'[a-z_]+")
CALLBACK_RE = re.compile(r"\bFn(?:Mut|Once)?\b")

RUST_GOVERNANCE_TOKENS: tuple[tuple[str, str], ...] = (
  ("rust_expect", "#[expect("),
  ("rust_must_use", "#[must_use"),
  ("rust_inline", "#[inline"),
)


def scan_file_chunks(
  bundle: DiffBundle,
  file_entries: Sequence[tuple[str, str, str]],
  repo_root: Path,
) -> tuple[tuple[str, ...], tuple[str, ...], tuple[str, ...], dict[str, int]]:
  """Extract public signature deltas, added signatures, imports, and scoped governance counts."""
  sig_deltas: list[str] = []
  added_sigs: list[str] = []
  imports: list[str] = []
  gov_counts: dict[str, int] = {}

  for path, label, role in file_entries:
    if path.endswith(".py") and role in {"prod", "test"}:
      py_sigs, py_added, py_imps, py_gov = _scan_python_file(bundle, path, label, role, repo_root)
      sig_deltas.extend(py_sigs)
      added_sigs.extend(py_added)
      imports.extend(py_imps)
      for key, delta in py_gov.items():
        gov_counts[key] = gov_counts.get(key, 0) + delta

  for raw_path, chunk in bundle.file_chunks:
    norm_path = _normalize_path(raw_path)
    if not norm_path or not chunk or norm_path.endswith(".py"):
      continue
    c_sigs, c_added, c_imps = _scan_non_python_chunk(
      norm_path, classify_file_role(norm_path), chunk, gov_counts
    )
    sig_deltas.extend(c_sigs)
    added_sigs.extend(c_added)
    imports.extend(c_imps)

  sorted_sigs = tuple(sorted(sig_deltas, key=sig_delta_sort_key))
  sorted_added = tuple(sorted(set(added_sigs), key=sig_delta_sort_key))
  sorted_imports = tuple(sorted(set(imports), key=import_sort_key))
  non_zero_gov = {k: v for k, v in sorted(gov_counts.items()) if v != 0}
  return sorted_sigs, sorted_added, sorted_imports, non_zero_gov


def collect_peer_constants(
  bundle: DiffBundle, changed_norm: Sequence[str], repo_root: Path
) -> tuple[str, ...]:
  """Collect peer boundary constants with balanced Rust/UI S1 quotas and diff-touched priority."""
  touched_text = "\n".join(chunk for _, chunk in bundle.file_chunks)
  rust_items: list[tuple[int, str]] = []
  ui_items: list[tuple[int, str]] = []
  other_items: list[tuple[int, str]] = []

  for rel in sorted(
    _expand_peer_scan_paths(changed_norm, repo_root), key=lambda p: (path_stratum_rank(p), p)
  ):
    raw = read_target_blob(bundle, repo_root, rel)
    if raw is None:
      continue
    text = raw.decode("utf-8", errors="replace")
    pairs = (
      _extract_python_ast_constants(rel, text)
      if rel.endswith(".py")
      else _extract_non_python_constants(rel, text)
    )
    target_bucket = (
      rust_items
      if rel.startswith("crates/")
      else (ui_items if rel.startswith("fractal-explorer-ui/") else other_items)
    )
    for const_name, rendered_entry in pairs:
      priority = 0 if const_name in touched_text else 1
      target_bucket.append((priority, rendered_entry))

  rust_sorted = [entry for _, entry in sorted(rust_items, key=lambda item: item[0])]
  ui_sorted = [entry for _, entry in sorted(ui_items, key=lambda item: item[0])]
  other_sorted = [entry for _, entry in sorted(other_items, key=lambda item: item[0])]
  return tuple(_interleave_constant_quotas(rust_sorted, ui_sorted, other_sorted))


def collect_workflow_triggers(changed_norm: Sequence[str], repo_root: Path) -> tuple[str, ...]:
  """Summarize .github/workflows/*.yaml event triggers and release builds when CI files change."""
  if not any(
    p.startswith((".github/", "tools/ci/")) or p in {"justfile", "mise.toml", "rust-toolchain.toml"}
    for p in changed_norm
  ):
    return ()
  wf_dir = repo_root / ".github" / "workflows"
  if not wf_dir.is_dir():
    return ()
  summaries: list[str] = []
  for wf in sorted(wf_dir.glob("*.yaml")):
    text = wf.read_text(encoding="utf-8", errors="replace")
    stripped_lines = {ln.rstrip() for ln in text.splitlines()}
    events = [
      ev
      for key, ev in (
        ("  pull_request:", "pull_request"),
        ("  push:", "push"),
        ("  workflow_dispatch:", "workflow_dispatch"),
      )
      if key in stripped_lines
    ]
    release_tag = (
      " [runs --release build]" if ("--release" in text and "cargo build" in text) else ""
    )
    summaries.append(f"{wf.name}: on=[{', '.join(events)}]{release_tag}")
  return tuple(summaries)


def extract_roadmap_horizon(repo_root: Path) -> str:
  """Extract active '- [ ]' milestones across STYLE_ROADMAP.md (when present) and ROADMAP.md."""
  excerpts: list[str] = []
  for filename, prefix in (
    ("STYLE_ROADMAP.md", "### Milestone "),
    ("ROADMAP.md", "## Phase "),
  ):
    doc_path = repo_root / filename
    if not doc_path.is_file():
      continue
    sections = _split_markdown_headings(
      doc_path.read_text(encoding="utf-8", errors="replace"), prefix
    )
    active_sections = [sec for sec in sections if sec.startswith(prefix) and "- [ ]" in sec]
    for sec in active_sections[:MIN_ROADMAP_PHASES]:
      filtered = _filter_active_phase_lines(sec)
      capped = filtered[:MAX_ROADMAP_PHASE_LINES]
      if len(filtered) > MAX_ROADMAP_PHASE_LINES:
        capped.append(
          f"  - ... (+{len(filtered) - MAX_ROADMAP_PHASE_LINES} more active lines in section)"
        )
      block = _close_unbalanced_markdown("\n".join(capped))
      if block:
        excerpts.append(block)
  return "\n\n".join(excerpts)


def classify_file_role(norm_path: str) -> str:
  """Classify a normalized repo-relative path into 'test', 'prod', or 'config'."""
  if is_test_path(norm_path):
    return "test"
  if norm_path.endswith(SOURCE_EXTENSIONS):
    return "prod"
  return "config"


def sig_delta_sort_key(entry: str) -> tuple[int, str, int, str]:
  """Sort signature deltas with S1 runtime paths ahead of S0/S2 tooling paths."""
  body = entry[2:] if entry.startswith(("+ ", "- ")) else entry
  rel_path = body.partition(" :: ")[0]
  sign_order = 0 if entry.startswith("+ ") else 1
  return (path_stratum_rank(rel_path), rel_path, sign_order, entry)


def import_sort_key(edge: str) -> tuple[int, int, str]:
  """Order [prod] intra-repo imports (0) before [test] intra-repo (1) and stdlib imports (2)."""
  header, _, stmt = edge.partition(" -> ")
  rel_path = header.partition("] ")[2].strip() if "] " in header else header
  clean_stmt = stmt.strip()
  is_stdlib = False
  if clean_stmt.startswith("from "):
    mod = clean_stmt.removeprefix("from ").split()[0]
    is_stdlib = not mod.startswith(".") and mod.split(".")[0] in sys.stdlib_module_names
  elif clean_stmt.startswith("import ") and " from " not in clean_stmt:
    root = clean_stmt.removeprefix("import ").split(".")[0].strip()
    is_stdlib = root in sys.stdlib_module_names

  tier = 2 if is_stdlib else (0 if edge.startswith("[prod]") else 1)
  return (tier, path_stratum_rank(rel_path), edge)


def path_stratum_rank(norm_path: str) -> int:
  """Rank repository paths with S1 runtime crates and UI ahead of S0/S2 tooling and docs."""
  if norm_path.endswith("api.ts"):
    return 4
  if norm_path in ROOT_BUILD_FILES:
    return 6
  return next((idx for prefix, idx in READING_ORDER_PREFIXES if norm_path.startswith(prefix)), 7)


def _interleave_constant_quotas(
  rust_sorted: list[str], ui_sorted: list[str], other_sorted: list[str]
) -> list[str]:
  if rust_sorted and ui_sorted:
    rust_quota = min(len(rust_sorted), max(HALF_DIGEST_ITEMS, MAX_DIGEST_ITEMS - len(ui_sorted)))
    ui_quota = min(len(ui_sorted), MAX_DIGEST_ITEMS - rust_quota)
    head = [*rust_sorted[:rust_quota], *ui_sorted[:ui_quota]]
    tail = [*rust_sorted[rust_quota:], *ui_sorted[ui_quota:], *other_sorted]
    return [*head, *tail]
  return [*rust_sorted, *ui_sorted, *other_sorted]


def _scan_python_file(
  bundle: DiffBundle,
  path: str,
  label: str,
  role: str,
  repo_root: Path,
) -> tuple[list[str], list[str], list[str], dict[str, int]]:
  base_text = ""
  if not label.endswith(("(added)", "(untracked)")):
    base_path = _extract_origin_path(label) or path
    base_bytes = read_base_blob(bundle, repo_root, base_path)
    base_text = base_bytes.decode("utf-8", errors="replace") if base_bytes is not None else ""

  target_text = ""
  if not label.endswith("(deleted)"):
    target_bytes = read_target_blob(bundle, repo_root, path)
    if target_bytes is None:
      return [], [], [], {}
    target_text = target_bytes.decode("utf-8", errors="replace")

  allow_boundary = path in ALLOWED_BOUNDARY_DECODER_PATHS
  base_boundary_sup, base_other_sup = _count_python_suppressions(
    base_text, allow_report_any=allow_boundary
  )
  target_boundary_sup, target_other_sup = _count_python_suppressions(
    target_text, allow_report_any=allow_boundary
  )
  py_gov: dict[str, int] = {}
  if role == "prod" and target_boundary_sup != base_boundary_sup:
    py_gov["python_boundary_decoders"] = target_boundary_sup - base_boundary_sup
  if target_other_sup != base_other_sup:
    py_gov["python_suppressions"] = target_other_sup - base_other_sup

  try:
    base_tree = ast.parse(base_text)
    target_tree = ast.parse(target_text)
  except SyntaxError:
    return [], [], [], py_gov

  base_sigs, base_imps = _extract_python_ast_items(base_tree, include_sigs=role == "prod")
  target_sigs, target_imps = _extract_python_ast_items(target_tree, include_sigs=role == "prod")
  sig_deltas = [
    *(f"- {path} :: {sig}" for sig in sorted(base_sigs - target_sigs)),
    *(f"+ {path} :: {sig}" for sig in sorted(target_sigs - base_sigs)),
  ]
  added_sigs = [f"{path} :: {sig}" for sig in sorted(target_sigs - base_sigs)]
  added_imps = [f"[{role}] {path} -> {imp}" for imp in sorted(target_imps - base_imps)]
  return sig_deltas, added_sigs, added_imps, py_gov


def _count_python_suppressions(source: str, *, allow_report_any: bool = False) -> tuple[int, int]:
  lowered = source.lower()
  if "noqa" not in lowered and "ignore" not in lowered:
    return 0, 0
  boundary_sup = 0
  other_sup = 0
  try:
    for tok in tokenize.generate_tokens(io.StringIO(source).readline):
      if tok.type == tokenize.COMMENT:
        is_boundary, is_other = _classify_python_comment_suppression(
          tok.string, allow_report_any=allow_report_any
        )
        boundary_sup += int(is_boundary)
        other_sup += int(is_other)
  except _TOKENIZE_ERRORS:
    return boundary_sup, other_sup
  return boundary_sup, other_sup


def _classify_python_comment_suppression(
  comment_text: str,
  *,
  allow_report_any: bool = False,
) -> tuple[bool, bool]:
  lower = " ".join(comment_text.lower().split())
  has_type_ignore = _has_hash_prefixed_directive(lower, "type: ignore")
  has_pyright_ignore = _has_hash_prefixed_directive(lower, "pyright: ignore")
  has_noqa = _find_noqa_directive_tail(lower) is not None
  if (
    allow_report_any
    and has_pyright_ignore
    and not has_type_ignore
    and not has_noqa
    and _has_only_report_any_pyright_ignores(comment_text)
  ):
    return True, False
  return False, has_type_ignore or has_pyright_ignore or has_noqa


def _has_only_report_any_pyright_ignores(comment_text: str) -> bool:
  normalized = " ".join(comment_text.split())
  lower = normalized.lower()
  search_start = 0
  found = False
  while True:
    idx = lower.find("pyright: ignore", search_start)
    if idx < 0:
      return found
    if normalized[:idx].rstrip().endswith("#"):
      found = True
      tail = normalized[idx + len("pyright: ignore") :].lstrip()
      if not tail.startswith("["):
        return False
      close_idx = tail.find("]")
      if close_idx < 0:
        return False
      codes = [code.strip() for code in tail[1:close_idx].split(",") if code.strip()]
      if codes != ["reportAny"]:
        return False
      after_bracket = tail[close_idx + 1 :].lstrip()
      if after_bracket and not after_bracket.startswith("#"):
        return False
    search_start = idx + len("pyright: ignore")


def _has_hash_prefixed_directive(lower_comment: str, directive: str) -> bool:
  search_start = 0
  while True:
    idx = lower_comment.find(directive, search_start)
    if idx < 0:
      return False
    if lower_comment[:idx].rstrip().endswith("#"):
      return True
    search_start = idx + len(directive)


def _find_noqa_directive_tail(lower_comment: str) -> str | None:
  search_start = 0
  while True:
    idx = lower_comment.find("noqa", search_start)
    if idx < 0:
      return None
    prefix = lower_comment[:idx].rstrip()
    after = lower_comment[idx + len("noqa") :]
    if prefix.endswith("#") and (not after or after.startswith((":", " #"))):
      return after
    search_start = idx + len("noqa")


def _extract_python_ast_items(tree: ast.Module, *, include_sigs: bool) -> tuple[set[str], set[str]]:
  sigs: set[str] = _extract_python_ast_sigs(tree) if include_sigs else set()
  return sigs, _extract_python_ast_imports(tree)


def _extract_python_ast_sigs(tree: ast.Module) -> set[str]:
  sigs: set[str] = set()
  for node in tree.body:
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and not node.name.startswith("_"):
      sigs.add(_format_py_function_sig(node, owner=""))
    elif isinstance(node, ast.ClassDef) and not node.name.startswith("_"):
      bases = f"({', '.join(ast.unparse(b) for b in node.bases)})" if node.bases else ""
      sigs.add(_annotate_signature(f"class {node.name}{bases}"))
      for child in node.body:
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)) and not child.name.startswith(
          "_"
        ):
          sigs.add(_format_py_function_sig(child, owner=f"{node.name}."))
  return sigs


def _extract_python_ast_imports(tree: ast.Module) -> set[str]:
  imports: set[str] = set()
  for node in ast.walk(tree):
    if isinstance(node, ast.Import):
      for alias in node.names:
        imports.add(f"import {alias.name}"[:100])
    elif isinstance(node, ast.ImportFrom):
      dots = "." * node.level
      mod = f"{dots}{node.module or ''}"
      names = ", ".join(alias.name for alias in node.names)
      imports.add(f"from {mod} import {names}"[:100])
  return imports


def _extract_python_ast_constants(rel_path: str, source: str) -> list[tuple[str, str]]:
  try:
    tree = ast.parse(source)
  except SyntaxError:
    return []
  found: list[tuple[str, str]] = []
  for node in tree.body:
    target_name, value_node = _unpack_constant_binding(node)
    if not target_name or value_node is None or not _is_upper_constant_name(target_name):
      continue
    if _is_scalar_constant_expr(value_node):
      rendered = ast.unparse(value_node)
      if len(rendered) <= MAX_CONST_VALUE_LEN:
        found.append((target_name, f"{rel_path}: {target_name} = {rendered}"))
  return found


def _unpack_constant_binding(node: ast.stmt) -> tuple[str, ast.expr | None]:
  if (
    isinstance(node, ast.Assign)
    and len(node.targets) == 1
    and isinstance(node.targets[0], ast.Name)
  ):
    return node.targets[0].id, node.value
  if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
    return node.target.id, node.value
  return "", None


def _is_upper_constant_name(name: str) -> bool:
  return (
    len(name) >= MIN_CONST_NAME_LEN
    and name.isascii()
    and name[0].isalpha()
    and name.isupper()
    and all(ch.isalnum() or ch == "_" for ch in name)
  )


def _is_scalar_constant_expr(expr: ast.expr) -> bool:
  if isinstance(expr, ast.Constant):
    return isinstance(expr.value, (int, float, str)) and not isinstance(expr.value, bool)
  if (
    isinstance(expr, ast.UnaryOp)
    and isinstance(expr.op, ast.USub)
    and isinstance(expr.operand, ast.Constant)
  ):
    return isinstance(expr.operand.value, (int, float)) and not isinstance(expr.operand.value, bool)
  return False


def _format_py_function_sig(node: ast.FunctionDef | ast.AsyncFunctionDef, *, owner: str) -> str:
  prefix = "async def" if isinstance(node, ast.AsyncFunctionDef) else "def"
  ret = f" -> {ast.unparse(node.returns)}" if node.returns is not None else ""
  return _annotate_signature(f"{prefix} {owner}{node.name}({ast.unparse(node.args)}){ret}")


def _scan_non_python_chunk(
  norm_path: str,
  role: str,
  chunk: str,
  gov_counts: dict[str, int],
) -> tuple[list[str], list[str], list[str]]:
  sig_deltas: list[str] = []
  added_sigs: list[str] = []
  imports: list[str] = []
  scan_gov = role in {"prod", "config"} and not norm_path.endswith(".md")
  scan_sigs = role == "prod" and not norm_path.endswith((".css", ".html"))

  for raw_line in chunk.splitlines():
    if raw_line.startswith(("+++", "---", "@@", "diff --git")) or not raw_line.startswith(
      ("+", "-")
    ):
      continue
    sign = 1 if raw_line.startswith("+") else -1
    body = raw_line[1:]
    if scan_sigs and (sig_match := NON_PY_PUB_SIG_RE.match(body)) is not None:
      formatted = _annotate_signature(sig_match.group(0))
      sig_deltas.append(f"{'+' if sign > 0 else '-'} {norm_path} :: {formatted}")
      if sign > 0:
        added_sigs.append(f"{norm_path} :: {formatted}")
    if (
      sign > 0
      and role in {"prod", "test"}
      and (imp_match := NON_PY_IMPORT_EDGE_RE.match(body)) is not None
    ):
      imports.append(f"[{role}] {norm_path} -> {' '.join(imp_match.group(0).split())[:100]}")
    if scan_gov:
      _update_non_python_governance(norm_path, body, sign, gov_counts)
  return sig_deltas, added_sigs, imports


def _annotate_signature(sig_text: str) -> str:
  tags: list[str] = []
  if "&mut self" in sig_text:
    tags.append("&mut self")
  if LIFETIME_RE.search(sig_text):
    tags.append("lifetime")
  if CALLBACK_RE.search(sig_text):
    tags.append("callback")
  suffix = f" [{' | '.join(tags)}]" if tags else ""
  compact = _elide_signature_middle(" ".join(sig_text.split()))
  return f"{compact}{suffix}"


def _elide_signature_middle(compact: str) -> str:
  if len(compact) <= MAX_SIG_LEN:
    return compact
  for sep, close_prefix in ((" -> ", "...) -> "), ("): ", "...): ")):
    if sep in compact and "(" in compact:
      head, _, ret_tail = compact.rpartition(sep)
      tail = f"{close_prefix}{ret_tail[:MAX_SIG_RETURN_LEN]}"
      keep = max(1, MAX_SIG_LEN - len(tail))
      return f"{head[:keep]}{tail}"
  return f"{compact[: MAX_SIG_LEN - 3]}..."


def _update_non_python_governance(
  norm_path: str, body: str, sign: int, gov_counts: dict[str, int]
) -> None:
  if norm_path.endswith(".rs"):
    stripped = _strip_line_comment(body, "//")
    for key, token in RUST_GOVERNANCE_TOKENS:
      if token in stripped:
        gov_counts[key] = gov_counts.get(key, 0) + sign
  elif norm_path == ".oxlintrc.json" and '"allowEstreeVisitors"' in body:
    gov_counts["oxlint_overrides"] = gov_counts.get("oxlint_overrides", 0) + sign
  elif norm_path.endswith("mutants.toml") and "exclude_" in _strip_line_comment(body, "#"):
    gov_counts["mutants_exclusions"] = gov_counts.get("mutants_exclusions", 0) + sign
  elif (
    norm_path == ".cspell.json" or norm_path.startswith("tools/dictionaries/")
  ) and body.strip():
    gov_counts["dictionary_entries"] = gov_counts.get("dictionary_entries", 0) + sign


def _extract_non_python_constants(rel_path: str, text: str) -> list[tuple[str, str]]:
  found: list[tuple[str, str]] = []
  for line in text.splitlines():
    clean_line = _strip_line_comment(line, "//").rstrip()
    if (match := NON_PY_CONST_DEF_RE.match(clean_line)) is None:
      continue
    name, val = match.group(1), match.group(2).strip().rstrip(";").rstrip(",").strip()
    if val and len(val) <= MAX_CONST_VALUE_LEN and (val[0].isdigit() or val[0] in {'"', "'", "-"}):
      found.append((name, f"{rel_path}: {name} = {val}"))
  return found


def _expand_peer_scan_paths(changed_norm: Sequence[str], repo_root: Path) -> set[str]:
  scan_paths = {
    p for p in changed_norm if p.endswith((".rs", ".ts", ".py")) and not is_test_path(p)
  }
  touches_boundary = any(
    p.startswith(
      (
        "crates/fractal_state/",
        "crates/fractal_engine/src/render/",
        "fractal-explorer-ui/src/settings/",
      )
    )
    or p.endswith("api.ts")
    for p in changed_norm
  )
  if not touches_boundary:
    return scan_paths
  for fixed in ("crates/fractal_state/src/wire.rs", "crates/fractal_engine/src/render/config.rs"):
    if (repo_root / fixed).is_file():
      scan_paths.add(fixed)
  ui_src = repo_root / "fractal-explorer-ui" / "src"
  if ui_src.is_dir():
    for candidate in sorted(ui_src.rglob("*.ts")):
      rel = candidate.relative_to(repo_root).as_posix()
      if (rel.endswith("api.ts") or "/settings/" in f"/{rel}") and not is_test_path(rel):
        scan_paths.add(rel)
  return scan_paths


def _filter_active_phase_lines(phase_sec: str) -> list[str]:
  kept: list[str] = []
  subsections = _split_markdown_headings(phase_sec, "### ")
  for sub_idx, sub in enumerate(subsections):
    if sub_idx > 0 and "- [ ]" not in sub:
      continue
    skip_indent: int | None = None
    for raw_line in sub.splitlines():
      stripped = raw_line.lstrip()
      if not stripped:
        continue
      indent = len(raw_line) - len(stripped)
      if stripped.startswith(("- [x] ", "- [X] ")):
        skip_indent = indent if skip_indent is None else min(skip_indent, indent)
        continue
      if (
        skip_indent is not None
        and indent > skip_indent
        and not stripped.startswith(("- [ ] ", "## ", "### "))
      ):
        continue
      skip_indent = None
      kept.append(raw_line)
  return kept


def _split_markdown_headings(text: str, heading_prefix: str) -> list[str]:
  blocks: list[list[str]] = []
  current: list[str] = []
  for line in text.splitlines():
    if line.startswith(heading_prefix) and current:
      blocks.append(current)
      current = [line]
    else:
      current.append(line)
  if current:
    blocks.append(current)
  return ["\n".join(block).strip() for block in blocks if any(ln.strip() for ln in block)]


def _close_unbalanced_markdown(text: str) -> str:
  out = text
  if out.count("`") % 2 == 1:
    out = f"{out}`"
  if out.count("**") % 2 == 1:
    out = f"{out}**"
  return out


def _strip_line_comment(line: str, marker: str) -> str:
  quote: str | None = None
  idx = 0
  marker_len = len(marker)
  while idx < len(line):
    ch = line[idx]
    if quote is not None:
      if ch == "\\" and idx + 1 < len(line):
        idx += 2
        continue
      if ch == quote:
        quote = None
    elif ch in {'"', "'"}:
      quote = ch
    elif line[idx : idx + marker_len] == marker:
      return line[:idx]
    idx += 1
  return line


def _extract_origin_path(label: str) -> str:
  if not label.endswith(")"):
    return ""
  for marker in ORIGIN_MARKERS:
    if marker in label:
      return _normalize_path(label.rpartition(marker)[2][:-1])
  return ""


def _normalize_path(path: str) -> str:
  return path.replace("\\", "/").removeprefix("./").lstrip("/")
