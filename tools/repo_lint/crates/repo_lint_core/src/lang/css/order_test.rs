use std::collections::BTreeSet;

use super::{EXTRA_CSS_DESCRIPTORS, RECESS_PROPERTY_ORDER, is_known_css_property, recess_rank};

#[test]
fn recess_property_order_has_unique_lowercase_entries() {
  let mut seen = BTreeSet::new();
  for &prop in RECESS_PROPERTY_ORDER {
    assert_eq!(prop, prop.to_ascii_lowercase(), "property must be lowercase: {prop}");
    assert!(seen.insert(prop), "duplicate property in RECESS_PROPERTY_ORDER: {prop}");
  }
}

#[test]
fn extra_descriptors_are_sorted_and_disjoint_from_recess() {
  assert!(EXTRA_CSS_DESCRIPTORS.windows(2).all(|pair| pair[0] < pair[1]));
  for &desc in EXTRA_CSS_DESCRIPTORS {
    assert!(recess_rank(desc).is_none(), "descriptor duplicates RECESS_PROPERTY_ORDER: {desc}");
    assert!(is_known_css_property(desc));
  }
}

#[test]
fn recess_rank_orders_layout_before_box_model_before_visual() {
  let pos = recess_rank("position").unwrap();
  let disp = recess_rank("display").unwrap();
  let pad = recess_rank("padding").unwrap();
  let margin = recess_rank("margin").unwrap();
  let color = recess_rank("color").unwrap();
  let bg = recess_rank("background").unwrap();
  let border = recess_rank("border").unwrap();
  let trans = recess_rank("transition").unwrap();

  assert!(pos < disp);
  assert!(disp < pad);
  assert!(pad < margin);
  assert!(margin < color);
  assert!(color < bg);
  assert!(bg < border);
  assert!(border < trans);
  assert!(!is_known_css_property("not-a-real-property"));
}
