"""Unit tests for tools.ci.decoders."""

import pytest

from tools.ci import decoders


def test_json_and_toml_decoders_narrow_types_and_reject_non_objects() -> None:
  assert decoders.load_json_value("[1, 2]") == [1, 2]
  assert decoders.load_json_object('{"ok": true, "count": 3}') == {"ok": True, "count": 3}
  with pytest.raises(TypeError, match="Expected top-level JSON object"):
    decoders.load_json_object("[1, 2]")

  parsed_toml = decoders.load_toml_object('[section]\nkey = "val"\n')
  assert parsed_toml == {"section": {"key": "val"}}
