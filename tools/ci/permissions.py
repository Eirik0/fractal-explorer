"""Least-privilege GitHub Actions workflow permission auditor."""

import dataclasses
from pathlib import Path


def audit_repo_workflows(repo_root: Path) -> str | None:
  """Audit every workflow YAML file under `.github/workflows/` for least-privilege permissions."""
  workflows_dir = repo_root / ".github" / "workflows"
  if not workflows_dir.is_dir():
    return None
  failures: list[str] = []
  workflow_paths = sorted((*workflows_dir.glob("*.yaml"), *workflows_dir.glob("*.yml")))
  for workflow_path in workflow_paths:
    workflow_errors = audit_workflow_permissions(workflow_path.read_text(encoding="utf-8"))
    failures.extend(f"{workflow_path.name}: {error}" for error in workflow_errors)
  if failures:
    return "Workflow permission audit failed:\n" + "\n".join(f"  - {item}" for item in failures)
  return None


def audit_workflow_permissions(workflow_text: str) -> list[str]:
  """Audit least-privilege GitHub Actions permissions against action usage in a workflow."""
  header, separator, jobs_body = workflow_text.partition("\njobs:\n")
  if not separator:
    return ["missing jobs block"]
  top_permissions, top_error = _extract_yaml_permissions(header.splitlines(), 0)
  if top_error is not None:
    return [f"top-level: {top_error}"]
  if top_permissions is None:
    return ["missing top-level permissions block"]

  errors = [
    f"top-level: unexpected {scope}: write"
    for scope, level in sorted(top_permissions.items())
    if level == "write"
  ]
  for job_id, job_lines in _split_workflow_job_blocks(jobs_body).items():
    errors.extend(_audit_job_permissions(job_id, job_lines, top_permissions))
  return errors


@dataclasses.dataclass(frozen=True)
class _JobPrivilegeFlags:
  deploy: bool
  attest: bool
  mut_git: bool


def _audit_job_permissions(
  job_id: str,
  job_lines: list[str],
  top_permissions: dict[str, str],
) -> list[str]:
  job_permissions, job_error = _extract_yaml_permissions(job_lines, 4)
  if job_error is not None:
    return [f"{job_id}: {job_error}"]
  effective = top_permissions if job_permissions is None else job_permissions
  uses_set = {
    target.split("@", 1)[0]
    for line in job_lines
    if (target := _extract_uses_target(line)) is not None
  }
  body = "\n".join(job_lines)
  flags = _JobPrivilegeFlags(
    deploy="actions/deploy-pages" in uses_set,
    attest="actions/attest-build-provenance" in uses_set,
    mut_git="gh release create" in body or "git/refs" in body,
  )
  errors = _required_job_permission_errors(job_id, effective, uses_set, flags)
  errors.extend(_unexpected_job_write_errors(job_id, effective, flags))
  return errors


def _required_job_permission_errors(
  job_id: str,
  effective: dict[str, str],
  uses_set: set[str],
  flags: _JobPrivilegeFlags,
) -> list[str]:
  checks = (
    (
      "actions/configure-pages" in uses_set and effective.get("pages") not in {"read", "write"},
      "configure-pages needs pages: read",
    ),
    (
      flags.deploy and (effective.get("pages") != "write" or effective.get("id-token") != "write"),
      "deploy-pages needs pages+id-token write",
    ),
    (
      flags.attest
      and (effective.get("attestations") != "write" or effective.get("id-token") != "write"),
      "attest needs attestations+id-token write",
    ),
    (
      "actions/upload-pages-artifact" in uses_set
      and (effective.get("pages") == "write" or effective.get("contents") == "write"),
      "upload-pages-artifact must stay read-only",
    ),
    (
      flags.mut_git and effective.get("contents") != "write",
      "release/tag mutation needs contents: write",
    ),
  )
  return [f"{job_id}: {message}" for failed, message in checks if failed]


def _unexpected_job_write_errors(
  job_id: str,
  effective: dict[str, str],
  flags: _JobPrivilegeFlags,
) -> list[str]:
  allowed_writes: set[str] = set()
  if flags.deploy:
    allowed_writes.update(("pages", "id-token"))
  if flags.attest:
    allowed_writes.update(("attestations", "id-token"))
  if flags.mut_git:
    allowed_writes.add("contents")
  return [
    f"{job_id}: unexpected {scope}: write"
    for scope, level in sorted(effective.items())
    if level == "write" and scope not in allowed_writes
  ]


def _extract_yaml_permissions(
  lines: list[str],
  key_indent: int,
) -> tuple[dict[str, str] | None, str | None]:
  prefix = " " * key_indent
  header_prefix = f"{prefix}permissions:"
  for i, raw in enumerate(lines):
    if not raw.startswith(header_prefix):
      continue
    rhs = raw.removeprefix(header_prefix).split("#", 1)[0].strip()
    if rhs == "{}":
      return {}, None
    if rhs:
      return None, f"disallowed or non-block permissions value '{rhs}'"
    return _parse_yaml_permission_block(lines[i + 1 :], f"{prefix}  ")
  return None, None


def _parse_yaml_permission_block(
  sub_lines: list[str],
  entry_prefix: str,
) -> tuple[dict[str, str] | None, str | None]:
  permissions: dict[str, str] = {}
  for sub_line in sub_lines:
    cleaned = sub_line.split("#", 1)[0]
    if not cleaned.strip():
      continue
    if not sub_line.startswith(entry_prefix):
      break
    key, separator, value = cleaned.strip().partition(":")
    clean_key = key.strip()
    clean_value = value.strip().strip("\"'")
    if not separator or not clean_key or not clean_value:
      return None, f"malformed permissions entry '{sub_line.strip()}'"
    permissions[clean_key] = clean_value
  return permissions, None


def _split_workflow_job_blocks(jobs_body: str) -> dict[str, list[str]]:
  blocks: dict[str, list[str]] = {}
  current: str | None = None
  for raw in jobs_body.splitlines():
    cleaned = raw.split("#", 1)[0].rstrip()
    if cleaned and not cleaned.startswith(" "):
      current = None
      continue
    if cleaned.startswith("  ") and not cleaned.startswith("   ") and cleaned.endswith(":"):
      current = cleaned.strip()[:-1]
      blocks[current] = []
    elif current is not None:
      blocks[current].append(raw)
  return blocks


def _extract_uses_target(line: str) -> str | None:
  stripped = line.lstrip()
  if stripped.startswith("-"):
    stripped = stripped[1:].lstrip()
  if not stripped.startswith("uses:"):
    return None
  rest = stripped.removeprefix("uses:").split("#", 1)[0].strip()
  return rest.split()[0] if rest else None
