use std::cell::Cell;
use std::io::Cursor;
use std::path::Path;
use std::rc::Rc;

use serde_json::{Value, json};
use tarski_core::diagnostics::TarskiError;
use tarski_core::vfs::RepoVfs;

use super::{CODE_ACTION_FIX_ALL_TARSKI, CODE_ACTION_QUICKFIX, LspServer, VfsLoader};
use crate::transport::{read_rpc_message, write_rpc_message};

const POLICY: &str = "\
[general]
agents_md_hard_max_bytes = 22000
agents_md_path = \"AGENTS.md\"
agents_md_soft_max_bytes = 15000
max_dir_stems = 12
max_doc_fence_columns = 100
waivers_path = \"tarski_waivers.toml\"
";

struct StaticVfsLoader {
  vfs: RepoVfs,
  loads: Rc<Cell<usize>>,
}

impl StaticVfsLoader {
  fn new(vfs: RepoVfs) -> (Self, Rc<Cell<usize>>) {
    let loads = Rc::new(Cell::new(0));
    (Self { vfs, loads: Rc::clone(&loads) }, loads)
  }
}

impl VfsLoader for StaticVfsLoader {
  fn load_vfs(&mut self, _repo_root: &Path) -> Result<RepoVfs, TarskiError> {
    self.loads.set(self.loads.get() + 1);
    Ok(self.vfs.clone())
  }
}

fn sample_server() -> (LspServer, Rc<Cell<usize>>) {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", POLICY),
    (
      "docs/proofs/math_01_demo.md",
      "# Demo\n\n## Alpha Theorem\n\n**Symbols:** `alpha` in `src/lib.rs`.\n\nBody.\n",
    ),
    ("src/lib.rs", "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-theorem`\npub fn alpha() {}\n"),
    ("src/lib_test.rs", "#[test]\nfn ok() {\n  assert_eq!(1, 1);\n}\n"),
    ("src/on_disk_dirty.rs", "// TODO: dirty on disk\npub fn dirty() {}\n"),
    ("src/on_disk_dirty_test.rs", "#[test]\nfn ok() {\n  assert_eq!(1, 1);\n}\n"),
    ("tools/script.py", "def run() -> int:\n  return 1\n"),
    ("tools/script_test.py", "def test_run() -> None:\n  assert True\n"),
  ]);
  let (loader, loads) = StaticVfsLoader::new(vfs);
  let server = LspServer::new(Path::new(r"\\?\C:\repo"), Box::new(loader));
  (server, loads)
}

#[test]
fn enforces_initialize_and_shutdown_lifecycle_and_loads_vfs_once_on_initialize() {
  let (mut server, loads) = sample_server();
  assert_eq!(loads.get(), 0, "pre-initialize LspServer::new must not load RepoVfs");

  let mut input = Vec::new();
  write_rpc_message(
    &mut input,
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "textDocument/documentLink", "params": {} }),
  )
  .unwrap();
  write_rpc_message(
    &mut input,
    &json!({
      "jsonrpc": "2.0",
      "id": 2,
      "method": "initialize",
      "params": { "rootUri": "file:///c%3A/repo" }
    }),
  )
  .unwrap();
  write_rpc_message(
    &mut input,
    &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
  )
  .unwrap();
  write_rpc_message(&mut input, &json!({ "jsonrpc": "2.0", "id": 3, "method": "shutdown" }))
    .unwrap();
  write_rpc_message(
    &mut input,
    &json!({ "jsonrpc": "2.0", "id": 4, "method": "textDocument/codeAction", "params": {} }),
  )
  .unwrap();
  write_rpc_message(&mut input, &json!({ "jsonrpc": "2.0", "method": "exit" })).unwrap();

  let mut output = Vec::new();
  let exit_code = server.run_stdio(&mut Cursor::new(input), &mut output).unwrap();
  assert_eq!(exit_code, 0);
  assert_eq!(loads.get(), 1, "initialize must load RepoVfs strictly once");

  let mut reader = Cursor::new(output);
  let pre_init = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(pre_init["error"]["code"], -32002);

  let init_ok = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(init_ok["id"], 2);
  assert_eq!(init_ok["result"]["capabilities"]["documentLinkProvider"]["resolveProvider"], false);
  let watch_globs =
    init_ok["result"]["capabilities"]["experimental"]["watchGlobs"].as_array().unwrap();
  assert!(watch_globs.iter().any(|g| g == "tarski.toml"));
  assert!(watch_globs.iter().any(|g| g == "docs/**/*.md"));
  let ignored_dirs =
    init_ok["result"]["capabilities"]["experimental"]["ignoredDirs"].as_array().unwrap();
  assert!(ignored_dirs.iter().any(|d| d == "target"));
  assert!(ignored_dirs.iter().any(|d| d == "node_modules"));

  let shutdown_ok = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(shutdown_ok["id"], 3);
  assert_eq!(shutdown_ok["result"], Value::Null);

  let post_shutdown = read_rpc_message(&mut reader).unwrap().unwrap();
  assert_eq!(post_shutdown["error"]["code"], -32600);
  assert_eq!(read_rpc_message(&mut reader).unwrap(), None);
}

