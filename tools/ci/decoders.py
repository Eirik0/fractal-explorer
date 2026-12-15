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
    msg = f"Expected top-level JSON object, got {type(parsed).__name__}"
    raise TypeError(msg)
  return {str(key): val for key, val in cast("dict[object, object]", parsed).items()}


def load_json_value(raw: str) -> object:
  """Decode untrusted JSON text into a top-level object without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def raw_decode_json_value(raw: str, index: int = 0) -> tuple[object, int]:
  """Decode one JSON value starting at index without leaking Any."""
  value, end_idx = json.JSONDecoder().raw_decode(raw, index)  # pyright: ignore[reportAny]
  return cast("object", value), end_idx


def load_toml_object(raw: str) -> dict[str, object]:
  """Decode TOML text into a top-level string-keyed object without leaking Any."""
  return cast("dict[str, object]", tomllib.loads(raw))  # pyright: ignore[reportAny]


def _strip_jsonc_comments(raw: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(raw)
  while idx < length:
    if raw[idx] == '"':
      literal, idx = _consume_json_string(raw, idx)
      out.append(literal)
    elif raw.startswith("//", idx):
      stops = [pos for pos in (raw.find("\n", idx + 2), raw.find("\r", idx + 2)) if pos != -1]
      idx = min(stops) if stops else length
    elif raw.startswith("/*", idx):
      end_block = raw.find("*/", idx + 2)
      end_idx = length if end_block == -1 else end_block + 2
      out.extend("\n" for ch in raw[idx:end_idx] if ch == "\n")
      idx = end_idx
    else:
      out.append(raw[idx])
      idx += 1
  return "".join(out)


def _consume_json_string(raw: str, start: int) -> tuple[str, int]:
  idx = start + 1
  length = len(raw)
  while idx < length:
    if raw[idx] == "\\":
      idx += 2
      continue
    if raw[idx] == '"':
      return raw[start : idx + 1], idx + 1
    idx += 1
  return raw[start:], length
