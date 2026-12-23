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
WASM_IMPORT_KIND_FUNCTION = 0x00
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
  error_stream: TextIO | None = None,
) -> int:
  """Parse CLI arguments, compile requested `.wasm` targets, and return `0`, `1`, or `2`."""
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if error_stream is None else error_stream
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
  ) as error:
    stderr.write(f"build-wasm error: {error}\n")
    return 1

  for mode, artifact_path in built.items():
    relative_path = (
      artifact_path.relative_to(repo_root).as_posix()
      if artifact_path.is_relative_to(repo_root)
      else artifact_path.as_posix()
    )
    stdout.write(f"build-wasm ({mode}, {profile}): {relative_path}\n")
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
  wasm_config = load_wasm_build_config(repo_root / "project.toml")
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
      config=wasm_config,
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
      for future in concurrent.futures.as_completed(future_map):
        built_artifacts[future_map[future]] = future.result()
  else:
    for spec in specs:
      built_artifacts[spec.mode] = _run_single_build(repo_root, cargo_exe, spec, active_runner)

  outputs: dict[WasmMode, Path] = {}
  for mode in modes:
    artifact = built_artifacts[mode]
    if resolved_stage is not None:
      staged = resolved_stage / f"{wasm_config.artifact_name}_{mode}.wasm"
      shutil.copy2(artifact, staged)
      outputs[mode] = staged
    else:
      outputs[mode] = artifact
  return outputs


def load_wasm_build_config(project_toml_path: Path) -> WasmBuildConfig:
  """Read and validate the declarative `[wasm]` table from `project.toml`."""
  if not project_toml_path.is_file():
    message = f"Missing project manifest '{project_toml_path}'"
    raise FileNotFoundError(message)
  document = decoders.load_toml_object(project_toml_path.read_text(encoding="utf-8"))
  raw_wasm = document.get("wasm")
  if not isinstance(raw_wasm, Mapping):
    message = f"Missing [wasm] table in '{project_toml_path}'"
    raise TypeError(message)
  table = cast("Mapping[str, object]", raw_wasm)

  package = _require_str(table, "package")
  artifact_name = _require_str(table, "artifact_name")
  threaded_dir = _require_str(table, "threaded_target_dir")
  single_dir = _require_str(table, "single_target_dir")
  if threaded_dir == single_dir:
    message = "threaded_target_dir and single_target_dir must be isolated directories"
    raise ValueError(message)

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
    message = f"Missing CI manifest '{ci_toml_path}'"
    raise FileNotFoundError(message)
  document = decoders.load_toml_object(ci_toml_path.read_text(encoding="utf-8"))
  raw_env = document.get("env")
  if not isinstance(raw_env, Mapping):
    message = f"Missing [env] table in '{ci_toml_path}'"
    raise TypeError(message)
  pin = _require_str(cast("Mapping[str, object]", raw_env), "RUST_NIGHTLY_TOOLCHAIN")
  if not pin.startswith("nightly-"):
    message = f"RUST_NIGHTLY_TOOLCHAIN must start with 'nightly-', got '{pin}'"
    raise ValueError(message)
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

  parsed_args = _CliArgs()
  try:
    known, extras = parser.parse_known_args(list(argv), namespace=parsed_args)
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
  command = build_cargo_command(cargo_exe, spec)
  code = runner(command, repo_root)
  if code != 0:
    message = f"cargo build ({spec.mode}, {spec.profile}) failed with exit code {code}"
    raise RuntimeError(message)

  target_dir = (
    spec.config.threaded_target_dir if spec.mode == "threaded" else spec.config.single_target_dir
  )
  out_subdir = PROFILE_OUT_SUBDIR[spec.profile]
  artifact = (
    repo_root / target_dir / WASM_TARGET_TRIPLE / out_subdir / f"{spec.config.artifact_name}.wasm"
  )
  _verify_wasm_binary(artifact, spec.config, spec.mode)
  return artifact


def _default_cargo_runner(argv: Sequence[str], cwd: Path) -> int:
  clean_env = {
    key: value for key, value in os.environ.items() if key not in SCRUBBED_CARGO_ENV_KEYS
  }
  process = subprocess.run(
    list(argv),
    cwd=cwd,
    env=clean_env,
    check=False,
    timeout=BUILD_TIMEOUT_SECONDS,
  )
  return process.returncode


@dataclasses.dataclass(frozen=True)
class _WasmMemoryLimits:
  flags: int
  initial_pages: int
  max_pages: int | None


@dataclasses.dataclass(frozen=True)
class _WasmAbiSummary:
  memory_imports: dict[tuple[str, str], _WasmMemoryLimits]
  function_imports: set[tuple[str, str]]
  exports: set[str]


