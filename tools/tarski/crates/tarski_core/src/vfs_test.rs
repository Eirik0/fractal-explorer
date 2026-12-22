use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{RepoVfs, scan_empty_dirs_on_disk};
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
  let vfs = RepoVfs::from_memory(BTreeMap::from([("bin.dat".to_owned(), vec![0xff, 0xfe])]));
  let bin = RepoPath::new("bin.dat");
  let missing = RepoPath::new("missing.txt");
  assert_eq!(vfs.read_bytes(&bin), Some(&[0xff_u8, 0xfe_u8][..]));
  assert!(matches!(vfs.read_utf8(&bin), Err(crate::diagnostics::LintError::Parse { .. })));
  assert!(matches!(vfs.read_utf8(&missing), Err(crate::diagnostics::LintError::Io { .. })));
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

  let empty = scan_empty_dirs_on_disk(&root, &BTreeSet::from(["src".to_owned()])).unwrap();
  assert_eq!(empty, vec!["src/empty_leaf".to_owned()]);

  let vfs = RepoVfs::from_disk(&root).unwrap().with_empty_dirs(empty);
  assert_eq!(vfs.files(), &[RepoPath::new("src/lib.rs")]);
  assert_eq!(vfs.empty_dirs(), &["src/empty_leaf".to_owned()]);
  assert!(vfs.is_dir("src/empty_leaf"));

  let new_mod = RepoPath::new("src/empty_leaf/new_mod.rs");
  let populated = vfs.with_overlay(&new_mod, b"pub fn z() {}\n".to_vec());
  assert!(populated.empty_dirs().is_empty(), "{:?}", populated.empty_dirs());
  assert!(populated.is_file(&new_mod));

  drop(fs::remove_dir_all(&root));
}
