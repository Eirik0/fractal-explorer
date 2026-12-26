//! Zero-dependency JSON-RPC 2.0 Language Server Protocol state machine over `WorkspaceSession`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tarski_core::diagnostics::{Diagnostic, RepoPath, TarskiError, TextEdit};
use tarski_core::vfs::{RepoVfs, is_ignored_walk_path};

use crate::session::{
  LSP_DIAGNOSTIC_SOURCE,
  LspDiagnostic,
  LspPosition,
  LspRange,
  WorkspaceSession,
  apply_content_change,
  diagnostic_to_lsp,
  ranges_intersect,
  text_edit_to_lsp,
};
use crate::transport::{TransportError, read_rpc_message, write_rpc_message};
use crate::uri::{file_uri_to_path, normalize_workspace_root, uri_to_repo_relative_path};

const CODE_ACTION_QUICKFIX: &str = "quickfix";
const CODE_ACTION_FIX_ALL: &str = "source.fixAll";
const CODE_ACTION_FIX_ALL_TARSKI: &str = "source.fixAll.tarski";

const RPC_INVALID_REQUEST: i32 = -32600;
const RPC_METHOD_NOT_FOUND: i32 = -32601;
const RPC_INVALID_PARAMS: i32 = -32602;
const RPC_SERVER_NOT_INITIALIZED: i32 = -32002;

/// Injectable workspace `RepoVfs` snapshot loader invoked on `initialize`, `didSave`, and
/// `workspace/didChangeWatchedFiles`.
pub trait VfsLoader {
  /// Load a fresh `RepoVfs` snapshot from `repo_root`.
  ///
  /// # Errors
  ///
  /// Returns `TarskiError` when repository scanning or UTF-8 file loading fails.
  fn load_vfs(&mut self, repo_root: &Path) -> Result<RepoVfs, TarskiError>;
}

struct OpenDocumentState {
  path: RepoPath,
  version: Option<i64>,
  text: String,
  raw_diagnostics: Vec<Diagnostic>,
  lsp_diagnostics: Vec<LspDiagnostic>,
}

struct DocumentSnapshot {
  path: RepoPath,
  text: String,
  raw_diagnostics: Vec<Diagnostic>,
}

/// Stateful JSON-RPC 2.0 LSP server driving `WorkspaceSession` diagnostics, Quick Fixes,
/// `source.fixAll.tarski`, and `proof-ref:` `DocumentLink`s.
pub struct LspServer {
  repo_root: PathBuf,
  session: WorkspaceSession,
  vfs_loader: Box<dyn VfsLoader>,
  open_documents: BTreeMap<String, OpenDocumentState>,
  initialized: bool,
  shutdown_requested: bool,
}

