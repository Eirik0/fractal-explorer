use std::collections::{BTreeMap, BTreeSet};
use std::fs;

use super::check_hygiene;
use crate::config::{GeneralConfig, RepoLintConfig, StrataConfig, TopologyConfig, parse_txtar};

#[test]
fn flags_inline_tests_test_prefixes_non_hermetic_imports_tuples_and_suppressions() {
  let archive = r#"
-- crates/lib_a/src/lib.rs --
// ======== Banner ========
// TODO: remove banner
#[cfg(test)]
mod tests {
  use std::net::TcpListener;
  use tokio::time::sleep;
  use tokio::time;
  #[test]
  fn test_bad_prefix() {
    let _ = TcpListener::bind("127.0.0.1:0");
    let _ = sleep;
    let _ = time::sleep;
  }
}
-- fractal-explorer-ui/src/helper.ts --
// @ts-nocheck
export function pairCoords(raw: unknown): readonly [number, number] {
  const arrowPair = (): [string, string] => ["a", "b"];
  void arrowPair;
  return (raw as unknown as [number, number]);
}
-- fractal-explorer-ui/src/worker/worker_transport.ts --
// oxlint-disable
export function decodeTransport(raw: unknown): number {
  return (raw as unknown as number);
}
"#;
  let files_map = parse_txtar(archive);
  let temp = make_temp_dir("hygiene_specimens");
  for (rel, body) in &files_map {
    let full = temp.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write");
  }
  let cfg = sample_config();
  let paths: Vec<String> = files_map.keys().cloned().collect();
  let diags = check_hygiene(&temp, &cfg, &paths).expect("hygiene check");
  let rules: BTreeSet<&str> = diags.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("comment-hygiene"));
  assert!(rules.contains("rust-no-inline-tests"));
  assert!(rules.contains("rust-test-name-prefix"));
  assert!(rules.contains("rust-hermetic-test"));
  assert!(rules.contains("no-suppression"));
  assert!(rules.contains("ts-no-homogeneous-tuple"));
  assert_eq!(
    diags.iter().filter(|d| d.rule == "ts-no-homogeneous-tuple").count(),
    2,
    "expected both export function and arrow helper tuple returns to fire: {diags:?}"
  );
  assert_eq!(
    diags.iter().filter(|d| d.rule == "no-suppression").count(),
    3,
    "expected @ts-nocheck, helper cast, and worker_transport oxlint-disable to fire: {diags:?}"
  );
  assert!(
    diags.iter().filter(|d| d.rule == "rust-hermetic-test").count() >= 3,
    "expected std::net, use tokio::time::sleep, and time::sleep to fire: {diags:?}"
  );
  drop(fs::remove_dir_all(&temp));
}

fn sample_config() -> RepoLintConfig {
  RepoLintConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: "AGENTS.md".to_owned(),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["utils".to_owned()],
      baseline_path: "repo_lint_baseline.json".to_owned(),
      max_directory_stems: 12,
      max_doc_fence_columns: 100,
    },
    strata: StrataConfig {
      s0: vec![".clippy.toml".to_owned(), "repo_lint.toml".to_owned()],
      s1: vec!["crates/**".to_owned(), "fractal-explorer-ui/**".to_owned()],
      s2: vec!["docs/**".to_owned()],
    },
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::from([
        "fractal-explorer-ui/src/worker/worker_transport.ts".to_owned(),
      ]),
      host_packages: BTreeSet::from(["crates/fractal_server".to_owned()]),
      peer_family_dirs: BTreeSet::new(),
      s1_crate_allowed_deps: BTreeMap::new(),
      s2_smoke_tests: BTreeSet::new(),
      shell_entrypoints: BTreeSet::new(),
    },
    thresholds: Vec::new(),
    contracts: Vec::new(),
  }
}

fn make_temp_dir(label: &str) -> std::path::PathBuf {
  let unique = format!(
    "repo_lint_{label}_{}_{}",
    std::process::id(),
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
  );
  let dir = std::env::temp_dir().join(unique);
  fs::create_dir_all(&dir).expect("create temp dir");
  dir
}
