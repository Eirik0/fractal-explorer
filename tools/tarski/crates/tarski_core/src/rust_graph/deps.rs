//! `rust-test-only-dep`: flags `Cargo.toml` `[dependencies]` and `[build-dependencies]`
//! (including target-scoped tables) with zero references across a crate's non-`#[cfg(test)]`
//! production AST, attributes, and macro token streams.

use std::collections::{BTreeMap, BTreeSet};

use super::scan::ScannedPackage;
use crate::diagnostics::{ByteSpan, Diagnostic};
use crate::rules::text_fix::LineIndex;
use crate::toml_scan::{collect_cargo_dep_tables, scan_toml_sections_detailed};

pub(super) fn check_package_deps(pkg: &ScannedPackage, diags: &mut Vec<Diagnostic>) {
  let feature_forwarded = collect_feature_forwarded_optional_deps(&pkg.parsed_manifest);
  let lines = LineIndex::new(&pkg.manifest_raw);
  let detailed = scan_toml_sections_detailed(&pkg.manifest_raw, &lines);

  for (sec_name, table) in collect_cargo_dep_tables(&pkg.parsed_manifest, false) {
    let is_build_sec =
      sec_name == "build-dependencies" || sec_name.ends_with(".build-dependencies");
    let key_spans: BTreeMap<&str, (usize, ByteSpan)> =
      detailed.get(&sec_name).map_or_else(BTreeMap::new, |(_, entries)| {
        entries
          .iter()
          .map(|entry| (entry.key.as_str(), (entry.start_line, entry.key_span)))
          .collect()
      });

    for (dep_key, dep_val) in table {
      if is_optional_feature_forwarder(dep_key, dep_val, &feature_forwarded) {
        continue;
      }
      let crate_ident = dep_key.replace('-', "_");
      if package_uses_ident(pkg, is_build_sec, &crate_ident) {
        continue;
      }
      let (line, span) =
        key_spans.get(dep_key.as_str()).copied().map_or((1, None), |(ln, sp)| (ln, Some(sp)));
      let mut diag = Diagnostic::error(
        &pkg.manifest_rel,
        line,
        "rust-test-only-dep",
        format!(
          "`[{sec_name}]` entry '{dep_key}' has zero production references in `{}`; move test-only dependencies to `[dev-dependencies]` or remove them.",
          pkg.manifest_rel
        ),
      );
      if let Some(sp) = span {
        diag = diag.with_span(sp);
      }
      diags.push(diag);
    }
  }
}

fn package_uses_ident(pkg: &ScannedPackage, is_build_sec: bool, crate_ident: &str) -> bool {
  if is_build_sec {
    return pkg.build_script_idents.contains(crate_ident);
  }
  pkg
    .code_targets
    .iter()
    .flat_map(|target| target.prod_idents_by_file.values())
    .any(|idents| idents.contains(crate_ident))
}

fn collect_feature_forwarded_optional_deps(parsed: &toml::Value) -> BTreeSet<String> {
  let mut forwarded = BTreeSet::new();
  let Some(features) = parsed.get("features").and_then(toml::Value::as_table) else {
    return forwarded;
  };
  for val in features.values() {
    let Some(arr) = val.as_array() else {
      continue;
    };
    for entry in arr {
      if let Some(spec) = entry.as_str()
        && let Some((dep, _feat)) = spec.split_once('/')
      {
        let clean = dep.trim_end_matches('?');
        if !clean.is_empty() {
          forwarded.insert(clean.to_owned());
        }
      }
    }
  }
  forwarded
}

fn is_optional_feature_forwarder(
  dep_key: &str,
  dep_val: &toml::Value,
  forwarded: &BTreeSet<String>,
) -> bool {
  dep_val.get("optional").and_then(toml::Value::as_bool) == Some(true)
    && forwarded.contains(dep_key)
}

#[cfg(test)]
#[path = "deps_test.rs"]
mod tests;
