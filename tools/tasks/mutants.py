"""Cross-OS diff-scoped Tier-3 Rust mutation audit runner (`just check-mutants`)."""

import argparse
import dataclasses
import os
import subprocess
import sys
import tempfile
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import TextIO, cast

from tools.ci import config, decoders, git_cli


DEFAULT_BASE_REF = "origin/main"
DEFAULT_MANIFEST_PATH = "Cargo.toml"
MUTANTS_TIMEOUT_SECONDS = 1800.0
VERSION_CHECK_TIMEOUT_SECONDS = 15.0
MAX_ADAPTIVE_JOBS = 8
ADAPTIVE_CPU_DIVISOR = 4
WINDOWS_DRIVE_PREFIX_LEN = 2
JOBS_ENV_VAR = "CARGO_MUTANTS_JOBS"
SHARD_ENV_VAR = "CARGO_MUTANTS_SHARD"
USAGE = (
  "Usage: python -m tools.tasks.mutants "
  "[--base <git-ref>] [--jobs <count>] [--manifest-path <Cargo.toml>] "
  "[--shard <k/n>] [--in-place]"
)


@dataclasses.dataclass(frozen=True)
class RunOptions:
  """Execution options for a single workspace `cargo-mutants` invocation."""

  manifest_path: str = DEFAULT_MANIFEST_PATH
  jobs: int | None = None
  in_place: bool = False
  shard: str | None = None


class _MutantsArgs(argparse.Namespace):
  base: str | None = None
  jobs: str | None = None
  manifest_path: str | None = None
  shard: str | None = None
  in_place: bool = False


