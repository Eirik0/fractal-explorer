"""Declarative JSON boundary decoders for review_loop."""

import json
from typing import cast


def load_json_value(raw: str) -> object:
  """Decode JSON text into a top-level object without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def raw_decode_json_value(raw: str, index: int = 0) -> tuple[object, int]:
  """Decode one JSON value starting at index without leaking Any."""
  value, end_idx = json.JSONDecoder().raw_decode(raw, index)  # pyright: ignore[reportAny]
  return cast("object", value), end_idx
