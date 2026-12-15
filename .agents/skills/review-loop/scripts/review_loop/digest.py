"""Stage 0 structural and governance digest, deterministic review map, and snapshot diffing."""

import dataclasses
import hashlib
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Self, cast

from review_loop.decoders import ProjectReviewConfig, load_project_review_config
from review_loop.digest_scanners import (
  MAX_DIGEST_ITEMS,
  classify_file_role,
  collect_workflow_triggers,
  extract_s0_digest_bundle,
  import_sort_key,
  path_stratum_rank,
  sig_delta_sort_key,
)
from review_loop.git_diff import (
  BINARY_PROBE_BYTES,
  DEFAULT_REPO_ROOT,
  DiffBundle,
  read_target_blob,
  run_git,
)


LARGE_FILE_LOC_THRESHOLD = 350
MIN_BULK_RENAMES = 5
MAX_PURE_MOVE_EDITED_LINES = 50
NUMSTAT_FIELD_COUNT = 3


@dataclasses.dataclass(frozen=True)
class FileDelta:
  """Line-count and role metadata for a single touched repository path."""

  path: str
  label: str
  role: str
  added_lines: int
  deleted_lines: int
  before_loc: int
  after_loc: int


@dataclasses.dataclass(frozen=True)
class CommitSeamRow:
  """Rename-vs-edit atomicity metrics for a single commit or dirty working tree."""

  label: str
  renamed_files: int
  modified_files: int
  added_lines: int
  deleted_lines: int
  mixed_move_and_edit: bool


@dataclasses.dataclass(frozen=True)
class DigestSnapshot:
  """Serializable Pass-1 structural baseline bound to a canonical base_rev SHA."""

  base_rev: str = ""
  pub_signatures: tuple[str, ...] = ()
  suppressions: dict[str, int] = dataclasses.field(default_factory=dict[str, int])
  cross_module_imports: tuple[str, ...] = ()
  architectural_notes: tuple[str, ...] = ()
  file_fingerprints: dict[str, str] = dataclasses.field(default_factory=dict[str, str])

  @classmethod
  def from_mapping(cls, raw: Mapping[str, object]) -> Self:
    """Rehydrate a snapshot from Pass 1's JSON output or workflow Args."""
    raw_base = str(raw.get("base_rev", "")).strip()
    sigs = _extract_snapshot_strings(raw.get("pub_signatures"))
    imps = _extract_snapshot_strings(raw.get("cross_module_imports"))
    notes = _extract_snapshot_strings(raw.get("architectural_notes"), strip_empty=True)
    raw_sup = raw.get("suppressions")
    sup = (
      {str(k): int(cast("int", v)) for k, v in cast("Mapping[str, object]", raw_sup).items()}
      if isinstance(raw_sup, Mapping)
      else {}
    )
    raw_fps = raw.get("file_fingerprints")
    fps = (
      {str(k): str(v) for k, v in cast("Mapping[str, object]", raw_fps).items()}
      if isinstance(raw_fps, Mapping)
      else {}
    )
    return cls(
      base_rev=raw_base,
      pub_signatures=sigs,
      suppressions=sup,
      cross_module_imports=imps,
      architectural_notes=notes,
      file_fingerprints=fps,
    )

  def to_dict(self) -> dict[str, object]:
    """Serialize snapshot into plain JSON-compatible primitives."""
    return {
      "base_rev": self.base_rev,
      "pub_signatures": list(self.pub_signatures),
      "suppressions": dict(self.suppressions),
      "cross_module_imports": list(self.cross_module_imports),
      "architectural_notes": list(self.architectural_notes),
      "file_fingerprints": dict(self.file_fingerprints),
    }