def main() -> None:
  """CLI entrypoint executed by local and Linux CI `check-mutants` audits."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path | None = None,
  out_stream: TextIO | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Run diff-scoped cargo-mutants audit; return 0 on pass/empty diff, 1 on failure, 2 on usage."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  parsed = _parse_args(sys.argv[1:] if argv is None else argv, stderr)
  if parsed is None:
    return 2

  try:
    base_ref = resolve_base_ref(parsed.base)
    jobs = _resolve_mode_jobs(parsed.jobs, in_place=parsed.in_place, jobs_label="--jobs")
    shard = resolve_shard(parsed.shard)
    manifests = (
      (resolve_manifest_path(resolved_root, parsed.manifest_path),)
      if parsed.manifest_path is not None
      else discover_workspace_manifests(resolved_root)
    )
    options = RunOptions(jobs=jobs, in_place=jobs is None, shard=shard)
    return _audit_workspaces(resolved_root, manifests, base_ref, options, (stdout, stderr))
  except _UsageError as error:
    stderr.write(f"check-mutants error: {error}\n")
    return 2
  except FileNotFoundError as error:
    _report_missing_binary(resolved_root, error, stderr)
    return 1
  except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired) as error:
    stderr.write(f"check-mutants error: {error}\n")
    return 1


def resolve_base_ref(
  base_override: str | None = None,
  *,
  env: Mapping[str, str] | None = None,
) -> str:
  """Resolve and validate the Git base ref (CLI override > GITHUB_BASE_REF > origin/main)."""
  if base_override is not None:
    candidate = base_override.strip()
  else:
    source_env = os.environ if env is None else env
    gh_base = source_env.get("GITHUB_BASE_REF", "").strip()
    candidate = f"origin/{gh_base}" if gh_base else DEFAULT_BASE_REF
  if not candidate or candidate.startswith("-") or not _is_safe_ref(candidate):
    message = f"Invalid base Git ref '{candidate}'"
    raise ValueError(message)
  return candidate


def resolve_manifest_path(repo_root: Path, raw_manifest: str) -> str:
  """Validate a repo-relative Cargo.toml path and verify it stays contained inside repo_root."""
  normalized = _normalize_manifest_path(raw_manifest)
  resolved_root = repo_root.resolve()
  candidate = (resolved_root / normalized).resolve()
  if not candidate.is_relative_to(resolved_root):
    message = f"Manifest path '{raw_manifest}' escapes repository root"
    raise ValueError(message)
  if not candidate.is_file():
    message = f"Manifest path '{normalized}' does not exist under {repo_root}"
    raise ValueError(message)
  return normalized


def discover_workspace_manifests(repo_root: Path) -> tuple[str, ...]:
  """Discover Cargo workspaces audited by `.github/ci.toml` `tier = "mutants"` jobs."""
  ci_toml = repo_root / ".github" / "ci.toml"
  project_toml = repo_root / "project.toml"
  if not ci_toml.is_file() or not project_toml.is_file():
    return (DEFAULT_MANIFEST_PATH,)
  target_manifests = _read_project_target_manifests(project_toml)
  mutants_targets = _read_mutants_job_targets(ci_toml, tuple(target_manifests))
  resolved_root = repo_root.resolve()
  discovered: set[str] = set()
  for target_id in mutants_targets:
    raw_manifest = target_manifests.get(target_id)
    if raw_manifest is None:
      continue
    discovered.add(_find_enclosing_workspace_manifest(resolved_root, raw_manifest))
  if not discovered:
    return (DEFAULT_MANIFEST_PATH,)
  others = sorted(manifest for manifest in discovered if manifest != DEFAULT_MANIFEST_PATH)
  return (DEFAULT_MANIFEST_PATH, *others) if DEFAULT_MANIFEST_PATH in discovered else tuple(others)


def collect_rust_diff(
  repo_root: Path,
  base_ref: str,
  *,
  manifest_path: str = DEFAULT_MANIFEST_PATH,
) -> str:
  """Return unified Git diff of workspace Rust files from merge-base(base_ref, HEAD) to worktree."""
  normalized_manifest = _normalize_manifest_path(manifest_path)
  workspace_dir = _workspace_relative_dir(normalized_manifest)
  merge_base = git_cli.git_check_output(
    repo_root, "merge-base", "--end-of-options", base_ref, "HEAD"
  ).strip()
  target_ref = merge_base or base_ref
  path_specs = _workspace_rust_path_specs(repo_root, normalized_manifest)
  diff_args = [
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--src-prefix=a/",
    "--dst-prefix=b/",
  ]
  if workspace_dir:
    diff_args.append(f"--relative={workspace_dir}")
  diff_args.extend(["--end-of-options", target_ref, "--", *path_specs])
  return git_cli.git_check_output(repo_root, *diff_args)


def run_cargo_mutants(
  repo_root: Path,
  diff_text: str,
  options: RunOptions | None = None,
) -> int:
  """Invoke cargo-mutants --in-diff for a Cargo workspace and return its exit code."""
  resolved_options = RunOptions() if options is None else options
  normalized_manifest = _normalize_manifest_path(resolved_options.manifest_path)
  workspace_root = (repo_root / normalized_manifest).parent
  resolved_jobs = _resolve_mode_jobs(
    resolved_options.jobs, in_place=resolved_options.in_place, jobs_label="jobs"
  )
  resolved_shard = resolve_shard(resolved_options.shard)
  parallel_args: tuple[str, ...] = (
    ("--in-place",) if resolved_jobs is None else ("-j", str(resolved_jobs))
  )
  shard_args: tuple[str, ...] = (
    ("--shard", resolved_shard, "--sharding", "round-robin") if resolved_shard is not None else ()
  )
  cargo_exe = git_cli.resolve_executable("cargo")
  _ = git_cli.resolve_executable("cargo-mutants")
  _verify_mutants_version(cargo_exe, repo_root)
  mutants_config = _load_mutants_config(workspace_root)
  _ensure_output_dir(workspace_root, mutants_config)
  nextest_args = _nextest_args(repo_root, workspace_root, mutants_config)
  run_env = _build_mutants_env(in_place=resolved_options.in_place)

  with tempfile.TemporaryDirectory(prefix="repo_mutants_") as temp_dir:
    diff_path = Path(temp_dir) / "branch.diff"
    diff_path.write_text(diff_text, encoding="utf-8", newline="\n")
    process = subprocess.run(
      [
        cargo_exe,
        "mutants",
        "--in-diff",
        str(diff_path),
        *parallel_args,
        *shard_args,
        "--jobserver=true",
        *nextest_args,
      ],
      cwd=workspace_root,
      env=run_env,
      check=False,
      timeout=MUTANTS_TIMEOUT_SECONDS,
    )
  return process.returncode


def resolve_jobs(
  jobs_override: str | int | None = None,
  *,
  env: Mapping[str, str] | None = None,
  cpu_count: int | None = None,
) -> int:
  """Resolve cargo-mutants parallelism (`--jobs` > `CARGO_MUTANTS_JOBS` > adaptive CPU bound)."""
  if jobs_override is not None:
    return _parse_positive_jobs(jobs_override, "--jobs")
  source_env = os.environ if env is None else env
  raw_env = source_env.get(JOBS_ENV_VAR, "").strip()
  if raw_env:
    return _parse_positive_jobs(raw_env, JOBS_ENV_VAR)
  detected_cpus = os.cpu_count() if cpu_count is None else cpu_count
  effective_cpus = max(1, detected_cpus or 1)
  return min(MAX_ADAPTIVE_JOBS, max(1, effective_cpus // ADAPTIVE_CPU_DIVISOR))


def resolve_shard(
  shard_override: str | None = None,
  *,
  env: Mapping[str, str] | None = None,
) -> str | None:
  """Resolve 0-indexed cargo-mutants shard `<k>/<n>` (`--shard` > `CARGO_MUTANTS_SHARD`)."""
  if shard_override is not None:
    return _parse_shard(shard_override, "--shard")
  source_env = os.environ if env is None else env
  raw_env = source_env.get(SHARD_ENV_VAR, "").strip()
  if raw_env:
    return _parse_shard(raw_env, SHARD_ENV_VAR)
  return None


def read_pinned_mutants_version(repo_root: Path) -> str | None:
  """Read the exact pinned cargo-mutants version from .github/ci.toml if configured."""
  ci_toml = repo_root / ".github" / "ci.toml"
  if not ci_toml.is_file():
    return None
  current: object = decoders.load_toml_object(ci_toml.read_text(encoding="utf-8"))
  for key in ("toolchains", "cargo-mutants", "with", "tool"):
    if not isinstance(current, Mapping):
      return None
    current = cast("Mapping[str, object]", current).get(key)
  if isinstance(current, str) and "@" in current:
    version = current.split("@", 1)[1].strip()
    return version or None
  return None


class _UsageError(ValueError):
  pass


def _resolve_mode_jobs(
  raw_jobs: str | int | None,
  *,
  in_place: bool,
  jobs_label: str,
) -> int | None:
  if in_place:
    if raw_jobs is not None and _parse_positive_jobs(raw_jobs, jobs_label) > 1:
      message = f"--in-place cannot be combined with {jobs_label} > 1"
      raise _UsageError(message)
    return None
  if raw_jobs is None:
    return resolve_jobs()
  return _parse_positive_jobs(raw_jobs, jobs_label)


def _audit_workspaces(
  repo_root: Path,
  manifests: Sequence[str],
  base_ref: str,
  options: RunOptions,
  streams: tuple[TextIO, TextIO],
) -> int:
  stdout, stderr = streams
  for manifest in manifests:
    diff_text = collect_rust_diff(repo_root, base_ref, manifest_path=manifest)
    if not diff_text.strip():
      stdout.write(
        f"check-mutants ({manifest}): no workspace Rust diff against '{base_ref}'; "
        "skipping mutation audit.\n"
      )
      stdout.flush()
      continue
    status = run_cargo_mutants(
      repo_root,
      diff_text,
      dataclasses.replace(options, manifest_path=manifest),
    )
    if status != 0:
      stderr.write(f"check-mutants ({manifest}): cargo-mutants exited with code {status}.\n")
      return 1
  return 0


def _report_missing_binary(
  repo_root: Path,
  error: FileNotFoundError,
  stderr: TextIO,
) -> None:
  stderr.write(f"check-mutants error: {error}\n")
  if "cargo-mutants" not in str(error):
    return
  pinned = read_pinned_mutants_version(repo_root)
  install_command = (
    f"cargo install --locked cargo-mutants --version {pinned}"
    if pinned is not None
    else "cargo install --locked cargo-mutants"
  )
  stderr.write(
    f"Install cargo-mutants locally (`{install_command}`) to run `just check-mutants`.\n"
  )


def _read_project_target_manifests(project_toml: Path) -> dict[str, str]:
  document = decoders.load_toml_object(project_toml.read_text(encoding="utf-8"))
  raw_targets = document.get("targets")
  if not isinstance(raw_targets, Sequence) or isinstance(raw_targets, (str, bytes)):
    return {}
  manifests: dict[str, str] = {}
  for entry in cast("Sequence[object]", raw_targets):
    if not isinstance(entry, Mapping):
      continue
    entry_map = cast("Mapping[str, object]", entry)
    target_id = entry_map.get("id")
    cargo_manifest = entry_map.get("cargo_manifest")
    if isinstance(target_id, str) and isinstance(cargo_manifest, str):
      manifests[target_id] = cargo_manifest
  return manifests


def _read_mutants_job_targets(ci_toml: Path, all_target_ids: tuple[str, ...]) -> tuple[str, ...]:
  document = decoders.load_toml_object(ci_toml.read_text(encoding="utf-8"))
  raw_jobs = document.get("jobs")
  if not isinstance(raw_jobs, Sequence) or isinstance(raw_jobs, (str, bytes)):
    return ()
  collected: list[str] = []
  for entry in cast("Sequence[object]", raw_jobs):
    if not isinstance(entry, Mapping):
      continue
    job_map = cast("Mapping[str, object]", entry)
    if job_map.get("tier") != "mutants":
      continue
    raw_targets = job_map.get("targets")
    if not isinstance(raw_targets, Sequence) or isinstance(raw_targets, (str, bytes)):
      continue
    targets = [item for item in cast("Sequence[object]", raw_targets) if isinstance(item, str)]
    expanded = all_target_ids if targets == ["*"] else tuple(targets)
    for target_id in expanded:
      if target_id not in collected:
        collected.append(target_id)
  return tuple(collected)


def _find_enclosing_workspace_manifest(resolved_root: Path, raw_manifest: str) -> str:
  normalized = resolve_manifest_path(resolved_root, raw_manifest)
  crate_dir = (resolved_root / normalized).resolve().parent
  current = crate_dir
  while True:
    candidate = current / DEFAULT_MANIFEST_PATH
    if candidate.is_file():
      relative_crate = "" if crate_dir == current else crate_dir.relative_to(current).as_posix()
      if _workspace_owns_crate(candidate, relative_crate):
        return candidate.relative_to(resolved_root).as_posix()
    if current == resolved_root:
      break
    current = current.parent
  return normalized


def _workspace_owns_crate(workspace_manifest: Path, relative_crate: str) -> bool:
  document = decoders.load_toml_object(workspace_manifest.read_text(encoding="utf-8"))
  workspace = document.get("workspace")
  if not isinstance(workspace, Mapping):
    return False
  if not relative_crate:
    return True
  workspace_map = cast("Mapping[str, object]", workspace)
  crate_posix = PurePosixPath(relative_crate)
  if _matches_workspace_globs(crate_posix, _workspace_table_strings(workspace_map, "exclude")):
    return False
  return _matches_workspace_globs(crate_posix, _workspace_table_strings(workspace_map, "members"))


def _workspace_rust_path_specs(repo_root: Path, normalized_manifest: str) -> tuple[str, ...]:
  workspace_dir = _workspace_relative_dir(normalized_manifest)
  fallback = (f":(glob){workspace_dir}/**/*.rs",) if workspace_dir else ("*.rs",)
  manifest = repo_root / normalized_manifest
  if not manifest.is_file():
    return fallback
  specs: list[str] = []
  for raw_member in _read_workspace_sequence(manifest, "members"):
    cleaned = raw_member.strip().replace("\\", "/").strip("/")
    if not cleaned or ".." in cleaned.split("/"):
      continue
    if cleaned == ".":
      spec = f":(glob){workspace_dir}/**/*.rs" if workspace_dir else ":(glob)**/*.rs"
    elif workspace_dir:
      spec = f":(glob){workspace_dir}/{cleaned}/**/*.rs"
    else:
      spec = f":(glob){cleaned}/**/*.rs"
    if spec not in specs:
      specs.append(spec)
  return tuple(specs) if specs else fallback


def _normalize_manifest_path(raw_manifest: str) -> str:
  normalized = _normalize_relative_subpath(raw_manifest, label="manifest path")
  if normalized != DEFAULT_MANIFEST_PATH and not normalized.endswith(f"/{DEFAULT_MANIFEST_PATH}"):
    message = f"Invalid manifest path '{raw_manifest}': must reference a Cargo.toml file"
    raise ValueError(message)
  return normalized


def _ensure_output_dir(
  workspace_root: Path,
  mutants_config: Mapping[str, object] | None,
) -> None:
  if mutants_config is None:
    return
  raw_output = mutants_config.get("output")
  if not isinstance(raw_output, str) or not raw_output.strip():
    return
  try:
    normalized_output = _normalize_relative_subpath(raw_output, label="output")
  except ValueError:
    return
  (workspace_root / normalized_output).mkdir(parents=True, exist_ok=True)


def _nextest_args(
  repo_root: Path,
  workspace_root: Path,
  mutants_config: Mapping[str, object] | None,
) -> tuple[str, ...]:
  if mutants_config is None or mutants_config.get("test_tool") != "nextest":
    return ()
  args: list[str] = []
  if (
    workspace_root.resolve() != repo_root.resolve()
    and not (workspace_root / ".config" / "nextest.toml").is_file()
  ):
    root_nextest = repo_root / ".config" / "nextest.toml"
    if root_nextest.is_file():
      args.extend(("--cargo-test-arg=--config-file", f"--cargo-test-arg={root_nextest.resolve()}"))
  args.append("--cargo-test-arg=--fail-fast")
  return tuple(args)


def _verify_mutants_version(cargo_exe: str, repo_root: Path) -> None:
  expected = read_pinned_mutants_version(repo_root)
  if expected is None:
    return
  process = subprocess.run(
    [cargo_exe, "mutants", "--version"],
    cwd=repo_root,
    check=False,
    capture_output=True,
    text=True,
    timeout=VERSION_CHECK_TIMEOUT_SECONDS,
  )
  if process.returncode != 0:
    detail = process.stderr.strip() or process.stdout.strip() or f"exit code {process.returncode}"
    message = f"Failed to query local cargo-mutants version: {detail}"
    raise RuntimeError(message)
  tokens = process.stdout.strip().split()
  actual = tokens[-1] if tokens else ""
  if actual != expected:
    message = (
      f"cargo-mutants version mismatch: local '{actual}' != pinned '{expected}' in "
      f".github/ci.toml; run `cargo install --locked cargo-mutants --version {expected}`."
    )
    raise RuntimeError(message)


def _build_mutants_env(*, in_place: bool = False) -> dict[str, str]:
  env = {
    key: value
    for key, value in os.environ.items()
    if key not in git_cli.GIT_REPO_ENV_VARS
    and not (in_place and key == JOBS_ENV_VAR)
    and not (os.name == "nt" and value == "")
  }
  # Override Swatinem/rust-cache's CARGO_INCREMENTAL=0 so repeated single-file mutant edits reuse
  # clean CGUs; mutation jobs run read-only caches (cache-save = false) and never upload target/.
  env["CARGO_INCREMENTAL"] = "1"
  env["GIT_CONFIG_GLOBAL"] = os.devnull
  env["GIT_CONFIG_NOSYSTEM"] = "1"
  return env


def _load_mutants_config(workspace_root: Path) -> Mapping[str, object] | None:
  mutants_toml = workspace_root / ".cargo" / "mutants.toml"
  if not mutants_toml.is_file():
    return None
  return decoders.load_toml_object(mutants_toml.read_text(encoding="utf-8"))


def _workspace_relative_dir(normalized_manifest: str) -> str:
  parent = PurePosixPath(normalized_manifest).parent.as_posix()
  return "" if parent == "." else parent


def _normalize_relative_subpath(raw_path: str, *, label: str) -> str:
  cleaned = raw_path.strip()
  has_drive = len(cleaned) >= WINDOWS_DRIVE_PREFIX_LEN and cleaned[1] == ":"
  if not cleaned or cleaned.startswith(("-", "/", "\\")) or has_drive:
    message = f"Invalid {label} '{raw_path}': must be a relative path inside the repository"
    raise ValueError(message)
  raw_parts = cleaned.replace("\\", "/").split("/")
  if ".." in raw_parts:
    message = f"Invalid {label} '{raw_path}': parent traversal ('..') is not allowed"
    raise ValueError(message)
  parts = [part for part in raw_parts if part and part != "."]
  if not parts:
    message = f"Invalid {label} '{raw_path}': path cannot be empty"
    raise ValueError(message)
  return "/".join(parts)


def _read_workspace_sequence(manifest_path: Path, field: str) -> tuple[str, ...]:
  document = decoders.load_toml_object(manifest_path.read_text(encoding="utf-8"))
  workspace = document.get("workspace")
  if not isinstance(workspace, Mapping):
    return ()
  return _workspace_table_strings(cast("Mapping[str, object]", workspace), field)


def _workspace_table_strings(workspace: Mapping[str, object], field: str) -> tuple[str, ...]:
  raw_items = workspace.get(field)
  if not isinstance(raw_items, Sequence) or isinstance(raw_items, (str, bytes)):
    return ()
  return tuple(item for item in cast("Sequence[object]", raw_items) if isinstance(item, str))


def _matches_workspace_globs(crate_posix: PurePosixPath, patterns: Sequence[str]) -> bool:
  return any(
    crate_posix.full_match(pattern.strip().replace("\\", "/").strip("/"))
    for pattern in patterns
    if pattern.strip()
  )


def _parse_positive_jobs(raw: str | int, source: str) -> int:
  if isinstance(raw, bool):
    message = f"Invalid {source} value '{raw}': expected a positive integer"
    raise TypeError(message)
  try:
    parsed = int(raw) if isinstance(raw, int) else int(raw.strip())
  except ValueError as error:
    message = f"Invalid {source} value '{raw}': expected a positive integer"
    raise ValueError(message) from error
  if parsed < 1:
    message = f"Invalid {source} value '{raw}': expected >= 1"
    raise ValueError(message)
  return parsed


def _parse_shard(raw: str, source: str) -> str:
  cleaned = raw.strip()
  left, separator, right = cleaned.partition("/")
  if separator == "/" and left.isascii() and left.isdigit() and right.isascii() and right.isdigit():
    index = int(left)
    total = int(right)
    if total >= 1 and 0 <= index < total:
      return f"{index}/{total}"
  message = f"Invalid {source} value '{raw}': expected <k>/<n> with 0 <= k < n"
  raise ValueError(message)


def _parse_args(argv: Sequence[str], stderr: TextIO) -> _MutantsArgs | None:
  parser = argparse.ArgumentParser(prog="python -m tools.tasks.mutants", add_help=False)
  parser.add_argument("--base", default=None)
  parser.add_argument("--jobs", default=None)
  parser.add_argument("--manifest-path", default=None)
  parser.add_argument("--shard", default=None)
  parser.add_argument("--in-place", action="store_true", default=False)
  try:
    return parser.parse_args(argv, namespace=_MutantsArgs())
  except SystemExit:
    stderr.write(f"{USAGE}\n")
    return None


def _is_safe_ref(value: str) -> bool:
  return bool(value) and all(
    char.isascii() and (char.isalnum() or char in "_./-~^") for char in value
  )


if __name__ == "__main__":
  main()
