"""Stratum S0-backed signature, import, governance, constant, workflow, and roadmap scanners."""

import dataclasses
import json
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from review_loop.decoders import (
  DEFAULT_PROJECT_REVIEW_CONFIG,
  ProjectReviewConfig,
  RoadmapSpec,
  load_json_value,
  load_project_review_config,
)
from review_loop.git_diff import (
  LOCKFILE_NAMES,
  DiffBundle,
  is_test_path,
  read_base_blob,
  read_target_blob,
  run_repo_lint_digest,
)
from tools.py_repo_lint.check import load_py_lint_config
from tools.py_repo_lint.digest import (
  extract_python_constants,
  extract_python_digest,
)


MAX_DIGEST_ITEMS = 28
HALF_DIGEST_ITEMS = MAX_DIGEST_ITEMS // 2
ALLOWED_BOUNDARY_DECODER_PATHS = frozenset(
  {
    ".agents/skills/git-workflow/scripts/git_guard.py",
    ".agents/skills/review-loop/scripts/host_bridge.py",
    ".agents/skills/review-loop/scripts/review_loop/decoders.py",
    ".agents/skills/socratic-qa/scripts/ask_guard.py",
    "tools/ci/decoders.py",
  }
)
ROOT_BUILD_FILES = frozenset(
  {
    "Cargo.toml",
    "deny.toml",
    "justfile",
    "knip.json",
    "mise.toml",
    "package.json",
    "project.toml",
    "pyproject.toml",
    "repo_lint.toml",
    "rust-toolchain.toml",
  }
)
SOURCE_EXTENSIONS = (".rs", ".ts", ".py", ".css", ".html", ".wgsl")
ORIGIN_MARKERS = (" (renamed from ", " (copied from ")


@dataclasses.dataclass(frozen=True)
class S0DigestScan:
  """Combined S0 AST signatures, imports, governance deltas, constants, S1 radar, and roadmaps."""

  pub_signatures: tuple[str, ...]
  added_signatures: tuple[str, ...]
  imports: tuple[str, ...]
  governance: dict[str, int]
  constants: tuple[str, ...]
  roadmap: str
  s1_large_prod_modules: tuple[str, ...] = ()
  near_ceiling_directories: tuple[str, ...] = ()
  s0_s2_large_modules: tuple[str, ...] = ()


def extract_s0_digest_bundle(
  bundle: DiffBundle,
  file_entries: Sequence[tuple[str, str, str]],
  changed_norm: Sequence[str],
  repo_root: Path,
) -> S0DigestScan:
  """Extract AST surface deltas, constants, governance counts, and roadmap horizon via S0 tools."""
  proj_cfg = load_project_review_config(repo_root)
  allowed_suppressions = _load_allowed_suppression_paths(repo_root)
  sig_deltas, added_sigs, imports, gov_counts = _scan_python_entries(
    bundle, file_entries, repo_root, allowed_suppressions
  )
  py_constants, request_payload = _collect_constants_and_s0_request(
    bundle, file_entries, changed_norm, repo_root, proj_cfg
  )
  s0_resp = _query_repo_lint_digest(request_payload, repo_root)

  sig_deltas.extend(
    str(item) for item in cast("Sequence[object]", s0_resp.get("signature_deltas", ()))
  )
  added_sigs.extend(
    str(item) for item in cast("Sequence[object]", s0_resp.get("added_signatures", ()))
  )
  imports.extend(str(item) for item in cast("Sequence[object]", s0_resp.get("added_imports", ())))
  for key, raw_delta in cast("Mapping[str, object]", s0_resp.get("governance_delta", {})).items():
    gov_counts[str(key)] = gov_counts.get(str(key), 0) + int(cast("int", raw_delta))

  sorted_sigs = tuple(sorted(sig_deltas, key=lambda s: sig_delta_sort_key(s, proj_cfg)))
  sorted_added = tuple(sorted(set(added_sigs), key=lambda s: sig_delta_sort_key(s, proj_cfg)))
  sorted_imports = tuple(sorted(set(imports), key=lambda e: import_sort_key(e, proj_cfg)))
  non_zero_gov = {k: v for k, v in sorted(gov_counts.items()) if v != 0}
  constants = _merge_and_rank_constants(bundle, py_constants, s0_resp, proj_cfg.constant_buckets)
  roadmap = str(s0_resp.get("roadmap_horizon", ""))
  s1_large = tuple(
    str(item) for item in cast("Sequence[object]", s0_resp.get("s1_large_prod_modules", ()))
  )
  near_ceiling = tuple(
    str(item) for item in cast("Sequence[object]", s0_resp.get("near_ceiling_directories", ()))
  )
  s0_s2_large = tuple(
    str(item) for item in cast("Sequence[object]", s0_resp.get("s0_s2_large_modules", ()))
  )
  return S0DigestScan(
    pub_signatures=sorted_sigs,
    added_signatures=sorted_added,
    imports=sorted_imports,
    governance=non_zero_gov,
    constants=constants,
    roadmap=roadmap,
    s1_large_prod_modules=s1_large,
    near_ceiling_directories=near_ceiling,
    s0_s2_large_modules=s0_s2_large,
  )


