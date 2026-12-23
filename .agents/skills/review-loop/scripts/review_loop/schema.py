"""Shared JSON Schema field primitives and builders for review_loop structured outputs."""

from collections.abc import Mapping, Sequence


STR_FIELD: dict[str, object] = {"type": "string"}
STR_LIST_FIELD: dict[str, object] = {"type": "array", "items": STR_FIELD}
SEVERITY_FIELD: dict[str, object] = {"type": "string", "enum": ["high", "medium", "low"]}
POSITIVE_INT_FIELD: dict[str, object] = {"type": "integer", "minimum": 1}


def string_field(
  *,
  min_length: int | None = None,
  max_length: int | None = None,
) -> dict[str, object]:
  """Build a JSON Schema string field with optional length bounds."""
  field: dict[str, object] = {"type": "string"}
  if min_length is not None:
    field["minLength"] = min_length
  if max_length is not None:
    field["maxLength"] = max_length
  return field


def enum_field(values: Sequence[str]) -> dict[str, object]:
  """Build a JSON Schema string enum field."""
  return {"type": "string", "enum": list(values)}


def array_field(
  items: dict[str, object],
  *,
  min_items: int | None = None,
  max_items: int | None = None,
) -> dict[str, object]:
  """Build a JSON Schema array field with optional cardinality bounds."""
  field: dict[str, object] = {"type": "array", "items": items}
  if min_items is not None:
    field["minItems"] = min_items
  if max_items is not None:
    field["maxItems"] = max_items
  return field


def object_schema(
  properties: Mapping[str, object],
  required: Sequence[str],
) -> dict[str, object]:
  """Build a JSON Schema object definition with explicit properties and required keys."""
  return {
    "type": "object",
    "properties": dict(properties),
    "required": list(required),
  }
