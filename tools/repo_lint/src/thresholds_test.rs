use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::check_thresholds;
use crate::config::{
  GeneralConfig,
  RepoLintConfig,
  Stratum,
  TargetSpec,
  ThresholdSpec,
  TopologyConfig,
};
use crate::repo_io::run_git_stdout;

#[test]
fn rejects_ceiling_increase_key_removal_off_severity_and_equal_count_waiver_swaps() {
  let temp = make_temp_dir("thresholds_anti_ratchet");
  init_base_repo(&temp);

  git(&temp, &["switch", "-c", "feature"]);
  fs::write(temp.join("crates/core/src/lib.rs"), "pub fn b() {}\n").expect("edit s1");
  fs::write(temp.join(".clippy.toml"), "# removed too-many-lines-threshold\n").expect("delete key");
  fs::write(
    temp.join(".oxlintrc.json"),
    "{\"rules\": {\"eslint/complexity\": [\"off\", {\"max\": 10}]}}\n",
  )
  .expect("disable oxlint rule");
  fs::write(
    temp.join("repo_lint_baseline.json"),
    "{\"entries\": {\"crates/core/src/lib.rs\": [\"rust-public-first\"]}}\n",
  )
  .expect("1-for-1 waiver swap");
  fs::write(
    temp.join("project.toml"),
    "[topology]\nallowed_suppression_paths = [\"web-ui/src/cast.ts\"]\n",
  )
  .expect("add project suppression path");
  git(&temp, &["add", "."]);
  git(&temp, &["commit", "--no-gpg-sign", "-m", "attempt anti-ratchet bypasses"]);

  let mut cfg = sample_config();
  cfg.topology.allowed_suppression_paths =
    BTreeSet::from(["crates/core/src/lib.rs".to_owned(), "web-ui/src/cast.ts".to_owned()]);
  let diags = check_thresholds(&temp, &cfg, Some("main")).expect("threshold check");
  let files: BTreeSet<&str> = diags.iter().map(|d| d.file.as_str()).collect();

  assert!(diags.iter().all(|d| d.rule == "threshold-relaxation"));
  assert!(files.contains(".clippy.toml"), "expected deleted key rejection: {diags:?}");
  assert!(files.contains(".oxlintrc.json"), "expected disabled rule rejection: {diags:?}");
  assert!(
    files.contains("repo_lint_baseline.json"),
    "expected 1-for-1 waiver swap rejection: {diags:?}"
  );
  assert!(files.contains("repo_lint.toml"), "expected repo_lint.toml suppression path: {diags:?}");
  assert!(files.contains("project.toml"), "expected project.toml suppression path: {diags:?}");
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn detects_untracked_s1_edits_and_recreated_baseline_while_allowing_s0_only_changes() {
  let temp = make_temp_dir("thresholds_untracked");
  git(&temp, &["init", "-b", "main"]);
  git(&temp, &["config", "user.name", "Test"]);
  git(&temp, &["config", "user.email", "test@example.com"]);

  fs::write(temp.join(".clippy.toml"), "too-many-lines-threshold = 80\n").expect("write clippy");
  fs::write(temp.join("repo_lint.toml"), sample_repo_lint_toml()).expect("write repo_lint");
  git(&temp, &["add", "."]);
  git(&temp, &["commit", "--no-gpg-sign", "-m", "base without baseline.json"]);

  git(&temp, &["switch", "-c", "s0-tune"]);
  fs::write(temp.join(".clippy.toml"), "too-many-lines-threshold = 120\n").expect("relax in s0");
  let cfg = sample_config();
  let s0_only = check_thresholds(&temp, &cfg, Some("main")).expect("s0-only check");
  assert!(s0_only.is_empty(), "S0-only branch may tune thresholds: {s0_only:?}");

  fs::create_dir_all(temp.join("crates/core/src")).expect("mkdir s1");
  fs::write(temp.join("crates/core/src/new_untracked.rs"), "pub fn added() {}\n")
    .expect("untracked s1");
  fs::write(
    temp.join("repo_lint_baseline.json"),
    "{\"entries\": {\"crates/core/src/new_untracked.rs\": [\"colocated-test\"]}}\n",
  )
  .expect("recreate baseline");

  let diags = check_thresholds(&temp, &cfg, Some("main")).expect("untracked s1 check");
  let files: BTreeSet<&str> = diags.iter().map(|d| d.file.as_str()).collect();
  assert!(files.contains(".clippy.toml"));
  assert!(files.contains("repo_lint_baseline.json"));
  drop(fs::remove_dir_all(&temp));
}

fn init_base_repo(temp: &Path) {
  git(temp, &["init", "-b", "main"]);
  git(temp, &["config", "user.name", "Test"]);
  git(temp, &["config", "user.email", "test@example.com"]);

  fs::create_dir_all(temp.join("crates/core/src")).expect("mkdir");
  fs::write(temp.join("crates/core/src/lib.rs"), "pub fn a() {}\n").expect("write s1");
  fs::write(temp.join(".clippy.toml"), "too-many-lines-threshold = 80\n").expect("write clippy");
  fs::write(
    temp.join(".oxlintrc.json"),
    "{\"rules\": {\"eslint/complexity\": [\"error\", {\"max\": 10}]}}\n",
  )
  .expect("write oxlint");
  fs::write(
    temp.join("repo_lint_baseline.json"),
    "{\"entries\": {\"tools/old.py\": [\"py-call-stepdown\"]}}\n",
  )
  .expect("write baseline");
  fs::write(temp.join("repo_lint.toml"), sample_repo_lint_toml()).expect("write repo_lint");
  git(temp, &["add", "."]);
  git(temp, &["commit", "--no-gpg-sign", "-m", "base"]);
}

fn sample_repo_lint_toml() -> &'static str {
  r#"[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
banned_barrel_filenames = ["index.ts"]
banned_extensions = [".js"]
banned_hub_stems = ["utils"]
baseline_path = "repo_lint_baseline.json"
max_directory_stems = 12
max_doc_fence_columns = 100

[topology]
allowed_suppression_paths = ["tools/ci/decoders.py"]
host_packages = []
peer_family_dirs = []
shell_entrypoints = []

[topology.s1_crate_allowed_deps]
"#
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
      project_manifest_path: "project.toml".to_owned(),
    },
    targets: vec![
      TargetSpec {
        id: "s0".to_owned(),
        paths: vec![
          ".clippy.toml".to_owned(),
          ".oxlintrc.json".to_owned(),
          "project.toml".to_owned(),
          "repo_lint_baseline.json".to_owned(),
          "repo_lint.toml".to_owned(),
          "tools/**".to_owned(),
        ],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "s1".to_owned(),
        paths: vec!["crates/**".to_owned(), "web-ui/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "s2".to_owned(),
        paths: vec!["docs/**".to_owned()],
        stratum: Stratum::S2,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig {
      allowed_suppression_paths: BTreeSet::from(["tools/ci/decoders.py".to_owned()]),
      ..TopologyConfig::default()
    },
    thresholds: vec![
      ThresholdSpec {
        file: ".clippy.toml".to_owned(),
        format: "toml".to_owned(),
        keys: vec!["too-many-lines-threshold".to_owned()],
      },
      ThresholdSpec {
        file: ".oxlintrc.json".to_owned(),
        format: "json".to_owned(),
        keys: vec!["rules.eslint/complexity.1.max".to_owned()],
      },
    ],
    ..RepoLintConfig::default()
  }
}

fn make_temp_dir(label: &str) -> PathBuf {
  let unique = format!(
    "repo_lint_{label}_{}_{}",
    std::process::id(),
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
  );
  let dir = std::env::temp_dir().join(unique);
  fs::create_dir_all(&dir).expect("create temp dir");
  dir
}

fn git(repo: &Path, args: &[&str]) {
  drop(run_git_stdout(repo, args).expect("run git"));
}