def collect_workflow_triggers(changed_norm: Sequence[str], repo_root: Path) -> tuple[str, ...]:
  """Summarize .github/workflows/*.yaml event triggers and release builds when CI files change."""
  if not any(
    p.startswith((".github/", "tools/ci/"))
    or p in {"justfile", "mise.toml", "project.toml", "rust-toolchain.toml"}
    for p in changed_norm
  ):
    return ()
  wf_dir = repo_root / ".github" / "workflows"
  if not wf_dir.is_dir():
    return ()
  summaries: list[str] = []
  for wf in sorted(wf_dir.glob("*.yaml")):
    text = wf.read_text(encoding="utf-8", errors="replace")
    events = _extract_workflow_events(text)
    release_tag = (
      " [runs --release build]" if ("--release" in text and "cargo build" in text) else ""
    )
    summaries.append(f"{wf.name}: on=[{', '.join(events)}]{release_tag}")
  return tuple(summaries)


def classify_file_role(norm_path: str) -> str:
  """Classify a normalized repo-relative path into 'test', 'prod', or 'config'."""
  if is_test_path(norm_path):
    return "test"
  if norm_path.endswith(SOURCE_EXTENSIONS):
    return "prod"
  return "config"


def sig_delta_sort_key(
  entry: str,
  proj_cfg: ProjectReviewConfig = DEFAULT_PROJECT_REVIEW_CONFIG,
) -> tuple[int, str, int, str]:
  """Sort signature deltas with S1 runtime paths ahead of S0/S2 tooling paths."""
  body = entry[2:] if entry.startswith(("+ ", "- ")) else entry
  rel_path = body.partition(" :: ")[0]
  sign_order = 0 if entry.startswith("+ ") else 1
  return (path_stratum_rank(rel_path, proj_cfg), rel_path, sign_order, entry)


def import_sort_key(
  edge: str,
  proj_cfg: ProjectReviewConfig = DEFAULT_PROJECT_REVIEW_CONFIG,
) -> tuple[int, int, str]:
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
  return (tier, path_stratum_rank(rel_path, proj_cfg), edge)


def path_stratum_rank(
  norm_path: str,
  proj_cfg: ProjectReviewConfig = DEFAULT_PROJECT_REVIEW_CONFIG,
) -> int:
  """Rank repository paths with S1 runtime crates and UI ahead of S0/S2 tooling and docs."""
  if norm_path.endswith("api.ts"):
    return proj_cfg.api_ts_rank
  if norm_path in ROOT_BUILD_FILES:
    return proj_cfg.tooling_rank
  fallback = proj_cfg.tooling_rank + 1
  return next(
    (idx for prefix, idx in proj_cfg.reading_order_prefixes if norm_path.startswith(prefix)),
    fallback,
  )


def _load_allowed_suppression_paths(repo_root: Path) -> frozenset[str]:
  if (repo_root / "repo_lint.toml").is_file():
    return load_py_lint_config(repo_root).allowed_suppression_paths
  return ALLOWED_BOUNDARY_DECODER_PATHS


