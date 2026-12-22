use std::collections::BTreeSet;
use std::fs;

use tarski_core::diagnostics::RepoPath;

use super::{
  discover_repo_files,
  discover_workspace_crate_names,
  is_same_directory,
  read_utf8,
  resolve_git_binary,
  unwrap_git_for_windows_shim,
};

#[test]
fn canonical_directory_comparison_catches_dot_and_separator_aliases() {
  let base = std::env::temp_dir().join(format!("tarski_cwd_canon_{}", std::process::id()));
  let other = std::env::temp_dir().join(format!("tarski_other_canon_{}", std::process::id()));
  fs::create_dir_all(&base).expect("create base");
  fs::create_dir_all(&other).expect("create other");

  let canon = fs::canonicalize(&base).expect("canonicalize base");
  let dot_alias = base.join(".");
  assert!(is_same_directory(&dot_alias, Some(&base), Some(&canon)));
  assert!(!is_same_directory(&other, Some(&base), Some(&canon)));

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

  let discovered = discover_repo_files(&temp).expect("discover files");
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
