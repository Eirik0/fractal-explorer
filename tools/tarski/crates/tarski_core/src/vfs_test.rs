use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{IgnoreMatcher, IgnorePolicy, RepoVfs, scan_empty_dirs_on_disk, walk_repo_files};
use crate::diagnostics::RepoPath;

fn temp_dir(tag: &str) -> PathBuf {
  let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
  let dir = std::env::temp_dir().join(format!("tarski_vfs_{tag}_{}_{nanos}", std::process::id()));
  fs::create_dir_all(&dir).unwrap();
  dir
}

#[test]
fn memory_vfs_normalizes_paths_derives_dirs_and_supports_overlays() {
  let vfs = RepoVfs::from_utf8_memory([("./src\\a\\mod_x.rs", "pub fn x() {}\n")]);
  let mod_x = RepoPath::new("src/a/mod_x.rs");
  assert_eq!(vfs.files(), std::slice::from_ref(&mod_x));
  let empty_paths: &[RepoPath] = &[];
  assert_eq!(vfs.files_with_prefix("./src\\a/"), std::slice::from_ref(&mod_x));
  assert_eq!(vfs.files_with_prefix("src/b/"), empty_paths);
  assert_eq!(vfs.files_with_prefix("./"), std::slice::from_ref(&mod_x));
  assert!(vfs.find_file("src/a/").is_none());
  assert!(vfs.find_file("src/a/mod_x.rs/").is_none());
  let found = vfs.find_file("src/./a/mod_x.rs").expect("canonical lookup");
  assert!(found.ptr_eq(&vfs.files()[0]), "find_file must borrow VFS-owned Arc");
  assert!(vfs.is_file(&mod_x));
  assert!(vfs.is_dir("src"));
  assert!(vfs.is_dir("src/a"));
  assert!(vfs.exists("src/a/"));
  assert!(!vfs.exists("src/a/mod_x.rs/"));
  assert_eq!(vfs.read_utf8(&mod_x).unwrap(), "pub fn x() {}\n");

  let overlaid = vfs.with_overlay(&mod_x, b"pub fn y() {}\n".to_vec());
  assert_eq!(overlaid.read_utf8(&mod_x).unwrap(), "pub fn y() {}\n");
  assert_eq!(vfs.read_utf8(&mod_x).unwrap(), "pub fn x() {}\n");
}

#[test]
fn memory_vfs_handles_binary_bytes_and_rejects_invalid_utf8_reads() {
  let bin = RepoPath::new("bin.dat");
  let vfs = RepoVfs::default().with_overlay(&bin, vec![0xff, 0xfe]);
  let missing = RepoPath::new("missing.txt");
  assert_eq!(vfs.read_bytes(&bin), Some(&[0xff_u8, 0xfe_u8][..]));
  assert!(matches!(vfs.read_utf8(&bin), Err(crate::diagnostics::TarskiError::Parse { .. })));
  assert!(matches!(vfs.read_utf8(&missing), Err(crate::diagnostics::TarskiError::Io { .. })));
}

#[test]
fn disk_vfs_and_empty_dir_scan_ignore_build_dirs() {
  let root = temp_dir("disk");
  fs::create_dir_all(root.join("src/empty_leaf")).unwrap();
  fs::create_dir_all(root.join("src/.cache/empty_shard")).unwrap();
  fs::create_dir_all(root.join("src/target/empty_build")).unwrap();
  fs::create_dir_all(root.join(".cache/check")).unwrap();
  fs::create_dir_all(root.join("target")).unwrap();
  fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
  fs::write(root.join(".cache/check/ignored.json"), "{}").unwrap();
  fs::write(root.join("target/ignored.rs"), "ignored").unwrap();

  let empty = scan_empty_dirs_on_disk(
    &root,
    &BTreeSet::from([RepoPath::new("src")]),
    IgnorePolicy::RespectGitignore,
  )
  .unwrap();
  assert_eq!(empty, vec![RepoPath::new("src/empty_leaf")]);

  let discovered = walk_repo_files(&root, IgnorePolicy::RespectGitignore).unwrap();
  assert_eq!(discovered, vec![RepoPath::new("src/lib.rs")]);
  let vfs = RepoVfs::from_disk_paths(&root, &discovered).unwrap().with_empty_dirs(vec![
    RepoPath::new("src/empty_leaf"),
    RepoPath::new("src/other_empty"),
    RepoPath::new("deep/nested/empty"),
  ]);
  assert_eq!(vfs.files(), &[RepoPath::new("src/lib.rs")]);
  assert_eq!(
    vfs.empty_dirs(),
    &[
      RepoPath::new("deep/nested/empty"),
      RepoPath::new("src/empty_leaf"),
      RepoPath::new("src/other_empty"),
    ]
  );
  assert!(vfs.is_dir("src/empty_leaf"));
  assert!(vfs.is_dir("deep"));
  assert!(vfs.is_dir("deep/nested"));
  assert!(vfs.is_dir("deep/nested/empty"));

  let new_mod = RepoPath::new("src/empty_leaf/new_mod.rs");
  let populated = vfs.with_overlay(&new_mod, b"pub fn z() {}\n".to_vec());
  assert_eq!(
    populated.empty_dirs(),
    &[RepoPath::new("deep/nested/empty"), RepoPath::new("src/other_empty")]
  );
  assert!(populated.is_file(&new_mod));

  let exact_replaced =
    populated.with_overlay(&RepoPath::new("src/other_empty"), b"file\n".to_vec());
  assert_eq!(exact_replaced.empty_dirs(), &[RepoPath::new("deep/nested/empty")]);

  drop(fs::remove_dir_all(&root));
}

