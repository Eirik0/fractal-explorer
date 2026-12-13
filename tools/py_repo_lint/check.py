"""Stratum S0 Python 3.15 AST outline, stratum-isolation, suppression, and test-layout verifier."""

import ast
import dataclasses
import io
import json
import os
import sys
import tokenize
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import TextIO, cast

from tools.ci.config import REPO_ROOT
from tools.ci.decoders import load_json_object, load_toml_object


DEFAULT_CONFIG_REL = "repo_lint.toml"
PY_RULE_PREFIX = "py-"
MIN_BANNER_REPEAT = 5
MIN_DAG_ITEMS = 2
BANNER_CHARS = frozenset("=-*~_")
PYRIGHT_MODE_DIRECTIVES = frozenset({"basic", "off", "standard", "strict"})
IGNORED_DIRS = frozenset(
  {
    ".git",
    ".hypothesis",
    ".pytest_cache",
    ".ruff_cache",
    ".rumdl_cache",
    ".venv",
    "__pycache__",
    "node_modules",
    "target",
  }
)
USAGE = "Usage: python -m tools.py_repo_lint [check] [--format=human|agent-jsonl]"
_TOKENIZE_ERRORS = (tokenize.TokenError, IndentationError)


@dataclasses.dataclass(frozen=True)
class Diagnostic:
  """Single static-verification finding compatible with repo_lint agent-jsonl output."""

  file: str
  line: int
  rule: str
  severity: str
  message: str

  def to_jsonl(self) -> str:
    """Serialize this diagnostic as a compact single-line JSON record."""
    payload = {
      "file": self.file,
      "line": self.line,
      "message": self.message,
      "rule": self.rule,
      "severity": self.severity,
    }
    return json.dumps(payload, sort_keys=True)


@dataclasses.dataclass(frozen=True)
class PyLintConfig:
  """Subset of repo_lint.toml and repo_lint_baseline.json consumed by the Python S0 verifier."""

  allowed_suppression_paths: frozenset[str]
  baseline_path: Path
  py_baseline: dict[str, frozenset[str]]
  s0_globs: tuple[str, ...] = ()
  s2_globs: tuple[str, ...] = ()
  shell_entrypoints: frozenset[str] = frozenset()


