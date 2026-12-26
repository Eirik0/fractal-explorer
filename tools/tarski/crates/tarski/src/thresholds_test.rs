use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tarski_core::config::{
  GeneralConfig,
  Stratum,
  TargetSpec,
  TarskiConfig,
  ThresholdSpec,
  TopologyConfig,
};
use tarski_core::diagnostics::RepoPath;

use super::check_thresholds;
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
    temp.join("tarski.toml"),
    sample_tarski_toml().replace("max_file_lines = 800", "max_file_lines = 0"),
  )
  .expect("zero sentinel");
  fs::write(
    temp.join("tarski_waivers.toml"),
    "[entries]\n\"crates/core/src/lib.rs\" = [\"rust-public-first\"]\n",
  )
  .expect("1-for-1 waiver swap");
  fs::write(
    temp.join("project.toml"),
    "[topology]\nallowed_suppression_paths = [\"web-ui/src/cast.ts\"]\n",
  )
  .expect("add project suppression path");
  git(&temp, &["add", "."]);
  git_commit(&temp, "attempt anti-ratchet bypasses");

  let mut config = sample_config();
  config.topology.allowed_suppression_paths =
    BTreeSet::from([RepoPath::new("crates/core/src/lib.rs"), RepoPath::new("web-ui/src/cast.ts")]);
  let diagnostics = check_thresholds(&temp, &config, Some("main")).expect("threshold check");
  let files: BTreeSet<&str> = diagnostics.iter().map(|d| d.file.as_str()).collect();

  assert!(diagnostics.iter().all(|d| d.rule == "threshold-relaxation"));
  assert!(files.contains(".clippy.toml"), "expected deleted key rejection: {diagnostics:?}");
  assert!(files.contains(".oxlintrc.json"), "expected disabled rule rejection: {diagnostics:?}");
  assert!(
    files.contains("tarski_waivers.toml"),
    "expected 1-for-1 waiver swap rejection: {diagnostics:?}"
  );
  assert!(files.contains("tarski.toml"), "expected tarski.toml rejection: {diagnostics:?}");
  assert!(
    diagnostics
      .iter()
      .any(|d| d.file.as_str() == "tarski.toml" && d.message.contains("max_file_lines")),
    "expected non-positive threshold rejection for max_file_lines = 0: {diagnostics:?}"
  );
  assert!(
    files.contains("project.toml"),
    "expected project.toml suppression path: {diagnostics:?}"
  );
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn detects_untracked_s1_edits_and_recreated_waivers_while_allowing_s0_only_changes() {
  let temp = make_temp_dir("thresholds_untracked");
  git(&temp, &["init", "--template=", "-b", "main"]);

  fs::write(temp.join(".clippy.toml"), "too-many-lines-threshold = 80\n").expect("write clippy");
  fs::write(temp.join("tarski.toml"), sample_tarski_toml()).expect("write tarski");
  git(&temp, &["add", "."]);
  git_commit(&temp, "base without waivers.toml");

  fs::write(temp.join(".clippy.toml"), "too-many-lines-threshold = 120\n").expect("relax in s0");
  let config = sample_config();
  let s0_only = check_thresholds(&temp, &config, Some("HEAD")).expect("s0-only check");
  assert!(s0_only.is_empty(), "S0-only branch may tune thresholds: {s0_only:?}");

  fs::create_dir_all(temp.join("crates/core/src")).expect("mkdir s1");
  fs::write(temp.join("crates/core/src/new_untracked.rs"), "pub fn added() {}\n")
    .expect("untracked s1");
  fs::write(
    temp.join("tarski_waivers.toml"),
    "[entries]\n\"crates/core/src/new_untracked.rs\" = [\"colocated-test\"]\n",
  )
  .expect("recreate waivers");

  let diagnostics = check_thresholds(&temp, &config, Some("HEAD")).expect("untracked s1 check");
  let files: BTreeSet<&str> = diagnostics.iter().map(|d| d.file.as_str()).collect();
  assert!(files.contains(".clippy.toml"));
  assert!(files.contains("tarski_waivers.toml"));
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn preserves_existing_waivers_across_staged_git_mv_renames() {
  let temp = make_temp_dir("thresholds_staged_git_mv");
  init_base_repo(&temp);

  fs::create_dir_all(temp.join("web-ui/src")).expect("mkdir web-ui");
  fs::write(temp.join("web-ui/src/app.ts"), "export const x = 1;\n").expect("touch s1");
  git(&temp, &["mv", "tools/old.py", "tools/renamed_old.py"]);
  fs::write(
    temp.join("tarski_waivers.toml"),
    "[entries]\n\"tools/renamed_old.py\" = [\"py-call-stepdown\"]\n",
  )
  .expect("carry waiver to renamed path");

  let config = sample_config();
  let staged_diagnostics =
    check_thresholds(&temp, &config, Some("HEAD")).expect("staged rename check");
  assert!(
    staged_diagnostics.is_empty(),
    "staged git mv waiver carry must pass: {staged_diagnostics:?}"
  );
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn rejects_extra_waiver_rule_added_onto_renamed_path() {
  let temp = make_temp_dir("thresholds_extra_rename_rule");
  init_base_repo(&temp);

  fs::create_dir_all(temp.join("web-ui/src")).expect("mkdir web-ui");
  fs::write(temp.join("web-ui/src/app.ts"), "export const x = 1;\n").expect("touch s1");
  git(&temp, &["mv", "tools/old.py", "tools/renamed_old.py"]);
  fs::write(
    temp.join("tarski_waivers.toml"),
    "[entries]\n\"tools/renamed_old.py\" = [\"py-call-stepdown\", \"py-public-first\"]\n",
  )
  .expect("sneak extra rule onto renamed path");

  let config = sample_config();
  let extra_rule_diagnostics =
    check_thresholds(&temp, &config, Some("HEAD")).expect("extra rule check");
  assert_eq!(extra_rule_diagnostics.len(), 1);
  assert_eq!(extra_rule_diagnostics[0].file.as_str(), "tarski_waivers.toml");
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn preserves_existing_waivers_across_committed_git_mv_renames() {
  let temp = make_temp_dir("thresholds_committed_git_mv");
  init_base_repo(&temp);

  fs::create_dir_all(temp.join("web-ui/src")).expect("mkdir web-ui");
  fs::write(temp.join("web-ui/src/app.ts"), "export const x = 1;\n").expect("touch s1");
  git(&temp, &["mv", "tools/old.py", "tools/renamed_old.py"]);
  fs::write(
    temp.join("tarski_waivers.toml"),
    "[entries]\n\"tools/renamed_old.py\" = [\"py-call-stepdown\"]\n",
  )
  .expect("carry waiver to renamed path");
  git(&temp, &["add", "."]);
  git_commit(&temp, "pure rename commit");

  let config = sample_config();
  let committed_diagnostics =
    check_thresholds(&temp, &config, Some("HEAD~1")).expect("committed rename check");
  assert!(
    committed_diagnostics.is_empty(),
    "committed git mv waiver carry must pass: {committed_diagnostics:?}"
  );
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn preserves_allowed_suppression_path_across_git_mv_and_rejects_duplicates() {
  let temp = make_temp_dir("thresholds_suppression_git_mv");
  init_base_repo(&temp);

  fs::create_dir_all(temp.join("web-ui/src/old_dir")).expect("mkdir old_dir");
  fs::write(
    temp.join("web-ui/src/old_dir/transport.ts"),
    "export function parse(v: unknown): string {\n  return String(v);\n}\n",
  )
  .expect("write transport");
  fs::write(
    temp.join("project.toml"),
    "[topology]\nallowed_suppression_paths = [\"web-ui/src/old_dir/transport.ts\"]\n",
  )
  .expect("write project.toml");
  git(&temp, &["add", "."]);
  git_commit(&temp, "add authorized suppression file");

  fs::create_dir_all(temp.join("web-ui/src/new_dir")).expect("mkdir new_dir");
  git(&temp, &["mv", "web-ui/src/old_dir/transport.ts", "web-ui/src/new_dir/transport.ts"]);
  fs::write(
    temp.join("project.toml"),
    "[topology]\nallowed_suppression_paths = [\"web-ui/src/new_dir/transport.ts\"]\n",
  )
  .expect("update project.toml for rename");

  let mut renamed_config = sample_config();
  renamed_config.topology.allowed_suppression_paths = BTreeSet::from([
    RepoPath::new("tools/ci/decoders.py"),
    RepoPath::new("web-ui/src/new_dir/transport.ts"),
  ]);
  let diagnostics = check_thresholds(&temp, &renamed_config, Some("HEAD")).expect("rename check");
  assert!(diagnostics.is_empty(), "1-for-1 git mv suppression carry must pass: {diagnostics:?}");

  let mut duplicate_config = sample_config();
  duplicate_config.topology.allowed_suppression_paths = BTreeSet::from([
    RepoPath::new("tools/ci/decoders.py"),
    RepoPath::new("web-ui/src/old_dir/transport.ts"),
    RepoPath::new("web-ui/src/new_dir/transport.ts"),
  ]);
  let duplicate_diagnostics =
    check_thresholds(&temp, &duplicate_config, Some("HEAD")).expect("dup check");
  assert_eq!(duplicate_diagnostics.len(), 1);
  assert_eq!(duplicate_diagnostics[0].file.as_str(), "project.toml");
  drop(fs::remove_dir_all(&temp));
}

#[test]
fn guards_binary_asset_extensions_against_s1_additions_while_allowing_tightening_and_s0() {
  let temp = make_temp_dir("thresholds_binary_assets");
  init_base_repo(&temp);

  let base_with_assets = sample_tarski_toml().replace(
    "banned_hub_stems = [\"utils\"]\n",
    "banned_hub_stems = [\"utils\"]\nbinary_asset_extensions = [\".png\", \".webp\"]\n",
  );
  fs::write(temp.join("tarski.toml"), &base_with_assets).expect("write base assets");
  git(&temp, &["add", "."]);
  git_commit(&temp, "configure binary assets");

  // S0-only PR may expand binary_asset_extensions.
  let mut s0_config = sample_config();
  s0_config.general.binary_asset_extensions =
    vec![".png".to_owned(), ".webp".to_owned(), ".woff2".to_owned()];
  let s0_diagnostics = check_thresholds(&temp, &s0_config, Some("HEAD")).expect("s0 binary assets");
  assert!(s0_diagnostics.is_empty(), "S0-only PR may add asset extensions: {s0_diagnostics:?}");

  // Touch Stratum S1: tightening and dot/case-equivalent spellings remain allowed.
  fs::write(temp.join("crates/core/src/lib.rs"), "pub fn b() {}\n").expect("touch s1");
  let mut equivalent_config = sample_config();
  equivalent_config.general.binary_asset_extensions = vec!["PNG".to_owned()];
  let equivalent_diagnostics =
    check_thresholds(&temp, &equivalent_config, Some("HEAD")).expect("equivalent assets");
  assert!(
    equivalent_diagnostics.is_empty(),
    "case/dot-equivalent tightening must pass on S1 PRs: {equivalent_diagnostics:?}"
  );

  // Touch Stratum S1 and add a new extension: rejected as threshold-relaxation.
  let mut bypassed_config = sample_config();
  bypassed_config.general.binary_asset_extensions =
    vec![".png".to_owned(), ".webp".to_owned(), ".ts".to_owned()];
  let bypass_diagnostics =
    check_thresholds(&temp, &bypassed_config, Some("HEAD")).expect("bypass check");
  assert_eq!(bypass_diagnostics.len(), 1, "{bypass_diagnostics:?}");
  assert_eq!(bypass_diagnostics[0].file.as_str(), "tarski.toml");
  assert_eq!(bypass_diagnostics[0].rule, "threshold-relaxation");
  assert!(bypass_diagnostics[0].message.contains("'.ts'"), "{bypass_diagnostics:?}");
  drop(fs::remove_dir_all(&temp));
}

struct SnapshotFile {
  bytes: Vec<u8>,
  relative_path: PathBuf,
}

static BASE_REPO_SNAPSHOT: OnceLock<Vec<SnapshotFile>> = OnceLock::new();

fn init_base_repo(temp: &Path) {
  let snapshot = BASE_REPO_SNAPSHOT.get_or_init(|| {
    let seed = make_temp_dir("thresholds_base_seed");
    populate_base_repo(&seed);
    let mut files = Vec::new();
    snapshot_dir_files(&seed, &seed, &mut files);
    drop(fs::remove_dir_all(&seed));
    files
  });
  for entry in snapshot {
    let destination = temp.join(&entry.relative_path);
    if let Some(parent) = destination.parent() {
      fs::create_dir_all(parent).expect("create snapshot parent");
    }
    fs::write(destination, &entry.bytes).expect("write snapshot file");
  }
}

fn populate_base_repo(temp: &Path) {
  git(temp, &["init", "--template=", "-b", "main"]);

  fs::create_dir_all(temp.join("crates/core/src")).expect("mkdir");
  fs::create_dir_all(temp.join("tools")).expect("mkdir tools");
  fs::write(temp.join("crates/core/src/lib.rs"), "pub fn a() {}\n").expect("write s1");
  fs::write(temp.join("tools/old.py"), "def helper() -> int:\n  return 1\n").expect("write old.py");
  fs::write(temp.join(".clippy.toml"), "too-many-lines-threshold = 80\n").expect("write clippy");
  fs::write(
    temp.join(".oxlintrc.json"),
    "{\"rules\": {\"eslint/complexity\": [\"error\", {\"max\": 10}]}}\n",
  )
  .expect("write oxlint");
  fs::write(
    temp.join("tarski_waivers.toml"),
    "[entries]\n\"tools/old.py\" = [\"py-call-stepdown\"]\n",
  )
  .expect("write waivers");
  fs::write(temp.join("tarski.toml"), sample_tarski_toml()).expect("write tarski");
  git(temp, &["add", "."]);
  git_commit(temp, "base");
}

fn snapshot_dir_files(root: &Path, current: &Path, out: &mut Vec<SnapshotFile>) {
  for entry in fs::read_dir(current).expect("read seed dir") {
    let entry = entry.expect("seed dir entry");
    let path = entry.path();
    if path.is_dir() {
      snapshot_dir_files(root, &path, out);
    } else if path.is_file() {
      let relative_path = path.strip_prefix(root).expect("seed relative path").to_path_buf();
      let bytes = fs::read(&path).expect("read seed file");
      out.push(SnapshotFile { bytes, relative_path });
    }
  }
}

fn sample_tarski_toml() -> &'static str {
  r#"[general]
agents_md_hard_max_bytes = 22000
agents_md_path = "AGENTS.md"
agents_md_soft_max_bytes = 15000
banned_barrel_filenames = ["index.ts"]
banned_extensions = [".js"]
banned_hub_stems = ["utils"]
max_dir_stems = 12
max_doc_fence_columns = 100
max_file_bytes = 46080
max_file_lines = 800
waivers_path = "tarski_waivers.toml"

[topology]
allowed_suppression_paths = ["tools/ci/decoders.py"]
host_packages = []
peer_family_dirs = []
shell_entrypoints = []

[topology.s1_crate_allowed_deps]
"#
}

fn sample_config() -> TarskiConfig {
  TarskiConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["utils".to_owned()],
      binary_asset_extensions: Vec::new(),
      max_dir_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: RepoPath::new("project.toml"),
      use_gitignore: true,
      waivers_path: RepoPath::new("tarski_waivers.toml"),
    },
    targets: vec![
      TargetSpec {
        id: "s0".to_owned(),
        paths: vec![
          ".clippy.toml".to_owned(),
          ".oxlintrc.json".to_owned(),
          "project.toml".to_owned(),
          "tarski_waivers.toml".to_owned(),
          "tarski.toml".to_owned(),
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
      allowed_suppression_paths: BTreeSet::from([RepoPath::new("tools/ci/decoders.py")]),
      ..TopologyConfig::default()
    },
    thresholds: vec![
      ThresholdSpec {
        file: RepoPath::new(".clippy.toml"),
        format: "toml".to_owned(),
        keys: vec!["too-many-lines-threshold".to_owned()],
      },
      ThresholdSpec {
        file: RepoPath::new(".oxlintrc.json"),
        format: "json".to_owned(),
        keys: vec!["rules.eslint/complexity.1.max".to_owned()],
      },
      ThresholdSpec {
        file: RepoPath::new("tarski.toml"),
        format: "toml".to_owned(),
        keys: vec!["general.max_file_lines".to_owned()],
      },
    ],
    ..TarskiConfig::default()
  }
}

fn make_temp_dir(label: &str) -> PathBuf {
  let unique = format!(
    "tarski_{label}_{}_{}",
    std::process::id(),
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos())
  );
  let dir = std::env::temp_dir().join(unique);
  fs::create_dir_all(&dir).expect("create temp dir");
  dir
}

fn git_commit(repo: &Path, message: &str) {
  git(
    repo,
    &[
      "-c",
      "user.name=Test",
      "-c",
      "user.email=test@example.com",
      "commit",
      "--no-gpg-sign",
      "-m",
      message,
    ],
  );
}

fn git(repo: &Path, args: &[&str]) {
  let mut full_args =
    vec!["-c", "core.fsmonitor=false", "-c", "core.autocrlf=false", "-c", "gc.auto=0"];
  full_args.extend_from_slice(args);
  drop(run_git_stdout(repo, &full_args).expect("run git"));
}
