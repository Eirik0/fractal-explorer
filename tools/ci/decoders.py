"""Declarative JSON and TOML boundary decoders for tools.ci."""

import json
import tomllib
from typing import cast


def load_jsonc_object(raw: str) -> dict[str, object]:
  """Strip JSONC // and /* */ comments outside string literals and decode a JSON object."""
  return load_json_object(_strip_jsonc_comments(raw))


def load_json_object(raw: str) -> dict[str, object]:
  """Decode JSON text and require a top-level JSON object."""
  parsed = load_json_value(raw)
  if not isinstance(parsed, dict):
    message = f"Expected top-level JSON object, got {type(parsed).__name__}"
    raise TypeError(message)
  return {str(key): value for key, value in cast("dict[object, object]", parsed).items()}


def load_json_value(raw: str) -> object:
  """Decode untrusted JSON text into a top-level object without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def raw_decode_json_value(raw: str, index: int = 0) -> tuple[object, int]:
  """Decode one JSON value starting at index without leaking Any."""
  value, end_index = json.JSONDecoder().raw_decode(raw, index)  # pyright: ignore[reportAny]
  return cast("object", value), end_index


def load_toml_object(raw: str) -> dict[str, object]:
  """Decode TOML text into a top-level string-keyed object without leaking Any."""
  return cast("dict[str, object]", tomllib.loads(raw))  # pyright: ignore[reportAny]


def _strip_jsonc_comments(raw: str) -> str:
  out: list[str] = []
  i = 0
  length = len(raw)
  while i < length:
    if raw[i] == '"':
      literal, i = _consume_json_string(raw, i)
      out.append(literal)
    elif raw.startswith("//", i):
      stops = [
        position for position in (raw.find("\n", i + 2), raw.find("\r", i + 2)) if position != -1
      ]
      i = min(stops) if stops else length
    elif raw.startswith("/*", i):
      end_block = raw.find("*/", i + 2)
      end_index = length if end_block == -1 else end_block + 2
      out.extend("\n" for char in raw[i:end_index] if char == "\n")
      i = end_index
    else:
      out.append(raw[i])
      i += 1
  return "".join(out)


def _consume_json_string(raw: str, start: int) -> tuple[str, int]:
  i = start + 1
  length = len(raw)
  while i < length:
    if raw[i] == "\\":
      i += 2
      continue
    if raw[i] == '"':
      return raw[start : i + 1], i + 1
    i += 1
  return raw[start:], length