#[test]
fn serves_s0_diagnostics_quickfix_fix_all_document_links_and_clears_on_did_close() {
  let (mut server, _) = sample_server();
  let mut out = Vec::new();
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  out.clear();

  let rs_uri = "file:///C:/repo/src/lib.rs";
  let rs_dirty = "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-theorem`\n#[derive(Serialize, Clone)]\npub struct Item;\npub fn alpha() {}\n";
  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didOpen",
      "params": { "textDocument": { "uri": rs_uri, "version": 1, "text": rs_dirty } }
    }),
    &mut out,
  );
  assert_eq!(out.len(), 1);
  let published_diagnostics = out[0]["params"]["diagnostics"].as_array().unwrap();
  assert!(published_diagnostics.iter().any(|d| d["code"] == "rust-derive-sorted"));
  assert!(published_diagnostics.iter().any(|d| d["code"] == "rust-item-spacing"));
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "id": 2,
      "method": "textDocument/codeAction",
      "params": {
        "textDocument": { "uri": rs_uri },
        "range": { "start": { "line": 3, "character": 2 }, "end": { "line": 3, "character": 2 } },
        "context": { "diagnostics": [] }
      }
    }),
    &mut out,
  );
  let actions = out[0]["result"].as_array().unwrap();
  assert!(actions.iter().any(|a| a["kind"] == CODE_ACTION_QUICKFIX));
  assert!(actions.iter().any(|a| a["kind"] == CODE_ACTION_FIX_ALL_TARSKI));
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "id": 3,
      "method": "textDocument/codeAction",
      "params": {
        "textDocument": { "uri": rs_uri },
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
        "context": { "diagnostics": [], "only": ["source.fixAll"] }
      }
    }),
    &mut out,
  );
  let filtered_actions = out[0]["result"].as_array().unwrap();
  assert_eq!(filtered_actions.len(), 1);
  assert_eq!(filtered_actions[0]["kind"], CODE_ACTION_FIX_ALL_TARSKI);
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "id": 4,
      "method": "textDocument/documentLink",
      "params": { "textDocument": { "uri": rs_uri } }
    }),
    &mut out,
  );
  let links = out[0]["result"].as_array().unwrap();
  assert_eq!(links.len(), 1);
  assert_eq!(links[0]["target"], "file:///C:/repo/docs/proofs/math_01_demo.md#L3");
}

#[test]
fn did_close_clears_published_diagnostics_even_when_disk_file_has_errors() {
  let (mut server, _) = sample_server();
  let mut out = Vec::new();
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  out.clear();

  let disk_dirty_uri = "file:///C:/repo/src/on_disk_dirty.rs";
  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didOpen",
      "params": {
        "textDocument": {
          "uri": disk_dirty_uri,
          "version": 1,
          "text": "// TODO: dirty on disk\npub fn dirty() {}\n"
        }
      }
    }),
    &mut out,
  );
  assert_eq!(out[0]["params"]["diagnostics"].as_array().unwrap().len(), 1);
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didClose",
      "params": { "textDocument": { "uri": disk_dirty_uri } }
    }),
    &mut out,
  );
  let closed_diagnostics = out[0]["params"]["diagnostics"].as_array().unwrap();
  assert!(closed_diagnostics.is_empty(), "didClose must clear diagnostics for closed documents");
}

