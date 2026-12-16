//! Zero-dependency JSON-RPC 2.0 Language Server Protocol state machine over `WorkspaceSession`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use repo_lint_core::diagnostics::{Diagnostic, LintError, TextEdit};
use repo_lint_core::vfs::RepoVfs;
use serde_json::{Value, json};

use crate::session::{
  LSP_DIAGNOSTIC_SOURCE,
  LspDiagnostic,
  LspPosition,
  LspRange,
  WorkspaceSession,
  apply_content_change,
  diagnostic_to_lsp,
  line_diagnostic_to_lsp,
  ranges_intersect,
  text_edit_to_lsp,
};
use crate::transport::{TransportError, read_rpc_message, write_rpc_message};
use crate::uri::{file_uri_to_path, normalize_workspace_root, uri_to_repo_rel_path};

const CODE_ACTION_QUICKFIX: &str = "quickfix";
const CODE_ACTION_FIX_ALL: &str = "source.fixAll";
const CODE_ACTION_FIX_ALL_REPO_LINT: &str = "source.fixAll.repo-lint";

const RPC_INVALID_REQUEST: i32 = -32600;
const RPC_METHOD_NOT_FOUND: i32 = -32601;
const RPC_INVALID_PARAMS: i32 = -32602;
const RPC_SERVER_NOT_INITIALIZED: i32 = -32002;

/// Injectable single-file Python `S0` analyzer invoked on `didOpen` and `didSave` for `.py` files.
pub trait ExternalPythonLinter {
  fn lint_python_file(&mut self, repo_root: &Path, rel_path: &str, source: &str)
  -> Vec<Diagnostic>;
}

/// Injectable workspace `RepoVfs` snapshot loader invoked on `initialize`, `didSave`, and
/// `workspace/didChangeWatchedFiles`.
pub trait VfsLoader {
  /// Load a fresh `RepoVfs` snapshot from `repo_root`.
  ///
  /// # Errors
  ///
  /// Returns `LintError` when repository scanning or UTF-8 file loading fails.
  fn load_vfs(&mut self, repo_root: &Path) -> Result<RepoVfs, LintError>;
}

struct OpenDocState {
  rel_path: String,
  version: Option<i64>,
  text: String,
  raw_s0_diags: Vec<Diagnostic>,
  s0_lsp_diags: Vec<LspDiagnostic>,
  cached_py_diags: Vec<LspDiagnostic>,
}

struct DocSnapshot {
  rel_path: String,
  text: String,
  raw_diags: Vec<Diagnostic>,
}

/// Stateful JSON-RPC 2.0 LSP server driving `WorkspaceSession` diagnostics, Quick Fixes,
/// `source.fixAll.repo-lint`, and `proof-ref:` `DocumentLink`s.
pub struct LspServer {
  repo_root: PathBuf,
  session: WorkspaceSession,
  vfs_loader: Box<dyn VfsLoader>,
  py_linter: Box<dyn ExternalPythonLinter>,
  open_docs: BTreeMap<String, OpenDocState>,
  initialized: bool,
  shutdown_requested: bool,
}

impl LspServer {
  #[must_use]
  pub fn new(
    repo_root: &Path,
    vfs_loader: Box<dyn VfsLoader>,
    py_linter: Box<dyn ExternalPythonLinter>,
  ) -> Self {
    Self {
      repo_root: normalize_workspace_root(repo_root),
      session: WorkspaceSession::empty(),
      vfs_loader,
      py_linter,
      open_docs: BTreeMap::new(),
      initialized: false,
      shutdown_requested: false,
    }
  }

  /// Drive the `Content-Length` JSON-RPC message loop over `reader` and `writer` until `exit` or
  /// clean `stdin` EOF, returning the process exit code (`0` after `shutdown`, `1` otherwise).
  ///
  /// # Errors
  ///
  /// Returns `TransportError` if frame decoding or writing to `writer` fails.
  pub fn run_stdio(
    &mut self,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
  ) -> Result<u8, TransportError> {
    let mut outbound = Vec::new();
    while let Some(msg) = read_rpc_message(reader)? {
      outbound.clear();
      let maybe_exit = self.handle_message(&msg, &mut outbound);
      for out_msg in &outbound {
        write_rpc_message(writer, out_msg)?;
      }
      if let Some(code) = maybe_exit {
        return Ok(code);
      }
    }
    Ok(u8::from(!self.shutdown_requested && self.initialized))
  }

