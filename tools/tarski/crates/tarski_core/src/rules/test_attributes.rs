//! Shared `#[cfg(test)]` Rust AST attribute predicates used across topology, proofs, and Rust
//! analyzers.

use syn::punctuated::Punctuated;
use syn::{Attribute, Item, Meta, Token};

/// Return `true` when `item` carries an effective `#[cfg(test)]` attribute (including `all(...)`
/// containing `test` or `any(...)` where every branch requires `test`).
#[must_use]
pub fn item_is_cfg_test(item: &Item) -> bool {
  item_attributes(item).is_some_and(has_cfg_test_attributes)
}

/// Return `true` when any attribute in `attributes` is a `#[cfg(...)]` predicate requiring `test`.
#[must_use]
pub fn has_cfg_test_attributes(attributes: &[Attribute]) -> bool {
  attributes.iter().any(|attribute| {
    attribute.path().is_ident("cfg")
      && attribute
        .meta
        .require_list()
        .is_ok_and(|list| list.parse_args::<Meta>().is_ok_and(|meta| cfg_meta_requires_test(&meta)))
  })
}

/// Return `true` when any attribute in `attributes` is a test attribute (such as `#[test]` or
/// `#[tokio::test]`).
#[must_use]
pub(crate) fn has_test_attribute(attributes: &[Attribute]) -> bool {
  attributes.iter().any(|attribute| {
    attribute.path().segments.last().is_some_and(|segment| segment.ident == "test")
  })
}

/// Return `true` when a parsed `#[cfg(...)]` predicate requires `test` to be active.
#[must_use]
pub(crate) fn cfg_meta_requires_test(meta: &Meta) -> bool {
  match meta {
    Meta::Path(p) => p.is_ident("test"),
    Meta::List(list) if list.path.is_ident("all") => list
      .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
      .is_ok_and(|args| args.iter().any(cfg_meta_requires_test)),
    Meta::List(list) if list.path.is_ident("any") => list
      .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
      .is_ok_and(|args| !args.is_empty() && args.iter().all(cfg_meta_requires_test)),
    _ => false,
  }
}

fn item_attributes(item: &Item) -> Option<&[Attribute]> {
  match item {
    Item::Const(i) => Some(&i.attrs),
    Item::Enum(i) => Some(&i.attrs),
    Item::ExternCrate(i) => Some(&i.attrs),
    Item::Fn(i) => Some(&i.attrs),
    Item::ForeignMod(i) => Some(&i.attrs),
    Item::Impl(i) => Some(&i.attrs),
    Item::Macro(i) => Some(&i.attrs),
    Item::Mod(i) => Some(&i.attrs),
    Item::Static(i) => Some(&i.attrs),
    Item::Struct(i) => Some(&i.attrs),
    Item::Trait(i) => Some(&i.attrs),
    Item::TraitAlias(i) => Some(&i.attrs),
    Item::Type(i) => Some(&i.attrs),
    Item::Union(i) => Some(&i.attrs),
    Item::Use(i) => Some(&i.attrs),
    _ => None,
  }
}

#[cfg(test)]
#[path = "test_attributes_test.rs"]
mod tests;