@dataclasses.dataclass(frozen=True)
class StructuralDigest:
  """Complete non-truncated branch structural summary, review map, and snapshot."""

  file_deltas: tuple[FileDelta, ...]
  omitted_summaries: dict[str, str]
  commit_seams: tuple[CommitSeamRow, ...]
  pub_signature_deltas: tuple[str, ...]
  import_edges: tuple[str, ...]
  peer_constants: tuple[str, ...]
  workflow_triggers: tuple[str, ...]
  roadmap_horizon: str
  governance_delta: dict[str, int]
  snapshot: DigestSnapshot
  pass2_delta_markdown: str
  review_map: dict[str, object]
  markdown: str
  pass2_changed_files: tuple[str, ...] = ()
  pass2_macro_trigger: bool = False
  s1_large_prod_modules: tuple[str, ...] = ()
  near_ceiling_directories: tuple[str, ...] = ()
  s0_s2_large_modules: tuple[str, ...] = ()


def build_structural_digest(
  bundle: DiffBundle,
  *,
  repo_root: Path = DEFAULT_REPO_ROOT,
  prior_snapshot: Mapping[str, object] | None = None,
  incremental_head: bool = False,
) -> StructuralDigest:
  """Build the zero-truncation Stage-0 StructuralDigest, review_map, and Pass-2 delta."""
  file_deltas, content_hashes = _collect_file_deltas(bundle, repo_root)
  commit_seams = _collect_commit_seams(bundle, repo_root)
  changed_norm = [fd.path for fd in file_deltas]
  entries = [(fd.path, fd.label, fd.role) for fd in file_deltas]
  s0_scan = extract_s0_digest_bundle(bundle, entries, changed_norm, repo_root)
  parts = _DigestParts(
    file_deltas=file_deltas,
    commit_seams=commit_seams,
    pub_sigs=s0_scan.pub_signatures,
    imports=s0_scan.imports,
    constants=s0_scan.constants,
    workflows=collect_workflow_triggers(changed_norm, repo_root),
    governance=s0_scan.governance,
    roadmap=s0_scan.roadmap,
    s1_large_prod=s0_scan.s1_large_prod_modules,
    near_ceiling_dirs=s0_scan.near_ceiling_directories,
    s0_s2_large=s0_scan.s0_s2_large_modules,
  )

  omitted_set = {_normalize(p) for p in bundle.omitted_files}
  omitted_summaries = {
    fd.path: (
      f"{fd.path} [{fd.role}, +{fd.added_lines}/-{fd.deleted_lines}, "
      f"{fd.before_loc} -> {fd.after_loc} LoC"
      f"{', >350 LoC' if fd.after_loc > LARGE_FILE_LOC_THRESHOLD else ''}]"
    )
    for fd in file_deltas
    if fd.path in omitted_set
  }

  parsed_prior = DigestSnapshot.from_mapping(prior_snapshot) if prior_snapshot is not None else None
  prior_notes = parsed_prior.architectural_notes if parsed_prior is not None else ()
  fingerprints = {fd.path: f"{fd.role}|{fd.label}|{content_hashes[fd.path]}" for fd in file_deltas}
  snapshot = DigestSnapshot(
    base_rev=bundle.base_rev,
    pub_signatures=s0_scan.added_signatures,
    suppressions=s0_scan.governance,
    cross_module_imports=s0_scan.imports,
    architectural_notes=prior_notes,
    file_fingerprints=fingerprints,
  )
  pass2_md, pass2_changed, pass2_macro = (
    _analyze_pass2_delta(snapshot, parsed_prior, incremental_head=incremental_head)
    if parsed_prior is not None
    else ("", (), False)
  )
  proj_cfg = load_project_review_config(repo_root)
  review_map = _build_review_map(parts, proj_cfg, architectural_notes=prior_notes)
  markdown = _render_digest_markdown(parts)

  return StructuralDigest(
    file_deltas=file_deltas,
    omitted_summaries=omitted_summaries,
    commit_seams=commit_seams,
    pub_signature_deltas=s0_scan.pub_signatures,
    import_edges=s0_scan.imports,
    peer_constants=parts.constants,
    workflow_triggers=parts.workflows,
    roadmap_horizon=parts.roadmap,
    governance_delta=s0_scan.governance,
    snapshot=snapshot,
    pass2_delta_markdown=pass2_md,
    review_map=review_map,
    markdown=markdown,
    pass2_changed_files=pass2_changed,
    pass2_macro_trigger=pass2_macro,
    s1_large_prod_modules=s0_scan.s1_large_prod_modules,
    near_ceiling_directories=s0_scan.near_ceiling_directories,
    s0_s2_large_modules=s0_scan.s0_s2_large_modules,
  )