impl LspServer {
  #[must_use]
  pub fn new(repo_root: &Path, vfs_loader: Box<dyn VfsLoader>) -> Self {
    Self {
      repo_root: normalize_workspace_root(repo_root),
      session: WorkspaceSession::empty(),
      vfs_loader,
      open_documents: BTreeMap::new(),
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
    while let Some(message) = read_rpc_message(reader)? {
      outbound.clear();
      let maybe_exit = self.handle_message(&message, &mut outbound);
      for outbound_message in &outbound {
        write_rpc_message(writer, outbound_message)?;
      }
      if let Some(code) = maybe_exit {
        return Ok(code);
      }
    }
    Ok(u8::from(!self.shutdown_requested && self.initialized))
  }

  /// Process a single decoded JSON-RPC message, appending outbound responses/notifications to
  /// `out` and returning `Some(exit_code)` only on an `"exit"` notification.
  pub fn handle_message(&mut self, message: &Value, out: &mut Vec<Value>) -> Option<u8> {
    let Some(object) = message.as_object() else {
      out.push(json_rpc_error(&Value::Null, RPC_INVALID_REQUEST, "expected JSON-RPC object"));
      return None;
    };
    let has_id = object.contains_key("id");
    let id = object.get("id").unwrap_or(&Value::Null);
    let Some(method) = object.get("method").and_then(Value::as_str) else {
      if has_id {
        out.push(json_rpc_error(id, RPC_INVALID_REQUEST, "missing JSON-RPC method"));
      }
      return None;
    };
    let params = object.get("params").unwrap_or(&Value::Null);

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
    let watch_config = self.session.watch_config();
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
              CODE_ACTION_FIX_ALL_TARSKI
            ]
          },
          "documentLinkProvider": {
            "resolveProvider": false
          },
          "experimental": {
            "ignoredDirs": watch_config.ignored_dirs,
            "watchGlobs": watch_config.watch_globs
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
      .map(|array| array.iter().filter_map(Value::as_str).map(str::to_owned).collect());

    let Some(snapshot) = self.lookup_document_snapshot(uri) else {
      return json_rpc_result(id, Value::Array(Vec::new()));
    };

    let mut actions = Vec::new();
    if code_action_kind_allowed(only_filter.as_deref(), CODE_ACTION_QUICKFIX) {
      actions.extend(build_quickfix_actions(
        uri,
        &snapshot.path,
        &snapshot.text,
        &snapshot.raw_diagnostics,
        query_range,
      ));
    }
    if code_action_kind_allowed(only_filter.as_deref(), CODE_ACTION_FIX_ALL_TARSKI)
      && let Some(fix_all) = self.build_fix_all_action(uri, &snapshot.path, &snapshot.text)
    {
      actions.push(fix_all);
    }

    json_rpc_result(id, Value::Array(actions))
  }

