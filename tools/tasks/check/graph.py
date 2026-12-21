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
from tools.ci.config import CiConfig, JobSpec
from tools.ci.decoders import load_json_object, load_toml_object
from tools.tasks.check.cache import hash_tokens


TARSKI_MANIFEST_REL = "tools/tarski/Cargo.toml"
TARSKI_PREBUILT_PREFIX = "./tools/tarski/target/debug/tarski "
VSIX_BUILD_INFO_REL = "target/vscode-tarski/tsconfig.build.tsbuildinfo"
VSIX_ENTRY_REL = "target/vscode-tarski/dist/extension.js"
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
  ci_cmd = "uv run --locked python -m tools.ci.generator --check"
  nodes = [
    NodeSpec("check-ci", (ci_cmd,), dict(config.env), ci_in),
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
  ext_tok = _hash_external_tarski_override(tarski_bin, resolve_cargo_tarski_path(repo_root))
  tarski_extra = (ext_tok,) if ext_tok else ()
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
      rec = load_json_object(line)
      msg = rec.get("message")
      if rec.get("reason") == "compiler-message" and isinstance(msg, dict):
        msg_map = cast("dict[str, object]", msg)
        if (
          msg_map.get("level") in {"error", "warning"}
          and isinstance(msg_map.get("rendered"), str)
          and (txt := str(msg_map["rendered"]).rstrip())
        ):
          rendered.append(txt)
        if _has_machine_applicable(msg_map) and (pkg := _extract_pkg_name(rec, manifest_cache)):
          packages.add(pkg)
  return tuple(sorted(packages)), tuple(rendered)


def scope_clippy_features_for_package(feats: Sequence[str], pkg: str) -> tuple[str, ...]:
  """Filter workspace `--features` flags to unqualified features and `<pkg>/<feat>` entries."""
  raw_specs: list[str] = []
  idx = 0
  while idx < len(feats):
    tok = feats[idx]
    if tok == "--features" and idx + 1 < len(feats):
      raw_specs.append(feats[idx + 1])
      idx += 2
    elif tok.startswith("--features="):
      raw_specs.append(tok.removeprefix("--features="))
      idx += 1
    else:
      idx += 1

  kept = [
    item
    for spec in raw_specs
    for item in spec.replace(",", " ").split()
    if "/" not in item or item.split("/", 1)[0] == pkg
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
  ext_tarski_tok: str | None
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
  ext_tarski_tok = _hash_external_tarski_override(tarski_bin, cargo_tarski)
  file_digest = hash_tokens(all_files)
  ui_dir = _read_toml_field(repo_root / "project.toml", "project", "ui_bundle_dir")
  has_vsix = (repo_root / "tools/vscode-tarski/package.json").is_file()
  has_vsix_build_info = (repo_root / "tools/vscode-tarski/tsconfig.build.json").is_file()
  vsix_archive = _resolve_vsix_archive_output(repo_root) if has_vsix else None
  return _CheckBuildInfo(
    all_files=all_files,
    cargo_tarski=cargo_tarski,
    tarski_str=tarski_str,
    ext_tarski_tok=ext_tarski_tok,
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
  nid = "check-embed" if job.id == "build-release" else job.id
  cmds = _adapt_commands(job.run, nid, info.tarski_str)
  inputs = (
    tuple(
      sorted(
        set(base_inputs) | set(detect.match_files(config.always_trigger_paths, info.all_files))
      )
    )
    if nid == "check-tests-python"
    else base_inputs
  )
  is_vsix = nid == "check-tests-vsix"
  outs = [info.cargo_tarski] if job.produces_tool == "tarski" else []
  if nid == "check-types-ts" and info.has_vsix:
    outs.append(repo_root / VSIX_ENTRY_REL)
    if info.has_vsix_build_info:
      outs.append(repo_root / VSIX_BUILD_INFO_REL)
  if is_vsix and info.vsix_archive is not None:
    outs.append(info.vsix_archive)
  if nid == "check-embed" and info.ui_dir:
    outs.append(repo_root / info.ui_dir / "index.html")
  extra_tokens, always = _node_extra_tokens(nid, repo_root, info.file_digest, info.dir_digest)
  if info.ext_tarski_tok and "tarski" in job.tool_deps:
    extra_tokens = (*extra_tokens, info.ext_tarski_tok)
  return NodeSpec(
    id=nid,
    commands=cmds,
    env={**config.env, **job.env},
    input_files=inputs,
    needs=job.needs,
    expected_outputs=tuple(outs),
    require_vsix_archive=is_vsix and info.has_vsix and info.vsix_archive is None,
    extra_tokens=extra_tokens,
    always_run=always,
    skip_vsix_tsc_if_built=is_vsix and "check-types-ts" in job.needs,
  )


def _adapt_commands(run: Sequence[str], nid: str, tarski_str: str) -> tuple[str, ...]:
  cmds: list[str] = []
  for cmd in run:
    if nid == "check-embed" and cmd.startswith("cargo build ") and " --release " in cmd:
      continue
    cur = (
      f"{tarski_str} {cmd.removeprefix(TARSKI_PREBUILT_PREFIX)}"
      if cmd.startswith(TARSKI_PREBUILT_PREFIX)
      else cmd
    )
    if nid == "check-deny" and " --offline " not in cur:
      cur = cur.replace(" check", " --offline check", 1)
    cmds.append(cur)
  return tuple(cmds)


def _node_extra_tokens(
  nid: str,
  repo_root: Path,
  file_digest: str,
  dir_digest: str,
) -> tuple[tuple[str, ...], bool]:
  if nid == "check-architecture":
    return (f"dir={dir_digest}",), False
  if nid == "check-tests-python":
    return (f"files={file_digest}",), False
  if nid != "check-thresholds":
    return (), False
  gh = os.environ.get("GITHUB_BASE_REF", "").strip()
  base = f"origin/{gh}" if gh else "origin/main"
  rev_res = git_cli.run_git(repo_root, "rev-parse", "--end-of-options", base, "HEAD")
  s_res = git_cli.run_git(repo_root, "status", "--porcelain=v1", "-z")
  if rev_res.returncode != 0 or s_res.returncode != 0:
    return (), True
  git_dig = hash_tokens((base, rev_res.stdout.strip(), s_res.stdout))
  return (f"git={git_dig}",), False


def _hash_external_tarski_override(tarski_bin: Path, cargo_tarski: Path) -> str | None:
  if tarski_bin == cargo_tarski or not tarski_bin.is_file():
    return None
  with contextlib.suppress(OSError):
    return f"tarski_bin={hashlib.sha256(tarski_bin.read_bytes()).hexdigest()}"
  return None


def _resolve_vsix_archive_output(repo_root: Path) -> Path | None:
  pkg_path = repo_root / "tools/vscode-tarski/package.json"
  if not pkg_path.is_file():
    return None
  with contextlib.suppress(OSError, TypeError, ValueError):
    raw = load_json_object(pkg_path.read_text(encoding="utf-8"))
    name, ver = raw.get("name"), raw.get("version")
    if isinstance(name, str) and name.strip() and isinstance(ver, str) and ver.strip():
      return repo_root / "target/vscode-tarski" / f"{name.strip()}-{ver.strip()}.vsix"
  return None


def _make_generator_fixers(
  config: CiConfig,
  repo_root: Path,
  all_files: tuple[str, ...],
  in_full: Mapping[str, tuple[str, ...]],
  tarski_cfg: tuple[str, tuple[str, ...]],
) -> tuple[NodeSpec, ...]:
  tarski_str, tarski_extra = tarski_cfg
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
  ci_cmd = "uv run --locked python -m tools.ci.generator"
  out.append(NodeSpec("fix-ci", (ci_cmd,), dict(config.env), ci_in))
  return tuple(out)


def _resolve_ci_generator_inputs(config: CiConfig, all_files: tuple[str, ...]) -> tuple[str, ...]:
  ci_tools = config.targets["ci-tools"].paths if "ci-tools" in config.targets else ("tools/ci/**",)
  ci_pats = (
    *ci_tools,
    *config.always_trigger_paths,
    ".github/workflows/**",
    "pyproject.toml",
    "uv.lock",
  )
  return tuple(sorted(set(detect.match_files(ci_pats, all_files))))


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
      NodeSpec(fid, (cmd,), {**config.env, **jobs[cid].env}, in_no_tool[cid])
      for fid, cid, cmd in lint_specs
      if cid in jobs
    ),
    *rust_clippy,
  )
  fmt_specs = (
    ("fix-format-oxfmt", "check-format-oxfmt", "npx oxfmt . --write"),
    ("fix-format-python", "check-format-python", "uv run --locked ruff format ."),
    ("fix-format-toml", "check-format-toml", "uv run --locked tombi format"),
  )
  s4 = [
    NodeSpec(fid, (cmd,), {**config.env, **jobs[cid].env}, in_no_tool[cid])
    for fid, cid, cmd in fmt_specs
    if cid in jobs
  ]
  if (rust_fmt := jobs.get("check-format-rust")) is not None:
    pin = config.env.get("RUST_NIGHTLY_TOOLCHAIN", "")
    tc = f"+{pin} " if pin else ""
    cfg_in = set(detect.match_files(rust_fmt.paths, all_files))
    pairs = (
      ("fix-format-rust-s1", "check-lint-rust", ""),
      ("fix-format-rust-s0", "check-tarski", f" --manifest-path {TARSKI_MANIFEST_REL}"),
    )
    for fid, cid, suf in pairs:
      if cid in jobs:
        rs_matched = detect.match_files(("**/*.rs", "**/Cargo.toml"), in_no_tool[cid])
        s4.append(
          NodeSpec(
            fid,
            (f"cargo {tc}fmt{suf}",),
            dict(config.env),
            tuple(sorted(cfg_in | set(rs_matched))),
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
    tokens = shlex.split(s1.run[0], posix=True) if s1.run else []
    feats = tuple(
      item
      for i, tok in enumerate(tokens)
      for item in (
        (tok, tokens[i + 1])
        if tok == "--features" and i + 1 < len(tokens)
        else ((tok,) if tok.startswith("--features=") else ())
      )
    )
    env1 = {**config.env, **s1.env}
    out.append(
      NodeSpec(
        "fix-lint-rust-s1",
        (f"clippy-s1 {' '.join(feats)}",),
        env1,
        in_full[s1.id],
        clippy_fix=(None, feats),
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
        clippy_fix=(TARSKI_MANIFEST_REL, ()),
      )
    )
  return tuple(out)


def _has_machine_applicable(msg_map: Mapping[str, object]) -> bool:
  spans = msg_map.get("spans")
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
  children = msg_map.get("children")
  return (
    isinstance(children, Sequence)
    and not isinstance(children, (str, bytes))
    and any(
      isinstance(c, Mapping) and _has_machine_applicable(cast("Mapping[str, object]", c))
      for c in cast("Sequence[object]", children)
    )
  )


def _extract_pkg_name(record: Mapping[str, object], cache: dict[str, str | None]) -> str | None:
  pkg_id = record.get("package_id")
  if isinstance(pkg_id, str) and pkg_id:
    if "#" in pkg_id:
      prefix, frag = pkg_id.rsplit("#", 1)
      if "@" in frag:
        return frag.split("@", 1)[0].strip() or None
      if tail := prefix.rstrip("/").rsplit("/", 1)[-1].strip():
        return tail
    else:
      return pkg_id.split(" ", 1)[0].strip() or None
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
    sec = load_toml_object(path.read_text(encoding="utf-8")).get(table)
    if isinstance(sec, Mapping) and isinstance(cast("Mapping[str, object]", sec).get(key), str):
      return str(cast("Mapping[str, object]", sec)[key]).strip() or None
  return None