def compute_pass2_delta(
  current: DigestSnapshot,
  prior: DigestSnapshot,
  *,
  incremental_head: bool = False,
) -> str:
  """Format newly added public signatures, suppressions, or cross-module imports since Pass 1."""
  return _analyze_pass2_delta(current, prior, incremental_head=incremental_head)[0]


@dataclasses.dataclass(frozen=True)
class _DigestParts:
  file_deltas: tuple[FileDelta, ...]
  commit_seams: tuple[CommitSeamRow, ...]
  pub_sigs: tuple[str, ...]
  imports: tuple[str, ...]
  constants: tuple[str, ...]
  workflows: tuple[str, ...]
  governance: dict[str, int]
  roadmap: str
  s1_large_prod: tuple[str, ...] = ()
  near_ceiling_dirs: tuple[str, ...] = ()
  s0_s2_large: tuple[str, ...] = ()


def _analyze_pass2_delta(
  current: DigestSnapshot,
  prior: DigestSnapshot,
  *,
  incremental_head: bool = False,
) -> tuple[str, tuple[str, ...], bool]:
  same_base = not current.base_rev or not prior.base_rev or current.base_rev == prior.base_rev
  if same_base:
    new_sigs = sorted(
      set(current.pub_signatures) - set(prior.pub_signatures), key=sig_delta_sort_key
    )
    new_imps = sorted(
      set(current.cross_module_imports) - set(prior.cross_module_imports), key=import_sort_key
    )
    all_keys = sorted(set(current.suppressions) | set(prior.suppressions))
    inc_sup = {
      key: delta
      for key in all_keys
      if (delta := current.suppressions.get(key, 0) - prior.suppressions.get(key, 0)) > 0
    }
    changed_paths, topology_changed = _diff_snapshot_fingerprints(
      current.file_fingerprints, prior.file_fingerprints
    )
  elif incremental_head:
    new_sigs = sorted(set(current.pub_signatures), key=sig_delta_sort_key)
    new_imps = sorted(set(current.cross_module_imports), key=import_sort_key)
    inc_sup = {key: val for key, val in sorted(current.suppressions.items()) if val > 0}
    changed_paths = set(current.file_fingerprints)
    topology_changed = any(
      _is_source_topology_fingerprint(fp) for fp in current.file_fingerprints.values()
    )
  else:
    return "", (), False

  changed_paths.update(_extract_paths_from_sigs_and_imports(new_sigs, new_imps))
  macro_trigger = bool(new_sigs or inc_sup or topology_changed)
  markdown = _render_pass2_delta_markdown(new_sigs, new_imps, inc_sup)
  return markdown, tuple(sorted(changed_paths)), macro_trigger


def _diff_snapshot_fingerprints(
  current_fps: Mapping[str, str],
  prior_fps: Mapping[str, str],
) -> tuple[set[str], bool]:
  if not prior_fps:
    return set(), False
  changed: set[str] = set()
  topology_changed = False
  for path in set(current_fps) | set(prior_fps):
    cur_fp = current_fps.get(path)
    old_fp = prior_fps.get(path)
    if cur_fp == old_fp:
      continue
    changed.add(path)
    cur_role, cur_label = _split_fp_role_and_label(cur_fp)
    old_role, old_label = _split_fp_role_and_label(old_fp)
    if (cur_role in {"prod", "test"} or old_role in {"prod", "test"}) and cur_label != old_label:
      topology_changed = True
  return changed, topology_changed


