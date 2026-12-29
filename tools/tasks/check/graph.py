"""Target-DAG compilation for incremental `just check` and `just fix` nodes."""

import contextlib
import dataclasses
import hashlib
import os
import shlex
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import cast

from tools.ci import detect, git_cli
from tools.ci.decoders import load_json_object, load_toml_object
from tools.ci.schema import CiConfig, JobSpec
from tools.tasks.check.cache import hash_tokens


TARSKI_MANIFEST_PATH = "tools/tarski/Cargo.toml"
TARSKI_PREBUILT_PREFIX = "./tools/tarski/target/debug/tarski "
VSIX_BUILD_INFO_PATH = "target/vscode-tarski/tsconfig.build.tsbuildinfo"
VSIX_ENTRY_PATH = "target/vscode-tarski/dist/extension.js"
VSIX_TSC_COMMAND = "npx tsc -b tools/vscode-tarski/tsconfig.json"


@dataclasses.dataclass(frozen=True)
class NodeSpec:
  """Unified DAG node specification for incremental check and fix execution."""

  id: str
  commands: tuple[str, ...] = ()
  env: dict[str, str] = dataclasses.field(default_factory=dict)
  input_files: tuple[str, ...] = ()
  needs: tuple[str, ...] = ()
  expected_outputs: tuple[Path, ...] = ()
  require_vsix_archive: bool = False
  extra_tokens: tuple[str, ...] = ()
  always_run: bool = False
  skip_vsix_tsc_if_built: bool = False
  uses_tarski: bool = False
  clippy_fix: tuple[str | None, tuple[str, ...]] | None = None


def build_check_nodes(
  config: CiConfig,
  repo_root: Path,
  all_files: tuple[str, ...],
  tarski_bin: Path,
  *,
  dir_digest: str = "",
) -> tuple[NodeSpec, ...]:
  """Compile Tier-1 `just check` DAG nodes directly from `project.toml` and `.github/ci.toml`."""
  in_by_job = detect.resolve_job_inputs_map(config, all_files)
  info = _build_check_info(repo_root, all_files, tarski_bin, dir_digest)
  ci_in = _resolve_ci_generator_inputs(config, all_files)
  ci_command = "uv run --locked python -m tools.ci.generator --check"
  nodes = [
    NodeSpec("check-ci", (ci_command,), dict(config.env), ci_in),
    *(
      _make_check_node(job, config, repo_root, in_by_job[job.id], info)
      for job in config.jobs
      if job.tier == "check"
    ),
  ]
  included = {n.id for n in nodes}
  return tuple(
    dataclasses.replace(n, needs=tuple(d for d in n.needs if d in included)) for n in nodes
  )


def build_deep_nodes(
  config: CiConfig,
  repo_root: Path,
  all_files: tuple[str, ...],
  tarski_bin: Path,
  *,
  dir_digest: str = "",
) -> tuple[NodeSpec, ...]:
  """Compile Tier-2 `just check-deep` DAG nodes from `project.toml` and `.github/ci.toml`."""
  in_by_job = detect.resolve_job_inputs_map(config, all_files)
  info = _build_check_info(repo_root, all_files, tarski_bin, dir_digest)
  nodes = [
    dataclasses.replace(
      _make_check_node(job, config, repo_root, in_by_job[job.id], info),
      uses_tarski=("tarski" in job.tool_deps),
    )
    for job in config.jobs
    if job.tier == "deep"
  ]
  included = {n.id for n in nodes}
  return tuple(
    dataclasses.replace(n, needs=tuple(d for d in n.needs if d in included)) for n in nodes
  )


def build_fix_stages(
  config: CiConfig,
  repo_root: Path,
  all_files: tuple[str, ...],
  tarski_bin: Path,
  *,
  rust_only: bool = False,
) -> tuple[tuple[NodeSpec, ...], ...]:
  """Build staged parallel fixer nodes for `fix-contracts -> fix-ci -> fix-lint -> fix-format`."""
  jobs = {j.id: j for j in config.jobs}
  in_full = detect.resolve_job_inputs_map(config, all_files, include_tool_deps=True)
  rust_clippy = _make_rust_clippy_fixers(config, jobs, in_full)
  if rust_only:
    return (rust_clippy,)

  in_no_tool = detect.resolve_job_inputs_map(config, all_files, include_tool_deps=False)
  tarski_str = shlex.quote(tarski_bin.as_posix())
  external_token = _hash_external_tarski_override(tarski_bin, resolve_cargo_tarski_path(repo_root))
  tarski_extra = (external_token,) if external_token else ()
  s1 = _make_generator_fixers(config, repo_root, all_files, in_full, (tarski_str, tarski_extra))
  s2 = (
    NodeSpec(
      "fix-lint-tarski",
      (f"{tarski_str} fix",),
      dict(config.env),
      all_files,
      extra_tokens=tarski_extra,
      uses_tarski=True,
    ),
  )
  s3, s4 = _make_lint_and_format_fixers(config, jobs, in_no_tool, all_files, rust_clippy)
  return tuple(stage for stage in (s1, s2, s3, s4) if stage)