#[test]
fn publishes_live_python_diagnostics_across_did_open_did_change_and_did_save() {
  let (mut server, _) = sample_server();
  let mut out = Vec::new();
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  out.clear();

  let py_uri = "file:///C:/repo/tools/script.py";
  let py_bad = "def _private_first() -> int:\n  return 1\n\ndef public_after() -> int:\n  return _private_first()\n# proof-ref: math_01#missing\n";
  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didOpen",
      "params": { "textDocument": { "uri": py_uri, "version": 1, "text": py_bad } }
    }),
    &mut out,
  );
  let py_open_diagnostics = out[0]["params"]["diagnostics"].as_array().unwrap();
  let pub_first = py_open_diagnostics
    .iter()
    .find(|d| d["code"] == "py-public-first")
    .expect("expected py-public-first on didOpen");
  assert_eq!(pub_first["range"]["start"], json!({ "line": 3, "character": 4 }));
  assert_eq!(pub_first["range"]["end"], json!({ "line": 3, "character": 16 }));
  assert!(py_open_diagnostics.iter().any(|d| d["code"] == "proof-ref-anchor"));
  out.clear();

  let py_changed = "# TODO: live unsaved edit\ndef public_first() -> int:\n  return _private_after()\n\ndef _private_after() -> int:\n  return 1\n";
  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didChange",
      "params": {
        "textDocument": { "uri": py_uri, "version": 2 },
        "contentChanges": [{ "text": py_changed }]
      }
    }),
    &mut out,
  );
  let py_dirty_diagnostics = out[0]["params"]["diagnostics"].as_array().unwrap();
  assert!(
    !py_dirty_diagnostics.iter().any(|d| d["code"] == "py-public-first"),
    "reordering functions in unsaved buffer must clear py-public-first immediately: {py_dirty_diagnostics:?}"
  );
  let hygiene = py_dirty_diagnostics
    .iter()
    .find(|d| d["code"] == "comment-hygiene")
    .expect("unsaved didChange must emit synchronous Python comment-hygiene diagnostic");
  assert_eq!(hygiene["range"]["start"], json!({ "line": 0, "character": 0 }));
  assert_eq!(hygiene["range"]["end"], json!({ "line": 0, "character": 25 }));
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didSave",
      "params": { "textDocument": { "uri": py_uri } }
    }),
    &mut out,
  );
  let py_saved_diagnostics = out[0]["params"]["diagnostics"].as_array().unwrap();
  assert!(py_saved_diagnostics.iter().any(|d| d["code"] == "comment-hygiene"));
}

fn make_did_open_message(uri: &str, text: &str) -> Value {
  json!({
    "jsonrpc": "2.0",
    "method": "textDocument/didOpen",
    "params": { "textDocument": { "uri": uri, "version": 1, "text": text } }
  })
}

#[test]
fn did_save_patches_tracked_files_without_disk_reload_and_refreshes_peer_open_documents() {
  let (mut server, loads) = sample_server();
  let mut out = Vec::new();
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  assert_eq!(loads.get(), 1);
  out.clear();

  let rs_uri = "file:///C:/repo/src/lib.rs";
  let proof_uri = "file:///C:/repo/docs/proofs/math_01_demo.md";
  server.handle_message(
    &make_did_open_message(
      rs_uri,
      "/// Alpha.\n///\n/// `proof-ref: math_01#alpha-theorem`\npub fn alpha() {}\n",
    ),
    &mut out,
  );
  assert_eq!(out[0]["params"]["diagnostics"].as_array().unwrap().len(), 0);
  out.clear();

  server.handle_message(
    &make_did_open_message(
      proof_uri,
      "# Demo\n\n## Renamed Theorem\n\n**Symbols:** `alpha` in `src/lib.rs`.\n\nBody.\n",
    ),
    &mut out,
  );
  out.clear();

  server.handle_message(
    &json!({ "jsonrpc": "2.0", "method": "textDocument/didSave", "params": { "textDocument": { "uri": proof_uri } } }),
    &mut out,
  );
  assert_eq!(loads.get(), 1, "saving tracked file must patch base_vfs in O(1) without load_vfs");
  let peer_notice = out
    .iter()
    .find(|message| message["params"]["uri"] == rs_uri)
    .expect("saving proof doc must refresh peer open Rust doc");
  assert!(
    peer_notice["params"]["diagnostics"]
      .as_array()
      .unwrap()
      .iter()
      .any(|d| d["code"] == "proof-ref-anchor")
  );
  out.clear();

  let new_uri = "file:///C:/repo/src/brand_new.rs";
  server.handle_message(&make_did_open_message(new_uri, "pub fn fresh() {}\n"), &mut out);
  out.clear();
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "method": "textDocument/didSave", "params": { "textDocument": { "uri": new_uri } } }),
    &mut out,
  );
  assert_eq!(loads.get(), 2, "saving untracked path must fall back to load_vfs");
}
