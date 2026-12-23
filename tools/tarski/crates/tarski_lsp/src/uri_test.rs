use std::path::{Path, PathBuf};

use super::{
  file_uri_to_path,
  normalize_workspace_root,
  path_to_file_uri,
  path_to_file_uri_with_line,
  uri_to_repo_relative_path,
};

#[test]
fn encodes_and_decodes_windows_and_posix_file_uris_with_percent_escapes_and_fragments() {
  assert_eq!(
    normalize_workspace_root(Path::new(r"\\?\c:\workspace\repo")),
    PathBuf::from(r"C:\workspace\repo")
  );
  assert_eq!(
    normalize_workspace_root(Path::new(r"\\?\UNC\srv\share\repo")),
    PathBuf::from(r"\\srv\share\repo")
  );
  let win_path = Path::new(r"C:\workspace\my repo\docs\proofs\math_01#draft.md");
  let win_uri = path_to_file_uri_with_line(win_path, 42).unwrap();
  assert_eq!(win_uri, "file:///C:/workspace/my%20repo/docs/proofs/math_01%23draft.md#L42");

  let lower_encoded = "file:///c%3A/workspace/my%20repo/src/lib.rs#L9";
  let relative = uri_to_repo_relative_path(Path::new(r"C:\workspace\my repo"), lower_encoded);
  assert_eq!(relative.as_ref().map(tarski_core::RepoPath::as_str), Some("src/lib.rs"));

  let outside = uri_to_repo_relative_path(
    Path::new(r"C:\workspace\my repo"),
    "file:///C:/workspace/other/src/lib.rs",
  );
  assert_eq!(outside, None);

  let posix_uri = path_to_file_uri(Path::new("/home/dev/project/src/main.rs")).unwrap();
  assert_eq!(posix_uri, "file:///home/dev/project/src/main.rs");
  assert_eq!(
    uri_to_repo_relative_path(Path::new("/home/dev/project"), &posix_uri)
      .as_ref()
      .map(tarski_core::RepoPath::as_str),
    Some("src/main.rs")
  );

  assert_eq!(file_uri_to_path("https://example.com/a.rs"), None);
  assert_eq!(file_uri_to_path("file:///tmp/bad%00null.rs"), None);
}
