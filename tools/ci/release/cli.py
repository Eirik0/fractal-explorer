"""Release version planning, subproject tagging, release notes, and binary packaging helpers."""

import dataclasses
import hashlib
import os
import subprocess
import sys
import tarfile
import zipfile
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci import config, git_cli
from tools.ci.decoders import load_toml_object
from tools.ci.release.scope import (
  ReleaseScope,
  load_project_release_bundle,
  matches_release_scope,
  parse_exact_semver,
  read_manifest_base_version,
  read_release_names,
)
from tools.ci.targets import TargetNode


BINARY_VERSION_TIMEOUT_SECONDS = 15.0
LOG_RECORD_FIELDS = 4
MERGE_PR_PREFIX = "Merge pull request #"
MERGE_MIN_PARENTS = 2
SHA256_CHUNK_SIZE = 65_536
USAGE = (
  "Usage: python -m tools.ci.release "
  "<plan | package <version> <target> <out_dir> | checksums <dist_dir> | "
  "notes <tag> <prev_tag> <out_file>>"
)


@dataclasses.dataclass(frozen=True)
class ReleasePlan:
  """Computed release decision and version metadata for the current HEAD commit."""

  should_release: bool
  version: str
  tag: str
  target_sha: str
  previous_tag: str | None
  commits_since_last: int
  skip_reason: str | None = None


@dataclasses.dataclass(frozen=True)
class SubprojectTagPlan:
  """Computed tag-only version decision for an independent subproject."""

  id: str
  should_tag: bool
  version: str
  tag: str
  target_sha: str
  previous_tag: str | None
  skip_reason: str | None = None


@dataclasses.dataclass(frozen=True)
class PagesReleasePlan:
  """Computed tag-anchored deployment decision for [release.pages]."""

  should_deploy: bool
  version: str
  tag: str
  target_sha: str
  previous_tag: str | None
  skip_reason: str | None = None


@dataclasses.dataclass(frozen=True)
class _CommitRecord:
  sha: str
  parents: list[str]
  subject: str
  body: str


@dataclasses.dataclass(frozen=True)
class _TagDecision:
  should_emit: bool
  version: str
  tag: str
  target_sha: str
  previous_tag: str | None
  commits_since_last: int
  skip_reason: str | None


def main() -> None:
  """CLI entrypoint for release planning, release notes, packaging, and checksum generation."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Run release CLI subcommand; return 0 on success, 1 on runtime error, or 2 on usage error."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  raw_args = list(sys.argv[1:] if argv is None else argv)
  try:
    match raw_args:
      case ["plan"]:
        plan = compute_release_plan(config.REPO_ROOT)
        subprojects = compute_subproject_tag_plans(config.REPO_ROOT)
        pages_plan = compute_pages_release_plan(config.REPO_ROOT)
        _write_github_outputs(plan, subprojects, pages_plan)
        stdout.write(f"{plan.tag} (should_release={plan.should_release})\n")
        if pages_plan is not None:
          stdout.write(f"pages: {pages_plan.tag} (should_deploy={pages_plan.should_deploy})\n")
        for subproject in subprojects:
          stdout.write(f"{subproject.id}: {subproject.tag} (should_tag={subproject.should_tag})\n")
      case ["package", version, target, out_dir]:
        bin_stem, _ = read_release_names(config.REPO_ROOT)
        exe_name = f"{bin_stem}.exe" if target.startswith("windows") else bin_stem
        binary_path = config.REPO_ROOT / "target" / "release" / exe_name
        verify_binary_version(binary_path, version)
        archive = package_release_archive(
          binary_path=binary_path,
          output_dir=Path(out_dir),
          version=version,
          target=target,
          repo_root=config.REPO_ROOT,
        )
        stdout.write(f"Packaged {archive}\n")
      case ["checksums", dist_dir]:
        checksum_path = write_sha256_checksums(Path(dist_dir))
        stdout.write(f"Wrote {checksum_path}\n")
      case ["notes", tag, previous_tag, out_file]:
        notes = render_release_notes(tag=tag, previous_tag=previous_tag or None)
        out_path = Path(out_file)
        out_path.write_text(notes, encoding="utf-8", newline="\n")
        stdout.write(f"Wrote {out_path}\n")
      case _:
        stderr.write(f"{USAGE}\n")
        return 2
  except (OSError, RuntimeError, TypeError, ValueError) as error:
    stderr.write(f"Release helper failed: {error}\n")
    return 1
  return 0


def compute_release_plan(repo_root: Path | None = None) -> ReleasePlan:
  """Compute the next MAJOR.MINOR.PATCH release plan from root Cargo.toml, tags, and scope."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  bundle = load_project_release_bundle(resolved_root)
  decision = _compute_scoped_tag_decision(
    repo_root=resolved_root,
    manifest_path="Cargo.toml",
    tag_prefix="v",
    scope=bundle.primary_scope,
    targets=bundle.targets,
  )
  return ReleasePlan(
    should_release=decision.should_emit,
    version=decision.version,
    tag=decision.tag,
    target_sha=decision.target_sha,
    previous_tag=decision.previous_tag,
    commits_since_last=decision.commits_since_last,
    skip_reason=decision.skip_reason,
  )


