"""Hermetic unit tests for tools.tasks.package_vsix .vsix assembly and integrity checks."""

import io
import json
import subprocess
import zipfile
from pathlib import Path

import pytest

from tools.ci.decoders import load_json_object
from tools.tasks import package_vsix


def _seed_synthetic_extension_repo(root: Path, *, version: str = "0.2.0") -> tuple[Path, Path]:
  (root / "LICENSE").write_text("MIT License\r\n", encoding="utf-8")
  (root / "project.toml").write_text(
    '[project]\nbanned_project_identifiers = ["demo_secret_app"]\n',
    encoding="utf-8",
  )
  cargo_dir = root / "tools" / "tarski"
  cargo_dir.mkdir(parents=True)
  (cargo_dir / "Cargo.toml").write_text(
    f'[workspace]\nmembers = []\n\n[workspace.package]\nversion = "{version}"\n',
    encoding="utf-8",
  )

  extension_dir = root / "tools" / "vscode-tarski"
  extension_dir.mkdir(parents=True)
  (extension_dir / "README.md").write_text("# Tarski\r\nPortable docs.\r\n", encoding="utf-8")
  (extension_dir / "package.json").write_text(
    json.dumps(
      {
        "name": "vscode-tarski",
        "displayName": "Tarski",
        "description": "Zero-dep LSP extension",
        "version": version,
        "publisher": "tarski",
        "license": "MIT",
        "type": "module",
        "engines": {"vscode": "^1.96.0"},
        "categories": ["Linters"],
        "main": "./dist/extension.js",
      },
      indent=2,
    ),
    encoding="utf-8",
  )

  dist_dir = root / "target" / "vscode-tarski" / "dist"
  dist_dir.mkdir(parents=True)
  (dist_dir / "extension.js").write_text(
    '"use strict";\nexports.activate = function () {};\n',
    encoding="utf-8",
  )
  (dist_dir / "extension.d.ts").write_text(
    "export declare function activate(): void;\n",
    encoding="utf-8",
  )
  (dist_dir / "leaked_test.js").write_text("should be excluded", encoding="utf-8")
  (dist_dir / "testing").mkdir()
  (dist_dir / "testing" / "leaked_helper.js").write_text("should be excluded", encoding="utf-8")
  (dist_dir / "tsconfig.tsbuildinfo").write_text("{}", encoding="utf-8")
  return extension_dir, dist_dir


def test_packages_reproducible_byte_identical_vsix_and_verifies_cli(tmp_path: Path) -> None:
  _seed_synthetic_extension_repo(tmp_path)
  out_a = tmp_path / "out" / "first.vsix"
  out_b = tmp_path / "out" / "second.vsix"

  stdout = io.StringIO()
  exit_code = package_vsix.run_cli(
    ["--root", str(tmp_path), "--output", str(out_a), "--verify"],
    out_stream=stdout,
  )
  assert exit_code == 0
  assert "VSIX packaged:" in stdout.getvalue()

  package_vsix.package_vsix(tmp_path, output_path=out_b, verify=True)
  assert out_a.read_bytes() == out_b.read_bytes()
  dist_package = tmp_path / "target" / "vscode-tarski" / "dist" / "package.json"
  assert load_json_object(dist_package.read_text(encoding="utf-8")) == {"type": "commonjs"}

  with zipfile.ZipFile(out_a, "r") as zf:
    names = zf.namelist()
    assert names == sorted(names)
    assert "extension/dist/extension.js" in names
    assert "extension/dist/extension.d.ts" not in names
    assert "extension/dist/package.json" not in names
    assert not any("leaked_test" in n or "leaked_helper" in n or "tsbuildinfo" in n for n in names)
    assert b"\r\n" not in zf.read("extension/README.md")
    package = load_json_object(zf.read("extension/package.json").decode("utf-8"))
    assert package["type"] == "commonjs"

  assert package_vsix.run_cli(["--unknown-flag"], error_stream=io.StringIO()) == 2


