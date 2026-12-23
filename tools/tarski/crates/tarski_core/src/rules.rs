//! Shared language-agnostic rule engines (comments, monotonic band ordering, proof-ref parity,
//! `#[cfg(test)]` AST predicates, and Tarjan Call-DAG Stepdown).

pub(crate) mod comments;
pub(crate) mod naming;
pub(crate) mod ordering;
pub(crate) mod proof_links;
pub(crate) mod proof_symbols;
pub(crate) mod proofs;
pub(crate) mod stepdown;
pub(crate) mod test_attributes;
pub(crate) mod text_fix;

use std::collections::BTreeSet;

pub use self::comments::is_test_like_path;
pub use self::proof_links::ProofRefLink;
pub use self::test_attributes::{has_cfg_test_attributes, item_is_cfg_test};

pub(crate) const RULE_NO_AMBIGUOUS_BOOL_PARAMS: &str = "no-ambiguous-bool-params";
pub(crate) const RULE_NO_NESTED_NAMED_FNS: &str = "no-nested-named-fns";
pub(crate) const RULE_NO_SUPPRESSION: &str = "no-suppression";
pub(crate) const RULE_PROD_TEST_EXCLUSION: &str = "prod-test-exclusion";
pub(crate) const RULE_PROP_CASE_BOUND: &str = "prop-case-bound";
pub(crate) const RULE_TEST_PROP_TAIL_BAND: &str = "test-prop-tail-band";

/// Orthogonal verification domains selectable via `tarski check --domain=<list>`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum CheckDomain {
  Css,
  Html,
  Proofs,
  Python,
  Rust,
  Topology,
  Ts,
}

impl CheckDomain {
  pub const ALL: [Self; 7] =
    [Self::Topology, Self::Proofs, Self::Rust, Self::Ts, Self::Python, Self::Css, Self::Html];

  /// Return the full set of all verification domains.
  #[must_use]
  pub fn all_set() -> BTreeSet<Self> {
    Self::ALL.into_iter().collect()
  }

  /// Parse a lowercase CLI domain name (`topology`, `proofs`, `rust`, `ts`, `python`, `css`,
  /// `html`).
  #[must_use]
  pub fn parse(raw: &str) -> Option<Self> {
    match raw {
      "css" => Some(Self::Css),
      "html" => Some(Self::Html),
      "proofs" => Some(Self::Proofs),
      "python" => Some(Self::Python),
      "rust" => Some(Self::Rust),
      "topology" => Some(Self::Topology),
      "ts" => Some(Self::Ts),
      _ => None,
    }
  }
}

#[cfg(test)]
#[path = "rules_test.rs"]
mod tests;
