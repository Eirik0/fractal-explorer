"""Repository-wide pytest configuration and static Git environment isolation."""

import os

import pytest
from hypothesis import settings as hypothesis_settings


hypothesis_settings.register_profile("s0_hermetic", database=None)
hypothesis_settings.load_profile("s0_hermetic")


_ISOLATED_ENV_PREFIXES = ("GIT_",)
_ISOLATED_ENV_KEYS = (
  "GITHUB_OUTPUT",
  "GITHUB_REPOSITORY",
  "GITHUB_SERVER_URL",
  "GITHUB_STEP_SUMMARY",
)


@pytest.fixture(autouse=True)
def _isolate_host_git_environment(monkeypatch: pytest.MonkeyPatch) -> None:
  for key in list(os.environ):
    if key.startswith(_ISOLATED_ENV_PREFIXES) or key in _ISOLATED_ENV_KEYS:
      monkeypatch.delenv(key, raising=False)
  monkeypatch.setenv("GIT_CONFIG_NOSYSTEM", "1")
  monkeypatch.setenv("GIT_CONFIG_GLOBAL", "")
