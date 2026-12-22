use crate::config::TarskiConfig;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn flags_test_only_prod_dependencies_while_allowing_macro_attr_and_example_usage() {
  let archive = r#"
-- crates/demo/Cargo.toml --
[package]
name = "demo"
version = "0.1.0"
edition = "2024"

[dependencies]
alpha-core = "1.0"
beta-json = "1.0"
gamma-attr = "1.0"
delta-example = "1.0"
test-only-crate = "1.0"

[dev-dependencies]
proptest = "1.0"
-- crates/demo/src/lib.rs --
use alpha_core::Value;

#[gamma_attr::mark]
pub fn build() -> Value {
  beta_json::emit!(Value::default())
}

#[cfg(test)]
mod tests {
  #[test]
  fn uses_test_only_crate() {
    let _ = test_only_crate::probe();
  }
}
-- crates/demo/examples/bench.rs --
fn main() {
  let _ = delta_example::run();
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = TarskiConfig::default();

  let vfs_diags: Vec<_> = crate::check_vfs_raw(&vfs, &cfg)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-dep")
    .collect();
  assert_eq!(vfs_diags.len(), 1, "{vfs_diags:?}");
  assert_eq!(vfs_diags[0].file.as_str(), "crates/demo/Cargo.toml");
  assert!(vfs_diags[0].message.contains("'test-only-crate'"));

  let cargo_path = crate::diagnostics::RepoPath::new("crates/demo/Cargo.toml");
  let raw = vfs.read_utf8(&cargo_path).expect("Cargo.toml");
  let sp = vfs_diags[0].span.expect("span");
  assert_eq!(&raw[sp.start()..sp.end()], "test-only-crate");

  let file_diags: Vec<_> = crate::check_file(&vfs, &cfg, &cargo_path)
    .expect("check_file")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-dep")
    .collect();
  assert_eq!(file_diags, vfs_diags);
}

#[test]
fn flags_orphaned_build_deps_and_tracks_build_script_and_custom_bin_submodules() {
  let archive = r#"
-- crates/orphan/Cargo.toml --
[package]
name = "orphan"
version = "0.1.0"
edition = "2024"

[build-dependencies]
dead-build-dep = "1.0"
-- crates/orphan/src/lib.rs --
pub fn ok() -> u32 { 1 }
-- crates/active/Cargo.toml --
[package]
name = "active"
version = "0.1.0"
edition = "2024"
autobins = false

[[bin]]
name = "runner"
path = "src/bin/runner.rs"

[dependencies]
bin-sub-dep = "1.0"

[build-dependencies]
live-build-dep = "1.0"
-- crates/active/build.rs --
mod build_helper;
fn main() {
  build_helper::generate();
}
-- crates/active/build_helper.rs --
pub(crate) fn generate() {
  let _ = live_build_dep::run();
}
-- crates/active/src/bin/runner.rs --
mod cli_helper;
fn main() {
  cli_helper::run();
}
-- crates/active/src/bin/cli_helper.rs --
pub(crate) fn run() {
  let _ = bin_sub_dep::exec();
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let cfg = TarskiConfig::default();

  let diags: Vec<_> = crate::check_vfs_raw(&vfs, &cfg)
    .expect("check_vfs_raw")
    .into_iter()
    .filter(|d| d.rule == "rust-test-only-dep")
    .collect();
  assert_eq!(diags.len(), 1, "{diags:?}");
  assert_eq!(diags[0].file.as_str(), "crates/orphan/Cargo.toml");
  assert!(diags[0].message.contains("'dead-build-dep'"), "{diags:?}");
}