def _scan_python_entries(
  bundle: DiffBundle,
  file_entries: Sequence[tuple[str, str, str]],
  repo_root: Path,
  allowed_suppressions: frozenset[str],
) -> tuple[list[str], list[str], list[str], dict[str, int]]:
  sig_deltas: list[str] = []
  added_sigs: list[str] = []
  imports: list[str] = []
  gov_counts: dict[str, int] = {}

  for path, label, role in file_entries:
    if not path.endswith(".py") or role not in {"prod", "test"}:
      continue
    texts = _read_pair_texts(bundle, path, label, repo_root)
    if texts is None:
      continue
    base_text, target_text = texts
    allow_boundary = path in allowed_suppressions
    include_sigs = role == "prod"
    base_d = extract_python_digest(
      base_text, include_signatures=include_sigs, allow_report_any=allow_boundary
    )
    target_d = extract_python_digest(
      target_text, include_signatures=include_sigs, allow_report_any=allow_boundary
    )
    if (
      role == "prod"
      and target_d.boundary_decoder_suppressions != base_d.boundary_decoder_suppressions
    ):
      delta = target_d.boundary_decoder_suppressions - base_d.boundary_decoder_suppressions
      gov_counts["python_boundary_decoders"] = gov_counts.get("python_boundary_decoders", 0) + delta
    if target_d.unauthorized_suppressions != base_d.unauthorized_suppressions:
      delta = target_d.unauthorized_suppressions - base_d.unauthorized_suppressions
      gov_counts["python_suppressions"] = gov_counts.get("python_suppressions", 0) + delta

    sig_deltas.extend(
      f"- {path} :: {sig}" for sig in sorted(base_d.signatures - target_d.signatures)
    )
    sig_deltas.extend(
      f"+ {path} :: {sig}" for sig in sorted(target_d.signatures - base_d.signatures)
    )
    added_sigs.extend(f"{path} :: {sig}" for sig in sorted(target_d.signatures - base_d.signatures))
    imports.extend(f"[{role}] {path} -> {imp}" for imp in sorted(target_d.imports - base_d.imports))
  return sig_deltas, added_sigs, imports, gov_counts


def _collect_constants_and_s0_request(
  bundle: DiffBundle,
  file_entries: Sequence[tuple[str, str, str]],
  changed_norm: Sequence[str],
  repo_root: Path,
  proj_cfg: ProjectReviewConfig,
) -> tuple[list[tuple[str, str, str]], dict[str, object]]:
  file_pairs = _build_repo_lint_file_pairs(bundle, file_entries, repo_root)
  py_constants: list[tuple[str, str, str]] = []
  s0_constant_files: list[dict[str, str]] = []

  scan_paths = sorted(
    _expand_peer_scan_paths(changed_norm, repo_root, proj_cfg),
    key=lambda p: (path_stratum_rank(p, proj_cfg), p),
  )
  for rel in scan_paths:
    raw = read_target_blob(bundle, repo_root, rel)
    if raw is None:
      continue
    text = raw.decode("utf-8", errors="replace")
    if rel.endswith(".py"):
      py_constants.extend(
        (rel, name, rendered) for name, rendered in extract_python_constants(rel, text)
      )
    elif rel.endswith((".rs", ".ts")):
      s0_constant_files.append({"path": rel, "text": text})

  request_payload: dict[str, object] = {
    "file_pairs": file_pairs,
    "constant_files": s0_constant_files,
    "roadmap_files": _build_roadmap_inputs(repo_root, proj_cfg.roadmaps),
    "workspace_crates": list(proj_cfg.workspace_crates),
  }
  if not bundle.targets_worktree and bundle.target_rev:
    request_payload["target_rev"] = bundle.target_rev
  return py_constants, request_payload


def _build_repo_lint_file_pairs(
  bundle: DiffBundle,
  file_entries: Sequence[tuple[str, str, str]],
  repo_root: Path,
) -> list[dict[str, str]]:
  pairs: list[dict[str, str]] = []
  for path, label, role in file_entries:
    if Path(path).name in LOCKFILE_NAMES or not _is_s0_digest_pair_target(path):
      continue
    texts = _read_pair_texts(bundle, path, label, repo_root)
    if texts is not None:
      pairs.append({"path": path, "role": role, "base_text": texts[0], "target_text": texts[1]})
  return pairs