  /// Process a single decoded JSON-RPC message, appending outbound responses/notifications to
  /// `out` and returning `Some(exit_code)` only on an `"exit"` notification.
  pub fn handle_message(&mut self, msg: &Value, out: &mut Vec<Value>) -> Option<u8> {
    let Some(obj) = msg.as_object() else {
      out.push(json_rpc_error(&Value::Null, RPC_INVALID_REQUEST, "expected JSON-RPC object"));
      return None;
    };
    let has_id = obj.contains_key("id");
    let id = obj.get("id").unwrap_or(&Value::Null);
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
      if has_id {
        out.push(json_rpc_error(id, RPC_INVALID_REQUEST, "missing JSON-RPC method"));
      }
      return None;
    };
    let params = obj.get("params").unwrap_or(&Value::Null);

    if has_id {
      out.push(self.handle_request(id, method, params));
      None
    } else {
      self.handle_notification(method, params, out)
    }
  }

  fn handle_request(&mut self, id: &Value, method: &str, params: &Value) -> Value {
    if self.shutdown_requested {
      return json_rpc_error(id, RPC_INVALID_REQUEST, "LSP server is shutting down");
    }
    if !self.initialized && method != "initialize" {
      return json_rpc_error(id, RPC_SERVER_NOT_INITIALIZED, "LSP server not initialized");
    }

    match method {
      "initialize" => self.handle_initialize(id, params),
      "shutdown" => {
        self.shutdown_requested = true;
        json_rpc_result(id, Value::Null)
      }
      "textDocument/codeAction" => self.handle_code_action(id, params),
      "textDocument/documentLink" => self.handle_document_link(id, params),
      _ => json_rpc_error(id, RPC_METHOD_NOT_FOUND, &format!("method not found: {method}")),
    }
  }

  fn handle_initialize(&mut self, id: &Value, params: &Value) -> Value {
    if self.initialized {
      return json_rpc_error(id, RPC_INVALID_REQUEST, "LSP server already initialized");
    }
    if let Some(new_root) = extract_workspace_root_from_init(params) {
      self.repo_root = new_root;
    }
    let initial_vfs = self.vfs_loader.load_vfs(&self.repo_root).unwrap_or_default();
    self.session = WorkspaceSession::from_vfs_resilient(initial_vfs);
    self.initialized = true;
    json_rpc_result(
      id,
      json!({
        "capabilities": {
          "positionEncoding": "utf-16",
          "textDocumentSync": {
            "openClose": true,
            "change": 2,
            "save": { "includeText": false }
          },
          "codeActionProvider": {
            "codeActionKinds": [
              CODE_ACTION_QUICKFIX,
              CODE_ACTION_FIX_ALL,
              CODE_ACTION_FIX_ALL_REPO_LINT
            ]
          },
          "documentLinkProvider": {
            "resolveProvider": false
          },
          "experimental": {
            "watchGlobs": self.session.watch_globs()
          }
        },
        "serverInfo": {
          "name": LSP_DIAGNOSTIC_SOURCE,
          "version": env!("CARGO_PKG_VERSION")
        }
      }),
    )
  }

  fn handle_code_action(&self, id: &Value, params: &Value) -> Value {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return json_rpc_error(id, RPC_INVALID_PARAMS, "missing textDocument.uri");
    };
    let Some(query_range) =
      params.get("range").and_then(|raw| serde_json::from_value::<LspRange>(raw.clone()).ok())
    else {
      return json_rpc_error(id, RPC_INVALID_PARAMS, "missing or invalid codeAction range");
    };
    let only_filter: Option<Vec<String>> = params
      .pointer("/context/only")
      .and_then(Value::as_array)
      .map(|arr| arr.iter().filter_map(Value::as_str).map(str::to_owned).collect());

    let Some(snap) = self.lookup_document_snapshot(uri) else {
      return json_rpc_result(id, Value::Array(Vec::new()));
    };

    let mut actions = Vec::new();
    if code_action_kind_allowed(only_filter.as_deref(), CODE_ACTION_QUICKFIX) {
      actions.extend(build_quickfix_actions(
        uri,
        &snap.rel_path,
        &snap.text,
        &snap.raw_diags,
        query_range,
      ));
    }
    if code_action_kind_allowed(only_filter.as_deref(), CODE_ACTION_FIX_ALL_REPO_LINT)
      && let Some(fix_all) = self.build_fix_all_action(uri, &snap.rel_path, &snap.text)
    {
      actions.push(fix_all);
    }

    json_rpc_result(id, Value::Array(actions))
  }

  fn handle_document_link(&self, id: &Value, params: &Value) -> Value {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return json_rpc_error(id, RPC_INVALID_PARAMS, "missing textDocument.uri");
    };
    let Some((rel_path, text)) = self.lookup_document_text(uri) else {
      return json_rpc_result(id, Value::Array(Vec::new()));
    };
    let links =
      self.session.resolve_document_links(&self.repo_root, &rel_path, &text).unwrap_or_default();
    let val = serde_json::to_value(links).unwrap_or_else(|_| Value::Array(Vec::new()));
    json_rpc_result(id, val)
  }

  fn lookup_document_snapshot(&self, uri: &str) -> Option<DocSnapshot> {
    if let Some(open) = self.open_docs.get(uri) {
      return Some(DocSnapshot {
        rel_path: open.rel_path.clone(),
        text: open.text.clone(),
        raw_diags: open.raw_s0_diags.clone(),
      });
    }
    let rel_path = uri_to_repo_rel_path(&self.repo_root, uri)?;
    let text = self.session.base_vfs().read_utf8(&rel_path).ok()?.to_owned();
    let analyzed = self.session.analyze_open_document_full(&rel_path, &text).ok()?;
    Some(DocSnapshot { rel_path, text, raw_diags: analyzed.raw_diagnostics })
  }

  fn lookup_document_text(&self, uri: &str) -> Option<(String, String)> {
    if let Some(open) = self.open_docs.get(uri) {
      return Some((open.rel_path.clone(), open.text.clone()));
    }
    let rel_path = uri_to_repo_rel_path(&self.repo_root, uri)?;
    let text = self.session.base_vfs().read_utf8(&rel_path).ok()?.to_owned();
    Some((rel_path, text))
  }

  fn build_fix_all_action(&self, uri: &str, rel_path: &str, text: &str) -> Option<Value> {
    let lsp_edit = self.session.compute_fix_all_edit(rel_path, text).ok().flatten()?;
    Some(json!({
      "title": "Fix all auto-fixable repo_lint issues",
      "kind": CODE_ACTION_FIX_ALL_REPO_LINT,
      "edit": {
        "changes": {
          uri: [lsp_edit]
        }
      }
    }))
  }

  fn handle_notification(
    &mut self,
    method: &str,
    params: &Value,
    out: &mut Vec<Value>,
  ) -> Option<u8> {
    if method == "exit" {
      return Some(u8::from(!self.shutdown_requested));
    }
    if !self.initialized || self.shutdown_requested {
      return None;
    }

    match method {
      "textDocument/didOpen" => self.handle_did_open(params, out),
      "textDocument/didChange" => self.handle_did_change(params, out),
      "textDocument/didSave" => self.handle_did_save(params, out),
      "textDocument/didClose" => self.handle_did_close(params, out),
      "workspace/didChangeWatchedFiles" => self.handle_did_change_watched_files(out),
      _ => {}
    }
    None
  }

  fn handle_did_open(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    let Some(text) = params.pointer("/textDocument/text").and_then(Value::as_str) else {
      return;
    };
    let version = params.pointer("/textDocument/version").and_then(Value::as_i64);
    let Some(rel_path) = uri_to_repo_rel_path(&self.repo_root, uri) else {
      return;
    };

    let (raw_s0_diags, s0_lsp_diags) = self.evaluate_s0(&rel_path, text);
    let cached_py_diags = self.evaluate_python_if_applicable(&rel_path, text);
    let doc = OpenDocState {
      rel_path,
      version,
      text: text.to_owned(),
      raw_s0_diags,
      s0_lsp_diags,
      cached_py_diags,
    };
    out.push(publish_doc_diagnostics(uri, &doc));
    self.open_docs.insert(uri.to_owned(), doc);
  }

  fn handle_did_change(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    let version = params.pointer("/textDocument/version").and_then(Value::as_i64);
    let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
      return;
    };
    let Some((rel_path, prev_text)) =
      self.open_docs.get(uri).map(|d| (d.rel_path.clone(), d.text.clone()))
    else {
      return;
    };

    let mut updated_text = prev_text.clone();
    for change in changes {
      let Some(new_piece) = change.get("text").and_then(Value::as_str) else {
        continue;
      };
      let range =
        change.get("range").and_then(|raw| serde_json::from_value::<LspRange>(raw.clone()).ok());
      updated_text = apply_content_change(&updated_text, range, new_piece);
    }

    let (raw_s0_diags, s0_lsp_diags) = self.evaluate_s0(&rel_path, &updated_text);
    if let Some(doc) = self.open_docs.get_mut(uri) {
      if updated_text != prev_text {
        doc.cached_py_diags.clear();
      }
      doc.version = version;
      doc.text = updated_text;
      doc.raw_s0_diags = raw_s0_diags;
      doc.s0_lsp_diags = s0_lsp_diags;
      out.push(publish_doc_diagnostics(uri, doc));
    }
  }

  fn handle_did_save(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    let saved_text_param = params.get("text").and_then(Value::as_str).map(str::to_owned);
    let Some((rel_path, current_text)) = self
      .open_docs
      .get(uri)
      .map(|d| (d.rel_path.clone(), saved_text_param.clone().unwrap_or_else(|| d.text.clone())))
      .or_else(|| {
        let rel = uri_to_repo_rel_path(&self.repo_root, uri)?;
        let txt = saved_text_param?;
        Some((rel, txt))
      })
    else {
      return;
    };

    let is_open = self.open_docs.contains_key(uri);
    if !self.session.patch_tracked_file(&rel_path, current_text.as_bytes().to_vec())
      && let Ok(loaded) = self.vfs_loader.load_vfs(&self.repo_root)
    {
      let synced = if is_open {
        loaded.with_overlay(&rel_path, current_text.as_bytes().to_vec())
      } else {
        loaded
      };
      self.session.update_base_vfs_resilient(synced);
    }

    let (raw_s0_diags, s0_lsp_diags) = self.evaluate_s0(&rel_path, &current_text);
    let cached_py_diags = self.evaluate_python_if_applicable(&rel_path, &current_text);
    if let Some(doc) = self.open_docs.get_mut(uri) {
      doc.text = current_text;
      doc.raw_s0_diags = raw_s0_diags;
      doc.s0_lsp_diags = s0_lsp_diags;
      doc.cached_py_diags = cached_py_diags;
      out.push(publish_doc_diagnostics(uri, doc));
    }
    self.refresh_open_docs_s0(Some(uri), out);
  }

  fn handle_did_close(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    self.open_docs.remove(uri);
    out.push(publish_raw_diagnostics(uri, None, &[]));
  }

  fn handle_did_change_watched_files(&mut self, out: &mut Vec<Value>) {
    if let Ok(fresh_vfs) = self.vfs_loader.load_vfs(&self.repo_root) {
      self.session.update_base_vfs_resilient(fresh_vfs);
    }
    self.refresh_open_docs_s0(None, out);
  }

  fn refresh_open_docs_s0(&mut self, skip_uri: Option<&str>, out: &mut Vec<Value>) {
    let uris: Vec<String> =
      self.open_docs.keys().filter(|uri| skip_uri != Some(uri.as_str())).cloned().collect();
    for uri in uris {
      if let Some((rel_path, text)) =
        self.open_docs.get(&uri).map(|d| (d.rel_path.clone(), d.text.clone()))
      {
        let (raw_s0_diags, s0_lsp_diags) = self.evaluate_s0(&rel_path, &text);
        if let Some(doc) = self.open_docs.get_mut(&uri) {
          doc.raw_s0_diags = raw_s0_diags;
          doc.s0_lsp_diags = s0_lsp_diags;
          out.push(publish_doc_diagnostics(&uri, doc));
        }
      }
    }
  }

  fn evaluate_s0(&self, rel_path: &str, text: &str) -> (Vec<Diagnostic>, Vec<LspDiagnostic>) {
    match self.session.analyze_open_document_full(rel_path, text) {
      Ok(analyzed) => (analyzed.raw_diagnostics, analyzed.lsp_diagnostics),
      Err(LintError::Parse { message, .. }) => {
        let zero = LspPosition { line: 0, character: 0 };
        let lsp = LspDiagnostic {
          range: LspRange { start: zero, end: zero },
          severity: 1,
          code: "manifest-parse-error".to_owned(),
          source: LSP_DIAGNOSTIC_SOURCE.to_owned(),
          message,
        };
        (Vec::new(), vec![lsp])
      }
      Err(_) => (Vec::new(), Vec::new()),
    }
  }

  fn evaluate_python_if_applicable(&mut self, rel_path: &str, text: &str) -> Vec<LspDiagnostic> {
    let is_py = Path::new(rel_path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("py"));
    if !is_py {
      return Vec::new();
    }
    self
      .py_linter
      .lint_python_file(&self.repo_root, rel_path, text)
      .iter()
      .filter(|diag| diag.file == rel_path)
      .map(|diag| line_diagnostic_to_lsp(text, diag))
      .collect()
  }
}

