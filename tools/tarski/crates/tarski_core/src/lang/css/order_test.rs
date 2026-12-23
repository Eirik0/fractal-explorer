use std::collections::BTreeSet;

use super::{EXTRA_CSS_DESCRIPTORS, RECESS_PROPERTY_ORDER, is_known_css_property, recess_rank};

#[test]
fn recess_property_order_has_unique_lowercase_entries() {
  let mut seen = BTreeSet::new();
  for &property in RECESS_PROPERTY_ORDER {
    assert_eq!(property, property.to_ascii_lowercase(), "property must be lowercase: {property}");
    assert!(seen.insert(property), "duplicate property in RECESS_PROPERTY_ORDER: {property}");
  }
}

#[test]
fn extra_descriptors_are_sorted_and_disjoint_from_recess() {
  assert!(EXTRA_CSS_DESCRIPTORS.windows(2).all(|pair| pair[0] < pair[1]));
  for &descriptor in EXTRA_CSS_DESCRIPTORS {
    assert!(
      recess_rank(descriptor).is_none(),
      "descriptor duplicates RECESS_PROPERTY_ORDER: {descriptor}"
    );
    assert!(is_known_css_property(descriptor));
  }
}

#[test]
fn recess_rank_orders_layout_before_box_model_before_visual() {
  let position = recess_rank("position").unwrap();
  let display = recess_rank("display").unwrap();
  let padding = recess_rank("padding").unwrap();
  let margin = recess_rank("margin").unwrap();
  let color = recess_rank("color").unwrap();
  let background = recess_rank("background").unwrap();
  let border = recess_rank("border").unwrap();
  let transition = recess_rank("transition").unwrap();

  assert!(position < display);
  assert!(display < padding);
  assert!(padding < margin);
  assert!(margin < color);
  assert!(color < background);
  assert!(background < border);
  assert!(border < transition);
  assert!(!is_known_css_property("not-a-real-property"));
}