def main() -> None:
  """CLI entrypoint for Stratum S0 Python AST verification."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path = REPO_ROOT,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Run Python S0 AST checks; return 0 when clean, 1 on violations/errors, or 2 on bad args."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  parsed_format = _parse_cli_args(sys.argv[1:] if argv is None else argv)
  if parsed_format is None:
    stderr.write(f"{USAGE}\n")
    return 2

  try:
    diagnostics = check_repository(repo_root)
  except (OSError, ValueError) as err:
    stderr.write(f"py_repo_lint error: {err}\n")
    return 1

  if parsed_format == "agent-jsonl":
    stdout.writelines(f"{diag.to_jsonl()}\n" for diag in diagnostics)
  else:
    _write_human_diagnostics(diagnostics, stderr)

  return 1 if diagnostics else 0


def check_repository(
  repo_root: Path = REPO_ROOT,
  *,
  config_rel: str = DEFAULT_CONFIG_REL,
) -> tuple[Diagnostic, ...]:
  """Verify all Python files under repo_root against repo_lint.toml and repo_lint_baseline.json."""
  cfg = load_py_lint_config(repo_root, config_rel=config_rel)
  py_files = _discover_python_files(repo_root)
  py_file_set = frozenset(py_files)
  s2_roots = _collect_s2_python_roots(py_files, cfg.s2_globs)
  raw_diags: list[Diagnostic] = []
  fired_rules_by_file: dict[str, set[str]] = {}

  for rel_path in py_files:
    source = (repo_root / rel_path).read_text(encoding="utf-8")
    allow_report_any = rel_path in cfg.allowed_suppression_paths
    forbidden_roots = (
      s2_roots if _is_s0_python_path(rel_path, cfg.s0_globs, cfg.s2_globs) else frozenset[str]()
    )
    file_diags = list(
      analyze_python_file(
        rel_path,
        source,
        allow_report_any=allow_report_any,
        forbidden_s2_roots=forbidden_roots,
      )
    )
    if _should_require_colocated_test(rel_path, source, cfg.shell_entrypoints) and not (
      _has_covering_py_test(rel_path, py_file_set)
    ):
      file_diags.append(
        Diagnostic(
          file=rel_path,
          line=1,
          rule="py-colocated-test",
          severity="error",
          message=f"Executable module '{rel_path}' requires a co-located `<stem>_test.py` sibling.",
        )
      )
    for diag in file_diags:
      fired_rules_by_file.setdefault(diag.file, set()).add(diag.rule)
      if diag.rule not in cfg.py_baseline.get(diag.file, frozenset()):
        raw_diags.append(diag)

  for base_file, base_rules in sorted(cfg.py_baseline.items()):
    fired = fired_rules_by_file.get(base_file, set())
    raw_diags.extend(
      Diagnostic(
        file=base_file,
        line=1,
        rule="py-stale-baseline",
        severity="error",
        message=(
          f"Stale baseline entry '{stale_rule}' in {cfg.baseline_path.name}; "
          "remove it now that the file complies."
        ),
      )
      for stale_rule in sorted(base_rules - fired)
    )

  return tuple(sorted(raw_diags, key=lambda d: (d.file, d.line, d.rule, d.message)))


def load_py_lint_config(
  repo_root: Path = REPO_ROOT,
  *,
  config_rel: str = DEFAULT_CONFIG_REL,
) -> PyLintConfig:
  """Load Python S0 rules and py-* baseline waivers from repo_lint.toml, project.toml, and JSON."""
  raw_cfg = load_toml_object((repo_root / config_rel).read_text(encoding="utf-8"))
  general = cast("Mapping[str, object]", raw_cfg.get("general", {}))
  project_rel = _normalize_rel_path(str(general.get("project_manifest_path", "project.toml")))
  project_path = repo_root / project_rel
  raw_proj = (
    load_toml_object(project_path.read_text(encoding="utf-8"))
    if project_path.is_file()
    else cast("dict[str, object]", {})
  )

  allowed = _collect_string_set(
    raw_cfg, ("framework_topology",), "allowed_suppression_paths"
  ) | _collect_string_set(raw_proj, ("topology",), "allowed_suppression_paths")
  shells = _collect_string_set(
    raw_cfg, ("framework_topology",), "shell_entrypoints"
  ) | _collect_string_set(raw_proj, ("topology",), "shell_entrypoints")
  s0_globs = _collect_strata_globs(raw_proj, "s0")
  s2_globs = _collect_strata_globs(raw_proj, "s2")
  baseline_rel = str(general.get("baseline_path", "repo_lint_baseline.json"))
  baseline_path = repo_root / baseline_rel
  py_baseline = _load_py_baseline(baseline_path) if baseline_path.is_file() else {}
  return PyLintConfig(
    allowed_suppression_paths=allowed,
    baseline_path=baseline_path,
    py_baseline=py_baseline,
    s0_globs=s0_globs,
    s2_globs=s2_globs,
    shell_entrypoints=shells,
  )


def analyze_python_file(
  rel_path: str,
  source: str,
  *,
  allow_report_any: bool = False,
  forbidden_s2_roots: frozenset[str] = frozenset(),
) -> tuple[Diagnostic, ...]:
  """Run Python 3.15 AST outline, stratum-import, suppression, and comment checks on one module."""
  norm_path = _normalize_rel_path(rel_path)
  diagnostics: list[Diagnostic] = []
  diagnostics.extend(_check_comments_and_suppressions(norm_path, source, allow_report_any))

  try:
    tree = ast.parse(source, filename=norm_path)
  except SyntaxError as err:
    diagnostics.append(
      Diagnostic(
        file=norm_path,
        line=err.lineno or 1,
        rule="py-syntax-error",
        severity="error",
        message=f"Python syntax error: {err.msg}",
      )
    )
    return tuple(diagnostics)

  if forbidden_s2_roots:
    diagnostics.extend(_check_s0_stratum_imports(norm_path, tree, forbidden_s2_roots))
  if not _is_test_like_path(norm_path):
    diagnostics.extend(_check_module_outline(norm_path, tree))
    for node in tree.body:
      if isinstance(node, ast.ClassDef):
        diagnostics.extend(_check_class_outline(norm_path, node))
  return tuple(diagnostics)


def count_python_suppressions(source: str, *, allow_report_any: bool = False) -> tuple[int, int]:
  """Count (boundary_decoder_suppressions, unauthorized_suppressions) across comment tokens."""
  lowered = source.lower()
  if "noqa" not in lowered and "ignore" not in lowered and "pyright" not in lowered:
    return 0, 0
  boundary_sup = 0
  other_sup = 0
  try:
    for tok in tokenize.generate_tokens(io.StringIO(source).readline):
      if tok.type == tokenize.COMMENT:
        is_boundary, is_other = _classify_comment_suppression(
          tok.string, allow_report_any=allow_report_any
        )
        boundary_sup += int(is_boundary)
        other_sup += int(is_other)
  except _TOKENIZE_ERRORS:
    return boundary_sup, other_sup
  return boundary_sup, other_sup


def _parse_cli_args(raw_args: Sequence[str]) -> str | None:
  fmt = "human"
  positional: list[str] = []
  for arg in raw_args:
    if arg.startswith("--format="):
      candidate = arg.removeprefix("--format=")
      if candidate not in {"human", "agent-jsonl"}:
        return None
      fmt = candidate
    elif arg.startswith("-"):
      return None
    else:
      positional.append(arg)
  if positional not in ([], ["check"]):
    return None
  return fmt


def _write_human_diagnostics(diagnostics: Sequence[Diagnostic], stream: TextIO) -> None:
  use_color = _should_use_color(stream)
  red = "\x1b[31m" if use_color else ""
  bold = "\x1b[1m" if use_color else ""
  reset = "\x1b[0m" if use_color else ""
  stream.writelines(
    f"{red}{diag.severity}{reset}[{bold}{diag.rule}{reset}] "
    f"{diag.file}:{diag.line}: {diag.message}\n"
    for diag in diagnostics
  )
  if diagnostics:
    stream.write(f"py_repo_lint: {len(diagnostics)} violation(s) found.\n")


def _should_use_color(stream: TextIO) -> bool:
  if os.environ.get("NO_COLOR", "") != "":
    return False
  isatty = getattr(stream, "isatty", None)
  return bool(callable(isatty) and isatty())


def _discover_python_files(repo_root: Path) -> list[str]:
  discovered: list[str] = []
  for current_root, dirnames, filenames in os.walk(repo_root):
    dirnames[:] = sorted(d for d in dirnames if d not in IGNORED_DIRS)
    root_path = Path(current_root)
    for filename in sorted(filenames):
      if filename.endswith(".py"):
        rel = (root_path / filename).relative_to(repo_root).as_posix()
        discovered.append(rel)
  return sorted(discovered)


def _collect_s2_python_roots(py_files: Sequence[str], s2_globs: Sequence[str]) -> frozenset[str]:
  if not s2_globs:
    return frozenset()
  roots: set[str] = set()
  for rel in py_files:
    if not _matches_any_glob(rel, s2_globs):
      continue
    posix = PurePosixPath(rel)
    if posix.name == "__init__.py":
      roots.add(posix.parent.name)
    elif "/scripts/" in f"/{rel}":
      after_scripts = rel.rpartition("/scripts/")[2]
      top_seg = after_scripts.split("/", 1)[0]
      roots.add(top_seg.removesuffix(".py"))
    else:
      roots.add(posix.stem)
  roots.discard("")
  return frozenset(roots)


def _is_s0_python_path(rel_path: str, s0_globs: Sequence[str], s2_globs: Sequence[str]) -> bool:
  return not _matches_any_glob(rel_path, s2_globs) and _matches_any_glob(rel_path, s0_globs)


def _matches_any_glob(rel_path: str, patterns: Sequence[str]) -> bool:
  posix = PurePosixPath(rel_path)
  return any(bool(pat) and posix.full_match(pat) for pat in patterns)


def _should_require_colocated_test(
  rel_path: str,
  source: str,
  shell_entrypoints: frozenset[str],
) -> bool:
  if (
    _is_test_like_path(rel_path)
    or rel_path.endswith(("__init__.py", "__main__.py"))
    or rel_path in shell_entrypoints
  ):
    return False
  return _has_executable_python_ast(source)


def _has_executable_python_ast(source: str) -> bool:
  try:
    tree = ast.parse(source)
  except SyntaxError:
    return False
  for node in tree.body:
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
      if not _is_stub_body(node.body):
        return True
    elif (
      isinstance(node, ast.ClassDef)
      and not _is_protocol_class_def(node)
      and any(
        isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)) and not _is_stub_body(child.body)
        for child in node.body
      )
    ):
      return True
  return False


def _is_protocol_class_def(cls_node: ast.ClassDef) -> bool:
  for base in cls_node.bases:
    if isinstance(base, ast.Name) and base.id == "Protocol":
      return True
    if isinstance(base, ast.Attribute) and base.attr == "Protocol":
      return True
  return False


def _is_stub_body(body: Sequence[ast.stmt]) -> bool:
  non_doc = [
    stmt
    for idx, stmt in enumerate(body)
    if not (
      idx == 0
      and isinstance(stmt, ast.Expr)
      and isinstance(stmt.value, ast.Constant)
      and isinstance(stmt.value.value, str)
    )
  ]
  return (
    len(non_doc) == 1
    and isinstance(non_doc[0], ast.Expr)
    and isinstance(non_doc[0].value, ast.Constant)
    and non_doc[0].value.value is Ellipsis
  )


def _has_covering_py_test(rel_path: str, py_file_set: frozenset[str]) -> bool:
  stem_path = rel_path.removesuffix(".py")
  if f"{stem_path}_test.py" in py_file_set:
    return True
  if "/" in stem_path:
    parent_dir = stem_path.rsplit("/", 1)[0]
    if f"{parent_dir}_test.py" in py_file_set:
      return True
  return False


def _check_s0_stratum_imports(
  norm_path: str,
  tree: ast.Module,
  forbidden_s2_roots: frozenset[str],
) -> list[Diagnostic]:
  diags: list[Diagnostic] = []
  for node in ast.walk(tree):
    if isinstance(node, ast.Import):
      for alias in node.names:
        root = alias.name.split(".", 1)[0]
        if root in forbidden_s2_roots:
          diags.append(
            Diagnostic(
              file=norm_path,
              line=node.lineno,
              rule="py-stratum-isolation",
              severity="error",
              message=f"Stratum S0 Python module cannot import Stratum S2 module '{alias.name}'.",
            )
          )
    elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
      root = node.module.split(".", 1)[0]
      if root in forbidden_s2_roots or any(a.name in forbidden_s2_roots for a in node.names):
        diags.append(
          Diagnostic(
            file=norm_path,
            line=node.lineno,
            rule="py-stratum-isolation",
            severity="error",
            message=f"Stratum S0 Python module cannot import Stratum S2 module '{node.module}'.",
          )
        )
  return diags


def _load_py_baseline(baseline_path: Path) -> dict[str, frozenset[str]]:
  raw = load_json_object(baseline_path.read_text(encoding="utf-8"))
  entries = cast("Mapping[str, object]", raw.get("entries", {}))
  result: dict[str, frozenset[str]] = {}
  for file_key, raw_rules in entries.items():
    norm_file = _normalize_rel_path(str(file_key))
    rules = frozenset(
      str(r) for r in cast("Sequence[object]", raw_rules) if str(r).startswith(PY_RULE_PREFIX)
    )
    if rules:
      result[norm_file] = rules
  return result


def _check_comments_and_suppressions(
  norm_path: str,
  source: str,
  allow_report_any: bool,
) -> list[Diagnostic]:
  diags: list[Diagnostic] = []
  try:
    tokens = list(tokenize.generate_tokens(io.StringIO(source).readline))
  except _TOKENIZE_ERRORS:
    return diags

  for tok in tokens:
    if tok.type != tokenize.COMMENT:
      continue
    line_no = tok.start[0]
    text = tok.string
    _, is_unauth = _classify_comment_suppression(text, allow_report_any=allow_report_any)
    if is_unauth:
      diags.append(
        Diagnostic(
          file=norm_path,
          line=line_no,
          rule="py-no-suppression",
          severity="error",
          message="Naked Python lint/type suppression comment is forbidden.",
        )
      )
    if _is_ascii_banner_comment(text):
      diags.append(
        Diagnostic(
          file=norm_path,
          line=line_no,
          rule="py-comment-hygiene",
          severity="error",
          message="ASCII divider banner comment is forbidden; rely on cohesive modules.",
        )
      )
    if _has_untracked_todo(text):
      diags.append(
        Diagnostic(
          file=norm_path,
          line=line_no,
          rule="py-comment-hygiene",
          severity="error",
          message="Untracked TODO/FIXME comment is forbidden; track work under docs/plans/.",
        )
      )
  return diags


def _is_ascii_banner_comment(comment: str) -> bool:
  body = comment.lstrip("#").strip()
  if len(body) < MIN_BANNER_REPEAT:
    return False
  return any(ch * MIN_BANNER_REPEAT in body for ch in BANNER_CHARS)


def _has_untracked_todo(comment: str) -> bool:
  body = comment.lstrip("#").strip()
  for marker in ("TODO", "FIXME"):
    idx = body.find(marker)
    if idx >= 0:
      before_ok = idx == 0 or not (body[idx - 1].isascii() and body[idx - 1].isalnum())
      after_pos = idx + len(marker)
      after_ok = after_pos == len(body) or body[after_pos] in {":", " ", "("}
      if before_ok and after_ok:
        return True
  return False


def _check_module_outline(norm_path: str, tree: ast.Module) -> list[Diagnostic]:
  diags: list[Diagnostic] = []
  stmts = tree.body
  seen_non_import = False
  for idx, stmt in enumerate(stmts):
    if idx == 0 and _is_docstring_stmt(stmt):
      continue
    if _is_import_band_stmt(stmt):
      if seen_non_import:
        diags.append(
          Diagnostic(
            file=norm_path,
            line=stmt.lineno,
            rule="py-import-band",
            severity="error",
            message="Top-level imports must remain in the top module import band.",
          )
        )
    else:
      seen_non_import = True

    if _is_main_guard(stmt) and idx != len(stmts) - 1:
      diags.append(
        Diagnostic(
          file=norm_path,
          line=stmt.lineno,
          rule="py-tail-main",
          severity="error",
          message="`if __name__ == '__main__':` must be the final top-level statement.",
        )
      )

  diags.extend(_check_module_public_first_and_stepdown(norm_path, stmts))
  return diags


def _is_docstring_stmt(stmt: ast.stmt) -> bool:
  return (
    isinstance(stmt, ast.Expr)
    and isinstance(stmt.value, ast.Constant)
    and isinstance(stmt.value.value, str)
  )


def _is_import_band_stmt(stmt: ast.stmt) -> bool:
  if isinstance(stmt, (ast.Import, ast.ImportFrom)):
    return True
  return (
    isinstance(stmt, ast.If) and isinstance(stmt.test, ast.Name) and stmt.test.id == "TYPE_CHECKING"
  )


def _check_module_public_first_and_stepdown(
  norm_path: str,
  stmts: Sequence[ast.stmt],
) -> list[Diagnostic]:
  defs: list[tuple[int, str, bool, ast.stmt]] = []
  def_names: set[str] = set()
  for idx, stmt in enumerate(stmts):
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
      if isinstance(stmt, ast.ClassDef) and _is_colocated_type_class(stmt):
        continue
      is_private = stmt.name.startswith("_")
      defs.append((idx, stmt.name, is_private, stmt))
      def_names.add(stmt.name)

  if not defs:
    return []

  load_allowed = _compute_module_load_exempt_privates(stmts, def_names)
  diags: list[Diagnostic] = []
  first_call_time_private: tuple[str, int] | None = None
  for _, name, is_private, stmt in defs:
    if is_private:
      if name not in load_allowed and first_call_time_private is None:
        first_call_time_private = (name, stmt.lineno)
    elif first_call_time_private is not None:
      priv_name, priv_line = first_call_time_private
      diags.append(
        Diagnostic(
          file=norm_path,
          line=stmt.lineno,
          rule="py-public-first",
          severity="error",
          message=(
            f"Public item '{name}' appears after call-time private helper "
            f"'{priv_name}' (line {priv_line})."
          ),
        )
      )

  fn_defs = [
    (name, is_private, stmt)
    for _, name, is_private, stmt in defs
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef))
  ]
  diags.extend(_check_function_tier_stepdown(norm_path, fn_defs, is_method=False))
  return diags


def _is_colocated_type_class(cls_node: ast.ClassDef) -> bool:
  type_bases = {"NamedTuple", "Namespace", "Protocol", "TypedDict"}
  has_type_base = any(_tail_attr_name(base) in type_bases for base in cls_node.bases)
  has_dataclass_dec = any(_is_dataclass_decorator(dec) for dec in cls_node.decorator_list)
  if not (has_type_base or has_dataclass_dec):
    return False
  if has_type_base and "Protocol" in {_tail_attr_name(base) for base in cls_node.bases}:
    return True
  return not any(
    isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)) for item in cls_node.body
  )


def _is_dataclass_decorator(expr: ast.expr) -> bool:
  target = expr.func if isinstance(expr, ast.Call) else expr
  return _tail_attr_name(target) == "dataclass"


def _tail_attr_name(expr: ast.expr) -> str:
  if isinstance(expr, ast.Name):
    return expr.id
  if isinstance(expr, ast.Attribute):
    return expr.attr
  return ""


def _compute_module_load_exempt_privates(
  stmts: Sequence[ast.stmt],
  def_names: set[str],
) -> set[str]:
  fn_map: dict[str, ast.FunctionDef | ast.AsyncFunctionDef] = {
    stmt.name: stmt
    for stmt in stmts
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)) and stmt.name.startswith("_")
  }
  last_public_idx = max(
    (
      idx
      for idx, stmt in enumerate(stmts)
      if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
      and not stmt.name.startswith("_")
    ),
    default=-1,
  )
  if last_public_idx < 0:
    return set()

  eager_refs: set[str] = set()
  eager_calls: set[str] = set()
  for idx, stmt in enumerate(stmts):
    is_def = isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
    if (idx <= last_public_idx or not is_def) and not _is_main_guard(stmt):
      refs, calls = _collect_eager_stmt_refs(stmt, def_names)
      eager_refs.update(refs)
      eager_calls.update(calls)

  exempt = {name for name in eager_refs if name.startswith("_")}
  worklist = [name for name in eager_calls if name in fn_map]
  while worklist:
    current = worklist.pop()
    exempt.add(current)
    for callee in _collect_body_calls(fn_map[current], set(fn_map), is_method=False):
      if callee not in exempt:
        exempt.add(callee)
        worklist.append(callee)
  return exempt


def _is_main_guard(stmt: ast.stmt) -> bool:
  if not isinstance(stmt, ast.If) or not isinstance(stmt.test, ast.Compare):
    return False
  cmp = stmt.test
  return (
    isinstance(cmp.left, ast.Name)
    and cmp.left.id == "__name__"
    and len(cmp.ops) == 1
    and isinstance(cmp.ops[0], ast.Eq)
    and len(cmp.comparators) == 1
    and isinstance(cmp.comparators[0], ast.Constant)
    and cmp.comparators[0].value == "__main__"
  )


def _collect_eager_stmt_refs(stmt: ast.stmt, candidates: set[str]) -> tuple[set[str], set[str]]:
  roots: list[ast.AST] = []
  if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
    roots.extend(stmt.decorator_list)
    roots.extend(stmt.args.defaults)
    roots.extend(d for d in stmt.args.kw_defaults if d is not None)
  elif isinstance(stmt, ast.ClassDef):
    roots.extend(stmt.decorator_list)
    roots.extend(stmt.bases)
    roots.extend(kw.value for kw in stmt.keywords)
    for item in stmt.body:
      if not isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
        roots.append(item)
      elif isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
        roots.extend(item.decorator_list)
        roots.extend(item.args.defaults)
        roots.extend(d for d in item.args.kw_defaults if d is not None)
  else:
    roots.append(stmt)

  refs: set[str] = set()
  calls: set[str] = set()
  for root in roots:
    _walk_stopping_at_callables(root, candidates, refs, calls)
  return refs, calls


def _walk_stopping_at_callables(
  node: ast.AST,
  candidates: set[str],
  refs: set[str],
  calls: set[str],
) -> None:
  if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
    return
  if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id in candidates:
    refs.add(node.id)
  if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id in candidates:
    calls.add(node.func.id)
  for child in ast.iter_child_nodes(node):
    _walk_stopping_at_callables(child, candidates, refs, calls)


def _check_class_outline(norm_path: str, cls_node: ast.ClassDef) -> list[Diagnostic]:
  methods: list[tuple[str, bool, ast.FunctionDef | ast.AsyncFunctionDef]] = []
  diags: list[Diagnostic] = []
  first_private: tuple[str, int] | None = None

  for item in cls_node.body:
    if not isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
      continue
    is_dunder = item.name.startswith("__") and item.name.endswith("__")
    is_private = item.name.startswith("_") and not is_dunder
    methods.append((item.name, is_private, item))
    if is_private:
      if first_private is None:
        first_private = (item.name, item.lineno)
    elif first_private is not None:
      priv_name, priv_line = first_private
      diags.append(
        Diagnostic(
          file=norm_path,
          line=item.lineno,
          rule="py-public-first",
          severity="error",
          message=(
            f"Public method '{cls_node.name}.{item.name}' appears after private method "
            f"'{priv_name}' (line {priv_line})."
          ),
        )
      )

  diags.extend(_check_function_tier_stepdown(norm_path, methods, is_method=True))
  return diags


def _check_function_tier_stepdown(
  norm_path: str,
  items: Sequence[tuple[str, bool, ast.FunctionDef | ast.AsyncFunctionDef]],
  *,
  is_method: bool,
) -> list[Diagnostic]:
  diags: list[Diagnostic] = []
  for tier_private in (False, True):
    tier_items = [(name, node) for name, is_priv, node in items if is_priv == tier_private]
    if len(tier_items) < MIN_DAG_ITEMS:
      continue
    diags.extend(_check_single_tier_dag(norm_path, tier_items, is_method=is_method))
  return diags


def _check_single_tier_dag(
  norm_path: str,
  tier_items: Sequence[tuple[str, ast.FunctionDef | ast.AsyncFunctionDef]],
  *,
  is_method: bool,
) -> list[Diagnostic]:
  order_index: dict[str, int] = {}
  nodes_by_name: dict[str, ast.FunctionDef | ast.AsyncFunctionDef] = {}
  for idx, (name, node) in enumerate(tier_items):
    if name not in order_index:
      order_index[name] = idx
      nodes_by_name[name] = node

  tier_names = set(order_index)
  edges: dict[str, set[str]] = {
    name: _collect_body_calls(node, tier_names, is_method=is_method) - {name}
    for name, node in nodes_by_name.items()
  }
  scc_id = _tarjan_scc(tier_names, edges)

  diags: list[Diagnostic] = []
  for caller, callees in sorted(edges.items(), key=lambda item: order_index[item[0]]):
    for callee in sorted(callees, key=lambda c: order_index[c]):
      if scc_id[caller] != scc_id[callee] and order_index[caller] > order_index[callee]:
        caller_node = nodes_by_name[caller]
        callee_node = nodes_by_name[callee]
        diags.append(
          Diagnostic(
            file=norm_path,
            line=caller_node.lineno,
            rule="py-call-stepdown",
            severity="error",
            message=(
              f"Caller '{caller}' (line {caller_node.lineno}) must precede same-tier "
              f"helper '{callee}' (line {callee_node.lineno})."
            ),
          )
        )
  return diags


def _collect_body_calls(
  fn_node: ast.FunctionDef | ast.AsyncFunctionDef,
  tier_names: set[str],
  *,
  is_method: bool,
) -> set[str]:
  self_param = _first_receiver_name(fn_node) if is_method else None
  refs: set[str] = set()
  for stmt in fn_node.body:
    _walk_same_tier_refs(stmt, tier_names, self_param, refs)
  return refs


def _first_receiver_name(fn_node: ast.FunctionDef | ast.AsyncFunctionDef) -> str | None:
  all_pos = [*fn_node.args.posonlyargs, *fn_node.args.args]
  if not all_pos:
    return None
  first = all_pos[0].arg
  return first if first in {"self", "cls"} else None


def _walk_same_tier_refs(
  node: ast.AST,
  tier_names: set[str],
  self_param: str | None,
  refs: set[str],
) -> None:
  if isinstance(node, ast.ClassDef):
    return
  if self_param is not None:
    if (
      isinstance(node, ast.Attribute)
      and isinstance(node.ctx, ast.Load)
      and isinstance(node.value, ast.Name)
      and node.value.id == self_param
      and node.attr in tier_names
    ):
      refs.add(node.attr)
  elif isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id in tier_names:
    refs.add(node.id)

  for child in ast.iter_child_nodes(node):
    _walk_same_tier_refs(child, tier_names, self_param, refs)


def _tarjan_scc(nodes: set[str], edges: Mapping[str, set[str]]) -> dict[str, int]:
  index_counter = 0
  indices: dict[str, int] = {}
  lowlink: dict[str, int] = {}
  stack: list[str] = []
  on_stack: set[str] = set()
  component_of: dict[str, int] = {}
  comp_counter = 0

  def strongconnect(node: str) -> None:
    nonlocal index_counter, comp_counter
    indices[node] = index_counter
    lowlink[node] = index_counter
    index_counter += 1
    stack.append(node)
    on_stack.add(node)

    for successor in sorted(edges.get(node, set())):
      if successor not in indices:
        strongconnect(successor)
        lowlink[node] = min(lowlink[node], lowlink[successor])
      elif successor in on_stack:
        lowlink[node] = min(lowlink[node], indices[successor])

    if lowlink[node] == indices[node]:
      while True:
        member = stack.pop()
        on_stack.remove(member)
        component_of[member] = comp_counter
        if member == node:
          break
      comp_counter += 1

  for node in sorted(nodes):
    if node not in indices:
      strongconnect(node)
  return component_of


def _classify_comment_suppression(
  comment_text: str,
  *,
  allow_report_any: bool,
) -> tuple[bool, bool]:
  lower = " ".join(comment_text.lower().split())
  has_type_ignore = _has_colon_directive(lower, "type", "ignore")
  has_pyright_ignore = _has_colon_directive(lower, "pyright", "ignore")
  has_pyright_file = _has_pyright_file_directive(lower)
  has_noqa = _find_noqa_directive_tail(lower) is not None
  if (
    allow_report_any
    and has_pyright_ignore
    and not has_pyright_file
    and not has_type_ignore
    and not has_noqa
    and _has_only_report_any_pyright_ignores(comment_text)
  ):
    return True, False
  return False, has_type_ignore or has_pyright_ignore or has_pyright_file or has_noqa


def _has_pyright_file_directive(lower_comment: str) -> bool:
  search_start = 0
  while True:
    idx = lower_comment.find("pyright:", search_start)
    if idx < 0:
      return False
    if lower_comment[:idx].rstrip().endswith("#"):
      tail = lower_comment[idx + len("pyright:") :].strip()
      for raw_tok in tail.split("#", 1)[0].split(","):
        token = raw_tok.strip()
        if token in PYRIGHT_MODE_DIRECTIVES or (
          "=" in token and token.partition("=")[0].strip().startswith("report")
        ):
          return True
    search_start = idx + len("pyright:")


def _find_noqa_directive_tail(lower_comment: str) -> str | None:
  search_start = 0
  while True:
    idx = lower_comment.find("noqa", search_start)
    if idx < 0:
      return None
    prefix = lower_comment[:idx].rstrip()
    after = lower_comment[idx + len("noqa") :]
    valid_prefix = prefix.endswith("#") or any(
      prefix.endswith(tag) and prefix[: -len(tag)].rstrip().endswith("#")
      for tag in ("ruff:", "flake8:")
    )
    if valid_prefix and (not after or after.startswith((":", " #"))):
      return after
    search_start = idx + len("noqa")


def _has_only_report_any_pyright_ignores(comment_text: str) -> bool:
  normalized = " ".join(comment_text.split())
  lower = normalized.lower()
  if _has_exact_hash_directive(lower, "pyright:ignore"):
    return False
  search_start = 0
  found = False
  while True:
    idx = lower.find("pyright: ignore", search_start)
    if idx < 0:
      return found
    if normalized[:idx].rstrip().endswith("#"):
      found = True
      tail = normalized[idx + len("pyright: ignore") :].lstrip()
      if not _is_report_any_bracket_tail(tail):
        return False
    search_start = idx + len("pyright: ignore")


def _is_report_any_bracket_tail(tail: str) -> bool:
  close_idx = tail.find("]")
  if not tail.startswith("[") or close_idx < 0:
    return False
  codes = [code.strip() for code in tail[1:close_idx].split(",") if code.strip()]
  after_bracket = tail[close_idx + 1 :].lstrip()
  return codes == ["reportAny"] and (not after_bracket or after_bracket.startswith("#"))


def _has_colon_directive(lower_comment: str, tool: str, verb: str) -> bool:
  return _has_exact_hash_directive(lower_comment, f"{tool}: {verb}") or _has_exact_hash_directive(
    lower_comment, f"{tool}:{verb}"
  )


def _has_exact_hash_directive(lower_comment: str, candidate: str) -> bool:
  search_start = 0
  while True:
    idx = lower_comment.find(candidate, search_start)
    if idx < 0:
      return False
    if lower_comment[:idx].rstrip().endswith("#"):
      return True
    search_start = idx + len(candidate)


def _is_test_like_path(norm_path: str) -> bool:
  wrapped = f"/{norm_path}"
  return (
    norm_path.endswith("_test.py")
    or wrapped.endswith("/conftest.py")
    or "/tests/" in wrapped
    or "test_support." in norm_path
  )


def _collect_string_set(
  doc: Mapping[str, object],
  sections: tuple[str, ...],
  key: str,
) -> frozenset[str]:
  items: list[str] = []
  for sec_name in sections:
    sec = doc.get(sec_name)
    if isinstance(sec, Mapping):
      raw_seq = cast("Mapping[str, object]", sec).get(key, ())
      if isinstance(raw_seq, Sequence) and not isinstance(raw_seq, (str, bytes)):
        items.extend(_normalize_rel_path(str(entry)) for entry in cast("Sequence[object]", raw_seq))
  return frozenset(items)


def _collect_strata_globs(
  project_doc: Mapping[str, object],
  stratum_key: str,
) -> tuple[str, ...]:
  strata = project_doc.get("strata")
  if not isinstance(strata, Mapping):
    return ()
  raw_seq = cast("Mapping[str, object]", strata).get(stratum_key, ())
  if not isinstance(raw_seq, Sequence) or isinstance(raw_seq, (str, bytes)):
    return ()
  return tuple(_normalize_rel_path(str(entry)) for entry in cast("Sequence[object]", raw_seq))


def _normalize_rel_path(path: str) -> str:
  return PurePosixPath(path.replace("\\", "/")).as_posix().removeprefix("./").lstrip("/")


if __name__ == "__main__":
  main()