def parse_machine_applicable_packages(json_stdout: str) -> tuple[tuple[str, ...], tuple[str, ...]]:
  """Extract sorted Cargo packages with MachineApplicable fixes and rendered diagnostics."""
  packages: set[str] = set()
  rendered: list[str] = []
  manifest_cache: dict[str, str | None] = {}
  for raw_line in json_stdout.splitlines():
    if not (line := raw_line.strip()).startswith("{"):
      continue
    with contextlib.suppress(TypeError, ValueError):
      record = load_json_object(line)
      message = record.get("message")
      if record.get("reason") == "compiler-message" and isinstance(message, dict):
        message_map = cast("dict[str, object]", message)
        if (
          message_map.get("level") in {"error", "warning"}
          and isinstance(message_map.get("rendered"), str)
          and (text := str(message_map["rendered"]).rstrip())
        ):
          rendered.append(text)
        if _has_machine_applicable(message_map) and (
          package := _extract_package_name(record, manifest_cache)
        ):
          packages.add(package)
  return tuple(sorted(packages)), tuple(rendered)


def scope_clippy_features_for_package(features: Sequence[str], package: str) -> tuple[str, ...]:
  """Filter workspace `--features` flags to unqualified and `<package>/<feature>` entries."""
  raw_specs: list[str] = []
  i = 0
  while i < len(features):
    flag = features[i]
    if flag == "--features" and i + 1 < len(features):
      raw_specs.append(features[i + 1])
      i += 2
    elif flag.startswith("--features="):
      raw_specs.append(flag.removeprefix("--features="))
      i += 1
    else:
      i += 1

  kept = [
    item
    for spec in raw_specs
    for item in spec.replace(",", " ").split()
    if "/" not in item or item.split("/", 1)[0] == package
  ]
  return ("--features", ",".join(kept)) if kept else ()


def resolve_local_tarski_path(repo_root: Path) -> Path:
  """Resolve active local prebuilt `tarski` binary path honoring TARSKI_BIN / CARGO_TARGET_DIR."""
  if override := os.environ.get("TARSKI_BIN", "").strip():
    return Path(override) if Path(override).is_absolute() else (repo_root / override)
  return resolve_cargo_tarski_path(repo_root)


def resolve_cargo_tarski_path(repo_root: Path) -> Path:
  """Resolve Cargo's output path for `cargo build --manifest-path tools/tarski/Cargo.toml`."""
  raw_target = os.environ.get("CARGO_TARGET_DIR", "").strip()
  t_dir = Path(raw_target) if raw_target else (repo_root / "tools/tarski/target")
  base = t_dir if t_dir.is_absolute() else (repo_root / t_dir)
  return base / "debug" / ("tarski.exe" if os.name == "nt" else "tarski")


@dataclasses.dataclass(frozen=True)
class _CheckBuildInfo:
  all_files: tuple[str, ...]
  cargo_tarski: Path
  tarski_str: str
  external_tarski_token: str | None
  ui_dir: str | None
  has_vsix: bool
  has_vsix_build_info: bool
  vsix_archive: Path | None
  file_digest: str
  dir_digest: str


def _build_check_info(
  repo_root: Path,
  all_files: tuple[str, ...],
  tarski_bin: Path,
  dir_digest: str,
) -> _CheckBuildInfo:
  tarski_str = shlex.quote(tarski_bin.as_posix())
  cargo_tarski = resolve_cargo_tarski_path(repo_root)
  external_tarski_token = _hash_external_tarski_override(tarski_bin, cargo_tarski)
  file_digest = hash_tokens(all_files)
  ui_dir = _read_toml_field(repo_root / "project.toml", "project", "ui_bundle_dir")
  has_vsix = (repo_root / "tools/vscode-tarski/package.json").is_file()
  has_vsix_build_info = (repo_root / "tools/vscode-tarski/tsconfig.build.json").is_file()
  vsix_archive = _resolve_vsix_archive_output(repo_root) if has_vsix else None
  return _CheckBuildInfo(
    all_files=all_files,
    cargo_tarski=cargo_tarski,
    tarski_str=tarski_str,
    external_tarski_token=external_tarski_token,
    ui_dir=ui_dir,
    has_vsix=has_vsix,
    has_vsix_build_info=has_vsix_build_info,
    vsix_archive=vsix_archive,
    file_digest=file_digest,
    dir_digest=dir_digest or file_digest,
  )


