"""Unit tests for review_loop.decoders."""

from review_loop import decoders


def test_json_decoders_parse_full_and_embedded_payloads() -> None:
  assert decoders.load_json_value('{"status": "clean"}') == {"status": "clean"}
  val, idx = decoders.raw_decode_json_value('prefix {"k": 1} suffix', 7)
  assert val == {"k": 1}
  assert idx == 15