#[test]
fn disk_vfs_honors_root_nested_gitignore_and_use_gitignore_toggle() {
  let root = temp_dir("gitignore");
  fs::create_dir_all(root.join("src/generated/empty_nested")).unwrap();
  fs::create_dir_all(root.join("packages/app")).unwrap();
  fs::create_dir_all(root.join(".venv/Lib/site-packages/basedpyright")).unwrap();
  fs::write(root.join(".gitignore"), "*.log\ngenerated/\n").unwrap();
  fs::write(root.join("packages/app/.gitignore"), "!keep.log\n").unwrap();
  fs::write(root.join("root.log"), "ignored").unwrap();
  fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
  fs::write(root.join("src/generated/code.rs"), "ignored").unwrap();
  fs::write(root.join("packages/app/keep.log"), "kept by nested negation").unwrap();
  fs::write(root.join("packages/app/drop.log"), "ignored by root").unwrap();
  fs::write(root.join(".venv/Lib/site-packages/basedpyright/package.json"), "{}").unwrap();

  let enabled_files = walk_repo_files(&root, IgnorePolicy::RespectGitignore).unwrap();
  let enabled = RepoVfs::from_disk_paths(&root, &enabled_files).unwrap();
  let enabled_matcher = IgnoreMatcher::from_vfs(&enabled, IgnorePolicy::RespectGitignore);
  assert_eq!(enabled_matcher.policy(), IgnorePolicy::RespectGitignore);
  assert!(enabled.is_file(&RepoPath::new("src/lib.rs")));
  assert!(enabled.is_file(&RepoPath::new("packages/app/keep.log")));
  assert!(!enabled.is_file(&RepoPath::new("root.log")));
  assert!(!enabled.is_file(&RepoPath::new("src/generated/code.rs")));
  assert!(!enabled.is_file(&RepoPath::new("packages/app/drop.log")));
  assert!(enabled_matcher.matches_rule(&RepoPath::new("root.log")));
  assert!(enabled_matcher.matches_rule(&RepoPath::new("src/generated/code.rs")));
  assert!(!enabled_matcher.matches_rule(&RepoPath::new("packages/app/keep.log")));
  assert!(
    enabled_matcher
      .matches_rule(&RepoPath::new(".venv/Lib/site-packages/basedpyright/package.json"))
  );

  let empty_with_gitignore = scan_empty_dirs_on_disk(
    &root,
    &BTreeSet::from([RepoPath::new("src")]),
    IgnorePolicy::RespectGitignore,
  )
  .unwrap();
  assert!(empty_with_gitignore.is_empty(), "{empty_with_gitignore:?}");

  fs::create_dir_all(root.join("packages/app/sub/ignored_empty")).unwrap();
  fs::create_dir_all(root.join("packages/app/sub/live_empty")).unwrap();
  fs::write(root.join("packages/app/.gitignore"), "!keep.log\nignored_empty/\n").unwrap();
  let nested_empty = scan_empty_dirs_on_disk(
    &root,
    &BTreeSet::from([RepoPath::new("packages/app/sub")]),
    IgnorePolicy::RespectGitignore,
  )
  .unwrap();
  assert_eq!(nested_empty, vec![RepoPath::new("packages/app/sub/live_empty")]);

  let disabled_files = walk_repo_files(&root, IgnorePolicy::SkipGitignore).unwrap();
  let disabled = RepoVfs::from_disk_paths(&root, &disabled_files).unwrap();
  let disabled_matcher = IgnoreMatcher::from_vfs(&disabled, IgnorePolicy::SkipGitignore);
  assert_eq!(disabled_matcher.policy(), IgnorePolicy::SkipGitignore);
  assert!(disabled.is_file(&RepoPath::new("root.log")));
  assert!(disabled.is_file(&RepoPath::new("src/generated/code.rs")));
  assert!(!disabled_matcher.matches_rule(&RepoPath::new("root.log")));
  assert!(
    disabled_matcher
      .matches_rule(&RepoPath::new(".venv/Lib/site-packages/basedpyright/package.json")),
    "IGNORED_WALK_DIRS must remain pruned even when IgnorePolicy::SkipGitignore"
  );

  drop(fs::remove_dir_all(&root));
}

