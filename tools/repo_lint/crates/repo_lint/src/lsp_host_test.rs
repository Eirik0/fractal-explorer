use std::fs;
use std::io::Cursor;

use repo_lint_lsp::transport::{read_rpc_message, write_rpc_message};
use repo_lint_lsp::uri::path_to_file_uri;
use serde_json::json;

use super::run_lsp_stdio;

const VALID_POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
baseline_path = \"repo_lint_waivers.toml\"
max_directory_stems = 12
max_doc_fence_columns = 100
";

#[test]
fn run_lsp_stdio_recovers_from_broken_startup_manifest() {
  let root = std::env::temp_dir().join(format!("repo_lint_lsp_broken_test_{}", std::process::id()));
  drop(fs::remove_dir_all(&root));
  fs::create_dir_all(root.join("src")).expect("create src");
  fs::write(root.join("repo_lint.toml"), "[general\nbroken = ").expect("write broken policy");
  fs::write(root.join("src/item.rs"), "pub fn item() {}\n").expect("write item.rs");
  fs::write(root.join("src/item_test.rs"), "#[test]\nfn ok() {\n  assert_eq!(1, 1);\n}\n")
    .expect("write item_test.rs");

  let root_uri = path_to_file_uri(&root).unwrap();
  let policy_uri = path_to_file_uri(&root.join("repo_lint.toml")).unwrap();
  let mut wire_in = Vec::new();
  write_rpc_message(
    &mut wire_in,
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": root_uri } }),
  )
  .unwrap();
  write_rpc_message(
    &mut wire_in,
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didOpen",
      "params": {
        "textDocument": { "uri": policy_uri, "version": 1, "text": "[general\nbroken = " }
      }
    }),
  )
  .unwrap();
  write_rpc_message(&mut wire_in, &json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }))
    .unwrap();
  write_rpc_message(&mut wire_in, &json!({ "jsonrpc": "2.0", "method": "exit" })).unwrap();

  let mut wire_out = Vec::new();
  assert_eq!(run_lsp_stdio(&root, &mut Cursor::new(wire_in), &mut wire_out).unwrap(), 0);
  let mut reader = Cursor::new(wire_out);
  assert_eq!(read_rpc_message(&mut reader).unwrap().unwrap()["id"], 1);
  let broken_notice = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(broken_notice["params"]["diagnostics"][0]["code"], "manifest-parse-error");
  assert_eq!(read_rpc_message(&mut reader).unwrap().unwrap()["id"], 2);
  drop(fs::remove_dir_all(&root));
}

fn push_did_open(wire_in: &mut Vec<u8>, uri: &str, text: &str) {
  write_rpc_message(
    wire_in,
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didOpen",
      "params": { "textDocument": { "uri": uri, "version": 1, "text": text } }
    }),
  )
  .unwrap();
}

#[test]
fn run_lsp_stdio_serves_rust_and_python_live_diagnostics_without_venv() {
  let root = std::env::temp_dir().join(format!("repo_lint_lsp_host_test_{}", std::process::id()));
  drop(fs::remove_dir_all(&root));
  fs::create_dir_all(root.join("src")).expect("create src");
  fs::create_dir_all(root.join("tools")).expect("create tools");
  fs::write(root.join("repo_lint.toml"), VALID_POLICY).expect("write valid policy");
  fs::write(root.join("src/item.rs"), "pub fn item() {}\n").expect("write item.rs");
  fs::write(root.join("src/item_test.rs"), "#[test]\nfn ok() {\n  assert_eq!(1, 1);\n}\n")
    .expect("write item_test.rs");
  fs::write(root.join("tools/sample.py"), "def ok() -> int:\n  return 1\n")
    .expect("write sample.py");
  fs::write(root.join("tools/sample_test.py"), "def test_ok() -> None:\n  assert True\n")
    .expect("write sample_test.py");

  let root_uri = path_to_file_uri(&root).unwrap();
  let item_uri = path_to_file_uri(&root.join("src/item.rs")).unwrap();
  let py_uri = path_to_file_uri(&root.join("tools/sample.py")).unwrap();
  let mut wire_in = Vec::new();
  write_rpc_message(
    &mut wire_in,
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": root_uri } }),
  )
  .unwrap();
  push_did_open(&mut wire_in, &item_uri, "// TODO: remove\npub fn item() {}\n");
  push_did_open(
    &mut wire_in,
    &py_uri,
    "def _helper() -> int:\n  return 1\n\ndef run() -> int:\n  return _helper()\n",
  );
  write_rpc_message(
    &mut wire_in,
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didChange",
      "params": {
        "textDocument": { "uri": py_uri, "version": 2 },
        "contentChanges": [{
          "text": "# TODO: unsaved\ndef run() -> int:\n  return _helper()\n\ndef _helper() -> int:\n  return 1\n"
        }]
      }
    }),
  )
  .unwrap();
  write_rpc_message(&mut wire_in, &json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }))
    .unwrap();
  write_rpc_message(&mut wire_in, &json!({ "jsonrpc": "2.0", "method": "exit" })).unwrap();

  let mut wire_out = Vec::new();
  assert_eq!(run_lsp_stdio(&root, &mut Cursor::new(wire_in), &mut wire_out).unwrap(), 0);
  let mut reader = Cursor::new(wire_out);
  drop(read_rpc_message(&mut reader).unwrap().unwrap());
  let rust_notice = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(rust_notice["params"]["diagnostics"][0]["code"], "comment-hygiene");
  let py_open_notice = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(py_open_notice["params"]["diagnostics"][0]["code"], "py-public-first");
  assert_eq!(
    py_open_notice["params"]["diagnostics"][0]["range"]["start"],
    json!({ "line": 3, "character": 4 })
  );
  let py_change_notice = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(py_change_notice["params"]["diagnostics"][0]["code"], "comment-hygiene");
  drop(fs::remove_dir_all(&root));
}
