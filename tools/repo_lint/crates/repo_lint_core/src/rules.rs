//! Shared language-agnostic rule engines (comments, monotonic band ordering, proof-ref parity,
//! `#[cfg(test)]` AST predicates, and Tarjan Call-DAG Stepdown).

pub(crate) mod comments;
pub(crate) mod ordering;
pub(crate) mod proof_symbols;
pub(crate) mod proofs;
pub(crate) mod rust_cfg;
pub(crate) mod stepdown;

pub use self::comments::is_test_like_path;
pub use self::rust_cfg::{has_cfg_test_attrs, item_is_cfg_test};
