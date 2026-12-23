"""Unit tests for `tools.tasks.build_wasm` dual-target WebAssembly builder."""

import io
import subprocess
import threading
from collections.abc import Mapping, Sequence
from pathlib import Path

import pytest

from tools.tasks import build_wasm


SAMPLE_PROJECT_TOML = """
[wasm]
artifact_name = "compute_host"
initial_memory_bytes = 16777216
max_memory_bytes = 2147483648
package = "compute_host"
single_target_dir = "target/wasm-single"
stack_size_bytes = 1048576
threaded_target_dir = "target/wasm-threaded"
"""

SAMPLE_CI_TOML = """
[env]
RUST_NIGHTLY_TOOLCHAIN = "nightly-2026-12-03"
"""


def test_build_cargo_command_isolates_threaded_and_single_flags(tmp_path: Path) -> None:
  _write_fixture_repo(tmp_path)
  config = build_wasm.load_wasm_build_config(tmp_path / "project.toml")
  pin = build_wasm.load_nightly_toolchain(tmp_path / ".github" / "ci.toml")
  assert pin == "nightly-2026-12-03"

  threaded_command = build_wasm.build_cargo_command(
    "cargo",
    build_wasm.WasmBuildSpec(
      config=config,
      nightly_toolchain=pin,
      mode="threaded",
      profile="release-symbols",
    ),
  )
  assert threaded_command[:8] == (
    "cargo",
    "+nightly-2026-12-03",
    "build",
    "--locked",
    "-Z",
    "build-std=std,panic_abort",
    "--target",
    "wasm32-unknown-unknown",
  )
  assert "target/wasm-threaded" in threaded_command
  assert "--profile" in threaded_command
  assert "release-symbols" in threaded_command
  threaded_config = threaded_command[threaded_command.index("--config") + 1]
  assert "'-D','warnings'" in threaded_config
  assert "+atomics,+bulk-memory,+mutable-globals,+simd128" in threaded_config
  assert "--shared-memory" in threaded_config
  assert "--import-memory" in threaded_config
  assert "--initial-memory=16777216" in threaded_config
  assert "--max-memory=2147483648" in threaded_config
  assert "--export=__wasm_init_tls" in threaded_config
  assert "--export=__stack_pointer" in threaded_config
  assert "-zstack-size=1048576" in threaded_config

  single_command = build_wasm.build_cargo_command(
    "cargo",
    build_wasm.WasmBuildSpec(
      config=config,
      nightly_toolchain=pin,
      mode="single",
      profile="release",
    ),
  )
  assert "target/wasm-single" in single_command
  assert "--release" in single_command
  single_config = single_command[single_command.index("--config") + 1]
  assert "+atomics" not in single_config
  assert "--shared-memory" not in single_config
  assert "--export=__wasm_init_tls" not in single_config
  assert "+bulk-memory,+mutable-globals,+simd128" in single_config
  assert "--import-memory" in single_config


def test_run_cli_stages_dual_artifacts_and_handles_exit_codes(tmp_path: Path) -> None:
  _write_fixture_repo(tmp_path)
  error = io.StringIO()
  assert build_wasm.run_cli(["--profile", "invalid"], repo_root=tmp_path, error_stream=error) == 2
  assert build_wasm.run_cli(["--mode", "invalid"], repo_root=tmp_path, error_stream=error) == 2
  assert build_wasm.run_cli(["--unknown"], repo_root=tmp_path, error_stream=error) == 2
  assert build_wasm.run_cli(["--help"], repo_root=tmp_path, error_stream=error) == 2

  fake = _FakeCargoRunner(barrier=threading.Barrier(2, timeout=5.0))
  out = io.StringIO()
  code = build_wasm.run_cli(
    ["--profile", "dev", "--mode", "all", "--stage-dir", "target/staged-wasm"],
    repo_root=tmp_path,
    runner=fake,
    out_stream=out,
    error_stream=io.StringIO(),
  )
  assert code == 0
  assert len(fake.calls) == 2
  assert (tmp_path / "target/staged-wasm/compute_host_threaded.wasm").is_file()
  assert (tmp_path / "target/staged-wasm/compute_host_single.wasm").is_file()
  out_lines = out.getvalue().splitlines()
  assert len(out_lines) == 2
  assert "compute_host_threaded.wasm" in out_lines[0]
  assert "compute_host_single.wasm" in out_lines[1]

  failing = _FakeCargoRunner(exit_code=101)
  fail_error = io.StringIO()
  assert (
    build_wasm.run_cli(
      ["--mode", "single"],
      repo_root=tmp_path,
      runner=failing,
      out_stream=io.StringIO(),
      error_stream=fail_error,
    )
    == 1
  )
  assert "exit code 101" in fail_error.getvalue()

  corrupt = _FakeCargoRunner(override_bytes=b"BAD!")
  assert (
    build_wasm.run_cli(
      ["--mode", "threaded"],
      repo_root=tmp_path,
      runner=corrupt,
      out_stream=io.StringIO(),
      error_stream=io.StringIO(),
    )
    == 1
  )


