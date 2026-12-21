"""Unit tests for tools.tasks.clean."""

import contextlib
import io
import os
import stat
import subprocess
import tempfile
import venv
from pathlib import Path

from tools.tasks import clean


def test_clean_preserves_tarski_target_and_unlinks_symlinks_safely(tmp_path: Path) -> None:
  repo_dir = tmp_path / "repo"
  tsbuild = repo_dir / "web-ui" / "tsconfig.tsbuildinfo"
  tsbuild.parent.mkdir(parents=True)
  tsbuild.write_text("{}", encoding="utf-8")
  (repo_dir / "package.json").write_text('{"workspaces": ["web-ui"]}\n', encoding="utf-8")
  ws_mod = repo_dir / "web-ui" / "node_modules" / "pkg" / "index.js"
  ws_mod.parent.mkdir(parents=True)
  ws_mod.write_text("export {};\n", encoding="utf-8")
  tarski_bin = repo_dir / "tools" / "tarski" / "target" / "release" / "tarski"
  tarski_bin.parent.mkdir(parents=True)
  tarski_bin.write_text("bin", encoding="utf-8")
  cache_stamp = repo_dir / ".cache" / "check" / "stamp.json"
  cache_stamp.parent.mkdir(parents=True)
  cache_stamp.write_text("{}\n", encoding="utf-8")

  err_buf = io.StringIO()
  assert clean.run_cli([], err_stream=err_buf) == 2
  assert clean.USAGE in err_buf.getvalue()
  assert clean.run_cli(["invalid"], err_stream=io.StringIO()) == 2
  assert clean.run_cli(["build", "--bad-flag"], err_stream=io.StringIO()) == 2
  assert clean.run_cli(["build", "--repo-root", str(repo_dir)], err_stream=io.StringIO()) == 0
  assert not tsbuild.exists()
  assert ws_mod.exists()
  assert tarski_bin.exists()
  assert cache_stamp.exists()

  external_target = tmp_path / "external_cache_file"
  external_target.write_text("keep-readable", encoding="utf-8")
  external_target.chmod(stat.S_IRUSR | stat.S_IWUSR)
  try:
    (repo_dir / "node_modules").symlink_to(tmp_path / "missing_dangling_target")
    (repo_dir / ".ruff_cache").symlink_to(external_target)
  except OSError:
    return

  assert clean.run_cli(["all", "--repo-root", str(repo_dir)], err_stream=io.StringIO()) == 0
  assert not (repo_dir / "web-ui" / "node_modules").exists()
  assert not (repo_dir / "node_modules").is_symlink()
  assert not (repo_dir / ".ruff_cache").is_symlink()
  assert not (repo_dir / ".cache").exists()
  assert bool(external_target.stat().st_mode & stat.S_IRUSR)


def test_clean_all_self_deletes_active_venv_and_sweeps_stubs(tmp_path: Path) -> None:
  repo_dir = tmp_path / "repo"
  tarski_bin = repo_dir / "tools" / "tarski" / "target" / "release" / "tarski"
  tarski_bin.parent.mkdir(parents=True)
  tarski_bin.write_text("bin", encoding="utf-8")

  venv_dir = repo_dir / ".venv"
  venv.EnvBuilder(symlinks=os.name != "nt", with_pip=False).create(venv_dir)
  site_packages = (
    venv_dir / "Lib" / "site-packages"
    if os.name == "nt"
    else next((venv_dir / "lib").glob("python*/site-packages"))
  )
  source_root = Path(__file__).resolve().parents[2]
  (site_packages / "repo_root.pth").write_text(f"{source_root}\n", encoding="utf-8")

  stale_stub = Path(tempfile.gettempdir()) / f"{clean.VENV_STUB_PREFIX}stale-test-stub.exe"
  if os.name == "nt":
    stale_stub.write_bytes(b"stale")

  venv_py = venv_dir / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
  child_env = {key: val for key, val in os.environ.items() if key != "PYTHONPATH"}
  try:
    res = subprocess.run(
      [str(venv_py), "-m", "tools.tasks.clean", "all", "--repo-root", str(repo_dir)],
      cwd=tmp_path,
      env=child_env,
      check=False,
      capture_output=True,
      text=True,
    )
    assert res.returncode == 0, res.stderr
    assert not venv_dir.exists()
    assert not tarski_bin.exists()
    if os.name == "nt":
      assert not stale_stub.exists()
  finally:
    if os.name == "nt":
      for stub in Path(tempfile.gettempdir()).glob(f"{clean.VENV_STUB_PREFIX}*"):
        with contextlib.suppress(OSError):
          stub.unlink()


def test_clean_default_repo_root_respects_conftest_sentinel() -> None:
  sentinel_build = Path.cwd() / "pkg" / "tsconfig.tsbuildinfo"
  sentinel_build.parent.mkdir(parents=True)
  sentinel_build.write_text("{}", encoding="utf-8")
  removed = clean.clean_build_artifacts()
  assert removed == [sentinel_build]
  assert not sentinel_build.exists()
