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

fn init_gitignore_server(out: &mut Vec<Value>) -> (LspServer, Rc<Cell<usize>>) {
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", POLICY),
    (".gitignore", "generated/\n"),
    ("docs/proofs/math_01_demo.md", "# Demo\n\n## Alpha Theorem\n\nBody.\n"),
    ("src/lib.rs", "// TODO: tracked violation\npub fn alpha() {}\n"),
    ("src/lib_test.rs", "#[test]\nfn ok() {}\n"),
    ("src/scratch_test.rs", "#[test]\nfn ok() {}\n"),
  ]);
  let (loader, loads) = StaticVfsLoader::new(vfs);
  let mut server = LspServer::new(Path::new(r"\\?\C:\repo"), Box::new(loader));
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    out,
  );
  (server, loads)
}

#[test]
fn ignores_venv_documents_across_lsp_requests_without_mutating_base_vfs() {
  let mut out = Vec::new();
  let (mut server, loads) = init_gitignore_server(&mut out);
  let watch_globs =
    out[0]["result"]["capabilities"]["experimental"]["watchGlobs"].as_array().unwrap();
  assert!(watch_globs.iter().any(|g| g == "**/.gitignore"));
  assert!(!watch_globs.iter().any(|g| g == ".gitignore"));
  assert_eq!(loads.get(), 1);
  out.clear();

  let venv_uri = "file:///C:/repo/.venv/Lib/site-packages/basedpyright/package.json";
  server.handle_message(
    &make_did_open_message(venv_uri, "{\"dependencies\": {\"bad\": \"1.0.0\"}}\n"),
    &mut out,
  );
  assert_eq!(out.len(), 1);
  assert_eq!(out[0]["params"]["uri"], venv_uri);
  assert_eq!(out[0]["params"]["diagnostics"], json!([]));
  assert!(
    !server.session.base_vfs().is_file(&tarski_core::diagnostics::RepoPath::new(
      ".venv/Lib/site-packages/basedpyright/package.json"
    )),
    "didOpen on ignored .venv file must not mutate base_vfs"
  );
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didChange",
      "params": {
        "textDocument": { "uri": venv_uri, "version": 2 },
        "contentChanges": [{ "text": "{}\n" }]
      }
    }),
    &mut out,
  );
  assert!(out.is_empty(), "didChange on ignored doc must be a no-op: {out:?}");

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didSave",
      "params": { "textDocument": { "uri": venv_uri }, "text": "{}\n" }
    }),
    &mut out,
  );
  assert!(out.is_empty(), "didSave on ignored doc must not reload or publish: {out:?}");
  assert_eq!(loads.get(), 1);

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "id": 2,
      "method": "textDocument/codeAction",
      "params": {
        "textDocument": { "uri": venv_uri },
        "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } },
        "context": { "diagnostics": [] }
      }
    }),
    &mut out,
  );
  assert_eq!(out[0]["result"], json!([]));
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "id": 3,
      "method": "textDocument/documentLink",
      "params": { "textDocument": { "uri": venv_uri } }
    }),
    &mut out,
  );
  assert_eq!(out[0]["result"], json!([]));
}

fn send_did_save(server: &mut LspServer, uri: &str, out: &mut Vec<Value>) {
  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didSave",
      "params": { "textDocument": { "uri": uri } }
    }),
    out,
  );
}

#[test]
fn reloads_workspace_and_refreshes_open_peers_when_gitignore_is_saved() {
  let mut out = Vec::new();
  let (mut server, loads) = init_gitignore_server(&mut out);
  out.clear();

  let tracked_uri = "file:///C:/repo/src/lib.rs";
  let untracked_uri = "file:///C:/repo/src/scratch.rs";
  server.handle_message(
    &make_did_open_message(tracked_uri, "// TODO: tracked violation\npub fn alpha() {}\n"),
    &mut out,
  );
  server.handle_message(
    &make_did_open_message(untracked_uri, "// TODO: untracked violation\npub fn beta() {}\n"),
    &mut out,
  );
  assert_ne!(out[0]["params"]["diagnostics"], json!([]));
  assert_ne!(out[1]["params"]["diagnostics"], json!([]));
  out.clear();

  let gitignore_uri = "file:///C:/repo/.gitignore";
  server.handle_message(
    &make_did_open_message(gitignore_uri, "generated/\nsrc/lib.rs\nsrc/scratch.rs\n"),
    &mut out,
  );
  out.clear();
  send_did_save(&mut server, gitignore_uri, &mut out);
  assert_eq!(loads.get(), 2, "saving .gitignore must reload WorkspaceSession");
  let cleared_untracked = out
    .iter()
    .find(|message| message["params"]["uri"] == untracked_uri)
    .expect("reloading .gitignore must refresh untracked open peer");
  assert_eq!(cleared_untracked["params"]["diagnostics"], json!([]));
  let kept_tracked = out
    .iter()
    .find(|message| message["params"]["uri"] == tracked_uri)
    .expect("reloading .gitignore must refresh tracked open peer");
  assert_ne!(
    kept_tracked["params"]["diagnostics"],
    json!([]),
    "Git-tracked file already in base_vfs must remain checked despite matching .gitignore"
  );
}

