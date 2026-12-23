"""Unit tests for review_loop.schema JSON Schema builders."""

from review_loop import schema


def test_schema_builders_construct_expected_json_schema_nodes() -> None:
  assert schema.STR_FIELD == {"type": "string"}
  assert schema.STR_LIST_FIELD == {"type": "array", "items": {"type": "string"}}
  assert schema.SEVERITY_FIELD == {"type": "string", "enum": ["high", "medium", "low"]}
  assert schema.POSITIVE_INT_FIELD == {"type": "integer", "minimum": 1}

  assert schema.string_field(min_length=3, max_length=20) == {
    "type": "string",
    "minLength": 3,
    "maxLength": 20,
  }
  assert schema.string_field() == {"type": "string"}
  assert schema.enum_field(("a", "b")) == {"type": "string", "enum": ["a", "b"]}
  assert schema.array_field(schema.STR_FIELD, min_items=1, max_items=4) == {
    "type": "array",
    "items": {"type": "string"},
    "minItems": 1,
    "maxItems": 4,
  }
  assert schema.object_schema({"name": schema.STR_FIELD}, ("name",)) == {
    "type": "object",
    "properties": {"name": {"type": "string"}},
    "required": ["name"],
  }
