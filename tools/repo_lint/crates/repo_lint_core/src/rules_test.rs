use super::CheckDomain;

#[test]
fn check_domain_parse_covers_all_canonical_names_and_rejects_unknowns() {
  let pairs = [
    ("topology", CheckDomain::Topology),
    ("proofs", CheckDomain::Proofs),
    ("rust", CheckDomain::Rust),
    ("ts", CheckDomain::Ts),
    ("python", CheckDomain::Python),
    ("css", CheckDomain::Css),
    ("html", CheckDomain::Html),
  ];
  assert_eq!(pairs.len(), CheckDomain::ALL.len());
  for (raw, expected) in pairs {
    assert_eq!(CheckDomain::parse(raw), Some(expected));
  }
  assert_eq!(CheckDomain::parse("unknown"), None);
  assert_eq!(CheckDomain::all_set().len(), CheckDomain::ALL.len());
}