def compute_subproject_tag_plans(
  repo_root: Path | None = None,
) -> tuple[SubprojectTagPlan, ...]:
  """Compute tag-only MAJOR.MINOR.PATCH plans for all [[release.subprojects]] in project.toml."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  bundle = load_project_release_bundle(resolved_root)
  plans: list[SubprojectTagPlan] = []
  for spec in bundle.subprojects:
    decision = _compute_scoped_tag_decision(
      repo_root=resolved_root,
      manifest_path=spec.manifest_path,
      tag_prefix=spec.tag_prefix,
      scope=spec.scope,
      targets=bundle.targets,
    )
    plans.append(
      SubprojectTagPlan(
        id=spec.id,
        should_tag=decision.should_emit,
        version=decision.version,
        tag=decision.tag,
        target_sha=decision.target_sha,
        previous_tag=decision.previous_tag,
        skip_reason=decision.skip_reason,
      )
    )
  return tuple(plans)


def compute_pages_release_plan(repo_root: Path | None = None) -> PagesReleasePlan | None:
  """Compute tag-anchored deployment plan for optional [release.pages] in project.toml."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  bundle = load_project_release_bundle(resolved_root)
  if bundle.pages is None:
    return None
  decision = _compute_scoped_tag_decision(
    repo_root=resolved_root,
    manifest_path=bundle.pages.manifest_path,
    tag_prefix=bundle.pages.tag_prefix,
    scope=bundle.pages.scope,
    targets=bundle.targets,
  )
  return PagesReleasePlan(
    should_deploy=decision.should_emit,
    version=decision.version,
    tag=decision.tag,
    target_sha=decision.target_sha,
    previous_tag=decision.previous_tag,
    skip_reason=decision.skip_reason,
  )


