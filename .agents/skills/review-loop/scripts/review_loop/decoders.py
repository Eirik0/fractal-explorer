"""Declarative JSON and project.toml boundary decoders for review_loop."""

import dataclasses
import graphlib
import json
import tomllib
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import cast


DEFAULT_READING_ORDER_PREFIXES: tuple[tuple[str, int], ...] = (
  ("crates/", 0),
  ("packages/", 1),
  ("src/", 2),
  ("tools/", 6),
  (".github/", 6),
  (".agents/", 6),
)


@dataclasses.dataclass(frozen=True)
class RoadmapSpec:
  """Declarative roadmap Markdown file and heading slice configuration."""

  path: str
  heading_level: int
  heading_prefix: str


@dataclasses.dataclass(frozen=True)
class SpecialistSpec:
  """Declarative domain-specialist path routing rule from project.toml."""

  id: str
  patterns: tuple[str, ...]
  exclude_patterns: tuple[str, ...] = ()


@dataclasses.dataclass(frozen=True)
class ContractSpec:
  """Declarative cross-language contract source/output mapping from project.toml."""

  output: str
  sources: tuple[str, ...]


@dataclasses.dataclass(frozen=True)
class ProjectReviewConfig:
  """Typed project review routing, digest ranking, and rubric overlay configuration."""

  project_name: str = ""
  overlay_path: str = ""
  reading_order_prefixes: tuple[tuple[str, int], ...] = DEFAULT_READING_ORDER_PREFIXES
  tooling_rank: int = 6
  api_ts_rank: int = 2
  roadmaps: tuple[RoadmapSpec, ...] = (
    RoadmapSpec("docs/plans/style_roadmap.md", 3, "Milestone "),
    RoadmapSpec("docs/plans/roadmap.md", 2, "Phase "),
  )
  specialists: dict[str, SpecialistSpec] = dataclasses.field(
    default_factory=dict[str, SpecialistSpec]
  )
  peer_constant_dirs: tuple[str, ...] = ()
  contracts: tuple[ContractSpec, ...] = ()
  constant_buckets: tuple[str, ...] = ("crates/", "src/")
  structural_triggers: tuple[str, ...] = ()
  workspace_crates: tuple[str, ...] = ()


DEFAULT_PROJECT_REVIEW_CONFIG = ProjectReviewConfig()


def load_project_review_config(repo_root: Path) -> ProjectReviewConfig:
  """Load declarative [review], [[targets]], and [[contracts]] metadata from project.toml."""
  manifest_path = repo_root / "project.toml"
  if not manifest_path.is_file():
    return DEFAULT_PROJECT_REVIEW_CONFIG
  doc = load_toml_object(manifest_path.read_text(encoding="utf-8"))
  project_table = _as_mapping(doc.get("project"))
  review_table = _as_mapping(doc.get("review"))
  prefixes, tooling_rank, api_rank = _derive_reading_order(
    doc.get("targets"),
    _read_str_tuple(review_table.get("reading_sub_paths")),
  )
  roadmaps = _parse_roadmaps(review_table.get("roadmaps"))
  buckets = _read_str_tuple(review_table.get("constant_buckets")) or ("crates/", "src/")
  return ProjectReviewConfig(
    project_name=str(project_table.get("name", "")).strip(),
    overlay_path=str(review_table.get("overlay_path", "")).strip(),
    reading_order_prefixes=prefixes,
    tooling_rank=tooling_rank,
    api_ts_rank=api_rank,
    roadmaps=roadmaps or DEFAULT_PROJECT_REVIEW_CONFIG.roadmaps,
    specialists=_parse_specialists(review_table.get("specialists")),
    peer_constant_dirs=_normalize_dir_prefixes(review_table.get("peer_constant_dirs")),
    contracts=_parse_contracts(doc.get("contracts")),
    constant_buckets=buckets,
    structural_triggers=_read_str_tuple(review_table.get("structural_triggers")),
    workspace_crates=_collect_workspace_crates(doc),
  )


