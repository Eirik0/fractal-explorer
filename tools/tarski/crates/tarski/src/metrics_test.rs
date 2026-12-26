use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use tarski_core::config::{
  ContractSpec,
  GeneralConfig,
  Stratum,
  TargetSpec,
  TarskiConfig,
  TopologyConfig,
};
use tarski_core::diagnostics::RepoPath;

use super::run_metrics;

#[test]
fn formats_telemetry_sections_and_counts_rust_expect_attributes() {
  let temp = std::env::temp_dir().join(format!("tarski_metrics_{}", std::process::id()));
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
  fs::create_dir_all(temp.join("tools/crowded")).expect("mkdir tools");
  for i in 0..10 {
    fs::write(temp.join(format!("tools/crowded/mod_{i}.py")), "X = 1\n").expect("write mod");
  }
  for i in 0..5 {
    fs::write(temp.join(format!("tools/crowded/icon_{i}.png")), [0x89, b'P', b'N', b'G'])
      .expect("write png");
  }
  fs::write(temp.join("tools/crowded/large_tool.py"), "X = 1\n".repeat(605)).expect("write tool");
  fs::write(
    temp.join("custom_waivers.toml"),
    "[entries]\n\"crates/demo/src/lib.rs\" = [\"rust-public-first\"]\n",
  )
  .expect("write waivers");

  let config = TarskiConfig {
    contracts: vec![ContractSpec {
      constants: Vec::new(),
      manifest_constants: BTreeMap::new(),
      output: RepoPath::new("crates/demo/src/protocol_api.ts"),
      sources: Vec::new(),
      types: Vec::new(),
    }],
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      binary_asset_extensions: vec![".png".to_owned()],
      max_dir_stems: 12,
      max_doc_fence_columns: 100,
      project_manifest_path: RepoPath::new("project.toml"),
      waivers_path: RepoPath::new("custom_waivers.toml"),
      ..GeneralConfig::default()
    },
    targets: vec![
      TargetSpec {
        id: "crates".to_owned(),
        paths: vec!["crates/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "tools".to_owned(),
        paths: vec!["tools/**".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::from([RepoPath::new("tools/ci/decoders.py")]),
      checked_dir_roots: BTreeSet::from([RepoPath::new("tools")]),
      ..TopologyConfig::default()
    },
    ..TarskiConfig::default()
  };

  let report = run_metrics(&temp, &config).expect("metrics");
  assert!(report.contains("Rust #[expect(...)]:         1"));
  assert!(report.contains("Rust #[cfg(test)] prod fns:  1"));
  assert!(report.contains("allowed_suppression_paths:   1"));
  assert!(report.contains("custom_waivers.toml:         1"), "{report}");
  assert!(report.contains("Rust:       1 pub/restricted vs. 1 private"));
  assert!(report.contains("505 lines  crates/demo/src/giant.rs"), "{report}");
  assert!(report.contains("605 lines  tools/crowded/large_tool.py"), "{report}");
  assert!(report.contains("11 / 12  tools/crowded  [near-ceiling]"), "{report}");
  assert!(!report.contains("protocol_api.ts"), "{report}");
  drop(fs::remove_dir_all(&temp));
}