#[test]
fn ignore_matcher_honors_nested_overrides_and_tracked_file_precedence() {
  let memory = RepoVfs::from_utf8_memory([
    (".gitignore", "*.vsix\n*.log\n"),
    ("-scoped/.gitignore", "!keep.log\n"),
    ("tracked.log", "git tracked despite *.log\n"),
    (".venv/tracked_venv.py", "walk-ignored even if present\n"),
    ("src/lib.rs", "pub fn ok() {}\n"),
  ]);
  let memory_matcher = IgnoreMatcher::from_vfs(&memory, IgnorePolicy::RespectGitignore);
  assert!(memory_matcher.matches_rule(&RepoPath::new("tools/tarski.vsix")));
  assert!(memory_matcher.matches_rule(&RepoPath::new("-scoped/drop.log")));
  assert!(
    !memory_matcher.matches_rule(&RepoPath::new("-scoped/keep.log")),
    "nested .gitignore lexicographically earlier than root .gitignore must still override root"
  );
  assert!(memory_matcher.matches_rule(&RepoPath::new("tracked.log")));
  assert!(
    !memory_matcher.is_ignored_in(&memory, &RepoPath::new("tracked.log")),
    "Git-tracked file present in snapshot must not be ignored"
  );
  assert!(memory_matcher.is_ignored_in(&memory, &RepoPath::new("untracked.log")));
  assert!(
    memory_matcher.is_ignored_in(&memory, &RepoPath::new(".venv/tracked_venv.py")),
    "IGNORED_WALK_DIRS paths must stay ignored even if present in snapshot"
  );
  let updated = memory.with_overlay(&RepoPath::new(".gitignore"), b"*.backup\n".to_vec());
  let updated_matcher = IgnoreMatcher::from_vfs(&updated, IgnorePolicy::RespectGitignore);
  assert!(!updated_matcher.matches_rule(&RepoPath::new("tools/tarski.vsix")));
  assert!(updated_matcher.matches_rule(&RepoPath::new("tools/tarski.backup")));
  let skipped_matcher = IgnoreMatcher::from_vfs(&updated, IgnorePolicy::SkipGitignore);
  assert!(!skipped_matcher.matches_rule(&RepoPath::new("tools/tarski.backup")));
  assert_eq!(skipped_matcher.policy(), IgnorePolicy::SkipGitignore);
}

struct CyclicLinkTempGuard {
  root: PathBuf,
  link: PathBuf,
}

impl Drop for CyclicLinkTempGuard {
  fn drop(&mut self) {
    #[cfg(unix)]
    drop(fs::remove_file(&self.link));
    #[cfg(windows)]
    drop(fs::remove_dir(&self.link));
    drop(fs::remove_dir_all(&self.root));
  }
}

#[test]
fn disk_walkers_skip_cyclic_directory_links_without_recursing() {
  let root = temp_dir("symlink_cycle");
  let loop_path = root.join("src").join("link_holder").join("loop_back");
  let _guard = CyclicLinkTempGuard { root: root.clone(), link: loop_path.clone() };
  fs::create_dir_all(root.join("src/link_holder")).unwrap();
  fs::create_dir_all(root.join("src/empty_leaf")).unwrap();
  fs::write(root.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();

  #[cfg(unix)]
  {
    std::os::unix::fs::symlink(&root, &loop_path).unwrap();
  }
  #[cfg(windows)]
  {
    let system_root =
      std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let command_shell = system_root.join("System32").join("cmd.exe");
    let status = std::process::Command::new(&command_shell)
      .args(["/d", "/c", "mklink", "/J"])
      .arg(&loop_path)
      .arg(&root)
      .status()
      .unwrap();
    assert!(status.success(), "mklink /J must succeed without elevated privileges");
  }

  let files = walk_repo_files(&root, IgnorePolicy::RespectGitignore).unwrap();
  assert_eq!(files, vec![RepoPath::new("src/lib.rs")]);
  let empty = scan_empty_dirs_on_disk(
    &root,
    &BTreeSet::from([RepoPath::new("src")]),
    IgnorePolicy::RespectGitignore,
  )
  .unwrap();
  assert_eq!(empty, vec![RepoPath::new("src/empty_leaf")]);
}
