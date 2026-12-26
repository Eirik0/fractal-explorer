use crate::diagnostics::{RepoPath, TarskiError};
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

const MINIMAL_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";

#[test]
fn check_file_surfaces_duplicate_crate_and_toolchain_drift_on_peer_manifests() {
  let archive = r#"
-- tarski.toml --
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = "tarski_waivers.toml"
-- .clippy.toml --
allowed-duplicate-crates = ["foo", "bar"]
-- deny.toml --
[bans]
skip = [{ crate = "foo@1.0.0" }]
-- mise.toml --
[tools]
"aqua:EmbarkStudios/cargo-deny" = "0.19.0"
"aqua:astral-sh/uv" = "0.10.0"
"aqua:casey/just" = "1.46.0"
"aqua:nextest-rs/nextest/cargo-nextest" = "0.9.130"
"core:node" = "24.14.0"
"core:python" = "3.15.0"
-- .github/ci.toml --
[env]
NODE_VERSION = "24.13.0"
PYTHON_VERSION = "3.15.0"
UV_VERSION = "0.9.0"
[toolchains.cargo-deny]
with = { tool = "cargo-deny@0.19.0" }
[toolchains.cargo-nextest]
with = { tool = "cargo-nextest@0.9.130" }
[toolchains.just]
with = { tool = "just@1.45.0" }
-- .github/workflows/release.yaml --
env:
  NODE_VERSION: "24.14.0"
  PYTHON_VERSION: "3.14.0"
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = crate::config::load_config_from_vfs(&vfs).expect("load cfg");

  let clippy_path = RepoPath::new(".clippy.toml");
  let deny_path = RepoPath::new("deny.toml");
  let mise_path = RepoPath::new("mise.toml");
  let ci_path = RepoPath::new(".github/ci.toml");
  let release_path = RepoPath::new(".github/workflows/release.yaml");

  let clippy_diagnostics =
    crate::check_file(&vfs, &config, &clippy_path).expect("clippy check_file");
  let clippy_sync =
    clippy_diagnostics.iter().find(|d| d.rule == "duplicate-crate-sync").unwrap_or_else(|| {
      panic!("expected duplicate-crate-sync on .clippy.toml: {clippy_diagnostics:?}")
    });
  assert_eq!(clippy_sync.file, clippy_path);
  assert_eq!(clippy_sync.waiver_target.as_ref(), Some(&deny_path));

  let release_diagnostics =
    crate::check_file(&vfs, &config, &release_path).expect("release check_file");
  let release_toolchain: Vec<_> =
    release_diagnostics.iter().filter(|d| d.rule == "toolchain-parity").collect();
  assert_eq!(release_toolchain.len(), 1, "only PYTHON_VERSION drifted: {release_diagnostics:?}");
  assert!(release_toolchain[0].message.contains("PYTHON_VERSION"));
  assert_eq!(release_toolchain[0].waiver_target.as_ref(), Some(&mise_path));

  let ci_diagnostics = crate::check_file(&vfs, &config, &ci_path).expect("ci check_file");
  assert!(
    ci_diagnostics
      .iter()
      .any(|d| d.rule == "toolchain-parity" && d.message.contains("NODE_VERSION")),
    "expected NODE_VERSION drift on .github/ci.toml: {ci_diagnostics:?}"
  );
  assert!(
    ci_diagnostics.iter().any(|d| d.rule == "toolchain-parity" && d.message.contains("'just'")),
    "expected just drift on .github/ci.toml: {ci_diagnostics:?}"
  );

  let mise_diagnostics = crate::check_file(&vfs, &config, &mise_path).expect("mise check_file");
  let mise_just = mise_diagnostics
    .iter()
    .find(|d| d.rule == "toolchain-parity" && d.message.contains("'just'"))
    .unwrap_or_else(|| panic!("expected just drift on mise.toml: {mise_diagnostics:?}"));
  assert_eq!(mise_just.waiver_target.as_ref(), Some(&ci_path));
}

#[test]
fn isolates_peer_toml_parse_errors_in_check_file_while_preserving_focus_and_batch_errors() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    (
      ".clippy.toml",
      "[[disallowed-methods]]\npath = \"z::fn\"\n\n[[disallowed-methods]]\npath = \"a::fn\"\n",
    ),
    ("deny.toml", "[bans\nbroken = "),
    ("mise.toml", "[tools\nbroken = "),
    (".github/ci.toml", "[env]\nNODE_VERSION = \"24.14.0\"\n"),
    (".github/workflows/release.yaml", "env:\n  NODE_VERSION: \"24.14.0\"\n"),
  ]);
  let config = crate::config::load_config_from_vfs(&vfs).expect("load cfg");

  let clippy_path = RepoPath::new(".clippy.toml");
  let deny_path = RepoPath::new("deny.toml");
  let release_path = RepoPath::new(".github/workflows/release.yaml");
  let mise_path = RepoPath::new("mise.toml");

  let clippy_diagnostics = crate::check_file(&vfs, &config, &clippy_path)
    .expect("broken peer deny.toml must not abort .clippy.toml checks");
  assert!(
    clippy_diagnostics.iter().any(|d| d.rule == "config-sorted"),
    "expected .clippy.toml config-sorted to still fire: {clippy_diagnostics:?}"
  );

  let release_diagnostics = crate::check_file(&vfs, &config, &release_path)
    .expect("broken peer mise.toml must not abort release.yaml checks");
  assert!(release_diagnostics.is_empty(), "{release_diagnostics:?}");

  assert!(
    matches!(
      crate::check_file(&vfs, &config, &deny_path),
      Err(TarskiError::Parse { ref path, .. }) if path == &deny_path
    ),
    "focused malformed deny.toml must still return TarskiError::Parse"
  );
  assert!(
    matches!(
      crate::check_file(&vfs, &config, &mise_path),
      Err(TarskiError::Parse { ref path, .. }) if path == &mise_path
    ),
    "focused malformed mise.toml must still return TarskiError::Parse"
  );
  assert!(
    matches!(crate::check_vfs_raw(&vfs, &config), Err(TarskiError::Parse { .. })),
    "batch check_vfs_raw must still return TarskiError::Parse on malformed TOML"
  );
}