def _is_source_topology_fingerprint(fp: str) -> bool:
  role, label = _split_fp_role_and_label(fp)
  return role in {"prod", "test"} and (
    label.endswith(("(added)", "(deleted)", "(untracked)"))
    or "(renamed from " in label
    or "(copied from " in label
  )


def _split_fp_role_and_label(fp: str | None) -> tuple[str, str]:
  if not fp:
    return "", ""
  role, sep, rest = fp.partition("|")
  return (role, rest.partition("|")[0]) if sep else ("", "")


def _extract_paths_from_sigs_and_imports(
  new_sigs: Sequence[str],
  new_imps: Sequence[str],
) -> set[str]:
  paths: set[str] = set()
  for sig in new_sigs:
    body = sig[2:] if sig.startswith(("+ ", "- ")) else sig
    rel = _normalize(body.partition(" :: ")[0])
    if rel:
      paths.add(rel)
  for imp in new_imps:
    lhs = imp.partition(" -> ")[0]
    rel = _normalize(lhs.split("] ", 1)[-1] if "] " in lhs else lhs)
    if rel:
      paths.add(rel)
  return paths


def _render_pass2_delta_markdown(
  new_sigs: Sequence[str],
  new_imps: Sequence[str],
  inc_sup: Mapping[str, int],
) -> str:
  if not new_sigs and not new_imps and not inc_sup:
    return ""
  sig_lines = _format_capped_bullets(new_sigs, prefix="New public/exported signature: ")
  imp_lines = _format_capped_bullets(new_imps, prefix="New cross-module import: ")
  lines = [
    "## Pass 1 -> Pass 2 Structural & Governance Delta (Verify Zero Regression)",
    (
      "Audit every item added during Pass-1 fix application against `AGENTS.md` single-authority "
      "and zero-bloat laws:"
    ),
    *sig_lines,
    *(
      f"- Increased governance token `{key}`: `+{delta}`" for key, delta in sorted(inc_sup.items())
    ),
    *imp_lines,
  ]
  return "\n".join(lines)


def _collect_file_deltas(
  bundle: DiffBundle,
  repo_root: Path,
) -> tuple[tuple[FileDelta, ...], dict[str, str]]:
  numstat: dict[str, tuple[int, int]] = {}
  if bundle.diff_target:
    raw = run_git(repo_root, "diff", "-M", "--numstat", "-z", bundle.diff_target)
    numstat = _parse_numstat_nul(raw)

  deltas: list[FileDelta] = []
  content_hashes: dict[str, str] = {}
  for raw_path, label in zip(bundle.changed_files, bundle.file_labels, strict=False):
    norm = _normalize(raw_path)
    role = classify_file_role(norm)
    after_loc, content_hash = (
      (0, "deleted") if label.endswith("(deleted)") else _stat_target_file(bundle, repo_root, norm)
    )
    content_hashes[norm] = content_hash
    if norm in numstat:
      added, deleted = numstat[norm]
    elif label.endswith("(untracked)"):
      added, deleted = after_loc, 0
    else:
      added, deleted = 0, 0
    before_loc = (
      0 if label.endswith(("(added)", "(untracked)")) else max(0, after_loc - added + deleted)
    )
    deltas.append(
      FileDelta(
        path=norm,
        label=label,
        role=role,
        added_lines=added,
        deleted_lines=deleted,
        before_loc=before_loc,
        after_loc=after_loc,
      )
    )
  return tuple(deltas), content_hashes


def _parse_numstat_nul(raw_numstat: str) -> dict[str, tuple[int, int]]:
  stats: dict[str, tuple[int, int]] = {}
  tokens = raw_numstat.split("\0")
  idx = 0
  while idx < len(tokens):
    entry = tokens[idx]
    if not entry:
      idx += 1
      continue
    parts = entry.split("\t", 2)
    if len(parts) < NUMSTAT_FIELD_COUNT:
      idx += 1
      continue
    add_s, del_s, path_field = parts
    added = int(add_s) if add_s.isdigit() else 0
    deleted = int(del_s) if del_s.isdigit() else 0
    if not path_field and idx + 2 < len(tokens):
      stats[_normalize(tokens[idx + 2])] = (added, deleted)
      idx += 3
    else:
      stats[_normalize(path_field)] = (added, deleted)
      idx += 1
  return stats


