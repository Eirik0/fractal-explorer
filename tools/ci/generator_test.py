"""Unit and property tests for tools.ci.generator."""

import io
import json
from pathlib import Path

from hypothesis import given, strategies as st

from tools.ci import config, generator


MINIMAL_TOML_HEADER = """
name = "Test CI"
always_trigger_paths = [".github/ci.toml"]

[env]
NODE_VERSION = "26.13.1"

[toolchains.node]
name = "Setup Node"
uses = "$/.github/actions/setup-node"

[path_groups]
node = ["package.json"]

[[matrix_os]]
name = "ubuntu"
os = "ubuntu-latest"
"""


def test_render_workflow_invariants_fetch_depth_and_cli_exit_codes(tmp_path: Path) -> None:
  live_cfg = config.load_config()
  rendered_yaml = generator.render_workflow(live_cfg)
  assert "\n  push:\n" not in rendered_yaml
  assert "fetch-depth: ${{ github.event_name != 'pull_request' && 1 || 0 }}" in rendered_yaml
  assert "defaults:\n  run:\n    shell: bash\n" in rendered_yaml
  assert "  ci-gate:\n" in rendered_yaml
  assert "\n    if: always()\n    steps:\n      - name: 🛒 Checkout repo\n" in rendered_yaml
  assert rendered_yaml.count("timeout-minutes:") == len(live_cfg.jobs) + 2

  (tmp_path / ".github" / "actions" / "setup-node").mkdir(parents=True)
  (tmp_path / ".github" / "workflows").mkdir(parents=True)
  (tmp_path / "package.json").write_text("{}\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-node" / "action.yaml").write_text(
    "name: node\n", encoding="utf-8"
  )
  wf_path = tmp_path / ".github" / "workflows" / "ci.yaml"
  cfg_path = tmp_path / ".github" / "ci.toml"
  cfg_path.write_text(
    MINIMAL_TOML_HEADER
    + """
[[jobs]]
id = "check-thresholds"
emoji = "📏"
toolchains = ["node"]
fetch_depth = 0
env = { CUSTOM_FLAG = "1" }
paths = ["@node"]
step_name = "Check thresholds"
run = ["npx knip"]
""",
    encoding="utf-8",
  )

  assert "does not exist" in (
    generator.check_or_write_workflow(True, cfg_path, wf_path, tmp_path) or ""
  )
  assert generator.check_or_write_workflow(False, cfg_path, wf_path, tmp_path) is None
  assert generator.check_or_write_workflow(True, cfg_path, wf_path, tmp_path) is None

  wf_text = wf_path.read_text(encoding="utf-8")
  assert '    env:\n      CUSTOM_FLAG: "1"\n' in wf_text
  assert (
    "        with:\n          fetch-depth: 0\n          persist-credentials: false\n" in wf_text
  )

  assert generator.run_cli(["--invalid"], err_stream=io.StringIO()) == 2
  assert generator.run_cli(["--check"], out_stream=io.StringIO()) == 0

  dumped = generator.dump_yaml(
    {
      "colon": "Check lint: oxlint",
      "persist": False,
      "uses": generator.CommentedScalar("actions/checkout@" + ("a" * 40), "v7.0.1"),
      "items": [generator.FlowMap({"label": "a, b", "os": "ubuntu-latest"})],
    }
  )
  assert 'colon: "Check lint: oxlint"' in dumped
  assert "persist: false" in dumped
  assert f"uses: actions/checkout@{'a' * 40} # v7.0.1" in dumped
  assert '  - { label: "a, b", os: ubuntu-latest }' in dumped


@given(
  hazard=st.one_of(
    st.sampled_from(["", "true", "FALSE", "null", "yes", "No", "0", "-42", "3.14", "~"]),
    st.text(min_size=1, max_size=20).map(lambda s: f" {s}"),
    st.text(min_size=1, max_size=20).map(lambda s: f"{s}: trailing"),
    st.text(min_size=1, max_size=20).map(lambda s: f"!{s}"),
  )
)
def test_format_scalar_quotes_yaml_plain_scalar_hazards(hazard: str) -> None:
  [rendered_line] = generator.dump_yaml({"v": hazard})
  formatted = rendered_line.removeprefix("v: ")
  assert formatted.startswith('"')
  assert formatted.endswith('"')
  assert json.loads(formatted) == hazard