def _verify_wasm_binary(artifact: Path, config: WasmBuildConfig, mode: WasmMode) -> None:
  if not artifact.is_file():
    message = f"Expected WebAssembly artifact '{artifact}' was not produced"
    raise FileNotFoundError(message)
  summary = _scan_wasm_abi_sections(artifact.read_bytes(), artifact)
  memory_limits = summary.memory_imports.get(ENV_MEMORY_IMPORT)
  expected_flags = (
    WASM_LIMITS_SHARED_BOUNDED if mode == "threaded" else WASM_LIMITS_UNSHARED_BOUNDED
  )
  if memory_limits is None or memory_limits.flags != expected_flags:
    actual_flags = None if memory_limits is None else memory_limits.flags
    message = (
      f"Artifact '{artifact}' ({mode}) expected env.memory limits flags "
      f"0x{expected_flags:02x}, got {actual_flags!r}"
    )
    raise ValueError(message)

  expected_initial_pages = config.initial_memory_bytes // WASM_PAGE_BYTES
  expected_max_pages = config.max_memory_bytes // WASM_PAGE_BYTES
  if (
    memory_limits.initial_pages != expected_initial_pages
    or memory_limits.max_pages != expected_max_pages
  ):
    message = (
      f"Artifact '{artifact}' ({mode}) expected env.memory page limits "
      f"({expected_initial_pages}, {expected_max_pages}), "
      f"got ({memory_limits.initial_pages}, {memory_limits.max_pages!r})"
    )
    raise ValueError(message)

  has_clock = SINGLE_CLOCK_IMPORT in summary.function_imports
  if mode == "threaded" and has_clock:
    message = f"Threaded artifact '{artifact}' must not import env.nowMicros"
    raise ValueError(message)
  if mode == "single" and not has_clock:
    message = f"Single-threaded artifact '{artifact}' is missing required env.nowMicros import"
    raise ValueError(message)

  if mode == "threaded":
    missing_tls = [symbol for symbol in THREADED_TLS_EXPORTS if symbol not in summary.exports]
    if missing_tls:
      message = f"Threaded artifact '{artifact}' is missing required TLS exports: {missing_tls}"
      raise ValueError(message)
  else:
    leaked_tls = [symbol for symbol in THREADED_TLS_EXPORTS if symbol in summary.exports]
    if leaked_tls:
      message = f"Single-threaded artifact '{artifact}' leaked threaded TLS exports: {leaked_tls}"
      raise ValueError(message)


def _scan_wasm_abi_sections(data: bytes, artifact: Path) -> _WasmAbiSummary:
  if not data.startswith(WASM_HEADER_V1):
    message = f"Artifact '{artifact}' does not start with WebAssembly v1 header"
    raise ValueError(message)

  memory_imports: dict[tuple[str, str], _WasmMemoryLimits] = {}
  function_imports: set[tuple[str, str]] = set()
  exports: set[str] = set()

  offset = len(WASM_HEADER_V1)
  while offset < len(data):
    section_id = data[offset]
    section_len, payload_start = _read_leb128_u32(data, offset + 1)
    section_end = payload_start + section_len
    if section_end > len(data):
      message = f"Truncated WebAssembly section {section_id} in '{artifact}'"
      raise ValueError(message)
    payload = data[payload_start:section_end]
    if section_id == WASM_SECTION_IMPORT:
      section_memories, section_functions = _parse_import_section(payload)
      memory_imports.update(section_memories)
      function_imports.update(section_functions)
    elif section_id == WASM_SECTION_EXPORT:
      exports.update(_parse_export_section(payload))
    offset = section_end

  return _WasmAbiSummary(
    memory_imports=memory_imports,
    function_imports=function_imports,
    exports=exports,
  )


def _parse_import_section(
  payload: bytes,
) -> tuple[dict[tuple[str, str], _WasmMemoryLimits], set[tuple[str, str]]]:
  memory_imports: dict[tuple[str, str], _WasmMemoryLimits] = {}
  function_imports: set[tuple[str, str]] = set()
  count, offset = _read_leb128_u32(payload, 0)
  for _ in range(count):
    module_name, offset = _read_wasm_name(payload, offset)
    field_name, offset = _read_wasm_name(payload, offset)
    descriptor, offset = _read_import_descriptor(payload, offset)
    if isinstance(descriptor, _WasmMemoryLimits):
      memory_imports[(module_name, field_name)] = descriptor
    elif descriptor == "function":
      function_imports.add((module_name, field_name))
  if offset != len(payload):
    message = "Trailing bytes in WebAssembly Import section"
    raise ValueError(message)
  return memory_imports, function_imports


def _parse_export_section(payload: bytes) -> set[str]:
  exports: set[str] = set()
  count, offset = _read_leb128_u32(payload, 0)
  for _ in range(count):
    export_name, offset = _read_wasm_name(payload, offset)
    if offset >= len(payload):
      message = "Truncated WebAssembly export descriptor"
      raise ValueError(message)
    _, offset = _read_leb128_u32(payload, offset + 1)
    exports.add(export_name)
  if offset != len(payload):
    message = "Trailing bytes in WebAssembly Export section"
    raise ValueError(message)
  return exports