def render_release_notes(
  *,
  tag: str,
  previous_tag: str | None,
  repo_root: Path | None = None,
) -> str:
  """Render concise Markdown release notes from first-parent Git history and PR commits."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  resolved_repo_url = _read_repository_url(resolved_root)
  head_sha = _git_output(resolved_root, "rev-parse", "HEAD")
  rev_range = f"{previous_tag}..HEAD" if previous_tag else "HEAD"
  result = _run_git(
    resolved_root,
    "log",
    "--first-parent",
    "--reverse",
    "--format=%H%x1f%P%x1f%s%x1f%b%x1e",
    "--end-of-options",
    rev_range,
  )
  if result.returncode != 0:
    message = f"git log failed: {result.stderr.strip()}"
    raise RuntimeError(message)

  bullets: list[str] = []
  for record in result.stdout.split("\x1e"):
    cleaned_record = record.strip("\r\n")
    if not cleaned_record:
      continue
    parts = cleaned_record.split("\x1f", LOG_RECORD_FIELDS - 1)
    if len(parts) < LOG_RECORD_FIELDS:
      continue
    commit_sha, raw_parents, subject, body = parts
    cleaned_subject = subject.strip()
    if cleaned_subject:
      bullets.extend(
        _format_commit_lines(
          _CommitRecord(
            sha=commit_sha.strip(),
            parents=raw_parents.split(),
            subject=cleaned_subject,
            body=body,
          ),
          head_sha=head_sha,
          repo_url=resolved_repo_url,
          repo_root=resolved_root,
        )
      )

  changelog_url = (
    f"{resolved_repo_url}/compare/{previous_tag}...{tag}"
    if previous_tag
    else f"{resolved_repo_url}/commits/{tag}"
  )
  lines = ["## What's Changed", ""]
  lines.extend(bullets or ["- Maintenance release"])
  lines.extend(["", f"**Full Changelog**: {changelog_url}", ""])
  return "\n".join(lines)


def verify_binary_version(
  binary_path: Path,
  expected_version: str,
  *,
  binary_name: str | None = None,
) -> None:
  """Verify that the compiled binary reports the exact stamped release version."""
  result = subprocess.run(
    [str(binary_path), "--version"],
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    timeout=BINARY_VERSION_TIMEOUT_SECONDS,
  )
  resolved_name = binary_name or binary_path.stem
  expected_output = f"{resolved_name} {expected_version}"
  actual_output = result.stdout.strip()
  if result.returncode != 0 or actual_output != expected_output:
    message = (
      f"Expected '{expected_output}' from {binary_path} --version, "
      f"got exit={result.returncode} stdout='{actual_output}'"
    )
    raise RuntimeError(message)


def package_release_archive(
  *,
  binary_path: Path,
  output_dir: Path,
  version: str,
  target: str,
  repo_root: Path | None = None,
) -> Path:
  """Package the compiled binary alongside LICENSE and README.md into a tar.gz or zip archive."""
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  output_dir.mkdir(parents=True, exist_ok=True)
  _, archive_prefix = read_release_names(resolved_root, fallback_stem=binary_path.stem)
  stem = f"{archive_prefix}-{version}-{target}"
  files = (
    (binary_path, binary_path.name, True),
    (resolved_root / "LICENSE", "LICENSE", False),
    (resolved_root / "README.md", "README.md", False),
  )

  if target.startswith("windows"):
    archive_path = output_dir / f"{stem}.zip"
    with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
      for source, arc_name, _ in files:
        archive.write(source, f"{stem}/{arc_name}")
    return archive_path

  archive_path = output_dir / f"{stem}.tar.gz"
  with tarfile.open(archive_path, "w:gz") as archive:
    for source, arc_name, is_exec in files:
      info = archive.gettarinfo(source, f"{stem}/{arc_name}")
      info.mode = 0o755 if is_exec else 0o644
      with source.open("rb") as handle:
        archive.addfile(info, handle)
  return archive_path


def write_sha256_checksums(dist_dir: Path) -> Path:
  """Generate sorted SHA256SUMS.txt covering all release archives in dist_dir."""
  checksum_path = dist_dir / "SHA256SUMS.txt"
  archives = sorted(
    path for path in dist_dir.iterdir() if path.is_file() and path.name != checksum_path.name
  )
  if not archives:
    message = f"No release archives found in {dist_dir}"
    raise ValueError(message)

  lines: list[str] = []
  for archive in archives:
    digest = hashlib.sha256()
    with archive.open("rb") as handle:
      while chunk := handle.read(SHA256_CHUNK_SIZE):
        digest.update(chunk)
    lines.append(f"{digest.hexdigest()}  {archive.name}\n")

  checksum_path.write_text("".join(lines), encoding="utf-8", newline="\n")
  return checksum_path


def _compute_scoped_tag_decision(
  *,
  repo_root: Path,
  manifest_path: str,
  tag_prefix: str,
  scope: ReleaseScope,
  targets: Mapping[str, TargetNode],
) -> _TagDecision:
  major, minor = read_manifest_base_version(repo_root, manifest_path)
  head_sha = _git_output(repo_root, "rev-parse", "HEAD")
  latest = _find_latest_tag(repo_root, tag_prefix=tag_prefix)

  if latest is None:
    commits = _count_first_parent_commits(repo_root, "HEAD")
    version = f"{major}.{minor}.0"
    return _TagDecision(
      should_emit=True,
      version=version,
      tag=f"{tag_prefix}{version}",
      target_sha=head_sha,
      previous_tag=None,
      commits_since_last=commits,
      skip_reason=None,
    )

  last_tag, (last_major, last_minor, last_patch) = latest
  ancestor_check = _run_git(
    repo_root, "merge-base", "--is-ancestor", "--end-of-options", f"{last_tag}^{{commit}}", "HEAD"
  )
  if ancestor_check.returncode != 0:
    message = (
      f"Latest release tag '{last_tag}' is not an ancestor of HEAD ({head_sha[:12]}); "
      "refusing out-of-order release"
    )
    raise ValueError(message)

  if (major, minor) < (last_major, last_minor):
    message = (
      f"Manifest base version {major}.{minor} regressed below latest release tag '{last_tag}'"
    )
    raise ValueError(message)

  last_tag_sha = _git_output(
    repo_root, "rev-parse", "--verify", "--end-of-options", f"{last_tag}^{{commit}}"
  )
  if last_tag_sha == head_sha:
    version = f"{last_major}.{last_minor}.{last_patch}"
    return _TagDecision(
      should_emit=False,
      version=version,
      tag=last_tag,
      target_sha=head_sha,
      previous_tag=last_tag,
      commits_since_last=0,
      skip_reason=f"`HEAD` already tagged as `{last_tag}`",
    )

  commits_since_last = _count_first_parent_commits(repo_root, f"{last_tag}..HEAD")
  if scope.is_scoped() and not _has_scoped_changes(repo_root, last_tag, scope, targets):
    version = f"{last_major}.{last_minor}.{last_patch}"
    return _TagDecision(
      should_emit=False,
      version=version,
      tag=last_tag,
      target_sha=head_sha,
      previous_tag=last_tag,
      commits_since_last=commits_since_last,
      skip_reason=f"No scoped files changed since `{last_tag}`",
    )

  next_patch = 0 if (major, minor) > (last_major, last_minor) else last_patch + 1
  version = f"{major}.{minor}.{next_patch}"
  return _TagDecision(
    should_emit=True,
    version=version,
    tag=f"{tag_prefix}{version}",
    target_sha=head_sha,
    previous_tag=last_tag,
    commits_since_last=commits_since_last,
    skip_reason=None,
  )


def _has_scoped_changes(
  repo_root: Path,
  previous_tag: str,
  scope: ReleaseScope,
  targets: Mapping[str, TargetNode],
) -> bool:
  raw = _git_output(
    repo_root,
    "diff",
    "--name-only",
    "--no-renames",
    "-z",
    "--end-of-options",
    f"{previous_tag}..HEAD",
  )
  changed = tuple(sorted({entry for entry in raw.split("\0") if entry}))
  return matches_release_scope(changed, scope, targets)


def _write_github_outputs(
  plan: ReleasePlan,
  subprojects: tuple[SubprojectTagPlan, ...] = (),
  pages_plan: PagesReleasePlan | None = None,
) -> None:
  active_sub_tags = [subproject.tag for subproject in subprojects if subproject.should_tag]
  output_file = os.environ.get("GITHUB_OUTPUT")
  if output_file:
    with Path(output_file).open("a", encoding="utf-8") as handle:
      handle.write(f"should_release={'true' if plan.should_release else 'false'}\n")
      handle.write(f"version={plan.version}\n")
      handle.write(f"tag={plan.tag}\n")
      handle.write(f"target_sha={plan.target_sha}\n")
      handle.write(f"previous_tag={plan.previous_tag or ''}\n")
      handle.write(f"has_subproject_tags={'true' if active_sub_tags else 'false'}\n")
      handle.write(f"subproject_tags={' '.join(active_sub_tags)}\n")
      pages_deploy = pages_plan is not None and pages_plan.should_deploy
      handle.write(f"should_deploy_pages={'true' if pages_deploy else 'false'}\n")
      handle.write(f"pages_version={pages_plan.version if pages_plan else ''}\n")
      handle.write(f"pages_tag={pages_plan.tag if pages_plan else ''}\n")

  summary_file = os.environ.get("GITHUB_STEP_SUMMARY")
  if summary_file:
    skip_note = plan.skip_reason or f"`HEAD` already tagged as `{plan.tag}`"
    status = f"Releasing `{plan.tag}`" if plan.should_release else f"Skipping ({skip_note})"
    summary_lines = [
      "## Release Plan",
      "",
      f"- **Status:** {status}",
      f"- **Target SHA:** `{plan.target_sha}`",
      f"- **Previous Tag:** `{plan.previous_tag or 'none'}`",
      f"- **First-Parent Commits:** `{plan.commits_since_last}`",
    ]
    if pages_plan is not None:
      pages_skip = pages_plan.skip_reason or f"`HEAD` already tagged as `{pages_plan.tag}`"
      pages_status = (
        f"Deploying `{pages_plan.tag}`" if pages_plan.should_deploy else f"Skipping ({pages_skip})"
      )
      summary_lines.extend(["", "### Pages Deployment", "", f"- **Pages:** {pages_status}"])
    if subprojects:
      summary_lines.extend(["", "### Subproject Tags", ""])
      for subproject in subprojects:
        sub_skip = subproject.skip_reason or f"`HEAD` already tagged as `{subproject.tag}`"
        sub_status = (
          f"Tagging `{subproject.tag}`" if subproject.should_tag else f"Skipping ({sub_skip})"
        )
        summary_lines.append(f"- **`{subproject.id}`:** {sub_status}")
    summary_lines.append("")
    with Path(summary_file).open("a", encoding="utf-8") as handle:
      handle.write("\n".join(summary_lines))


def _find_latest_tag(
  repo_root: Path,
  *,
  tag_prefix: str = "v",
) -> tuple[str, tuple[int, int, int]] | None:
  raw_tags = _git_output(repo_root, "tag", "--list", f"{tag_prefix}*")
  parsed: list[tuple[tuple[int, int, int], str]] = []
  for line in raw_tags.splitlines():
    tag = line.strip()
    if tag.startswith(tag_prefix):
      version = parse_exact_semver(tag.removeprefix(tag_prefix))
      if version is not None:
        parsed.append((version, tag))
  if not parsed:
    return None
  version_tuple, latest_tag = max(parsed, key=lambda item: item[0])
  return latest_tag, version_tuple


def _count_first_parent_commits(repo_root: Path, rev_range: str) -> int:
  return int(
    _git_output(repo_root, "rev-list", "--first-parent", "--count", "--end-of-options", rev_range)
  )


def _read_repository_url(repo_root: Path) -> str:
  server_url = os.environ.get("GITHUB_SERVER_URL")
  repository = os.environ.get("GITHUB_REPOSITORY")
  if server_url and repository:
    return f"{server_url.rstrip('/')}/{repository.strip('/')}"
  cargo_data = load_toml_object((repo_root / "Cargo.toml").read_text(encoding="utf-8"))
  workspace = cast("dict[str, object]", cargo_data["workspace"])
  package = cast("dict[str, object]", workspace["package"])
  return str(package["repository"]).rstrip("/")


def _format_commit_lines(
  commit: _CommitRecord,
  *,
  head_sha: str,
  repo_url: str,
  repo_root: Path,
) -> list[str]:
  # Annotate only strictly intermediate commits so concurrent publish/deploy-pages jobs never race
  # on HEAD's live web/v* tag state.
  tag_suffix = (
    "" if commit.sha == head_sha else _format_non_primary_tag_suffix(repo_root, commit.sha)
  )
  pr_number = _extract_merge_pr_number(commit.subject)
  if pr_number is None:
    return [f"- {commit.subject}{tag_suffix}"]
  body_title = next((line.strip() for line in commit.body.splitlines() if line.strip()), "")
  title = body_title or commit.subject
  lines = [f"- {title} ([#{pr_number}]({repo_url}/pull/{pr_number})){tag_suffix}"]
  if len(commit.parents) >= MERGE_MIN_PARENTS:
    pr_commits = _list_pr_commit_subjects(repo_root, commit.parents[0], commit.parents[1])
    if len(pr_commits) > 1 or (len(pr_commits) == 1 and pr_commits[0] != title):
      lines.extend(f"  - {commit_subject}" for commit_subject in pr_commits)
  return lines


def _format_non_primary_tag_suffix(repo_root: Path, commit_sha: str) -> str:
  if not commit_sha:
    return ""
  raw_tags = _git_output(repo_root, "tag", f"--points-at={commit_sha}")
  badges = sorted(
    tag
    for line in raw_tags.splitlines()
    if (tag := line.strip())
    and not (tag.startswith("v") and parse_exact_semver(tag.removeprefix("v")) is not None)
  )
  if not badges:
    return ""
  formatted = ", ".join(f"`{tag}`" for tag in badges)
  return f" ({formatted})"


def _extract_merge_pr_number(subject: str) -> str | None:
  if not subject.startswith(MERGE_PR_PREFIX):
    return None
  number, separator, _ = subject.removeprefix(MERGE_PR_PREFIX).partition(" from ")
  return number if separator and number.isascii() and number.isdigit() else None


def _list_pr_commit_subjects(repo_root: Path, first_parent: str, second_parent: str) -> list[str]:
  raw = _git_output(
    repo_root,
    "log",
    "--no-merges",
    "--reverse",
    "--format=%s",
    "--end-of-options",
    f"{first_parent}..{second_parent}",
  )
  return [line.strip() for line in raw.splitlines() if line.strip()]


def _git_output(repo_root: Path, *args: str) -> str:
  result = _run_git(repo_root, *args)
  if result.returncode != 0:
    message = f"git {' '.join(args)} failed: {result.stderr.strip()}"
    raise RuntimeError(message)
  return result.stdout.strip()


def _run_git(repo_root: Path, *args: str) -> subprocess.CompletedProcess[str]:
  return git_cli.run_git(repo_root, *args)


if __name__ == "__main__":
  main()