def _is_s0_digest_pair_target(path: str) -> bool:
  return (
    path.endswith((".rs", ".ts", ".py", ".css", ".html", ".wgsl", "mutants.toml"))
    or path in {".oxlintrc.json", ".cspell.json"}
    or path.startswith("tools/dictionaries/")
  )


def _read_pair_texts(
  bundle: DiffBundle,
  path: str,
  label: str,
  repo_root: Path,
) -> tuple[str, str] | None:
  base_text = ""
  if not label.endswith(("(added)", "(untracked)")):
    base_path = _extract_origin_path(label) or path
    base_bytes = read_base_blob(bundle, repo_root, base_path)
    base_text = base_bytes.decode("utf-8", errors="replace") if base_bytes is not None else ""

  target_text = ""
  if not label.endswith("(deleted)"):
    target_bytes = read_target_blob(bundle, repo_root, path)
    if target_bytes is None:
      return None
    target_text = target_bytes.decode("utf-8", errors="replace")
  return base_text, target_text


def _extract_origin_path(label: str) -> str:
  if not label.endswith(")"):
    return ""
  for marker in ORIGIN_MARKERS:
    if marker in label:
      return _normalize_path(label.rpartition(marker)[2][:-1])
  return ""


def _normalize_path(path: str) -> str:
  return path.replace("\\", "/").removeprefix("./").lstrip("/")


def _expand_peer_scan_paths(
  changed_norm: Sequence[str],
  repo_root: Path,
  proj_cfg: ProjectReviewConfig,
) -> set[str]:
  scan_paths = {
    p for p in changed_norm if p.endswith((".rs", ".ts", ".py")) and not is_test_path(p)
  }
  contract_files = {
    path for contract in proj_cfg.contracts for path in (contract.output, *contract.sources) if path
  }
  touches_boundary = any(
    (proj_cfg.peer_constant_dirs and p.startswith(proj_cfg.peer_constant_dirs))
    or p in contract_files
    or p.endswith("api.ts")
    for p in changed_norm
  )
  if not touches_boundary:
    return scan_paths

  for fixed in sorted(contract_files):
    if (repo_root / fixed).is_file():
      scan_paths.add(fixed)
  for dir_prefix in proj_cfg.peer_constant_dirs:
    scan_paths.update(_collect_dir_peer_ts_paths(dir_prefix, repo_root))
  return scan_paths


def _collect_dir_peer_ts_paths(dir_prefix: str, repo_root: Path) -> set[str]:
  dir_path = repo_root / dir_prefix.rstrip("/")
  if not dir_path.is_dir():
    return set()
  found = {
    candidate.relative_to(repo_root).as_posix()
    for candidate in sorted(dir_path.rglob("*.ts"))
    if not is_test_path(candidate.relative_to(repo_root).as_posix())
  }
  parent_src = dir_path.parent
  if parent_src.name == "src":
    found.update(
      api_file.relative_to(repo_root).as_posix()
      for api_file in sorted(parent_src.rglob("*api.ts"))
      if not is_test_path(api_file.relative_to(repo_root).as_posix())
    )
  return found


def _build_roadmap_inputs(
  repo_root: Path,
  roadmaps: Sequence[RoadmapSpec],
) -> list[dict[str, object]]:
  inputs: list[dict[str, object]] = []
  for spec in roadmaps:
    doc_path = repo_root / spec.path
    if doc_path.is_file():
      inputs.append(
        {
          "heading_level": spec.heading_level,
          "heading_prefix": spec.heading_prefix,
          "text": doc_path.read_text(encoding="utf-8", errors="replace"),
        }
      )
  return inputs


def _query_repo_lint_digest(
  request_payload: Mapping[str, object],
  repo_root: Path,
) -> Mapping[str, object]:
  has_work = (repo_root / "project.toml").is_file() or any(
    bool(request_payload.get(key)) for key in ("file_pairs", "constant_files", "roadmap_files")
  )
  if not has_work:
    return {}
  raw_out = run_repo_lint_digest(json.dumps(dict(request_payload)), repo_root=repo_root)
  decoded = load_json_value(raw_out)
  return cast("Mapping[str, object]", decoded) if isinstance(decoded, Mapping) else {}