#[test]
fn keeps_incremental_buffers_synced_across_gitignore_ignore_and_unignore_cycles() {
  let mut out = Vec::new();
  let (mut server, _) = init_gitignore_server(&mut out);
  out.clear();

  let scratch_uri = "file:///C:/repo/src/scratch.rs";
  let generated_uri = "file:///C:/repo/generated/dirty.rs";
  let gitignore_uri = "file:///C:/repo/.gitignore";
  server.handle_message(
    &make_did_open_message(scratch_uri, "// TODO: untracked violation\npub fn beta() {}\n"),
    &mut out,
  );
  server.handle_message(
    &make_did_open_message(generated_uri, "// TODO: initially gitignored\npub fn gen() {}\n"),
    &mut out,
  );
  assert_ne!(out[0]["params"]["diagnostics"], json!([]));
  assert_eq!(out[1]["params"]["diagnostics"], json!([]));
  server.handle_message(
    &make_did_open_message(gitignore_uri, "generated/\nsrc/scratch.rs\n"),
    &mut out,
  );
  out.clear();
  send_did_save(&mut server, gitignore_uri, &mut out);
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didChange",
      "params": {
        "textDocument": { "uri": scratch_uri, "version": 2 },
        "contentChanges": [{
          "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 1, "character": 0 } },
          "text": ""
        }]
      }
    }),
    &mut out,
  );
  assert_eq!(out[0]["params"]["diagnostics"], json!([]));
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didChange",
      "params": {
        "textDocument": { "uri": gitignore_uri, "version": 2 },
        "contentChanges": [{ "text": "" }]
      }
    }),
    &mut out,
  );
  out.clear();
  send_did_save(&mut server, gitignore_uri, &mut out);

  let unignored_scratch = out
    .iter()
    .find(|message| message["params"]["uri"] == scratch_uri)
    .expect("un-ignoring scratch_uri must re-analyze synced text");
  assert_eq!(
    unignored_scratch["params"]["diagnostics"],
    json!([]),
    "incremental deletion made while ignored must remain synced after un-ignoring"
  );
  let unignored_gen = out
    .iter()
    .find(|message| message["params"]["uri"] == generated_uri)
    .expect("tab opened while dynamically gitignored must activate when un-ignored");
  assert_ne!(unignored_gen["params"]["diagnostics"], json!([]));
}

#[test]
fn skips_watched_file_reload_only_when_every_file_event_is_an_untracked_ignored_path() {
  let mut out = Vec::new();
  let (mut server, loads) = init_gitignore_server(&mut out);
  out.clear();

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "workspace/didChangeWatchedFiles",
      "params": {
        "changes": [
          { "uri": "file:///C:/repo/generated/a.rs", "type": 1 },
          { "uri": "file:///C:/repo/.venv/pkg/index.py", "type": 2 },
          { "uri": "file:///C:/repo/node_modules/pkg/.gitignore", "type": 1 }
        ]
      }
    }),
    &mut out,
  );
  assert_eq!(loads.get(), 1, "all-ignored FileEvent batch must skip disk reload");
  assert_eq!(out, Vec::<Value>::new());

  for (label, params) in [
    ("empty changes fallback", json!({ "changes": [] })),
    ("missing changes array", json!({})),
    (
      "mixed ignored and live file",
      json!({
        "changes": [
          { "uri": "file:///C:/repo/generated/a.rs", "type": 2 },
          { "uri": "file:///C:/repo/src/lib.rs", "type": 2 }
        ]
      }),
    ),
    (
      "nested gitignore inside ignored dir",
      json!({ "changes": [{ "uri": "file:///C:/repo/generated/.gitignore", "type": 2 }] }),
    ),
    (
      "tarski.toml change",
      json!({ "changes": [{ "uri": "file:///C:/repo/tarski.toml", "type": 2 }] }),
    ),
    ("outside repo URI", json!({ "changes": [{ "uri": "file:///C:/elsewhere/a.rs", "type": 2 }] })),
    ("malformed event without uri", json!({ "changes": [{ "type": 2 }] })),
  ] {
    let before = loads.get();
    server.handle_message(
      &json!({
        "jsonrpc": "2.0",
        "method": "workspace/didChangeWatchedFiles",
        "params": params
      }),
      &mut out,
    );
    assert_eq!(loads.get(), before + 1, "{label} must trigger workspace reload");
  }
}

