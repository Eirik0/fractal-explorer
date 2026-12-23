//! `rust-test-only-dep`: flags `Cargo.toml` `[dependencies]` and `[build-dependencies]`
//! (including target-scoped tables) with zero references across a crate's non-`#[cfg(test)]`
//! production AST, attributes, and macro token streams.

use std::collections::{BTreeMap, BTreeSet};

use super::scan::ScannedPackage;
use crate::diagnostics::{ByteSpan, Diagnostic};
use crate::rules::text_fix::LineIndex;
use crate::toml_scan::{collect_cargo_dep_tables, scan_toml_sections_detailed};

pub(super) fn check_package_deps(package: &ScannedPackage, diagnostics: &mut Vec<Diagnostic>) {
  let feature_forwarded = collect_feature_forwarded_optional_deps(&package.parsed_manifest);
  let lines = LineIndex::new(&package.manifest_raw);
  let detailed = scan_toml_sections_detailed(&package.manifest_raw, &lines);

  for (section_name, table) in collect_cargo_dep_tables(&package.parsed_manifest, false) {
    let is_build_section =
      section_name == "build-dependencies" || section_name.ends_with(".build-dependencies");
    let key_spans: BTreeMap<&str, (usize, ByteSpan)> =
      detailed.get(&section_name).map_or_else(BTreeMap::new, |(_, entries)| {
        entries
          .iter()
          .map(|entry| (entry.key.as_str(), (entry.start_line, entry.key_span)))
          .collect()
      });

    for (dep_key, dep_value) in table {
      if is_optional_feature_forwarder(dep_key, dep_value, &feature_forwarded) {
        continue;
      }
      let crate_identifier = dep_key.replace('-', "_");
      if package_uses_identifier(package, is_build_section, &crate_identifier) {
        continue;
      }
      let (line, span) = key_spans
        .get(dep_key.as_str())
        .copied()
        .map_or((1, None), |(line_no, byte_span)| (line_no, Some(byte_span)));
      let mut diagnostic = Diagnostic::error(
        &package.manifest_path,
        line,
        "rust-test-only-dep",
        format!(
          "`[{section_name}]` entry '{dep_key}' has zero production references in `{}`; move test-only dependencies to `[dev-dependencies]` or remove them.",
          package.manifest_path
        ),
      );
      if let Some(byte_span) = span {
        diagnostic = diagnostic.with_span(byte_span);
      }
      diagnostics.push(diagnostic);
    }
  }
}

fn package_uses_identifier(
  package: &ScannedPackage,
  is_build_section: bool,
  crate_identifier: &str,
) -> bool {
  if is_build_section {
    return package.build_script_identifiers.contains(crate_identifier);
  }
  package
    .code_targets
    .iter()
    .flat_map(|target| target.prod_identifiers_by_file.values())
    .any(|identifiers| identifiers.contains(crate_identifier))
}

fn collect_feature_forwarded_optional_deps(parsed: &toml::Value) -> BTreeSet<String> {
  let mut forwarded = BTreeSet::new();
  let Some(features) = parsed.get("features").and_then(toml::Value::as_table) else {
    return forwarded;
  };
  for value in features.values() {
    let Some(array) = value.as_array() else {
      continue;
    };
    for entry in array {
      if let Some(spec) = entry.as_str()
        && let Some((dep, _feature)) = spec.split_once('/')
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
  dep_value: &toml::Value,
  forwarded: &BTreeSet<String>,
) -> bool {
  dep_value.get("optional").and_then(toml::Value::as_bool) == Some(true)
    && forwarded.contains(dep_key)
}

#[cfg(test)]
#[path = "deps_test.rs"]
mod tests;