def _merge_and_rank_constants(
  bundle: DiffBundle,
  py_constants: Sequence[tuple[str, str, str]],
  s0_resp: Mapping[str, object],
  constant_buckets: tuple[str, ...],
) -> tuple[str, ...]:
  touched_text = "\n".join(chunk for _, chunk in bundle.file_chunks)
  primary_prefix = constant_buckets[0] if constant_buckets else "crates/"
  secondary_prefix = constant_buckets[1] if len(constant_buckets) > 1 else "src/"
  primary_items: list[tuple[int, str]] = []
  secondary_items: list[tuple[int, str]] = []
  other_items: list[tuple[int, str]] = []

  combined: list[tuple[str, str, str]] = list(py_constants)
  for raw_item in cast("Sequence[object]", s0_resp.get("constants", ())):
    item = cast("Mapping[str, object]", raw_item)
    combined.append((str(item["path"]), str(item["name"]), str(item["rendered"])))

  for rel, const_name, rendered_entry in combined:
    target_bucket = (
      primary_items
      if rel.startswith(primary_prefix)
      else (secondary_items if rel.startswith(secondary_prefix) else other_items)
    )
    priority = 0 if const_name in touched_text else 1
    target_bucket.append((priority, rendered_entry))

  primary_sorted = [entry for _, entry in sorted(primary_items, key=lambda pair: pair[0])]
  secondary_sorted = [entry for _, entry in sorted(secondary_items, key=lambda pair: pair[0])]
  other_sorted = [entry for _, entry in sorted(other_items, key=lambda pair: pair[0])]
  return tuple(_interleave_constant_quotas(primary_sorted, secondary_sorted, other_sorted))


def _interleave_constant_quotas(
  primary_sorted: list[str],
  secondary_sorted: list[str],
  other_sorted: list[str],
) -> list[str]:
  if primary_sorted and secondary_sorted:
    primary_quota = min(
      len(primary_sorted), max(HALF_DIGEST_ITEMS, MAX_DIGEST_ITEMS - len(secondary_sorted))
    )
    secondary_quota = min(len(secondary_sorted), MAX_DIGEST_ITEMS - primary_quota)
    head = [*primary_sorted[:primary_quota], *secondary_sorted[:secondary_quota]]
    tail = [*primary_sorted[primary_quota:], *secondary_sorted[secondary_quota:], *other_sorted]
    return [*head, *tail]
  return [*primary_sorted, *secondary_sorted, *other_sorted]


def _extract_workflow_events(yaml_text: str) -> list[str]:
  tracked = ("pull_request", "push", "workflow_dispatch")
  found: set[str] = set()
  in_on_block = False
  child_indent: int | None = None
  for raw_line in yaml_text.splitlines():
    code = raw_line.split("#", 1)[0].rstrip()
    stripped = code.lstrip()
    if not stripped:
      continue
    indent = len(code) - len(stripped)
    if indent == 0:
      in_on_block = False
      child_indent = None
      key, sep, tail = stripped.partition(":")
      if sep and key.strip().strip("\"'") == "on":
        inline = tail.strip()
        if inline:
          found.update(_parse_inline_workflow_events(inline, tracked))
        else:
          in_on_block = True
    elif in_on_block:
      if child_indent is None:
        child_indent = indent
      if indent == child_indent:
        ev_key = stripped.removeprefix("-").strip().partition(":")[0].strip().strip("\"'")
        if ev_key in tracked:
          found.add(ev_key)
  return [ev for ev in tracked if ev in found]


def _parse_inline_workflow_events(inline_tail: str, tracked: Sequence[str]) -> list[str]:
  inner = inline_tail.strip().removeprefix("[").removesuffix("]")
  tokens = {part.strip().strip("\"'") for part in inner.split(",") if part.strip()}
  return [ev for ev in tracked if ev in tokens]
