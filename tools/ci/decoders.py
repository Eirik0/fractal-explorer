"""Declarative JSON and TOML boundary decoders for tools.ci."""

import json
import tomllib
from typing import cast


def load_json_value(raw: str) -> object:
  """Decode untrusted JSON text into a top-level object without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def load_json_object(raw: str) -> dict[str, object]:
  """Decode JSON text and require a top-level JSON object."""
  parsed = load_json_value(raw)
  if not isinstance(parsed, dict):
    msg = f"Expected top-level JSON object, got {type(parsed).__name__}"
    raise TypeError(msg)
  return {str(key): val for key, val in cast("dict[object, object]", parsed).items()}


def load_toml_object(raw: str) -> dict[str, object]:
  """Decode TOML text into a top-level string-keyed object without leaking Any."""
  return cast("dict[str, object]", tomllib.loads(raw))  # pyright: ignore[reportAny]