#[test]
fn standalone_rust_toolchain_toml_has_batch_and_check_file_parity() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("rust-toolchain.toml", "[toolchain]\nchannel = \"stable\"\n"),
  ]);
  let config = crate::config::load_config_from_vfs(&vfs).expect("load cfg");
  let toolchain_path = RepoPath::new("rust-toolchain.toml");

  let batch: Vec<_> = crate::check_vfs_raw(&vfs, &config)
    .expect("batch")
    .into_iter()
    .filter(|d| d.file == toolchain_path)
    .collect();
  let single = crate::check_file(&vfs, &config, &toolchain_path).expect("single");

  assert_eq!(batch.len(), 1, "standalone rust-toolchain.toml must fail in batch mode: {batch:?}");
  assert_eq!(batch[0].rule, "toolchain-parity");
  assert_eq!(batch, single, "batch and check_file must match for standalone rust-toolchain.toml");
}

#[test]
fn enforces_rust_stable_toolchain_lockstep_between_rust_toolchain_toml_and_release_yaml() {
  let toolchain_path = RepoPath::new("rust-toolchain.toml");
  let release_path = RepoPath::new(".github/workflows/release.yaml");

  let synced = RepoVfs::from_utf8_memory([
    ("tarski.toml", MINIMAL_POLICY),
    ("rust-toolchain.toml", "[toolchain]\nchannel = \"1.100.1\"\n"),
    (
      ".github/workflows/release.yaml",
      "env:\n\n  # pinned Rust stable channel\n  RUST_STABLE_TOOLCHAIN: \"1.100.1\"\njobs:\n  build:\n    runs-on: ubuntu-latest\n",
    ),
  ]);
  let config = crate::config::load_config_from_vfs(&synced).expect("load cfg");
  assert_eq!(crate::check_file(&synced, &config, &toolchain_path).unwrap(), Vec::new());
  assert_eq!(crate::check_file(&synced, &config, &release_path).unwrap(), Vec::new());
  assert_eq!(crate::check_vfs_raw(&synced, &config).unwrap(), Vec::new());

  let drifted = synced.with_overlay(
    &release_path,
    b"env:\n  RUST_STABLE_TOOLCHAIN: \"1.99.0\"\njobs:\n  build:\n    runs-on: ubuntu-latest\n"
      .to_vec(),
  );
  let batch = crate::check_vfs_raw(&drifted, &config).unwrap();
  assert_eq!(batch.len(), 1, "{batch:?}");
  assert_eq!(batch[0].file, toolchain_path);
  assert_eq!(batch[0].rule, "toolchain-parity");
  assert!(batch[0].message.contains("RUST_STABLE_TOOLCHAIN"));

  let toolchain_single = crate::check_file(&drifted, &config, &toolchain_path).unwrap();
  assert_eq!(toolchain_single, batch);

  let release_single = crate::check_file(&drifted, &config, &release_path).unwrap();
  assert_eq!(release_single.len(), 1, "{release_single:?}");
  assert_eq!(release_single[0].file, release_path);
  assert_eq!(release_single[0].waiver_target.as_ref(), Some(&toolchain_path));
  assert!(release_single[0].message.contains("RUST_STABLE_TOOLCHAIN"));

  let commented_out = synced.with_overlay(
    &release_path,
    b"env:\n  # RUST_STABLE_TOOLCHAIN: \"1.100.1\"\njobs:\n  build:\n    runs-on: ubuntu-latest\n"
      .to_vec(),
  );
  let missing_diagnostics = crate::check_file(&commented_out, &config, &release_path).unwrap();
  assert_eq!(missing_diagnostics.len(), 1, "{missing_diagnostics:?}");
  assert!(missing_diagnostics[0].message.contains("<missing>"));

  let broken_peer = synced.with_overlay(&toolchain_path, b"[toolchain\nbroken = ".to_vec());
  assert_eq!(crate::check_file(&broken_peer, &config, &release_path).unwrap(), Vec::new());

  let binary_release = synced.with_overlay(&release_path, vec![0xff, 0xfe]);
  assert_eq!(crate::check_file(&binary_release, &config, &toolchain_path).unwrap(), Vec::new());
  assert!(matches!(
    crate::check_file(&binary_release, &config, &release_path),
    Err(TarskiError::Parse { ref path, .. }) if path == &release_path
  ));
  assert!(matches!(
    crate::check_vfs_raw(&binary_release, &config),
    Err(TarskiError::Parse { ref path, .. }) if path == &release_path
  ));
}
