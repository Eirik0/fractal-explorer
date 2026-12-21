"""Repository-wide pytest configuration, Git env isolation, and live-repo root sentinel."""

import os
import sys
from pathlib import Path
from typing import Protocol, cast

import pytest
from hypothesis import settings as hypothesis_settings


hypothesis_settings.register_profile("s0_hermetic", database=None)
hypothesis_settings.load_profile("s0_hermetic")


_ISOLATED_ENV_PREFIXES = ("GIT_",)
_ISOLATED_ENV_KEYS = (
  "CARGO_MUTANTS_JOBS",
  "GITHUB_BASE_REF",
  "GITHUB_OUTPUT",
  "GITHUB_REPOSITORY",
  "GITHUB_SERVER_URL",
  "GITHUB_STEP_SUMMARY",
)
_STATIC_RESOURCE_ATTRS = frozenset(
  {
    "DEFAULT_CHECKLIST_PATH",
    "DEFAULT_TEMPLATE_PATH",
    "SCRIPTS_DIR",
    "SKILL_DIR",
  }
)


class _ItemFixtureRequest(Protocol):
  @property
  def node(self) -> pytest.Item: ...


@pytest.fixture(autouse=True)
def _isolate_host_git_environment(monkeypatch: pytest.MonkeyPatch) -> None:
  for key in list(os.environ):
    if key.startswith(_ISOLATED_ENV_PREFIXES) or key in _ISOLATED_ENV_KEYS:
      monkeypatch.delenv(key, raising=False)
  monkeypatch.setenv("GIT_CONFIG_NOSYSTEM", "1")
  monkeypatch.setenv("GIT_CONFIG_GLOBAL", "")


@pytest.fixture(autouse=True)
def _isolate_live_repo_root(
  request: _ItemFixtureRequest,
  tmp_path: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  if request.node.get_closest_marker("live_repo") is not None:
    return

  real_root = Path(__file__).resolve().parent
  self_file = Path(__file__).resolve()
  sentinel_root = tmp_path / "_isolated_repo_root"
  sentinel_root.mkdir()

  _normalize_tarski_bin_for_isolation(real_root, monkeypatch)
  monkeypatch.chdir(sentinel_root)

  for mod in list(sys.modules.values()):
    mod_file = getattr(mod, "__file__", None)
    if not isinstance(mod_file, str):
      continue
    resolved_file = Path(mod_file).resolve()
    if resolved_file == self_file or not _is_repo_source_module(resolved_file, real_root):
      continue
    for attr, val in list(cast("dict[str, object]", vars(mod)).items()):
      if attr in _STATIC_RESOURCE_ATTRS or not isinstance(val, Path) or not val.is_absolute():
        continue
      resolved_val = val.resolve()
      if resolved_val.is_relative_to(real_root):
        rel = resolved_val.relative_to(real_root)
        monkeypatch.setattr(mod, attr, sentinel_root / rel)


def _normalize_tarski_bin_for_isolation(
  real_root: Path,
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  raw_tarski = os.environ.get("TARSKI_BIN", "").strip()
  if raw_tarski:
    tarski_path = Path(raw_tarski)
    if not tarski_path.is_absolute():
      monkeypatch.setenv("TARSKI_BIN", str(real_root / tarski_path))
    return
  exe_name = "tarski.exe" if os.name == "nt" else "tarski"
  prebuilt_tarski = real_root / "tools" / "tarski" / "target" / "debug" / exe_name
  if prebuilt_tarski.is_file():
    monkeypatch.setenv("TARSKI_BIN", str(prebuilt_tarski))


def _is_repo_source_module(resolved_file: Path, real_root: Path) -> bool:
  if not resolved_file.is_relative_to(real_root):
    return False
  first_part = resolved_file.relative_to(real_root).parts[0]
  return first_part not in {".venv", "node_modules", "target"}