def _read_import_descriptor(
  payload: bytes,
  offset: int,
) -> tuple[_WasmMemoryLimits | Literal["function"] | None, int]:
  if offset >= len(payload):
    message = "Truncated WebAssembly import descriptor"
    raise ValueError(message)
  kind = payload[offset]
  offset += 1
  if kind == WASM_IMPORT_KIND_FUNCTION:
    _, offset = _read_leb128_u32(payload, offset)
    return "function", offset
  if kind == WASM_IMPORT_KIND_MEMORY:
    limits, offset = _read_wasm_limits(payload, offset)
    return limits, offset
  if kind == WASM_IMPORT_KIND_TABLE:
    if offset >= len(payload):
      message = "Truncated WebAssembly table import"
      raise ValueError(message)
    _, offset = _read_wasm_limits(payload, offset + 1)
    return None, offset
  if kind == WASM_IMPORT_KIND_GLOBAL:
    next_offset = offset + WASM_GLOBAL_TYPE_BYTES
    if next_offset > len(payload):
      message = "Truncated WebAssembly global import"
      raise ValueError(message)
    return None, next_offset
  message = f"Unsupported WebAssembly import descriptor kind {kind}"
  raise ValueError(message)


def _read_wasm_limits(payload: bytes, offset: int) -> tuple[_WasmMemoryLimits, int]:
  flags, offset = _read_leb128_u32(payload, offset)
  initial_pages, offset = _read_leb128_u32(payload, offset)
  max_pages: int | None = None
  if (flags & WASM_LIMITS_HAS_MAX_BIT) != 0:
    max_pages, offset = _read_leb128_u32(payload, offset)
  return _WasmMemoryLimits(flags=flags, initial_pages=initial_pages, max_pages=max_pages), offset


def _read_wasm_name(data: bytes, offset: int) -> tuple[str, int]:
  length, offset = _read_leb128_u32(data, offset)
  end = offset + length
  if end > len(data):
    message = "Truncated WebAssembly UTF-8 name"
    raise ValueError(message)
  return data[offset:end].decode("utf-8"), end


def _read_leb128_u32(data: bytes, offset: int) -> tuple[int, int]:
  result = 0
  shift = 0
  for _ in range(LEB128_MAX_BYTES_U32):
    if offset >= len(data):
      message = "Truncated WebAssembly LEB128 integer"
      raise ValueError(message)
    byte = data[offset]
    offset += 1
    result |= (byte & LEB128_VALUE_MASK) << shift
    if (byte & LEB128_CONTINUATION_BIT) == 0:
      return result, offset
    shift += LEB128_SHIFT_BITS
  message = "Overlong WebAssembly u32 LEB128 integer"
  raise ValueError(message)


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


def _validate_memory_bounds(
  initial_memory_bytes: int,
  max_memory_bytes: int,
  stack_bytes: int,
) -> None:
  if initial_memory_bytes <= 0 or initial_memory_bytes % WASM_PAGE_BYTES != 0:
    message = (
      f"initial_memory_bytes ({initial_memory_bytes}) must be a positive multiple of "
      f"{WASM_PAGE_BYTES}"
    )
    raise ValueError(message)
  if (
    max_memory_bytes < initial_memory_bytes
    or max_memory_bytes > WASM_MAX_ADDRESS_SPACE_BYTES
    or max_memory_bytes % WASM_PAGE_BYTES != 0
  ):
    message = (
      f"max_memory_bytes ({max_memory_bytes}) must be a multiple of {WASM_PAGE_BYTES} "
      f"within {initial_memory_bytes}..={WASM_MAX_ADDRESS_SPACE_BYTES}"
    )
    raise ValueError(message)
  if (
    stack_bytes <= 0
    or stack_bytes % WASM_STACK_ALIGNMENT != 0
    or stack_bytes >= initial_memory_bytes
  ):
    message = (
      f"stack_size_bytes ({stack_bytes}) must be a positive multiple of {WASM_STACK_ALIGNMENT} "
      f"strictly less than initial_memory_bytes ({initial_memory_bytes})"
    )
    raise ValueError(message)


def _require_str(table: Mapping[str, object], key: str) -> str:
  raw = table.get(key)
  if not isinstance(raw, str) or not raw.strip():
    message = f"Expected non-empty string for '{key}'"
    raise ValueError(message)
  return raw.strip()


def _require_int(table: Mapping[str, object], key: str) -> int:
  raw = table.get(key)
  if isinstance(raw, bool) or not isinstance(raw, int):
    message = f"Expected integer for '{key}'"
    raise TypeError(message)
  return raw


if __name__ == "__main__":
  main()