def _make_check_node(
  job: JobSpec,
  config: CiConfig,
  repo_root: Path,
  base_inputs: tuple[str, ...],
  info: _CheckBuildInfo,
) -> NodeSpec:
  node_id = "check-embed" if job.id == "check-bundle" else job.id
  commands = _adapt_commands(job.run, node_id, info.tarski_str)
  inputs = (
    tuple(
      sorted(
        set(base_inputs) | set(detect.match_files(config.always_trigger_paths, info.all_files))
      )
    )
    if node_id == "check-tests-python"
    else base_inputs
  )
  is_vsix = node_id == "check-tests-vsix"
  outs = [info.cargo_tarski] if job.produces_tool == "tarski" else []
  if node_id == "check-types-ts" and info.has_vsix:
    outs.append(repo_root / VSIX_ENTRY_PATH)
    if info.has_vsix_build_info:
      outs.append(repo_root / VSIX_BUILD_INFO_PATH)
  if is_vsix and info.vsix_archive is not None:
    outs.append(info.vsix_archive)
  if node_id == "check-embed" and info.ui_dir:
    outs.append(repo_root / info.ui_dir / "index.html")
  extra_tokens, always = _node_extra_tokens(node_id, repo_root, info.file_digest, info.dir_digest)
  if info.external_tarski_token and "tarski" in job.tool_deps:
    extra_tokens = (*extra_tokens, info.external_tarski_token)
  derived_needs = _derive_node_needs(node_id, job, config)
  return NodeSpec(
    id=node_id,
    commands=commands,
    env={**config.env, **job.env},
    input_files=inputs,
    needs=derived_needs,
    expected_outputs=tuple(outs),
    require_vsix_archive=is_vsix and info.has_vsix and info.vsix_archive is None,
    extra_tokens=extra_tokens,
    always_run=always,
    skip_vsix_tsc_if_built=is_vsix and "check-types-ts" in derived_needs,
  )


def _derive_node_needs(
  node_id: str,
  job: JobSpec,
  config: CiConfig,
) -> tuple[str, ...]:
  producers = {j.produces_tool: j.id for j in config.jobs if j.produces_tool is not None}
  derived_needs: list[str] = []
  for tool_id in job.tool_deps:
    producer_id = producers.get(tool_id)
    if producer_id is not None and producer_id != node_id and producer_id not in derived_needs:
      derived_needs.append(producer_id)
  for dep_id in job.job_deps:
    resolved_dep = "check-embed" if dep_id == "check-bundle" else dep_id
    if resolved_dep != node_id and resolved_dep not in derived_needs:
      derived_needs.append(resolved_dep)
  return tuple(derived_needs)


def _adapt_commands(run: Sequence[str], node_id: str, tarski_str: str) -> tuple[str, ...]:
  commands: list[str] = []
  for command in run:
    if node_id == "check-embed" and command.startswith("cargo build ") and " --release " in command:
      continue
    current = (
      f"{tarski_str} {command.removeprefix(TARSKI_PREBUILT_PREFIX)}"
      if command.startswith(TARSKI_PREBUILT_PREFIX)
      else command
    )
    if node_id == "check-deny" and " --offline " not in current:
      current = current.replace(" check", " --offline check", 1)
    commands.append(current)
  return tuple(commands)


def _node_extra_tokens(
  node_id: str,
  repo_root: Path,
  file_digest: str,
  dir_digest: str,
) -> tuple[tuple[str, ...], bool]:
  if node_id == "check-architecture":
    return (f"dir={dir_digest}",), False
  if node_id == "check-tests-python":
    return (f"files={file_digest}",), False
  if node_id != "check-thresholds":
    return (), False
  gh = os.environ.get("GITHUB_BASE_REF", "").strip()
  base = f"origin/{gh}" if gh else "origin/main"
  rev_result = git_cli.run_git(repo_root, "rev-parse", "--end-of-options", base, "HEAD")
  status_result = git_cli.run_git(repo_root, "status", "--porcelain=v1", "-z")
  if rev_result.returncode != 0 or status_result.returncode != 0:
    return (), True
  git_digest = hash_tokens((base, rev_result.stdout.strip(), status_result.stdout))
  return (f"git={git_digest}",), False


