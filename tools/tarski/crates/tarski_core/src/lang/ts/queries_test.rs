use super::{
  is_strict_camel_case,
  is_strict_pascal_case,
  is_type_parameter_pascal_case,
  is_unquoted_identifier,
  is_upper_case,
};

#[test]
fn casing_predicates_match_word_cased_acronyms_dimensions_and_axis_prefixes() {
  assert!(is_strict_camel_case("rgbToHex"));
  assert!(is_strict_camel_case("create2DContext"));
  assert!(is_strict_camel_case("canvas2D"));
  assert!(!is_strict_camel_case("parseURL"));
  assert!(!is_strict_camel_case("bad_name"));

  assert!(is_strict_pascal_case("WebGpuRenderer"));
  assert!(is_strict_pascal_case("Canvas2DContext"));
  assert!(is_strict_pascal_case("Canvas2D"));
  assert!(is_strict_pascal_case("XAxis"));
  assert!(is_strict_pascal_case("YAxis"));
  assert!(!is_strict_pascal_case("HTMLCanvas"));
  assert!(!is_strict_pascal_case("Bad_Type"));

  assert!(is_type_parameter_pascal_case("T"));
  assert!(is_type_parameter_pascal_case("TValue"));
  assert!(is_type_parameter_pascal_case("Target"));
  assert!(!is_type_parameter_pascal_case("TBadURL"));
  assert!(!is_type_parameter_pascal_case("HTMLItem"));

  assert!(is_upper_case("MAX_ITERATIONS"));
  assert!(is_upper_case("PI"));
  assert!(!is_upper_case("MAX__ITER"));
  assert!(!is_upper_case("maxValue"));

  assert!(is_unquoted_identifier("$foo_1"));
  assert!(!is_unquoted_identifier("/ws"));
  assert!(!is_unquoted_identifier("1abc"));
}
