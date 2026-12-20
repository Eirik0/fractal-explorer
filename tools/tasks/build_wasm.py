"""Repo-agnostic dual-target WebAssembly builder (shared-memory threaded + single-threaded)."""

import argparse
import concurrent.futures
import dataclasses
import os
import shutil
import subprocess
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import Literal, Protocol, TextIO, cast

from tools.ci import decoders, git_cli
from tools.ci.config import REPO_ROOT


WasmMode = Literal["threaded", "single"]
WasmProfile = Literal["release", "release-symbols", "dev"]

WASM_TARGET_TRIPLE = "wasm32-unknown-unknown"
WASM_PAGE_BYTES = 65_536
WASM_MAX_ADDRESS_SPACE_BYTES = 4_294_967_296
WASM_STACK_ALIGNMENT = 16
WASM_HEADER_V1 = b"\x00asm\x01\x00\x00\x00"
WASM_SECTION_IMPORT = 2
WASM_SECTION_EXPORT = 7
WASM_IMPORT_KIND_FUNC = 0x00
WASM_IMPORT_KIND_TABLE = 0x01
WASM_IMPORT_KIND_MEMORY = 0x02
WASM_IMPORT_KIND_GLOBAL = 0x03
WASM_GLOBAL_TYPE_BYTES = 2
WASM_LIMITS_HAS_MAX_BIT = 0x01
WASM_LIMITS_UNSHARED_BOUNDED = 0x01
WASM_LIMITS_SHARED_BOUNDED = 0x03
LEB128_CONTINUATION_BIT = 0x80
LEB128_VALUE_MASK = 0x7F
LEB128_SHIFT_BITS = 7
LEB128_MAX_BYTES_U32 = 5
BUILD_TIMEOUT_SECONDS = 900.0
SCRUBBED_CARGO_ENV_KEYS: frozenset[str] = frozenset({"RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"})
ENV_MEMORY_IMPORT: tuple[str, str] = ("env", "memory")
SINGLE_CLOCK_IMPORT: tuple[str, str] = ("env", "nowMicros")
USAGE = (
  "Usage: python -m tools.tasks.build_wasm "
  "[--profile <release|release-symbols|dev>] "
  "[--mode <all|threaded|single>] "
  "[--stage-dir <path>]"
)

PROFILE_OUT_SUBDIR: dict[WasmProfile, str] = {
  "dev": "debug",
  "release": "release",
  "release-symbols": "release-symbols",
}

THREADED_TLS_EXPORTS: tuple[str, ...] = (
  "__wasm_init_tls",
  "__tls_size",
  "__tls_align",
  "__tls_base",
  "__stack_pointer",
)


@dataclasses.dataclass(frozen=True)
class WasmBuildConfig:
  """Validated `[wasm]` build configuration loaded from `project.toml`."""

  package: str
  artifact_name: str
  threaded_target_dir: str
  single_target_dir: str
  initial_memory_bytes: int
  max_memory_bytes: int
  stack_size_bytes: int


@dataclasses.dataclass(frozen=True)
class WasmBuildSpec:
  """Parameters for a single `cargo build --target wasm32-unknown-unknown` invocation."""

  config: WasmBuildConfig
  nightly_toolchain: str
  mode: WasmMode
  profile: WasmProfile


class CargoRunner(Protocol):
  """Subprocess boundary callable executing a resolved Cargo command."""

  def __call__(self, argv: Sequence[str], cwd: Path) -> int: ...


class _CliArgs(argparse.Namespace):
  profile: str = "release"
  mode: str = "all"
  stage_dir: str | None = None
  help: bool = False