def _stat_target_file(bundle: DiffBundle, repo_root: Path, rel_path: str) -> tuple[int, str]:
  raw = read_target_blob(bundle, repo_root, rel_path)
  if raw is None:
    return 0, "deleted"
  content_hash = hashlib.blake2s(raw, digest_size=8).hexdigest()
  if b"\x00" in raw[:BINARY_PROBE_BYTES]:
    return 0, content_hash
  return len(raw.decode("utf-8", errors="replace").splitlines()), content_hash


def _collect_commit_seams(bundle: DiffBundle, repo_root: Path) -> tuple[CommitSeamRow, ...]:
  if not bundle.commit_range:
    return ()
  raw = run_git(
    repo_root,
    "log",
    "--reverse",
    "--format=COMMIT:%h %s",
    "--numstat",
    "-M25%",
    bundle.commit_range,
  )
  rows: list[CommitSeamRow] = []
  cur_label = ""
  renamed = 0
  modified = 0
  added = 0
  deleted = 0

  for line in raw.splitlines():
    if line.startswith("COMMIT:"):
      _append_commit_seam_row(rows, cur_label, (renamed, modified, added, deleted))
      cur_label = line.removeprefix("COMMIT:").strip()
      renamed = modified = added = deleted = 0
      continue
    parts = line.split("\t", 2)
    if len(parts) == NUMSTAT_FIELD_COUNT:
      added += int(parts[0]) if parts[0].isdigit() else 0
      deleted += int(parts[1]) if parts[1].isdigit() else 0
      if "=>" in parts[2]:
        renamed += 1
      else:
        modified += 1
  _append_commit_seam_row(rows, cur_label, (renamed, modified, added, deleted))
  return tuple(rows)


def _append_commit_seam_row(
  rows: list[CommitSeamRow],
  label: str,
  counts: tuple[int, int, int, int],
) -> None:
  if not label:
    return
  renamed, modified, added, deleted = counts
  mixed = renamed >= MIN_BULK_RENAMES and (added + deleted) > MAX_PURE_MOVE_EDITED_LINES
  rows.append(CommitSeamRow(label, renamed, modified, added, deleted, mixed))


def _extract_snapshot_strings(raw_val: object, *, strip_empty: bool = False) -> tuple[str, ...]:
  if not isinstance(raw_val, Sequence) or isinstance(raw_val, (str, bytes)):
    return ()
  items = (str(x).strip() if strip_empty else str(x) for x in cast("Sequence[object]", raw_val))
  return tuple(item for item in items if not strip_empty or item)


def _build_review_map(
  parts: _DigestParts,
  proj_cfg: ProjectReviewConfig,
  *,
  architectural_notes: Sequence[str] = (),
) -> dict[str, object]:
  reading_order = [
    (
      f"{fd.path} ({fd.role}, +{fd.added_lines}/-{fd.deleted_lines}, "
      f"{fd.before_loc}->{fd.after_loc} LoC)"
    )
    for fd in sorted(parts.file_deltas, key=lambda fd: _reading_order_rank(fd, proj_cfg))
  ]
  seam_ledger = [
    f"{row.label}: renames={row.renamed_files}, edits={row.modified_files}, "
    f"+{row.added_lines}/-{row.deleted_lines}"
    + (" [MIXED_MOVE_AND_EDIT]" if row.mixed_move_and_edit else " [clean seam]")
    for row in parts.commit_seams
  ]
  return {
    "reading_order": reading_order,
    "commit_seam_ledger": seam_ledger,
    "parity_and_governance": {
      "peer_constants": _cap_plain_list(parts.constants),
      "workflow_triggers": list(parts.workflows),
      "governance_delta": dict(parts.governance),
      "s1_large_prod_modules": list(parts.s1_large_prod),
      "near_ceiling_directories": list(parts.near_ceiling_dirs),
      "s0_s2_large_modules": list(parts.s0_s2_large),
    },
    "architectural_notes": list(architectural_notes),
  }


