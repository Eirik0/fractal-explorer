//! Verifies `//!` module-level intra-doc `[Symbol]` references against declared and imported names.

use std::collections::BTreeSet;

use syn::spanned::Spanned;
use syn::{Expr, Item, UseTree};

use crate::diagnostics::{Diagnostic, RepoPath};

const RUST_PRELUDE_AND_PRIMITIVES: &[&str] = &[
  "AsMut",
  "AsRef",
  "Box",
  "Clone",
  "Copy",
  "Default",
  "Drop",
  "Eq",
  "Err",
  "Fn",
  "FnMut",
  "FnOnce",
  "From",
  "Into",
  "IntoIterator",
  "Iterator",
  "None",
  "Ok",
  "Option",
  "Ord",
  "PartialEq",
  "PartialOrd",
  "Result",
  "Self",
  "Send",
  "Sized",
  "Some",
  "String",
  "Sync",
  "TryFrom",
  "TryInto",
  "Vec",
  "bool",
  "char",
  "crate",
  "f32",
  "f64",
  "i8",
  "i16",
  "i32",
  "i64",
  "i128",
  "isize",
  "self",
  "str",
  "super",
  "u8",
  "u16",
  "u32",
  "u64",
  "u128",
  "usize",
];

pub(super) fn check_inner_doc_symbols(
  path: &RepoPath,
  file: &syn::File,
  diagnostics: &mut Vec<Diagnostic>,
) {
  let doc_lines: Vec<(usize, String)> = file
    .attrs
    .iter()
    .filter_map(|attribute| {
      if attribute.path().is_ident("doc")
        && let Ok(name_value) = attribute.meta.require_name_value()
        && let Expr::Lit(expression_literal) = &name_value.value
        && let syn::Lit::Str(s) = &expression_literal.lit
      {
        Some((attribute.span().start().line, s.value()))
      } else {
        None
      }
    })
    .collect();
  if doc_lines.is_empty() {
    return;
  }
  let known = collect_declared_and_imported_symbols(&file.items);
  for (line, doc) in doc_lines {
    for symbol in extract_intra_doc_brackets(&doc) {
      let root = symbol.split("::").next().unwrap_or(&symbol);
      if !root.is_empty() && !known.contains(root) {
        diagnostics.push(Diagnostic::error(
          path,
          line,
          "rust-doc-symbol",
          format!("Module doc reference `[{symbol}]` does not match any symbol in `{path}`."),
        ));
      }
    }
  }
}

fn collect_declared_and_imported_symbols(items: &[Item]) -> BTreeSet<String> {
  let mut names: BTreeSet<String> =
    RUST_PRELUDE_AND_PRIMITIVES.iter().map(|&s| s.to_owned()).collect();
  for item in items {
    match item {
      Item::Const(c) => {
        names.insert(c.ident.to_string());
      }
      Item::Enum(e) => {
        names.insert(e.ident.to_string());
      }
      Item::Fn(item_fn) => {
        names.insert(item_fn.sig.ident.to_string());
      }
      Item::Macro(m) => {
        if let Some(identifier) = &m.ident {
          names.insert(identifier.to_string());
        }
      }
      Item::Mod(m) => {
        names.insert(m.ident.to_string());
      }
      Item::Static(s) => {
        names.insert(s.ident.to_string());
      }
      Item::Struct(s) => {
        names.insert(s.ident.to_string());
      }
      Item::Trait(t) => {
        names.insert(t.ident.to_string());
      }
      Item::Type(t) => {
        names.insert(t.ident.to_string());
      }
      Item::Use(u) => collect_use_leaf_names(&u.tree, &mut names),
      _ => {}
    }
  }
  names
}

fn collect_use_leaf_names(tree: &UseTree, out: &mut BTreeSet<String>) {
  match tree {
    UseTree::Path(p) => collect_use_leaf_names(&p.tree, out),
    UseTree::Name(n) => {
      out.insert(n.ident.to_string());
    }
    UseTree::Rename(r) => {
      out.insert(r.rename.to_string());
    }
    UseTree::Group(g) => {
      for child in &g.items {
        collect_use_leaf_names(child, out);
      }
    }
    UseTree::Glob(_) => {}
  }
}

fn extract_intra_doc_brackets(line: &str) -> Vec<String> {
  let bytes = line.as_bytes();
  let mut out = Vec::new();
  let mut index = 0;
  let mut in_backticks = false;
  while index < bytes.len() {
    if bytes[index] == b'`' {
      in_backticks = !in_backticks;
      index += 1;
      continue;
    }
    if !in_backticks
      && bytes[index] == b'['
      && (index == 0 || bytes[index - 1] != b'#')
      && let Some(relative_end) = line[index + 1..].find(']')
    {
      let close = index + 1 + relative_end;
      let next = bytes.get(close + 1).copied();
      let raw_inner = line[index + 1..close].trim().trim_matches('`');
      if !matches!(next, Some(b'(' | b':' | b'[')) && is_plausible_rust_symbol(raw_inner) {
        out.push(raw_inner.trim_end_matches("()").to_owned());
      }
      index = close + 1;
      continue;
    }
    index += 1;
  }
  out
}

fn is_plausible_rust_symbol(raw: &str) -> bool {
  let cleaned = raw.trim_end_matches("()");
  !cleaned.is_empty()
    && !matches!(cleaned, "x" | "X")
    && !cleaned.starts_with('!')
    && cleaned
      .chars()
      .next()
      .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
    && cleaned
      .chars()
      .all(|character| character.is_ascii_alphanumeric() || character == '_' || character == ':')
}

#[cfg(test)]
#[path = "docs_test.rs"]
mod tests;