def test_rejects_version_drift_runtime_deps_missing_dist_and_banned_project_leaks(
  tmp_path: Path,
) -> None:
  extension_dir, dist_dir = _seed_synthetic_extension_repo(tmp_path, version="0.2.0")
  (tmp_path / "tools" / "tarski" / "Cargo.toml").write_text(
    '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.3.0"\n',
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="must match"):
    package_vsix.package_vsix(tmp_path)

  (tmp_path / "tools" / "tarski" / "Cargo.toml").write_text(
    '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "0.2.0"\n',
    encoding="utf-8",
  )
  (dist_dir / "extension.js").write_text(
    "// leaked demo_secret_app identifier\n",
    encoding="utf-8",
  )
  with pytest.raises(ValueError, match="Banned project identifier"):
    package_vsix.package_vsix(tmp_path, verify=True)

  (dist_dir / "extension.js").unlink()
  with pytest.raises(ValueError, match="extension\\.js"):
    package_vsix.package_vsix(tmp_path)

  bad_package = dict(load_json_object((extension_dir / "package.json").read_text(encoding="utf-8")))
  bad_package["dependencies"] = {"vscode-languageclient": "9.0.0"}
  (extension_dir / "package.json").write_text(json.dumps(bad_package), encoding="utf-8")
  with pytest.raises(ValueError, match="zero-dependency"):
    package_vsix.load_extension_metadata(tmp_path)


def test_install_flag_invokes_resolved_editor_cli_and_fails_cleanly_when_missing(
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  _seed_synthetic_extension_repo(tmp_path)
  invocations: list[list[str]] = []

  def fake_resolve(name: str) -> str:
    if name == "code":
      return "/usr/bin/code"
    raise FileNotFoundError(name)

  def fake_run(args: list[str], **kwargs: object) -> subprocess.CompletedProcess[str]:
    assert kwargs.get("check") is False
    assert kwargs.get("capture_output") is True
    assert kwargs.get("text") is True
    assert kwargs.get("encoding") == "utf-8"
    assert kwargs.get("errors") == "replace"
    assert kwargs.get("timeout") == package_vsix.INSTALL_TIMEOUT_SECONDS
    invocations.append(args)
    return subprocess.CompletedProcess(args=args, returncode=0, stdout="", stderr="")

  monkeypatch.setattr("tools.tasks.package_vsix.resolve_executable", fake_resolve)
  monkeypatch.setattr("tools.tasks.package_vsix.subprocess.run", fake_run)

  out = io.StringIO()
  exit_code = package_vsix.run_cli(["--root", str(tmp_path), "--install"], out_stream=out)
  assert exit_code == 0
  assert len(invocations) == 1
  assert invocations[0][1] == "--install-extension"
  assert invocations[0][3] == "--force"
  assert "VSIX installed via" in out.getvalue()

  def fake_resolve_antigravity(name: str) -> str:
    if name == "antigravity-ide":
      return "/usr/local/bin/antigravity-ide"
    raise FileNotFoundError(name)

  monkeypatch.setattr("tools.tasks.package_vsix.resolve_executable", fake_resolve_antigravity)
  out_agy = io.StringIO()
  exit_code_agy = package_vsix.run_cli(["--root", str(tmp_path), "--install"], out_stream=out_agy)
  assert exit_code_agy == 0
  assert "VSIX installed via antigravity-ide:" in out_agy.getvalue()

  def fake_resolve_missing(name: str) -> str:
    raise FileNotFoundError(name)

  monkeypatch.setattr("tools.tasks.package_vsix.resolve_executable", fake_resolve_missing)
  error = io.StringIO()
  exit_code_missing = package_vsix.run_cli(
    ["--root", str(tmp_path), "--install", "--editor", "nonexistent-code-cli"],
    out_stream=io.StringIO(),
    error_stream=error,
  )
  assert exit_code_missing == 1
  assert "nonexistent-code-cli" in error.getvalue()

  relative_error = io.StringIO()
  relative_exit_code = package_vsix.run_cli(
    ["--root", str(tmp_path), "--install", "--editor", "./local-trojan"],
    out_stream=io.StringIO(),
    error_stream=relative_error,
  )
  assert relative_exit_code == 1
  assert "forbidden" in relative_error.getvalue()