def load_toml_object(raw: str) -> dict[str, object]:
  """Decode TOML text into a top-level string-keyed object without leaking Any."""
  return cast("dict[str, object]", tomllib.loads(raw))  # pyright: ignore[reportAny]


def load_json_value(raw: str) -> object:
  """Decode JSON text into a top-level object without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def raw_decode_json_value(raw: str, index: int = 0) -> tuple[object, int]:
  """Decode one JSON value starting at index without leaking Any."""
  value, end_idx = json.JSONDecoder().raw_decode(raw, index)  # pyright: ignore[reportAny]
  return cast("object", value), end_idx


def _derive_reading_order(
  raw_targets: object,
  sub_paths: tuple[str, ...],
) -> tuple[tuple[tuple[str, int], ...], int, int]:
  s1_cargo, s1_other = _partition_s1_targets(raw_targets)
  if not s1_cargo and not s1_other:
    return DEFAULT_READING_ORDER_PREFIXES, 6, 2

  ordered_prefixes = [
    *_topological_order_prefixes(s1_cargo),
    *_topological_order_prefixes(s1_other),
  ]
  norm_subs = [p if p.endswith("/") else f"{p}/" for p in sub_paths if p]
  ranked: list[tuple[str, int]] = []
  rank = 0
  first_non_cargo_rank: int | None = None
  cargo_prefix_set = {pair[0] for pair in s1_cargo.values()}
  for prefix in ordered_prefixes:
    is_non_cargo = prefix not in cargo_prefix_set
    matching_subs = [sub for sub in norm_subs if sub.startswith(prefix)]
    if is_non_cargo and first_non_cargo_rank is None:
      first_non_cargo_rank = rank
    for sub in matching_subs:
      ranked.append((sub, rank))
      rank += 1
    ranked.append((prefix, rank))
    rank += 1

  tooling_rank = rank
  non_s1_prefixes = _collect_non_s1_prefixes(raw_targets) or ("tools/", ".github/", ".agents/")
  ranked.extend((prefix, tooling_rank) for prefix in non_s1_prefixes)
  api_rank = first_non_cargo_rank if first_non_cargo_rank is not None else max(0, tooling_rank - 1)
  return tuple(ranked), tooling_rank, api_rank


def _partition_s1_targets(
  raw_targets: object,
) -> tuple[
  dict[str, tuple[str, tuple[str, ...]]],
  dict[str, tuple[str, tuple[str, ...]]],
]:
  s1_cargo: dict[str, tuple[str, tuple[str, ...]]] = {}
  s1_other: dict[str, tuple[str, tuple[str, ...]]] = {}
  for entry in _iter_mappings(raw_targets):
    if str(entry.get("stratum", "")).lower() != "s1":
      continue
    tid = str(entry.get("id", "")).strip()
    prefix = _first_dir_prefix(_read_str_tuple(entry.get("paths")))
    if not tid or not prefix:
      continue
    deps = _read_str_tuple(entry.get("deps"))
    target_bucket = s1_cargo if "cargo_manifest" in entry else s1_other
    target_bucket[tid] = (prefix, deps)
  return s1_cargo, s1_other


def _topological_order_prefixes(
  entries: Mapping[str, tuple[str, tuple[str, ...]]],
) -> list[str]:
  known = set(entries)
  graph = {tid: {dep for dep in deps if dep in known} for tid, (_, deps) in entries.items()}
  try:
    ordered_ids = list(graphlib.TopologicalSorter(graph).static_order())
  except graphlib.CycleError:
    ordered_ids = sorted(entries)
  return [entries[tid][0] for tid in ordered_ids if tid in entries]


def _collect_non_s1_prefixes(raw_targets: object) -> tuple[str, ...]:
  prefixes: list[str] = []
  for entry in _iter_mappings(raw_targets):
    if str(entry.get("stratum", "")).lower() not in {"s0", "s2"}:
      continue
    for pat in _read_str_tuple(entry.get("paths")):
      prefix = _first_dir_prefix((pat,))
      if prefix and prefix not in prefixes:
        prefixes.append(prefix)
  return tuple(prefixes)


def _first_dir_prefix(patterns: tuple[str, ...]) -> str:
  for pat in patterns:
    parts: list[str] = []
    for seg in pat.split("/"):
      if "*" in seg or "?" in seg:
        break
      if seg:
        parts.append(seg)
    if parts:
      return "/".join(parts) + "/"
  return ""


def _collect_workspace_crates(doc: Mapping[str, object]) -> tuple[str, ...]:
  crates: set[str] = set()
  for entry in _iter_mappings(doc.get("targets")):
    pkg = str(entry.get("cargo_package", "")).strip()
    if pkg:
      crates.add(pkg.replace("-", "_"))
      continue
    manifest = str(entry.get("cargo_manifest", "")).strip()
    if manifest:
      parent_name = PurePosixPath(manifest.replace("\\", "/")).parent.name
      if parent_name:
        crates.add(parent_name.replace("-", "_"))
  if not crates:
    topology = _as_mapping(doc.get("topology"))
    allowed = _as_mapping(topology.get("s1_crate_allowed_deps"))
    crates.update(str(k).strip().replace("-", "_") for k in allowed if str(k).strip())
  return tuple(sorted(crates))


def _parse_roadmaps(raw_roadmaps: object) -> tuple[RoadmapSpec, ...]:
  specs: list[RoadmapSpec] = []
  for entry in _iter_mappings(raw_roadmaps):
    path = str(entry.get("path", "")).strip()
    level = entry.get("heading_level")
    prefix = str(entry.get("heading_prefix", ""))
    if path and isinstance(level, int) and not isinstance(level, bool):
      specs.append(RoadmapSpec(path=path, heading_level=level, heading_prefix=prefix))
  return tuple(specs)


def _parse_specialists(raw_specialists: object) -> dict[str, SpecialistSpec]:
  specs: dict[str, SpecialistSpec] = {}
  for entry in _iter_mappings(raw_specialists):
    spec_id = str(entry.get("id", "")).strip()
    patterns = _read_str_tuple(entry.get("patterns"))
    excludes = _read_str_tuple(entry.get("exclude_patterns"))
    if spec_id and patterns:
      specs[spec_id] = SpecialistSpec(id=spec_id, patterns=patterns, exclude_patterns=excludes)
  return specs


def _parse_contracts(raw_contracts: object) -> tuple[ContractSpec, ...]:
  specs: list[ContractSpec] = []
  for entry in _iter_mappings(raw_contracts):
    output = str(entry.get("output", "")).strip()
    sources = _read_str_tuple(entry.get("sources"))
    if output or sources:
      specs.append(ContractSpec(output=output, sources=sources))
  return tuple(specs)


def _normalize_dir_prefixes(raw_value: object) -> tuple[str, ...]:
  return tuple(p if p.endswith("/") else f"{p}/" for p in _read_str_tuple(raw_value))


def _iter_mappings(raw_seq: object) -> list[Mapping[str, object]]:
  if not isinstance(raw_seq, Sequence) or isinstance(raw_seq, (str, bytes)):
    return []
  return [
    cast("Mapping[str, object]", item)
    for item in cast("Sequence[object]", raw_seq)
    if isinstance(item, Mapping)
  ]


def _as_mapping(raw_val: object) -> Mapping[str, object]:
  return cast("Mapping[str, object]", raw_val) if isinstance(raw_val, Mapping) else {}


def _read_str_tuple(raw_val: object) -> tuple[str, ...]:
  if not isinstance(raw_val, Sequence) or isinstance(raw_val, (str, bytes)):
    return ()
  return tuple(str(item).strip() for item in cast("Sequence[object]", raw_val) if str(item).strip())
