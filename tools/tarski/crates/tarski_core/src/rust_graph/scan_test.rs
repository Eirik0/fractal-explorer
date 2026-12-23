use syn::Item;

use super::{collect_prod_identifiers_in_file, scan_package_targets, span_to_byte_span};
use crate::config::TarskiConfig;
use crate::rules::text_fix::LineIndex;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn collects_macro_attribute_and_serde_string_path_identifiers_while_skipping_cfg_test_items() {
  let source = "\
// π prefix comment
#[derive(serde::Serialize)]
#[serde(default = \"crate::defaults::default_port\", with = \"serde_bytes\")]
#[cfg(feature = \"ignored_cfg_token\")]
#[allow(clippy::too_many_lines)]
pub fn live() -> u32 {
  custom_macro!(inner_token::VALUE)
}

#[cfg(test)]
fn only_in_tests() {
  let _ = test_only_crate::probe();
}
";
  let parsed = syn::parse_file(source).expect("parse rust");
  let identifiers = collect_prod_identifiers_in_file(&parsed);
  assert!(identifiers.contains("serde"));
  assert!(identifiers.contains("Serialize"));
  assert!(identifiers.contains("defaults"));
  assert!(identifiers.contains("default_port"));
  assert!(identifiers.contains("serde_bytes"));
  assert!(identifiers.contains("custom_macro"));
  assert!(identifiers.contains("inner_token"));
  assert!(identifiers.contains("VALUE"));
  assert!(!identifiers.contains("ignored_cfg_token"));
  assert!(!identifiers.contains("test_only_crate"));
  assert!(!identifiers.contains("probe"));

  let lines = LineIndex::new(source);
  let Item::Fn(live_fn) = &parsed.items[0] else {
    panic!("expected Item::Fn");
  };
  let (line, span) = span_to_byte_span(source, &lines, live_fn.sig.ident.span()).expect("span");
  assert_eq!(line, 6);
  assert_eq!(&source[span.start()..span.end()], "live");
}

#[test]
fn resolves_non_lib_crate_root_submodules_root_build_script_and_bin_cycles() {
  let archive = r#"
-- Cargo.toml --
[package]
name = "root_pkg"
version = "0.1.0"
edition = "2024"
autobins = false

[[bin]]
name = "cli"
path = "src/bin/cli.rs"
-- build.rs --
mod codegen;
fn main() {
  codegen::emit();
}
-- codegen.rs --
pub(crate) fn emit() {
  let _ = build_dep::run();
}
-- src/bin/cli.rs --
mod alpha;
mod beta;
fn main() {
  let _ = alpha::one() + beta::two();
}
-- src/bin/alpha.rs --
use crate::beta::two;
pub(crate) fn one() -> u32 {
  two()
}
-- src/bin/beta.rs --
use crate::alpha::one;
pub(crate) fn two() -> u32 {
  one()
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let package = scan_package_targets(&vfs, &crate::diagnostics::RepoPath::new("Cargo.toml"))
    .expect("scan")
    .expect("package");
  assert_eq!(package.code_targets.len(), 1);
  let files: Vec<&str> =
    package.code_targets[0].mod_files.values().map(crate::diagnostics::RepoPath::as_str).collect();
  assert!(files.contains(&"src/bin/cli.rs"), "{files:?}");
  assert!(files.contains(&"src/bin/alpha.rs"), "{files:?}");
  assert!(files.contains(&"src/bin/beta.rs"), "{files:?}");
  assert!(
    package.build_script_identifiers.contains("build_dep"),
    "{:?}",
    package.build_script_identifiers
  );
  assert!(package.code_targets[0].mod_files.values().all(|p| !p.as_str().starts_with('/')));

  let diagnostics: Vec<_> = crate::check_vfs_raw(&vfs, &TarskiConfig::default())
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "rust-mod-cycle")
    .collect();
  assert_eq!(diagnostics.len(), 1, "bin target module cycle must be detected: {diagnostics:?}");
}

#[test]
fn discover_mod_tree_terminates_on_cyclic_path_attributes() {
  let archive = r#"
-- Cargo.toml --
[package]
name = "loop_pkg"
version = "0.1.0"
edition = "2024"
-- src/lib.rs --
#[path = "lib.rs"]
mod self_loop;
#[path = "alpha.rs"]
mod alpha;
-- src/alpha.rs --
#[path = "beta.rs"]
mod beta;
-- src/beta.rs --
#[path = "alpha.rs"]
mod back_to_alpha;
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let package = scan_package_targets(&vfs, &crate::diagnostics::RepoPath::new("Cargo.toml"))
    .expect("cyclic #[path] must terminate cleanly")
    .expect("package");
  assert_eq!(package.code_targets.len(), 1);
  let files: Vec<&str> =
    package.code_targets[0].mod_files.values().map(crate::diagnostics::RepoPath::as_str).collect();
  assert!(files.contains(&"src/lib.rs"), "{files:?}");
  assert!(files.contains(&"src/alpha.rs"), "{files:?}");
  assert!(files.contains(&"src/beta.rs"), "{files:?}");
}
