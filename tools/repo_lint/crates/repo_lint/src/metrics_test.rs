use std::collections::BTreeSet;
use std::fs;

use repo_lint_core::config::{
  ContractSpec,
  GeneralConfig,
  RepoLintConfig,
  Stratum,
  TargetSpec,
  TopologyConfig,
};

use super::run_metrics;

#[test]
fn formats_telemetry_sections_and_counts_rust_expect_attributes() {
  let temp = std::env::temp_dir().join(format!("repo_lint_metrics_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  fs::create_dir_all(temp.join("crates/demo/src")).expect("mkdir");
  fs::write(
    temp.join("crates/demo/src/lib.rs"),
    "#[expect(dead_code, reason = \"demo\")]\nfn hidden() {}\npub fn api() {}\n#[cfg(test)]\nfn hook() {}\n",
  )
  .expect("write");
  fs::write(temp.join("crates/demo/src/giant.rs"), "pub const X: u32 = 1;\n".repeat(505))
    .expect("write");
  fs::write(temp.join("crates/demo/src/protocol_api.ts"), "export type X = 1;\n".repeat(520))
    .expect("write");
  fs::write(
    temp.join("custom_waivers.toml"),
    "[entries]\n\"crates/demo/src/lib.rs\" = [\"rust-public-first\"]\n",
  )
  .expect("write waivers");

  let cfg = RepoLintConfig {
    contracts: vec![ContractSpec {
      constants: Vec::new(),
      output: "crates/demo/src/protocol_api.ts".to_owned(),
      sources: Vec::new(),
      types: Vec::new(),
    }],
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      baseline_path: "custom_waivers.toml".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 100,
      project_manifest_path: "project.toml".to_owned(),
      ..GeneralConfig::default()
    },
    targets: vec![TargetSpec {
      id: "crates".to_owned(),
      paths: vec!["crates/**".to_owned()],
      stratum: Stratum::S1,
      ..TargetSpec::default()
    }],
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::from(["tools/ci/decoders.py".to_owned()]),
      ..TopologyConfig::default()
    },
    ..RepoLintConfig::default()
  };

  let report = run_metrics(&temp, &cfg).expect("metrics");
  assert!(report.contains("Rust #[expect(...)]:         1"));
  assert!(report.contains("Rust #[cfg(test)] prod fns:  1"));
  assert!(report.contains("allowed_suppression_paths:   1"));
  assert!(report.contains("custom_waivers.toml:         1"), "{report}");
  assert!(report.contains("Rust:       1 pub/restricted vs. 1 private"));
  assert!(report.contains("505 lines  crates/demo/src/giant.rs"), "{report}");
  assert!(!report.contains("protocol_api.ts"), "{report}");
  drop(fs::remove_dir_all(&temp));
}