def test_verify_wasm_binary_enforces_mode_specific_imports_and_exports(tmp_path: Path) -> None:
  _write_fixture_repo(tmp_path)
  bad_cases: tuple[tuple[str, bytes, str], ...] = (
    (
      "threaded",
      _encode_stub_wasm(
        memory_flags=0x01,
        include_clock_import=False,
        exports=build_wasm.THREADED_TLS_EXPORTS,
      ),
      "env.memory limits flags 0x03",
    ),
    (
      "threaded",
      _encode_stub_wasm(
        memory_flags=0x03,
        include_clock_import=True,
        exports=build_wasm.THREADED_TLS_EXPORTS,
      ),
      "must not import env.nowMicros",
    ),
    (
      "threaded",
      _encode_stub_wasm(
        memory_flags=0x03,
        include_clock_import=False,
        exports=build_wasm.THREADED_TLS_EXPORTS[:-1],
      ),
      "missing required TLS exports",
    ),
    (
      "single",
      _encode_stub_wasm(
        memory_flags=0x03,
        include_clock_import=True,
        exports=(),
      ),
      "env.memory limits flags 0x01",
    ),
    (
      "single",
      _encode_stub_wasm(
        memory_flags=0x01,
        include_clock_import=False,
        exports=(),
      ),
      "missing required env.nowMicros",
    ),
    (
      "single",
      _encode_stub_wasm(
        memory_flags=0x01,
        include_clock_import=True,
        exports=("__stack_pointer",),
      ),
      "leaked threaded TLS exports",
    ),
    (
      "threaded",
      _encode_stub_wasm(
        memory_flags=0x03,
        include_clock_import=False,
        exports=build_wasm.THREADED_TLS_EXPORTS,
        initial_pages=128,
      ),
      "env.memory page limits (256, 32768), got (128, 32768)",
    ),
    (
      "single",
      _encode_stub_wasm(
        memory_flags=0x01,
        include_clock_import=True,
        exports=(),
        max_pages=16_384,
      ),
      "env.memory page limits (256, 32768), got (256, 16384)",
    ),
  )

  for mode, wasm_bytes, expected_error in bad_cases:
    error_buffer = io.StringIO()
    code = build_wasm.run_cli(
      ["--mode", mode],
      repo_root=tmp_path,
      runner=_FakeCargoRunner(override_bytes=wasm_bytes),
      out_stream=io.StringIO(),
      error_stream=error_buffer,
    )
    assert code == 1
    assert expected_error in error_buffer.getvalue()


