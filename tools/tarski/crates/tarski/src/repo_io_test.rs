use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;

use tarski_core::diagnostics::RepoPath;
use tarski_core::vfs::IgnorePolicy;

use super::{
  discover_repo_files,
  discover_workspace_crate_names,
  is_same_dir,
  peek_ignore_policy_on_disk,
  read_utf8,
  resolve_git_binary,
  run_git_stdout,
  unwrap_git_for_windows_shim,
};

#[test]
fn canonical_dir_comparison_catches_dot_and_separator_aliases() {
  let base = std::env::temp_dir().join(format!("tarski_cwd_canon_{}", std::process::id()));
  let other = std::env::temp_dir().join(format!("tarski_other_canon_{}", std::process::id()));
  fs::create_dir_all(&base).expect("create base");
  fs::create_dir_all(&other).expect("create other");

  let canon = fs::canonicalize(&base).expect("canonicalize base");
  let dot_alias = base.join(".");
  assert!(is_same_dir(&dot_alias, Some(&base), Some(&canon)));
  assert!(!is_same_dir(&other, Some(&base), Some(&canon)));

  drop(fs::remove_dir_all(&base));
  drop(fs::remove_dir_all(&other));
}

#[test]
fn discovers_non_git_workspace_files_crate_names_and_git_binary() {
  let temp = std::env::temp_dir().join(format!("tarski_io_walk_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  fs::create_dir_all(temp.join("crates/app-core/src")).expect("mkdir crate");
  fs::create_dir_all(temp.join("target/debug")).expect("mkdir ignored target");
  fs::write(temp.join("Cargo.toml"), "[workspace]\nmembers = [\"crates/app-core\"]\n")
    .expect("write root cargo");
  fs::write(
    temp.join("crates/app-core/Cargo.toml"),
    "[package]\nname = \"app-core\"\nversion = \"0.1.0\"\n",
  )
  .expect("write crate cargo");
  fs::write(temp.join("crates/app-core/src/lib.rs"), "pub const X: u8 = 1;\n").expect("write lib");
  fs::write(temp.join("target/debug/ignored.txt"), "skip").expect("write ignored");

  let discovered =
    discover_repo_files(&temp, IgnorePolicy::RespectGitignore).expect("discover files");
  assert_eq!(
    discovered,
    [
      RepoPath::new("Cargo.toml"),
      RepoPath::new("crates/app-core/Cargo.toml"),
      RepoPath::new("crates/app-core/src/lib.rs"),
    ]
  );
  assert_eq!(discover_workspace_crate_names(&temp), BTreeSet::from(["app_core".to_owned()]));
  read_utf8(&temp.join("missing.rs")).unwrap_err();
  assert!(resolve_git_binary().expect("git binary").is_absolute());

  let shim = temp.join("Git").join("cmd").join("git.exe");
  let direct = temp.join("Git").join("mingw64").join("bin").join("git.exe");
  fs::create_dir_all(shim.parent().expect("shim dir")).expect("mkdir shim");
  fs::write(&shim, b"shim").expect("write shim");
  assert_eq!(unwrap_git_for_windows_shim(shim.clone()), shim);
  fs::create_dir_all(direct.parent().expect("direct dir")).expect("mkdir direct");
  fs::write(&direct, b"direct").expect("write direct");
  assert_eq!(unwrap_git_for_windows_shim(shim), direct);

  drop(fs::remove_dir_all(&temp));
}

#[test]
fn discover_via_git_prunes_ignored_walk_dirs_even_when_omitted_from_gitignore() {
  let temp = std::env::temp_dir().join(format!("tarski_io_git_prune_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  fs::create_dir_all(temp.join("src")).expect("mkdir src");
  fs::create_dir_all(temp.join(".venv/Lib/site-packages/basedpyright")).expect("mkdir venv");
  fs::create_dir_all(temp.join("sub/target/debug")).expect("mkdir nested target");
  fs::write(temp.join(".gitignore"), "*.log\n").expect("write gitignore without .venv");
  fs::write(temp.join("src/lib.rs"), "pub fn ok() {}\n").expect("write lib");
  fs::write(temp.join("root.log"), "gitignored").expect("write log");
  fs::write(temp.join("tracked.log"), "gitignored but tracked").expect("write tracked log");
  fs::write(temp.join(".venv/Lib/site-packages/basedpyright/package.json"), "{}")
    .expect("write venv package");
  fs::write(temp.join("sub/target/debug/out.rs"), "ignored").expect("write nested target");
  run_git_stdout(&temp, &["init"]).expect("git init");
  run_git_stdout(&temp, &["add", "-f", "tracked.log"]).expect("git add -f tracked.log");

  assert_eq!(peek_ignore_policy_on_disk(&temp), IgnorePolicy::RespectGitignore);
  let discovered =
    discover_repo_files(&temp, IgnorePolicy::RespectGitignore).expect("discover git repo files");
  assert_eq!(
    discovered,
    [RepoPath::new(".gitignore"), RepoPath::new("src/lib.rs"), RepoPath::new("tracked.log")]
  );

  fs::write(temp.join("tarski.toml"), "[general]\nuse_gitignore = false\n")
    .expect("write tarski.toml");
  assert_eq!(peek_ignore_policy_on_disk(&temp), IgnorePolicy::SkipGitignore);
  let all_discovered = discover_repo_files(&temp, IgnorePolicy::SkipGitignore)
    .expect("discover git repo files without gitignore");
  assert!(all_discovered.contains(&RepoPath::new("root.log")));
  assert!(!all_discovered.contains(&RepoPath::new("sub/target/debug/out.rs")));

  drop(fs::remove_dir_all(&temp));
}

struct TempDirGuard(std::path::PathBuf);

impl Drop for TempDirGuard {
  fn drop(&mut self) {
    drop(fs::remove_dir_all(&self.0));
  }
}

const ORACLE_DIRS: &[&str] = &[
  "docs/a/b",
  "logs/nested",
  "logs/deep",
  "nested_star/inner",
  "build",
  "restored",
  "dist",
  "packages/app/sub",
  "other",
  "foo",
  "sub/foo",
  "dir",
  "sub",
];

const ORACLE_ROOT_IGNORE_BODY: &str = "\
# comment
\\#hash.txt
\\!bang.txt
*.log
/root_only.txt
**/generated.rs
docs/**/draft.md
logs/**
nested_star/**/
pre**fix.txt
build/
!build/keep.txt
restored/
!restored/
dist/*
!dist/keep.txt
file_[abc].txt
range_[a-z].txt
neg_[!0-9].txt
caret_[^a-z].txt
close_first_[]a].txt
dash_[-a].txt
digit_[[:digit:]].txt
bogus_[[:bogus:]].txt
unclosed_posix_[[:digit:].txt
lit_[unclosed.txt
esc_\\[unclosed.txt
a[b/c]d
dir/a[b/c]d
foo\\/bar
dangling\\
u??.txt
v[!a][!a].txt
";

const ORACLE_PROBES: &[&str] = &[
  "#hash.txt",
  "!bang.txt",
  "a.log",
  "root_only.txt",
  "other/root_only.txt",
  "generated.rs",
  "other/generated.rs",
  "docs/draft.md",
  "docs/a/b/draft.md",
  "other/draft.md",
  "logs/app.txt",
  "logs/nested/app.txt",
  "nested_star/direct.txt",
  "nested_star/inner/nested.txt",
  "prefix.txt",
  "pre_mid_fix.txt",
  "build/keep.txt",
  "restored/keep.txt",
  "dist/drop.txt",
  "dist/keep.txt",
  "file_b.txt",
  "file_z.txt",
  "range_m.txt",
  "range_M.txt",
  "range_9.txt",
  "neg_x.txt",
  "neg_5.txt",
  "caret_5.txt",
  "caret_m.txt",
  "close_first_].txt",
  "close_first_a.txt",
  "close_first_b.txt",
  "dash_-.txt",
  "dash_a.txt",
  "dash_b.txt",
  "digit_7.txt",
  "digit_a.txt",
  "bogus_b].txt",
  "bogus_:].txt",
  "unclosed_posix_7.txt",
  "unclosed_posix_d.txt",
  "lit_[unclosed.txt",
  "esc_[unclosed.txt",
  "abd",
  "acd",
  "sub/abd",
  "dir/abd",
  "dir/acd",
  "foo/bar",
  "sub/foo/bar",
  "dangling",
  "u\u{00e9}.txt",
  "v\u{00e9}.txt",
  "packages/app/keep.log",
  "packages/app/drop.log",
  "packages/app/local.txt",
  "packages/app/sub/local.txt",
  "packages/app/sub/cache.tmp",
  "packages/app/sub/keep.rs",
];

#[test]
fn gitignore_matcher_agrees_with_git_check_ignore_across_patterns_and_nested_files() {
  let temp = std::env::temp_dir().join(format!("tarski_io_git_oracle_{}", std::process::id()));
  drop(fs::remove_dir_all(&temp));
  let _guard = TempDirGuard(temp.clone());
  let repo = temp.join("repo");
  let empty_home = temp.join("home");
  fs::create_dir_all(&empty_home).unwrap();
  for dir in ORACLE_DIRS {
    fs::create_dir_all(repo.join(dir)).unwrap();
  }

  let bom = String::from_utf8_lossy(&[0xEF, 0xBB, 0xBF]);
  let root_ignore = format!("{bom}{ORACLE_ROOT_IGNORE_BODY}");
  let nested_ignore = "!keep.log\n/local.txt\nsub/*.tmp\n";
  fs::write(repo.join(".gitignore"), &root_ignore).unwrap();
  fs::write(repo.join("packages/app/.gitignore"), nested_ignore).unwrap();
  let init_status = hermetic_git_command(&repo, &empty_home)
    .args(["-c", "init.templateDir=", "init", "--template="])
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::piped())
    .output()
    .unwrap();
  assert!(
    init_status.status.success(),
    "git init failed: {}",
    String::from_utf8_lossy(&init_status.stderr)
  );
  let git_ignored = run_git_check_ignore(&repo, &empty_home, ORACLE_PROBES);

  let vfs = tarski_core::vfs::RepoVfs::from_utf8_memory([
    (".gitignore", root_ignore.as_str()),
    ("packages/app/.gitignore", nested_ignore),
  ]);
  let matcher = tarski_core::vfs::IgnoreMatcher::from_vfs(&vfs, IgnorePolicy::RespectGitignore);
  for probe in ORACLE_PROBES {
    let expected = git_ignored.contains(*probe);
    let actual = matcher.matches_rule(&RepoPath::new(probe));
    assert_eq!(actual, expected, "GitignoreMatcher diverged from `git check-ignore` on '{probe}'");
  }
}

fn run_git_check_ignore(repo_root: &Path, empty_home: &Path, probes: &[&str]) -> BTreeSet<String> {
  let mut child = hermetic_git_command(repo_root, empty_home)
    .args([
      "-c",
      "core.excludesFile=",
      "-c",
      "core.quotePath=false",
      "-c",
      "core.ignorecase=false",
      "check-ignore",
      "--no-index",
      "--stdin",
      "-z",
    ])
    .stdin(std::process::Stdio::piped())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::piped())
    .spawn()
    .unwrap();
  let stdin = child.stdin.as_mut().unwrap();
  for probe in probes {
    stdin.write_all(probe.as_bytes()).unwrap();
    stdin.write_all(&[0]).unwrap();
  }
  let output = child.wait_with_output().unwrap();
  assert!(
    matches!(output.status.code(), Some(0 | 1)),
    "git check-ignore failed (status={:?}): {}",
    output.status.code(),
    String::from_utf8_lossy(&output.stderr)
  );
  String::from_utf8(output.stdout)
    .unwrap()
    .split('\0')
    .filter(|entry| !entry.is_empty())
    .map(str::to_owned)
    .collect()
}

fn hermetic_git_command(repo_root: &Path, empty_home: &Path) -> std::process::Command {
  let git_bin = resolve_git_binary().unwrap();
  let mut command = std::process::Command::new(git_bin);
  for var in super::GIT_REPO_ENV_VARS {
    command.env_remove(var);
  }
  command
    .env("GIT_CONFIG_GLOBAL", empty_home.join("gitconfig"))
    .env("GIT_CONFIG_NOSYSTEM", "1")
    .env("HOME", empty_home)
    .env("USERPROFILE", empty_home)
    .env("XDG_CONFIG_HOME", empty_home)
    .env("APPDATA", empty_home)
    .current_dir(repo_root);
  command
}
