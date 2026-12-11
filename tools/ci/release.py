"""Release version planning, release notes generation, binary packaging, and SHA-256 checksum helpers."""

import dataclasses
import hashlib
import os
import re
import subprocess
import sys
import tarfile
import zipfile
from collections.abc import Sequence
from pathlib import Path
from typing import TextIO, cast

from tools.ci.config import REPO_ROOT
from tools.ci.decoders import load_toml_object


MANIFEST_VERSION_RE = re.compile(r"^(?P<major>\d+)\.(?P<minor>\d+)\.(?P<patch>\d+)$")
RELEASE_TAG_RE = re.compile(r"^v(?P<major>\d+)\.(?P<minor>\d+)\.(?P<patch>\d+)$")
MERGE_PR_RE = re.compile(r"^Merge pull request #(?P<number>\d+) from ")
MERGE_MIN_PARENTS = 2
SHA256_CHUNK_SIZE = 65_536
GIT_REPO_ENV_VARS = frozenset(
  {
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_WORK_TREE",
  }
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


def _run_git(repo_root: Path, *args: str) -> subprocess.CompletedProcess[str]:
  clean_env = {k: v for k, v in os.environ.items() if k not in GIT_REPO_ENV_VARS}
  return subprocess.run(
    ["git", *args],
    cwd=repo_root,
    env=clean_env,
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
  )


def _git_output(repo_root: Path, *args: str) -> str:
  result = _run_git(repo_root, *args)
  if result.returncode != 0:
    msg = f"git {' '.join(args)} failed: {result.stderr.strip()}"
    raise RuntimeError(msg)
  return result.stdout.strip()


def read_manifest_base_version(repo_root: Path = REPO_ROOT) -> tuple[int, int]:
  """Read and validate the MAJOR.MINOR.0 workspace version from root Cargo.toml."""
  cargo_data = load_toml_object((repo_root / "Cargo.toml").read_text(encoding="utf-8"))
  workspace = cast("dict[str, object]", cargo_data["workspace"])
  package = cast("dict[str, object]", workspace["package"])
  cargo_version = str(package["version"])

  match = MANIFEST_VERSION_RE.match(cargo_version)
  if match is None:
    msg = f"Invalid manifest version '{cargo_version}'; expected MAJOR.MINOR.0"
    raise ValueError(msg)
  major, minor, patch = int(match["major"]), int(match["minor"]), int(match["patch"])
  if patch != 0:
    msg = f"Manifest version '{cargo_version}' must keep PATCH == 0 (CI stamps PATCH automatically)"
    raise ValueError(msg)
  return major, minor


def _find_latest_release_tag(repo_root: Path) -> tuple[str, tuple[int, int, int]] | None:
  raw_tags = _git_output(repo_root, "tag", "--list", "v*")
  parsed: list[tuple[tuple[int, int, int], str]] = []
  for line in raw_tags.splitlines():
    tag = line.strip()
    match = RELEASE_TAG_RE.match(tag)
    if match is not None:
      parsed.append(((int(match["major"]), int(match["minor"]), int(match["patch"])), tag))
  if not parsed:
    return None
  version_tuple, latest_tag = max(parsed, key=lambda item: item[0])
  return latest_tag, version_tuple


def _count_first_parent_commits(repo_root: Path, rev_range: str) -> int:
  return int(_git_output(repo_root, "rev-list", "--first-parent", "--count", rev_range))


def compute_release_plan(repo_root: Path = REPO_ROOT) -> ReleasePlan:
  """Compute the next sequential MAJOR.MINOR.PATCH release plan from root Cargo.toml and Git release tags."""
  major, minor = read_manifest_base_version(repo_root)
  head_sha = _git_output(repo_root, "rev-parse", "HEAD")
  latest = _find_latest_release_tag(repo_root)

  if latest is None:
    commits = _count_first_parent_commits(repo_root, "HEAD")
    version = f"{major}.{minor}.0"
    return ReleasePlan(
      should_release=True,
      version=version,
      tag=f"v{version}",
      target_sha=head_sha,
      previous_tag=None,
      commits_since_last=commits,
    )

  last_tag, (last_major, last_minor, last_patch) = latest
  ancestor_check = _run_git(repo_root, "merge-base", "--is-ancestor", f"{last_tag}^{{commit}}", "HEAD")
  if ancestor_check.returncode != 0:
    msg = f"Latest release tag '{last_tag}' is not an ancestor of HEAD ({head_sha[:12]}); refusing out-of-order release"
    raise ValueError(msg)

  if (major, minor) < (last_major, last_minor):
    msg = f"Manifest base version {major}.{minor} regressed below latest release tag '{last_tag}'"
    raise ValueError(msg)

  last_tag_sha = _git_output(repo_root, "rev-parse", f"{last_tag}^{{commit}}")
  if last_tag_sha == head_sha:
    version = f"{last_major}.{last_minor}.{last_patch}"
    return ReleasePlan(
      should_release=False,
      version=version,
      tag=last_tag,
      target_sha=head_sha,
      previous_tag=last_tag,
      commits_since_last=0,
    )

  commits_since_last = _count_first_parent_commits(repo_root, f"{last_tag}..HEAD")
  next_patch = 0 if (major, minor) > (last_major, last_minor) else last_patch + 1
  version = f"{major}.{minor}.{next_patch}"
  return ReleasePlan(
    should_release=True,
    version=version,
    tag=f"v{version}",
    target_sha=head_sha,
    previous_tag=last_tag,
    commits_since_last=commits_since_last,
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


def _list_pr_commit_subjects(repo_root: Path, first_parent: str, second_parent: str) -> list[str]:
  raw = _git_output(repo_root, "log", "--no-merges", "--reverse", "--format=%s", f"{first_parent}..{second_parent}")
  return [line.strip() for line in raw.splitlines() if line.strip()]


def _format_commit_lines(
  *,
  parents: list[str],
  subject: str,
  body: str,
  repo_url: str,
  repo_root: Path,
) -> list[str]:
  merge_match = MERGE_PR_RE.match(subject)
  if merge_match is None:
    return [f"- {subject}"]

  pr_number = merge_match["number"]
  body_title = next((line.strip() for line in body.splitlines() if line.strip()), "")
  title = body_title or subject
  lines = [f"- {title} ([#{pr_number}]({repo_url}/pull/{pr_number}))"]
  if len(parents) >= MERGE_MIN_PARENTS:
    pr_commits = _list_pr_commit_subjects(repo_root, parents[0], parents[1])
    if len(pr_commits) > 1 or (len(pr_commits) == 1 and pr_commits[0] != title):
      lines.extend(f"  - {commit_subject}" for commit_subject in pr_commits)
  return lines


def render_release_notes(
  *,
  tag: str,
  previous_tag: str | None,
  repo_root: Path = REPO_ROOT,
) -> str:
  """Render concise Markdown release notes from first-parent Git history and PR commits."""
  resolved_repo_url = _read_repository_url(repo_root)
  rev_range = f"{previous_tag}..HEAD" if previous_tag else "HEAD"
  result = _run_git(repo_root, "log", "--first-parent", "--reverse", "--format=%P%x1f%s%x1f%b%x1e", rev_range)
  if result.returncode != 0:
    msg = f"git log failed: {result.stderr.strip()}"
    raise RuntimeError(msg)

  bullets: list[str] = []
  for record in result.stdout.split("\x1e"):
    cleaned_record = record.strip("\r\n")
    if not cleaned_record:
      continue
    raw_parents, sep, rest = cleaned_record.partition("\x1f")
    if not sep:
      continue
    subject, _, body = rest.partition("\x1f")
    cleaned_subject = subject.strip()
    if cleaned_subject:
      bullets.extend(
        _format_commit_lines(
          parents=raw_parents.split(),
          subject=cleaned_subject,
          body=body,
          repo_url=resolved_repo_url,
          repo_root=repo_root,
        )
      )

  changelog_url = (
    f"{resolved_repo_url}/compare/{previous_tag}...{tag}" if previous_tag else f"{resolved_repo_url}/commits/{tag}"
  )
  lines = ["## What's Changed", ""]
  lines.extend(bullets or ["- Maintenance release"])
  lines.extend(["", f"**Full Changelog**: {changelog_url}", ""])
  return "\n".join(lines)


def verify_binary_version(binary_path: Path, expected_version: str) -> None:
  """Verify that the compiled binary reports the exact stamped release version."""
  result = subprocess.run(
    [str(binary_path), "--version"],
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
  )
  expected_output = f"fractal_explorer {expected_version}"
  actual_output = result.stdout.strip()
  if result.returncode != 0 or actual_output != expected_output:
    msg = f"Expected '{expected_output}' from {binary_path} --version, got exit={result.returncode} stdout='{actual_output}'"
    raise RuntimeError(msg)


def package_release_archive(
  *,
  binary_path: Path,
  output_dir: Path,
  version: str,
  target: str,
  repo_root: Path = REPO_ROOT,
) -> Path:
  """Package the compiled binary alongside LICENSE and README.md into a tar.gz or zip archive."""
  output_dir.mkdir(parents=True, exist_ok=True)
  stem = f"fractal_explorer-{version}-{target}"
  files = (
    (binary_path, binary_path.name, True),
    (repo_root / "LICENSE", "LICENSE", False),
    (repo_root / "README.md", "README.md", False),
  )

  if target.startswith("windows"):
    archive_path = output_dir / f"{stem}.zip"
    with zipfile.ZipFile(archive_path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
      for src, arc_name, _ in files:
        archive.write(src, f"{stem}/{arc_name}")
    return archive_path

  archive_path = output_dir / f"{stem}.tar.gz"
  with tarfile.open(archive_path, "w:gz") as archive:
    for src, arc_name, is_exec in files:
      info = archive.gettarinfo(src, f"{stem}/{arc_name}")
      info.mode = 0o755 if is_exec else 0o644
      with src.open("rb") as handle:
        archive.addfile(info, handle)
  return archive_path


def write_sha256_checksums(dist_dir: Path) -> Path:
  """Generate sorted SHA256SUMS.txt covering all release archives in dist_dir."""
  checksum_path = dist_dir / "SHA256SUMS.txt"
  archives = sorted(path for path in dist_dir.iterdir() if path.is_file() and path.name != checksum_path.name)
  if not archives:
    msg = f"No release archives found in {dist_dir}"
    raise ValueError(msg)

  lines: list[str] = []
  for archive in archives:
    digest = hashlib.sha256()
    with archive.open("rb") as handle:
      while chunk := handle.read(SHA256_CHUNK_SIZE):
        digest.update(chunk)
    lines.append(f"{digest.hexdigest()}  {archive.name}\n")

  checksum_path.write_text("".join(lines), encoding="utf-8", newline="\n")
  return checksum_path


def _write_github_outputs(plan: ReleasePlan) -> None:
  output_file = os.environ.get("GITHUB_OUTPUT")
  if output_file:
    with Path(output_file).open("a", encoding="utf-8") as handle:
      handle.write(f"should_release={'true' if plan.should_release else 'false'}\n")
      handle.write(f"version={plan.version}\n")
      handle.write(f"tag={plan.tag}\n")
      handle.write(f"target_sha={plan.target_sha}\n")
      handle.write(f"previous_tag={plan.previous_tag or ''}\n")

  summary_file = os.environ.get("GITHUB_STEP_SUMMARY")
  if summary_file:
    status = f"Releasing `{plan.tag}`" if plan.should_release else f"Skipping (`HEAD` already tagged as `{plan.tag}`)"
    summary = (
      "## Release Plan\n\n"
      f"- **Status:** {status}\n"
      f"- **Target SHA:** `{plan.target_sha}`\n"
      f"- **Previous Tag:** `{plan.previous_tag or 'none'}`\n"
      f"- **First-Parent Commits:** `{plan.commits_since_last}`\n"
    )
    with Path(summary_file).open("a", encoding="utf-8") as handle:
      handle.write(summary)


USAGE = (
  "Usage: python -m tools.ci.release "
  "<plan | package <version> <target> <out_dir> | checksums <dist_dir> | notes <tag> <prev_tag> <out_file>>"
)


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Execute release CLI subcommand and return 0 on success, 1 on runtime error, or 2 on usage error."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  raw_args = list(sys.argv[1:] if argv is None else argv)
  try:
    match raw_args:
      case ["plan"]:
        plan = compute_release_plan()
        _write_github_outputs(plan)
        stdout.write(f"{plan.tag} (should_release={plan.should_release})\n")
      case ["package", version, target, out_dir]:
        binary_name = "fractal_explorer.exe" if target.startswith("windows") else "fractal_explorer"
        binary_path = REPO_ROOT / "target" / "release" / binary_name
        verify_binary_version(binary_path, version)
        archive = package_release_archive(
          binary_path=binary_path,
          output_dir=Path(out_dir),
          version=version,
          target=target,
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
  except (OSError, RuntimeError, ValueError) as err:
    stderr.write(f"release command failed: {err}\n")
    return 1
  return 0


def main() -> None:
  """CLI entrypoint for release planning, release notes, packaging, and checksum generation."""
  sys.exit(run_cli())


if __name__ == "__main__":
  main()