def _hash_external_tarski_override(tarski_bin: Path, cargo_tarski: Path) -> str | None:
  if tarski_bin == cargo_tarski or not tarski_bin.is_file():
    return None
  with contextlib.suppress(OSError):
    return f"tarski_bin={hashlib.sha256(tarski_bin.read_bytes()).hexdigest()}"
  return None


def _resolve_vsix_archive_output(repo_root: Path) -> Path | None:
  package_path = repo_root / "tools/vscode-tarski/package.json"
  if not package_path.is_file():
    return None
  with contextlib.suppress(OSError, TypeError, ValueError):
    raw = load_json_object(package_path.read_text(encoding="utf-8"))
    name, version = raw.get("name"), raw.get("version")
    if isinstance(name, str) and name.strip() and isinstance(version, str) and version.strip():
      return repo_root / "target/vscode-tarski" / f"{name.strip()}-{version.strip()}.vsix"
  return None


def _make_generator_fixers(
  config: CiConfig,
  repo_root: Path,
  all_files: tuple[str, ...],
  in_full: Mapping[str, tuple[str, ...]],
  tarski_config: tuple[str, tuple[str, ...]],
) -> tuple[NodeSpec, ...]:
  tarski_str, tarski_extra = tarski_config
  out: list[NodeSpec] = []
  if _has_project_contracts(repo_root / "project.toml"):
    c_matched = detect.match_files(("project.toml", "**/*.rs", "**/*_api.ts"), all_files)
    c_in = tuple(sorted(set(in_full.get("check-tarski", ())) | set(c_matched)))
    out.append(
      NodeSpec(
        "fix-contracts",
        (f"{tarski_str} emit-contracts",),
        dict(config.env),
        c_in,
        extra_tokens=tarski_extra,
        uses_tarski=True,
      )
    )
  ci_in = _resolve_ci_generator_inputs(config, all_files)
  ci_command = "uv run --locked python -m tools.ci.generator"
  out.append(NodeSpec("fix-ci", (ci_command,), dict(config.env), ci_in))
  return tuple(out)


def _resolve_ci_generator_inputs(config: CiConfig, all_files: tuple[str, ...]) -> tuple[str, ...]:
  ci_tools = config.targets["ci-tools"].paths if "ci-tools" in config.targets else ("tools/ci/**",)
  ci_patterns = (
    *ci_tools,
    *config.always_trigger_paths,
    ".github/workflows/**",
    "pyproject.toml",
    "rust-toolchain.toml",
    "uv.lock",
  )
  return tuple(sorted(set(detect.match_files(ci_patterns, all_files))))


def _has_project_contracts(project_toml: Path) -> bool:
  if not project_toml.is_file():
    return False
  with contextlib.suppress(OSError, ValueError):
    return bool(load_toml_object(project_toml.read_text(encoding="utf-8")).get("contracts"))
  return False