def test_default_cargo_runner_scrubs_ambient_rustflags(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  _write_fixture_repo(tmp_path)
  monkeypatch.setenv("RUSTFLAGS", "-C target-cpu=native")
  monkeypatch.setenv("CARGO_ENCODED_RUSTFLAGS", "-D warnings")
  monkeypatch.setenv("UNRELATED_BUILD_VAR", "keep-me")
  monkeypatch.setattr(build_wasm.git_cli, "resolve_executable", _fake_resolve_cargo)
  recorder = _RecordingSubprocessRun(returncode=0)
  monkeypatch.setattr(build_wasm.subprocess, "run", recorder)

  built = build_wasm.build_wasm_artifacts(tmp_path, modes=("single",))
  assert "single" in built
  assert recorder.captured_cwd == tmp_path
  assert recorder.captured_argv[:2] == ["cargo", "+nightly-2026-12-03"]
  assert recorder.captured_env is not None
  assert "RUSTFLAGS" not in recorder.captured_env
  assert "CARGO_ENCODED_RUSTFLAGS" not in recorder.captured_env
  assert recorder.captured_env.get("UNRELATED_BUILD_VAR") == "keep-me"


def test_load_wasm_build_config_rejects_overlapping_dirs_and_unaligned_memory(
  tmp_path: Path,
) -> None:
  same_dir = SAMPLE_PROJECT_TOML.replace("target/wasm-single", "target/wasm-threaded")
  _write_fixture_repo(tmp_path, project_toml=same_dir)
  with pytest.raises(ValueError, match="isolated directories"):
    build_wasm.load_wasm_build_config(tmp_path / "project.toml")

  bad_page = SAMPLE_PROJECT_TOML.replace("16777216", "10000")
  _write_fixture_repo(tmp_path, project_toml=bad_page)
  with pytest.raises(ValueError, match="initial_memory_bytes"):
    build_wasm.load_wasm_build_config(tmp_path / "project.toml")

  bad_stack = SAMPLE_PROJECT_TOML.replace("1048576", "1023")
  _write_fixture_repo(tmp_path, project_toml=bad_stack)
  with pytest.raises(ValueError, match="stack_size_bytes"):
    build_wasm.load_wasm_build_config(tmp_path / "project.toml")


class _FakeCargoRunner:
  def __init__(
    self,
    *,
    exit_code: int = 0,
    override_bytes: bytes | None = None,
    barrier: threading.Barrier | None = None,
  ) -> None:
    self.calls: list[tuple[str, ...]] = []
    self._exit_code = exit_code
    self._override_bytes = override_bytes
    self._barrier = barrier

  def __call__(self, argv: Sequence[str], cwd: Path) -> int:
    if self._barrier is not None:
      self._barrier.wait()
    args = tuple(argv)
    self.calls.append(args)
    if self._exit_code != 0:
      return self._exit_code
    target_dir = args[args.index("--target-dir") + 1]
    package = args[args.index("-p") + 1]
    config_arg = args[args.index("--config") + 1]
    is_threaded = "--shared-memory" in config_arg
    if "--release" in args:
      out_subdir = "release"
    elif "--profile" in args:
      out_subdir = args[args.index("--profile") + 1]
    else:
      out_subdir = "debug"
    out_file = cwd / target_dir / "wasm32-unknown-unknown" / out_subdir / f"{package}.wasm"
    out_file.parent.mkdir(parents=True, exist_ok=True)
    if self._override_bytes is not None:
      payload = self._override_bytes
    elif is_threaded:
      payload = _encode_stub_wasm(
        memory_flags=0x03,
        include_clock_import=False,
        exports=build_wasm.THREADED_TLS_EXPORTS,
      )
    else:
      payload = _encode_stub_wasm(
        memory_flags=0x01,
        include_clock_import=True,
        exports=(),
      )
    out_file.write_bytes(payload)
    return 0


class _RecordingSubprocessRun:
  def __init__(self, *, returncode: int) -> None:
    self._returncode = returncode
    self.captured_argv: list[str] = []
    self.captured_cwd: Path | None = None
    self.captured_env: dict[str, str] | None = None

  def __call__(
    self,
    argv: list[str],
    *,
    cwd: Path,
    env: Mapping[str, str],
    check: bool,
    timeout: float,
  ) -> subprocess.CompletedProcess[bytes]:
    assert check is False
    assert timeout > 0
    self.captured_argv = list(argv)
    self.captured_cwd = cwd
    self.captured_env = dict(env)
    if self._returncode == 0:
      _FakeCargoRunner()(argv, cwd)
    return subprocess.CompletedProcess(args=argv, returncode=self._returncode)


def _fake_resolve_cargo(_name: str) -> str:
  return "cargo"


def _write_fixture_repo(root: Path, *, project_toml: str = SAMPLE_PROJECT_TOML) -> None:
  (root / ".github").mkdir(parents=True, exist_ok=True)
  (root / "project.toml").write_text(project_toml, encoding="utf-8")
  (root / ".github" / "ci.toml").write_text(SAMPLE_CI_TOML, encoding="utf-8")


def _encode_stub_wasm(
  *,
  memory_flags: int,
  include_clock_import: bool,
  exports: Sequence[str],
  initial_pages: int = 256,
  max_pages: int | None = 32_768,
) -> bytes:
  memory_entry = (
    _encode_name("env")
    + _encode_name("memory")
    + bytes([0x02])
    + _encode_leb128_u32(memory_flags)
    + _encode_leb128_u32(initial_pages)
  )
  if max_pages is not None and (memory_flags & 0x01) != 0:
    memory_entry += _encode_leb128_u32(max_pages)
  imports_entries: list[bytes] = [memory_entry]
  if include_clock_import:
    imports_entries.append(
      _encode_name("env") + _encode_name("nowMicros") + bytes([0x00]) + _encode_leb128_u32(0)
    )
  import_payload = _encode_leb128_u32(len(imports_entries)) + b"".join(imports_entries)

  export_entries = [
    _encode_name(symbol) + bytes([0x00]) + _encode_leb128_u32(i) for i, symbol in enumerate(exports)
  ]
  export_payload = _encode_leb128_u32(len(export_entries)) + b"".join(export_entries)

  return (
    b"\x00asm\x01\x00\x00\x00"
    + _encode_section(2, import_payload)
    + _encode_section(7, export_payload)
  )


def _encode_section(section_id: int, payload: bytes) -> bytes:
  return bytes([section_id]) + _encode_leb128_u32(len(payload)) + payload


def _encode_name(text: str) -> bytes:
  encoded = text.encode("utf-8")
  return _encode_leb128_u32(len(encoded)) + encoded


def _encode_leb128_u32(value: int) -> bytes:
  out = bytearray()
  remaining = value
  while True:
    byte = remaining & 0x7F
    remaining >>= 7
    if remaining != 0:
      out.append(byte | 0x80)
    else:
      out.append(byte)
      return bytes(out)