def _reading_order_rank(fd: FileDelta, proj_cfg: ProjectReviewConfig) -> tuple[int, str]:
  if fd.role == "test":
    return (proj_cfg.tooling_rank + 2, fd.path)
  return (path_stratum_rank(fd.path, proj_cfg), fd.path)


def _render_digest_markdown(parts: _DigestParts) -> str:
  sections: list[str] = ["## Full-Branch Structural & Governance Digest (100% File Coverage)"]
  file_lines = [
    f"- `{fd.label}` [{fd.role}]: `+{fd.added_lines}/-{fd.deleted_lines}` "
    f"(`{fd.before_loc} -> {fd.after_loc}` LoC)"
    + (" **[>350 LoC]**" if fd.after_loc > LARGE_FILE_LOC_THRESHOLD else "")
    for fd in parts.file_deltas
  ]
  sections.append(f"### Touched File Topology ({len(parts.file_deltas)})\n" + "\n".join(file_lines))
  if parts.commit_seams:
    seam_lines = [
      f"- `{r.label}`: renames={r.renamed_files}, modified={r.modified_files}, "
      f"`+{r.added_lines}/-{r.deleted_lines}`"
      + (" **[IMPURE MOVE+EDIT SEAM]**" if r.mixed_move_and_edit else "")
      for r in parts.commit_seams
    ]
    sections.append("### Commit-Seam Purity Matrix\n" + "\n".join(seam_lines))
  if parts.pub_sigs:
    sections.append(
      "### Public / Exported Signature Deltas\n" + "\n".join(_format_capped_bullets(parts.pub_sigs))
    )
  if parts.imports:
    sections.append(
      "### Added Cross-Module Import Edges\n" + "\n".join(_format_capped_bullets(parts.imports))
    )
  if parts.constants:
    sections.append(
      "### Peer Boundary Constants\n" + "\n".join(_format_capped_bullets(parts.constants))
    )
  if parts.workflows:
    sections.append(
      "### Aggregate GitHub Workflow Triggers\n" + "\n".join(f"- `{w}`" for w in parts.workflows)
    )
  if parts.governance:
    gov_lines = [f"- `{k}`: `{v:+d}`" for k, v in parts.governance.items()]
    sections.append("### Non-Blocking Governance & Attribute Delta\n" + "\n".join(gov_lines))
  for title, items in (
    ("S1 Production Modules > 500 Lines", parts.s1_large_prod),
    ("Near-Ceiling Directory Stems", parts.near_ceiling_dirs),
    ("S0/S2 Modules > 600 Lines", parts.s0_s2_large),
  ):
    if items:
      sections.append(f"### {title} ({len(items)})\n" + "\n".join(_format_capped_bullets(items)))
  if parts.roadmap:
    sections.append(f"### Active & Next Roadmap Trajectory Horizon\n{parts.roadmap}")
  return "\n\n".join(sections)


def _format_capped_bullets(items: Sequence[str], *, prefix: str = "") -> list[str]:
  lines = [f"- {prefix}`{item}`" for item in items[:MAX_DIGEST_ITEMS]]
  if len(items) > MAX_DIGEST_ITEMS:
    lines.append(f"- ... (+{len(items) - MAX_DIGEST_ITEMS} omitted)")
  return lines


def _cap_plain_list(items: Sequence[str]) -> list[str]:
  out = list(items[:MAX_DIGEST_ITEMS])
  if len(items) > MAX_DIGEST_ITEMS:
    out.append(f"... (+{len(items) - MAX_DIGEST_ITEMS} omitted)")
  return out


def _normalize(path: str) -> str:
  return path.replace("\\", "/").removeprefix("./").lstrip("/")