fn build_quickfix_actions(
  uri: &str,
  rel_path: &str,
  text: &str,
  raw_diags: &[Diagnostic],
  query_range: LspRange,
) -> Vec<Value> {
  let mut actions = Vec::new();
  let mut seen_batches: BTreeSet<(String, Vec<TextEdit>)> = BTreeSet::new();

  for diag in raw_diags {
    if diag.edits.is_empty() || diag.edits.iter().any(|edit| edit.path != rel_path) {
      continue;
    }
    let lsp_diag = diagnostic_to_lsp(Some(text), diag);
    if !ranges_intersect(query_range, lsp_diag.range) {
      continue;
    }
    if !seen_batches.insert((diag.rule.clone(), diag.edits.clone())) {
      continue;
    }
    let lsp_edits: Vec<_> = diag.edits.iter().map(|edit| text_edit_to_lsp(text, edit)).collect();
    actions.push(json!({
      "title": format!("Fix `{}` (repo_lint)", diag.rule),
      "kind": CODE_ACTION_QUICKFIX,
      "isPreferred": true,
      "diagnostics": [lsp_diag],
      "edit": {
        "changes": {
          uri: lsp_edits
        }
      }
    }));
  }
  actions
}

fn publish_doc_diagnostics(uri: &str, doc: &OpenDocState) -> Value {
  let mut combined = doc.s0_lsp_diags.clone();
  combined.extend(doc.cached_py_diags.iter().cloned());
  publish_raw_diagnostics(uri, doc.version, &combined)
}

