use super::{has_cfg_test_attributes, item_is_cfg_test};

#[test]
fn detects_plain_and_compound_cfg_test_attributes() {
  let file = syn::parse_file(
    r"
#[cfg(test)]
fn a() {}

#[cfg(all(unix, test))]
fn b() {}

#[cfg(any(test, all(test, windows)))]
fn c() {}

#[cfg(any(test, debug_assertions))]
fn d() {}

#[cfg(not(test))]
fn e() {}
",
  )
  .expect("parse rust");

  let flags: Vec<bool> = file.items.iter().map(item_is_cfg_test).collect();
  assert_eq!(flags, vec![true, true, true, false, false]);
  assert!(!has_cfg_test_attributes(&[]));
}