def main() -> None:
  """CLI entrypoint for `python -m tools.tasks.build_wasm`."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path = REPO_ROOT,
  runner: CargoRunner | None = None,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Parse CLI arguments, compile requested `.wasm` targets, and return `0`, `1`, or `2`."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  parsed = _parse_args(sys.argv[1:] if argv is None else argv, stderr)
  if parsed is None:
    return 2

  profile, modes, stage_dir = parsed
  try:
    built = build_wasm_artifacts(
      repo_root,
      profile=profile,
      modes=modes,
      stage_dir=stage_dir,
      runner=runner,
    )
  except (
    FileNotFoundError,
    OSError,
    RuntimeError,
    TypeError,
    ValueError,
    subprocess.TimeoutExpired,
  ) as err:
    stderr.write(f"build-wasm error: {err}\n")
    return 1

  for mode, artifact_path in built.items():
    rel = (
      artifact_path.relative_to(repo_root).as_posix()
      if artifact_path.is_relative_to(repo_root)
      else artifact_path.as_posix()
    )
    stdout.write(f"build-wasm ({mode}, {profile}): {rel}\n")
  return 0


def build_wasm_artifacts(
  repo_root: Path = REPO_ROOT,
  *,
  profile: WasmProfile = "release",
  modes: Sequence[WasmMode] = ("threaded", "single"),
  stage_dir: Path | None = None,
  runner: CargoRunner | None = None,
) -> dict[WasmMode, Path]:
  """Compile isolated threaded and/or single-threaded `.wasm` artifacts and verify magic headers."""
  wasm_cfg = load_wasm_build_config(repo_root / "project.toml")
  nightly = load_nightly_toolchain(repo_root / ".github" / "ci.toml")
  cargo_exe = "cargo" if runner is not None else git_cli.resolve_executable("cargo")
  active_runner = _default_cargo_runner if runner is None else runner

  resolved_stage = (
    (stage_dir if stage_dir.is_absolute() else (repo_root / stage_dir))
    if stage_dir is not None
    else None
  )
  if resolved_stage is not None:
    resolved_stage.mkdir(parents=True, exist_ok=True)

  specs = tuple(
    WasmBuildSpec(
      config=wasm_cfg,
      nightly_toolchain=nightly,
      mode=mode,
      profile=profile,
    )
    for mode in modes
  )
  built_artifacts: dict[WasmMode, Path] = {}
  if len(specs) > 1:
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(specs)) as pool:
      future_map: dict[concurrent.futures.Future[Path], WasmMode] = {
        pool.submit(_run_single_build, repo_root, cargo_exe, spec, active_runner): spec.mode
        for spec in specs
      }
      for fut in concurrent.futures.as_completed(future_map):
        built_artifacts[future_map[fut]] = fut.result()
  else:
    for spec in specs:
      built_artifacts[spec.mode] = _run_single_build(repo_root, cargo_exe, spec, active_runner)

  outputs: dict[WasmMode, Path] = {}
  for mode in modes:
    artifact = built_artifacts[mode]
    if resolved_stage is not None:
      staged = resolved_stage / f"{wasm_cfg.artifact_name}_{mode}.wasm"
      shutil.copy2(artifact, staged)
      outputs[mode] = staged
    else:
      outputs[mode] = artifact
  return outputs


def load_wasm_build_config(project_toml_path: Path) -> WasmBuildConfig:
  """Read and validate the declarative `[wasm]` table from `project.toml`."""
  if not project_toml_path.is_file():
    msg = f"Missing project manifest '{project_toml_path}'"
    raise FileNotFoundError(msg)
  doc = decoders.load_toml_object(project_toml_path.read_text(encoding="utf-8"))
  raw_wasm = doc.get("wasm")
  if not isinstance(raw_wasm, Mapping):
    msg = f"Missing [wasm] table in '{project_toml_path}'"
    raise TypeError(msg)
  table = cast("Mapping[str, object]", raw_wasm)

  package = _require_str(table, "package")
  artifact_name = _require_str(table, "artifact_name")
  threaded_dir = _require_str(table, "threaded_target_dir")
  single_dir = _require_str(table, "single_target_dir")
  if threaded_dir == single_dir:
    msg = "threaded_target_dir and single_target_dir must be isolated directories"
    raise ValueError(msg)

  initial_mem = _require_int(table, "initial_memory_bytes")
  max_mem = _require_int(table, "max_memory_bytes")
  stack_bytes = _require_int(table, "stack_size_bytes")
  _validate_memory_bounds(initial_mem, max_mem, stack_bytes)

  return WasmBuildConfig(
    package=package,
    artifact_name=artifact_name,
    threaded_target_dir=threaded_dir,
    single_target_dir=single_dir,
    initial_memory_bytes=initial_mem,
    max_memory_bytes=max_mem,
    stack_size_bytes=stack_bytes,
  )


def load_nightly_toolchain(ci_toml_path: Path) -> str:
  """Read `RUST_NIGHTLY_TOOLCHAIN` from `.github/ci.toml`."""
  if not ci_toml_path.is_file():
    msg = f"Missing CI manifest '{ci_toml_path}'"
    raise FileNotFoundError(msg)
  doc = decoders.load_toml_object(ci_toml_path.read_text(encoding="utf-8"))
  raw_env = doc.get("env")
  if not isinstance(raw_env, Mapping):
    msg = f"Missing [env] table in '{ci_toml_path}'"
    raise TypeError(msg)
  pin = _require_str(cast("Mapping[str, object]", raw_env), "RUST_NIGHTLY_TOOLCHAIN")
  if not pin.startswith("nightly-"):
    msg = f"RUST_NIGHTLY_TOOLCHAIN must start with 'nightly-', got '{pin}'"
    raise ValueError(msg)
  return pin


def build_cargo_command(cargo_exe: str, spec: WasmBuildSpec) -> tuple[str, ...]:
  """Construct the target-scoped `cargo +<nightly> build -Z build-std` argv for `spec`."""
  target_dir = (
    spec.config.threaded_target_dir if spec.mode == "threaded" else spec.config.single_target_dir
  )
  profile_args: tuple[str, ...] = (
    ("--release",)
    if spec.profile == "release"
    else (("--profile", "release-symbols") if spec.profile == "release-symbols" else ())
  )
  return (
    cargo_exe,
    f"+{spec.nightly_toolchain}",
    "build",
    "--locked",
    "-Z",
    "build-std=std,panic_abort",
    "--target",
    WASM_TARGET_TRIPLE,
    "--target-dir",
    target_dir,
    "--config",
    _rustflags_config_arg(spec.config, spec.mode),
    "-p",
    spec.config.package,
    *profile_args,
  )


def _parse_args(
  argv: Sequence[str],
  stderr: TextIO,
) -> tuple[WasmProfile, tuple[WasmMode, ...], Path | None] | None:
  parser = argparse.ArgumentParser(prog="python -m tools.tasks.build_wasm", add_help=False)
  parser.add_argument("--profile", default="release")
  parser.add_argument("--mode", default="all")
  parser.add_argument("--stage-dir", default=None)
  parser.add_argument("-h", "--help", action="store_true")

  ns = _CliArgs()
  try:
    known, extras = parser.parse_known_args(list(argv), namespace=ns)
  except SystemExit:
    stderr.write(f"{USAGE}\n")
    return None

  if known.help or extras:
    stderr.write(f"{USAGE}\n")
    return None

  if known.profile not in {"release", "release-symbols", "dev"}:
    stderr.write(f"{USAGE}\n")
    return None
  profile = cast("WasmProfile", known.profile)

  modes: tuple[WasmMode, ...]
  if known.mode == "all":
    modes = ("threaded", "single")
  elif known.mode == "threaded":
    modes = ("threaded",)
  elif known.mode == "single":
    modes = ("single",)
  else:
    stderr.write(f"{USAGE}\n")
    return None

  stage_path = Path(known.stage_dir) if known.stage_dir else None
  return profile, modes, stage_path


def _run_single_build(
  repo_root: Path,
  cargo_exe: str,
  spec: WasmBuildSpec,
  runner: CargoRunner,
) -> Path:
  cmd = build_cargo_command(cargo_exe, spec)
  code = runner(cmd, repo_root)
  if code != 0:
    msg = f"cargo build ({spec.mode}, {spec.profile}) failed with exit code {code}"
    raise RuntimeError(msg)

  target_dir = (
    spec.config.threaded_target_dir if spec.mode == "threaded" else spec.config.single_target_dir
  )
  out_subdir = PROFILE_OUT_SUBDIR[spec.profile]
  artifact = (
    repo_root / target_dir / WASM_TARGET_TRIPLE / out_subdir / f"{spec.config.artifact_name}.wasm"
  )
  _verify_wasm_binary(artifact, spec.mode)
  return artifact


def _default_cargo_runner(argv: Sequence[str], cwd: Path) -> int:
  clean_env = {
    key: value for key, value in os.environ.items() if key not in SCRUBBED_CARGO_ENV_KEYS
  }
  proc = subprocess.run(
    list(argv),
    cwd=cwd,
    env=clean_env,
    check=False,
    timeout=BUILD_TIMEOUT_SECONDS,
  )
  return proc.returncode


@dataclasses.dataclass(frozen=True)
class _WasmAbiSummary:
  memory_imports: dict[tuple[str, str], int]
  func_imports: set[tuple[str, str]]
  exports: set[str]


def _verify_wasm_binary(artifact: Path, mode: WasmMode) -> None:
  if not artifact.is_file():
    msg = f"Expected WebAssembly artifact '{artifact}' was not produced"
    raise FileNotFoundError(msg)
  summary = _scan_wasm_abi_sections(artifact.read_bytes(), artifact)
  memory_flags = summary.memory_imports.get(ENV_MEMORY_IMPORT)
  expected_flags = (
    WASM_LIMITS_SHARED_BOUNDED if mode == "threaded" else WASM_LIMITS_UNSHARED_BOUNDED
  )
  if memory_flags != expected_flags:
    msg = (
      f"Artifact '{artifact}' ({mode}) expected env.memory limits flags "
      f"0x{expected_flags:02x}, got {memory_flags!r}"
    )
    raise ValueError(msg)

  has_clock = SINGLE_CLOCK_IMPORT in summary.func_imports
  if mode == "threaded" and has_clock:
    msg = f"Threaded artifact '{artifact}' must not import env.nowMicros"
    raise ValueError(msg)
  if mode == "single" and not has_clock:
    msg = f"Single-threaded artifact '{artifact}' is missing required env.nowMicros import"
    raise ValueError(msg)

  if mode == "threaded":
    missing_tls = [sym for sym in THREADED_TLS_EXPORTS if sym not in summary.exports]
    if missing_tls:
      msg = f"Threaded artifact '{artifact}' is missing required TLS exports: {missing_tls}"
      raise ValueError(msg)
  else:
    leaked_tls = [sym for sym in THREADED_TLS_EXPORTS if sym in summary.exports]
    if leaked_tls:
      msg = f"Single-threaded artifact '{artifact}' leaked threaded TLS exports: {leaked_tls}"
      raise ValueError(msg)


def _scan_wasm_abi_sections(data: bytes, artifact: Path) -> _WasmAbiSummary:
  if not data.startswith(WASM_HEADER_V1):
    msg = f"Artifact '{artifact}' does not start with WebAssembly v1 header"
    raise ValueError(msg)

  memory_imports: dict[tuple[str, str], int] = {}
  func_imports: set[tuple[str, str]] = set()
  exports: set[str] = set()

  pos = len(WASM_HEADER_V1)
  while pos < len(data):
    section_id = data[pos]
    section_len, payload_start = _read_leb128_u32(data, pos + 1)
    section_end = payload_start + section_len
    if section_end > len(data):
      msg = f"Truncated WebAssembly section {section_id} in '{artifact}'"
      raise ValueError(msg)
    payload = data[payload_start:section_end]
    if section_id == WASM_SECTION_IMPORT:
      sec_memories, sec_functions = _parse_import_section(payload)
      memory_imports.update(sec_memories)
      func_imports.update(sec_functions)
    elif section_id == WASM_SECTION_EXPORT:
      exports.update(_parse_export_section(payload))
    pos = section_end

  return _WasmAbiSummary(
    memory_imports=memory_imports,
    func_imports=func_imports,
    exports=exports,
  )


def _parse_import_section(
  payload: bytes,
) -> tuple[dict[tuple[str, str], int], set[tuple[str, str]]]:
  memory_imports: dict[tuple[str, str], int] = {}
  func_imports: set[tuple[str, str]] = set()
  count, pos = _read_leb128_u32(payload, 0)
  for _ in range(count):
    module_name, pos = _read_wasm_name(payload, pos)
    field_name, pos = _read_wasm_name(payload, pos)
    kind, flags, pos = _read_import_descriptor(payload, pos)
    if kind == WASM_IMPORT_KIND_MEMORY:
      memory_imports[(module_name, field_name)] = flags
    elif kind == WASM_IMPORT_KIND_FUNC:
      func_imports.add((module_name, field_name))
  if pos != len(payload):
    msg = "Trailing bytes in WebAssembly Import section"
    raise ValueError(msg)
  return memory_imports, func_imports


def _parse_export_section(payload: bytes) -> set[str]:
  exports: set[str] = set()
  count, pos = _read_leb128_u32(payload, 0)
  for _ in range(count):
    export_name, pos = _read_wasm_name(payload, pos)
    if pos >= len(payload):
      msg = "Truncated WebAssembly export descriptor"
      raise ValueError(msg)
    _, pos = _read_leb128_u32(payload, pos + 1)
    exports.add(export_name)
  if pos != len(payload):
    msg = "Trailing bytes in WebAssembly Export section"
    raise ValueError(msg)
  return exports


def _read_import_descriptor(payload: bytes, pos: int) -> tuple[int, int, int]:
  if pos >= len(payload):
    msg = "Truncated WebAssembly import descriptor"
    raise ValueError(msg)
  kind = payload[pos]
  pos += 1
  if kind == WASM_IMPORT_KIND_FUNC:
    _, pos = _read_leb128_u32(payload, pos)
    return kind, 0, pos
  if kind == WASM_IMPORT_KIND_MEMORY:
    flags, pos = _skip_wasm_limits(payload, pos)
    return kind, flags, pos
  if kind == WASM_IMPORT_KIND_TABLE:
    if pos >= len(payload):
      msg = "Truncated WebAssembly table import"
      raise ValueError(msg)
    _, pos = _skip_wasm_limits(payload, pos + 1)
    return kind, 0, pos
  if kind == WASM_IMPORT_KIND_GLOBAL:
    next_pos = pos + WASM_GLOBAL_TYPE_BYTES
    if next_pos > len(payload):
      msg = "Truncated WebAssembly global import"
      raise ValueError(msg)
    return kind, 0, next_pos
  msg = f"Unsupported WebAssembly import descriptor kind {kind}"
  raise ValueError(msg)


def _skip_wasm_limits(payload: bytes, pos: int) -> tuple[int, int]:
  flags, pos = _read_leb128_u32(payload, pos)
  _, pos = _read_leb128_u32(payload, pos)
  if (flags & WASM_LIMITS_HAS_MAX_BIT) != 0:
    _, pos = _read_leb128_u32(payload, pos)
  return flags, pos


def _read_wasm_name(data: bytes, pos: int) -> tuple[str, int]:
  length, pos = _read_leb128_u32(data, pos)
  end = pos + length
  if end > len(data):
    msg = "Truncated WebAssembly UTF-8 name"
    raise ValueError(msg)
  return data[pos:end].decode("utf-8"), end


def _read_leb128_u32(data: bytes, pos: int) -> tuple[int, int]:
  result = 0
  shift = 0
  for _ in range(LEB128_MAX_BYTES_U32):
    if pos >= len(data):
      msg = "Truncated WebAssembly LEB128 integer"
      raise ValueError(msg)
    byte = data[pos]
    pos += 1
    result |= (byte & LEB128_VALUE_MASK) << shift
    if (byte & LEB128_CONTINUATION_BIT) == 0:
      return result, pos
    shift += LEB128_SHIFT_BITS
  msg = "Overlong WebAssembly u32 LEB128 integer"
  raise ValueError(msg)


def _rustflags_config_arg(config: WasmBuildConfig, mode: WasmMode) -> str:
  features = (
    "+atomics,+bulk-memory,+mutable-globals,+simd128"
    if mode == "threaded"
    else "+bulk-memory,+mutable-globals,+simd128"
  )
  flags: list[str] = [
    "-D",
    "warnings",
    "-C",
    f"target-feature={features}",
  ]
  if mode == "threaded":
    flags.extend(["-C", "link-arg=--shared-memory"])
  flags.extend(
    [
      "-C",
      "link-arg=--import-memory",
      "-C",
      f"link-arg=--initial-memory={config.initial_memory_bytes}",
      "-C",
      f"link-arg=--max-memory={config.max_memory_bytes}",
    ]
  )
  if mode == "threaded":
    for symbol in THREADED_TLS_EXPORTS:
      flags.extend(["-C", f"link-arg=--export={symbol}"])
  flags.extend(["-C", f"link-arg=-zstack-size={config.stack_size_bytes}"])

  serialized = ",".join(f"'{item}'" for item in flags)
  return f"target.{WASM_TARGET_TRIPLE}.rustflags=[{serialized}]"


def _validate_memory_bounds(initial_mem: int, max_mem: int, stack_bytes: int) -> None:
  if initial_mem <= 0 or initial_mem % WASM_PAGE_BYTES != 0:
    msg = f"initial_memory_bytes ({initial_mem}) must be a positive multiple of {WASM_PAGE_BYTES}"
    raise ValueError(msg)
  if (
    max_mem < initial_mem
    or max_mem > WASM_MAX_ADDRESS_SPACE_BYTES
    or max_mem % WASM_PAGE_BYTES != 0
  ):
    msg = (
      f"max_memory_bytes ({max_mem}) must be a multiple of {WASM_PAGE_BYTES} "
      f"within {initial_mem}..={WASM_MAX_ADDRESS_SPACE_BYTES}"
    )
    raise ValueError(msg)
  if stack_bytes <= 0 or stack_bytes % WASM_STACK_ALIGNMENT != 0 or stack_bytes >= initial_mem:
    msg = (
      f"stack_size_bytes ({stack_bytes}) must be a positive multiple of {WASM_STACK_ALIGNMENT} "
      f"strictly less than initial_memory_bytes ({initial_mem})"
    )
    raise ValueError(msg)


def _require_str(table: Mapping[str, object], key: str) -> str:
  raw = table.get(key)
  if not isinstance(raw, str) or not raw.strip():
    msg = f"Expected non-empty string for '{key}'"
    raise ValueError(msg)
  return raw.strip()


def _require_int(table: Mapping[str, object], key: str) -> int:
  raw = table.get(key)
  if isinstance(raw, bool) or not isinstance(raw, int):
    msg = f"Expected integer for '{key}'"
    raise TypeError(msg)
  return raw


if __name__ == "__main__":
  main()