#[test]
fn applies_ignore_policy_on_tarski_toml_save_and_reloads_when_tarski_toml_is_watched() {
  let mut out = Vec::new();
  let (mut server, _) = init_gitignore_server(&mut out);
  out.clear();

  let policy_uri = "file:///C:/repo/tarski.toml";
  let disabled_policy = format!("{POLICY}use_gitignore = false\n");
  server.handle_message(&make_did_open_message(policy_uri, &disabled_policy), &mut out);
  out.clear();
  send_did_save(&mut server, policy_uri, &mut out);
  assert!(
    !server.session.is_ignored_path(&tarski_core::diagnostics::RepoPath::new("generated/foo.rs")),
    "saving open tarski.toml with use_gitignore = false must apply SkipGitignore on session"
  );

  let (skip_loader, _) = StaticVfsLoader::new(RepoVfs::from_utf8_memory([
    ("tarski.toml", disabled_policy.as_str()),
    (".gitignore", "*.log\n"),
  ]));
  let mut skip_server = LspServer::new(Path::new(r"\\?\C:\repo"), Box::new(skip_loader));
  skip_server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  let extra_uri = "file:///C:/repo/src/new_untracked.rs";
  skip_server.handle_message(&make_did_open_message(extra_uri, "pub fn ok() {}\n"), &mut out);
  send_did_save(&mut skip_server, extra_uri, &mut out);
  assert!(
    !skip_server.session.is_ignored_path(&tarski_core::diagnostics::RepoPath::new("app.log")),
    "saving a non-manifest file must preserve loaded ignore_policy"
  );
  assert!(
    skip_server
      .session
      .base_vfs()
      .is_file(&tarski_core::diagnostics::RepoPath::new("src/new_untracked.rs")),
    "saving an open non-ignored file must overlay it onto reloaded base_vfs"
  );

  let (toml_ignored_loader, toml_ignored_loads) =
    StaticVfsLoader::new(RepoVfs::from_utf8_memory([(".gitignore", "*.toml\n")]));
  let mut toml_ignored_server =
    LspServer::new(Path::new(r"\\?\C:\repo"), Box::new(toml_ignored_loader));
  toml_ignored_server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  toml_ignored_server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "workspace/didChangeWatchedFiles",
      "params": { "changes": [{ "uri": "file:///C:/repo/tarski.toml", "type": 1 }] }
    }),
    &mut out,
  );
  assert_eq!(
    toml_ignored_loads.get(),
    2,
    "creating tarski.toml must still trigger reload even when .gitignore matches *.toml"
  );
}

#[test]
fn reloads_on_ignored_manifest_or_nested_gitignore_save_without_promoting_untracked_files() {
  let mut out = Vec::new();
  let (loader, loads) = StaticVfsLoader::new(RepoVfs::from_utf8_memory([(
    ".gitignore",
    "dist/*\n!dist/keep.rs\n*.toml\n",
  )]));
  let mut server = LspServer::new(Path::new(r"\\?\C:\repo"), Box::new(loader));
  server.handle_message(
    &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "rootUri": "file:///C:/repo" } }),
    &mut out,
  );
  out.clear();

  let nested_gitignore_uri = "file:///C:/repo/dist/.gitignore";
  server.handle_message(&make_did_open_message(nested_gitignore_uri, "!keep.rs\n"), &mut out);
  out.clear();
  send_did_save(&mut server, nested_gitignore_uri, &mut out);
  assert_eq!(loads.get(), 2, "saving ignored nested .gitignore must trigger workspace reload");
  assert!(
    !server.session.base_vfs().is_file(&tarski_core::diagnostics::RepoPath::new("dist/.gitignore")),
    "saving ignored nested .gitignore must not promote it into base_vfs as tracked"
  );

  let policy_uri = "file:///C:/repo/tarski.toml";
  let disabled_policy = format!("{POLICY}use_gitignore = false\n");
  server.handle_message(&make_did_open_message(policy_uri, &disabled_policy), &mut out);
  out.clear();
  send_did_save(&mut server, policy_uri, &mut out);
  assert_eq!(loads.get(), 3, "saving ignored tarski.toml with policy toggle must trigger reload");
  assert!(
    !server.session.is_ignored_path(&tarski_core::diagnostics::RepoPath::new("dist/drop.rs"))
  );
  assert!(
    server.session.base_vfs().is_file(&tarski_core::diagnostics::RepoPath::new("tarski.toml"))
  );

  server.handle_message(
    &json!({
      "jsonrpc": "2.0",
      "method": "textDocument/didSave",
      "params": {
        "textDocument": { "uri": "file:///C:/repo/.venv/.gitignore" },
        "text": "*.log\n"
      }
    }),
    &mut out,
  );
  assert_eq!(loads.get(), 3, "didSave on .gitignore inside IGNORED_WALK_DIRS must never reload");
}
