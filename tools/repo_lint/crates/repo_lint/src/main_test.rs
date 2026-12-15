use super::run_cli;

#[test]
fn cli_returns_exit_code_two_on_unknown_flags_and_emits_jsonl_on_digest() {
  let mut out = Vec::new();
  let mut err = Vec::new();
  let bad_args = vec!["--unknown-flag".to_owned()];
  assert_eq!(run_cli(&bad_args, false, &mut out, &mut err), 2);
  assert!(String::from_utf8_lossy(&err).contains("Usage:"));

  let misplaced_req =
    vec!["check".to_owned(), "--request-file".to_owned(), "unused.json".to_owned()];
  assert_eq!(run_cli(&misplaced_req, false, &mut out, &mut err), 2);

  let temp_req =
    std::env::temp_dir().join(format!("repo_lint_cli_req_{}.json", std::process::id()));
  std::fs::write(&temp_req, "{}").expect("write empty digest request");
  out.clear();
  err.clear();
  let digest_args =
    vec!["digest".to_owned(), "--request-file".to_owned(), temp_req.to_string_lossy().into_owned()];
  assert_eq!(run_cli(&digest_args, false, &mut out, &mut err), 0);
  let rendered = String::from_utf8(out).expect("utf8 json");
  assert!(rendered.contains("\"signature_deltas\":[]"));
  drop(std::fs::remove_file(temp_req));
}