  fn handle_document_link(&self, id: &Value, params: &Value) -> Value {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return json_rpc_error(id, RPC_INVALID_PARAMS, "missing textDocument.uri");
    };
    let Some((path, text)) = self.lookup_document_text(uri) else {
      return json_rpc_result(id, Value::Array(Vec::new()));
    };
    let links =
      self.session.resolve_document_links(&self.repo_root, &path, &text).unwrap_or_default();
    let value = serde_json::to_value(links).unwrap_or_else(|_| Value::Array(Vec::new()));
    json_rpc_result(id, value)
  }

  fn lookup_document_snapshot(&self, uri: &str) -> Option<DocumentSnapshot> {
    if let Some(open) = self.open_documents.get(uri) {
      if self.session.is_ignored_path(&open.path) {
        return None;
      }
      return Some(DocumentSnapshot {
        path: open.path.clone(),
        text: open.text.clone(),
        raw_diagnostics: open.raw_diagnostics.clone(),
      });
    }
    let path = uri_to_repo_relative_path(&self.repo_root, uri)?;
    if self.session.is_ignored_path(&path) {
      return None;
    }
    let text = self.session.base_vfs().read_utf8(&path).ok()?.to_owned();
    let analyzed = self.session.analyze_open_document_full(&path, &text).ok()?;
    Some(DocumentSnapshot { path, text, raw_diagnostics: analyzed.raw_diagnostics })
  }

  fn lookup_document_text(&self, uri: &str) -> Option<(RepoPath, String)> {
    if let Some(open) = self.open_documents.get(uri) {
      if self.session.is_ignored_path(&open.path) {
        return None;
      }
      return Some((open.path.clone(), open.text.clone()));
    }
    let path = uri_to_repo_relative_path(&self.repo_root, uri)?;
    if self.session.is_ignored_path(&path) {
      return None;
    }
    let text = self.session.base_vfs().read_utf8(&path).ok()?.to_owned();
    Some((path, text))
  }

  fn build_fix_all_action(&self, uri: &str, path: &RepoPath, text: &str) -> Option<Value> {
    let lsp_edit = self.session.compute_fix_all_edit(path, text).ok().flatten()?;
    Some(json!({
      "title": "Fix all auto-fixable tarski issues",
      "kind": CODE_ACTION_FIX_ALL_TARSKI,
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
      "workspace/didChangeWatchedFiles" => self.handle_did_change_watched_files(params, out),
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
    let Some(path) = uri_to_repo_relative_path(&self.repo_root, uri) else {
      return;
    };
    if is_ignored_walk_path(&path) {
      out.push(publish_raw_diagnostics(uri, version, &[]));
      return;
    }

    let (raw_diagnostics, lsp_diagnostics) = self.evaluate_s0(&path, text);
    let document =
      OpenDocumentState { path, version, text: text.to_owned(), raw_diagnostics, lsp_diagnostics };
    out.push(publish_document_diagnostics(uri, &document));
    self.open_documents.insert(uri.to_owned(), document);
  }

  fn handle_did_change(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    let version = params.pointer("/textDocument/version").and_then(Value::as_i64);
    let Some(changes) = params.get("contentChanges").and_then(Value::as_array) else {
      return;
    };
    let Some((path, previous_text)) =
      self.open_documents.get(uri).map(|d| (d.path.clone(), d.text.clone()))
    else {
      return;
    };

    let mut updated_text = previous_text;
    for change in changes {
      let Some(new_piece) = change.get("text").and_then(Value::as_str) else {
        continue;
      };
      let range =
        change.get("range").and_then(|raw| serde_json::from_value::<LspRange>(raw.clone()).ok());
      updated_text = apply_content_change(&updated_text, range, new_piece);
    }

    let (raw_diagnostics, lsp_diagnostics) = self.evaluate_s0(&path, &updated_text);
    if let Some(document) = self.open_documents.get_mut(uri) {
      document.version = version;
      document.text = updated_text;
      document.raw_diagnostics = raw_diagnostics;
      document.lsp_diagnostics = lsp_diagnostics;
      out.push(publish_document_diagnostics(uri, document));
    }
  }

  fn handle_did_save(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    let saved_text_param = params.get("text").and_then(Value::as_str).map(str::to_owned);
    let Some((path, current_text)) = self
      .open_documents
      .get(uri)
      .map(|d| (d.path.clone(), saved_text_param.clone().unwrap_or_else(|| d.text.clone())))
      .or_else(|| {
        let resolved_path = uri_to_repo_relative_path(&self.repo_root, uri)?;
        let text = saved_text_param?;
        Some((resolved_path, text))
      })
    else {
      return;
    };

    let force_reload = self.session.requires_full_reload_on_save(&path, &current_text);
    if !force_reload && self.session.is_ignored_path(&path) {
      if let Some(document) = self.open_documents.get_mut(uri) {
        document.text = current_text;
        document.raw_diagnostics.clear();
        document.lsp_diagnostics.clear();
        out.push(publish_document_diagnostics(uri, document));
      }
      return;
    }

    if (force_reload || !self.session.patch_tracked_file(&path, current_text.as_bytes().to_vec()))
      && let Ok(loaded) = self.vfs_loader.load_vfs(&self.repo_root)
    {
      let open_text = self.open_documents.contains_key(uri).then_some(current_text.as_str());
      self.session.apply_reloaded_vfs_after_save(loaded, &path, open_text);
    }

    let (raw_diagnostics, lsp_diagnostics) = self.evaluate_s0(&path, &current_text);
    if let Some(document) = self.open_documents.get_mut(uri) {
      document.text = current_text;
      document.raw_diagnostics = raw_diagnostics;
      document.lsp_diagnostics = lsp_diagnostics;
      out.push(publish_document_diagnostics(uri, document));
    }
    self.refresh_open_documents_s0(Some(uri), out);
  }

  fn handle_did_close(&mut self, params: &Value, out: &mut Vec<Value>) {
    let Some(uri) = params.pointer("/textDocument/uri").and_then(Value::as_str) else {
      return;
    };
    self.open_documents.remove(uri);
    out.push(publish_raw_diagnostics(uri, None, &[]));
  }

  fn handle_did_change_watched_files(&mut self, params: &Value, out: &mut Vec<Value>) {
    if self.watched_file_changes_all_ignored(params) {
      return;
    }
    if let Ok(fresh_vfs) = self.vfs_loader.load_vfs(&self.repo_root) {
      self.session.update_base_vfs_resilient(fresh_vfs);
    }
    self.refresh_open_documents_s0(None, out);
  }

  fn watched_file_changes_all_ignored(&self, params: &Value) -> bool {
    let Some(changes) = params.get("changes").and_then(Value::as_array) else {
      return false;
    };
    !changes.is_empty()
      && changes.iter().all(|event| {
        event
          .get("uri")
          .and_then(Value::as_str)
          .and_then(|uri| uri_to_repo_relative_path(&self.repo_root, uri))
          .is_some_and(|path| !self.session.should_reload_on_watched_path(&path))
      })
  }

  fn refresh_open_documents_s0(&mut self, skip_uri: Option<&str>, out: &mut Vec<Value>) {
    let uris: Vec<String> =
      self.open_documents.keys().filter(|uri| skip_uri != Some(uri.as_str())).cloned().collect();
    for uri in uris {
      if let Some((path, text)) =
        self.open_documents.get(&uri).map(|d| (d.path.clone(), d.text.clone()))
      {
        let (raw_diagnostics, lsp_diagnostics) = self.evaluate_s0(&path, &text);
        if let Some(document) = self.open_documents.get_mut(&uri) {
          document.raw_diagnostics = raw_diagnostics;
          document.lsp_diagnostics = lsp_diagnostics;
          out.push(publish_document_diagnostics(&uri, document));
        }
      }
    }
  }

  fn evaluate_s0(&self, path: &RepoPath, text: &str) -> (Vec<Diagnostic>, Vec<LspDiagnostic>) {
    match self.session.analyze_open_document_full(path, text) {
      Ok(analyzed) => (analyzed.raw_diagnostics, analyzed.lsp_diagnostics),
      Err(TarskiError::Parse { message, .. }) => {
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
}

fn build_quickfix_actions(
  uri: &str,
  path: &RepoPath,
  text: &str,
  raw_diagnostics: &[Diagnostic],
  query_range: LspRange,
) -> Vec<Value> {
  let mut actions = Vec::new();
  let mut seen_batches: BTreeSet<(String, Vec<TextEdit>)> = BTreeSet::new();

  for diagnostic in raw_diagnostics {
    if diagnostic.edits.is_empty() || diagnostic.edits.iter().any(|edit| &edit.path != path) {
      continue;
    }
    let lsp_diagnostic = diagnostic_to_lsp(Some(text), diagnostic);
    if !ranges_intersect(query_range, lsp_diagnostic.range) {
      continue;
    }
    if !seen_batches.insert((diagnostic.rule.clone(), diagnostic.edits.clone())) {
      continue;
    }
    let lsp_edits: Vec<_> =
      diagnostic.edits.iter().map(|edit| text_edit_to_lsp(text, edit)).collect();
    actions.push(json!({
      "title": format!("Fix `{}` (tarski)", diagnostic.rule),
      "kind": CODE_ACTION_QUICKFIX,
      "isPreferred": true,
      "diagnostics": [lsp_diagnostic],
      "edit": {
        "changes": {
          uri: lsp_edits
        }
      }
    }));
  }
  actions
}

fn publish_document_diagnostics(uri: &str, document: &OpenDocumentState) -> Value {
  publish_raw_diagnostics(uri, document.version, &document.lsp_diagnostics)
}

fn publish_raw_diagnostics(
  uri: &str,
  version: Option<i64>,
  diagnostics: &[LspDiagnostic],
) -> Value {
  let mut params = serde_json::Map::new();
  params.insert("uri".to_owned(), Value::String(uri.to_owned()));
  if let Some(version) = version {
    params.insert("version".to_owned(), Value::from(version));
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
  filters.iter().any(|requested| {
    action_kind == requested
      || action_kind.strip_prefix(requested).is_some_and(|rest| rest.starts_with('.'))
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