fn publish_raw_diagnostics(
  uri: &str,
  version: Option<i64>,
  diagnostics: &[LspDiagnostic],
) -> Value {
  let mut params = serde_json::Map::new();
  params.insert("uri".to_owned(), Value::String(uri.to_owned()));
  if let Some(ver) = version {
    params.insert("version".to_owned(), Value::from(ver));
  }
  params.insert(
    "diagnostics".to_owned(),
    serde_json::to_value(diagnostics).unwrap_or_else(|_| Value::Array(Vec::new())),
  );
  json!({
    "jsonrpc": "2.0",
    "method": "textDocument/publishDiagnostics",
    "params": Value::Object(params)
  })
}

fn extract_workspace_root_from_init(params: &Value) -> Option<PathBuf> {
  let folder_uri = params
    .pointer("/workspaceFolders/0/uri")
    .and_then(Value::as_str)
    .or_else(|| params.get("rootUri").and_then(Value::as_str));
  if let Some(uri) = folder_uri
    && let Some(path) = file_uri_to_path(uri)
  {
    return Some(normalize_workspace_root(&path));
  }
  params.get("rootPath").and_then(Value::as_str).map(|raw| normalize_workspace_root(Path::new(raw)))
}

fn code_action_kind_allowed(only_filter: Option<&[String]>, action_kind: &str) -> bool {
  let Some(filters) = only_filter else {
    return true;
  };
  filters.iter().any(|req| {
    action_kind == req || action_kind.strip_prefix(req).is_some_and(|rest| rest.starts_with('.'))
  })
}

fn json_rpc_result(id: &Value, result: Value) -> Value {
  let mut map = serde_json::Map::with_capacity(3);
  map.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
  map.insert("id".to_owned(), id.clone());
  map.insert("result".to_owned(), result);
  Value::Object(map)
}

fn json_rpc_error(id: &Value, code: i32, message: &str) -> Value {
  json!({
    "jsonrpc": "2.0",
    "id": id,
    "error": {
      "code": code,
      "message": message
    }
  })
}

#[cfg(test)]
#[path = "server_test.rs"]
mod tests;