def _make_lint_and_format_fixers(
  config: CiConfig,
  jobs: Mapping[str, JobSpec],
  in_no_tool: Mapping[str, tuple[str, ...]],
  all_files: tuple[str, ...],
  rust_clippy: tuple[NodeSpec, ...],
) -> tuple[tuple[NodeSpec, ...], tuple[NodeSpec, ...]]:
  lint_specs = (
    ("fix-lint-ts", "check-lint-ts", "npx oxlint . --fix"),
    (
      "fix-lint-markdown",
      "check-lint-markdown",
      "uv run --locked rumdl check . --fix --deny-config-warnings",
    ),
    ("fix-lint-python", "check-lint-python", "uv run --locked ruff check . --fix"),
  )
  s3 = (
    *(
      NodeSpec(fix_id, (command,), {**config.env, **jobs[check_id].env}, in_no_tool[check_id])
      for fix_id, check_id, command in lint_specs
      if check_id in jobs
    ),
    *rust_clippy,
  )
  format_specs = (
    ("fix-format-oxfmt", "check-format-oxfmt", "npx oxfmt . --write"),
    ("fix-format-python", "check-format-python", "uv run --locked ruff format ."),
    ("fix-format-toml", "check-format-toml", "uv run --locked tombi format"),
  )
  s4 = [
    NodeSpec(fix_id, (command,), {**config.env, **jobs[check_id].env}, in_no_tool[check_id])
    for fix_id, check_id, command in format_specs
    if check_id in jobs
  ]
  if (rust_format := jobs.get("check-format-rust")) is not None:
    pin = config.env.get("RUST_NIGHTLY_TOOLCHAIN", "")
    toolchain = f"+{pin} " if pin else ""
    config_inputs = set(detect.match_files(rust_format.paths, all_files))
    pairs = (
      ("fix-format-rust-s1", "check-lint-rust", ""),
      ("fix-format-rust-s0", "check-tarski", f" --manifest-path {TARSKI_MANIFEST_PATH}"),
    )
    for fix_id, check_id, suffix in pairs:
      if check_id in jobs:
        rs_matched = detect.match_files(("**/*.rs", "**/Cargo.toml"), in_no_tool[check_id])
        s4.append(
          NodeSpec(
            fix_id,
            (f"cargo {toolchain}fmt{suffix}",),
            dict(config.env),
            tuple(sorted(config_inputs | set(rs_matched))),
          )
        )
  return s3, tuple(s4)


def _make_rust_clippy_fixers(
  config: CiConfig,
  jobs: Mapping[str, JobSpec],
  in_full: Mapping[str, tuple[str, ...]],
) -> tuple[NodeSpec, ...]:
  out: list[NodeSpec] = []
  if (s1 := jobs.get("check-lint-rust")) is not None:
    parts = shlex.split(s1.run[0], posix=True) if s1.run else []
    features = tuple(
      item
      for i, part in enumerate(parts)
      for item in (
        (part, parts[i + 1])
        if part == "--features" and i + 1 < len(parts)
        else ((part,) if part.startswith("--features=") else ())
      )
    )
    env1 = {**config.env, **s1.env}
    out.append(
      NodeSpec(
        "fix-lint-rust-s1",
        (f"clippy-s1 {' '.join(features)}",),
        env1,
        in_full[s1.id],
        clippy_fix=(None, features),
      )
    )
  if (s0 := jobs.get("check-tarski")) is not None:
    env0 = {**config.env, **s0.env}
    out.append(
      NodeSpec(
        "fix-lint-rust-s0",
        ("clippy-s0",),
        env0,
        in_full[s0.id],
        clippy_fix=(TARSKI_MANIFEST_PATH, ()),
      )
    )
  return tuple(out)


def _has_machine_applicable(message_map: Mapping[str, object]) -> bool:
  spans = message_map.get("spans")
  if (
    isinstance(spans, Sequence)
    and not isinstance(spans, (str, bytes))
    and any(
      isinstance(s, Mapping)
      and cast("Mapping[str, object]", s).get("suggestion_applicability") == "MachineApplicable"
      for s in cast("Sequence[object]", spans)
    )
  ):
    return True
  children = message_map.get("children")
  return (
    isinstance(children, Sequence)
    and not isinstance(children, (str, bytes))
    and any(
      isinstance(c, Mapping) and _has_machine_applicable(cast("Mapping[str, object]", c))
      for c in cast("Sequence[object]", children)
    )
  )


def _extract_package_name(record: Mapping[str, object], cache: dict[str, str | None]) -> str | None:
  package_id = record.get("package_id")
  if isinstance(package_id, str) and package_id:
    if "#" in package_id:
      prefix, fragment = package_id.rsplit("#", 1)
      if "@" in fragment:
        return fragment.split("@", 1)[0].strip() or None
      if tail := prefix.rstrip("/").rsplit("/", 1)[-1].strip():
        return tail
    else:
      return package_id.split(" ", 1)[0].strip() or None
  m_path = record.get("manifest_path")
  if isinstance(m_path, str) and m_path:
    if m_path not in cache:
      cache[m_path] = _read_toml_field(Path(m_path), "package", "name")
    return cache[m_path]
  return None


def _read_toml_field(path: Path, table: str, key: str) -> str | None:
  if not path.is_file():
    return None
  with contextlib.suppress(OSError, ValueError):
    section = load_toml_object(path.read_text(encoding="utf-8")).get(table)
    if isinstance(section, Mapping) and isinstance(
      cast("Mapping[str, object]", section).get(key), str
    ):
      return str(cast("Mapping[str, object]", section)[key]).strip() or None
  return None
