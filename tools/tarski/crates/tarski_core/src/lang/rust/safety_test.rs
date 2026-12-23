use std::collections::BTreeSet;

use super::check_rust_safety;
use crate::config::{Stratum, TargetSpec, TarskiConfig};
use crate::diagnostics::{Diagnostic, RepoPath};
use crate::rules::text_fix::{LineIndex, SourceLineContext};
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;
use crate::{check_file, check_vfs_raw};

fn run_safety(file_path: &str, source: &str) -> Vec<Diagnostic> {
  let parsed = syn::parse_file(source).expect("parse rust");
  let lines = LineIndex::new(source);
  let path = RepoPath::new(file_path);
  let context = SourceLineContext { path: &path, source, lines: &lines };
  let mut diagnostics = Vec::new();
  check_rust_safety(&context, &parsed, &mut diagnostics);
  diagnostics
}

#[test]
fn flags_panicking_macros_and_methods_in_non_unwinding_extern_bodies_and_closures() {
  let invalid = r#"
pub extern "C" fn c_abi(opt: Option<u32>, res: Result<u32, u32>) -> u32 {
  assert!(opt.is_some());
  core::assert_eq!(1, 1);
  debug_assert!(true);
  std::debug_assert_ne!(1, 2);
  let closure = || {
    if opt.is_none() {
      panic!("boom");
    }
    res.expect_err("err")
  };
  let _ = closure();
  opt.unwrap() + res.expect("ok") + res.unwrap_err()
}

pub unsafe extern "system" fn sys_abi() {
  std::unreachable!();
}

pub extern fn bare_extern() {
  core::todo!();
}

pub struct Bridge;

impl Bridge {
  pub extern "C" fn method() {
    unimplemented!();
  }
}

pub trait FfiHook {
  extern "C" fn default_hook() {
    std::panic!("trait");
  }
}
"#;
  let diagnostics = run_safety("crates/demo/src/ffi.rs", invalid);
  assert_eq!(diagnostics.len(), 13, "{diagnostics:?}");
  assert!(diagnostics.iter().all(|d| d.rule == "rust-extern-c-no-panic"), "{diagnostics:?}");
  let highlighted: Vec<&str> = diagnostics
    .iter()
    .map(|d| {
      let span = d.span.expect("span");
      &invalid[span.start()..span.end()]
    })
    .collect();
  assert!(highlighted.contains(&"assert"), "{highlighted:?}");
  assert!(highlighted.contains(&"core::assert_eq"), "{highlighted:?}");
  assert!(highlighted.contains(&"debug_assert"), "{highlighted:?}");
  assert!(highlighted.contains(&"std::debug_assert_ne"), "{highlighted:?}");
  assert!(highlighted.contains(&"panic"), "{highlighted:?}");
  assert!(highlighted.contains(&"expect_err"), "{highlighted:?}");
  assert!(highlighted.contains(&"unwrap"), "{highlighted:?}");
  assert!(highlighted.contains(&"expect"), "{highlighted:?}");
  assert!(highlighted.contains(&"unwrap_err"), "{highlighted:?}");
  assert!(highlighted.contains(&"std::unreachable"), "{highlighted:?}");
  assert!(highlighted.contains(&"core::todo"), "{highlighted:?}");
  assert!(highlighted.contains(&"unimplemented"), "{highlighted:?}");
  assert!(highlighted.contains(&"std::panic"), "{highlighted:?}");
}

#[test]
fn allows_unwinding_extern_abis_indexing_non_panicking_calls_and_cfg_test() {
  let valid = r#"
unsafe extern "C" {
  fn host_callback(x: i32) -> i32;
}

pub extern "C-unwind" fn unwind_ok(opt: Option<u32>) -> u32 {
  assert!(opt.is_some());
  opt.unwrap()
}

pub extern "system-unwind" fn sys_unwind_ok() {
  panic!("allowed");
}

pub extern "Rust" fn rust_abi_ok() {
  unreachable!();
}

pub fn normal_rust(cb: extern "C" fn()) {
  let _ = cb;
  panic!("normal rust fn");
}

pub extern "C" fn safe_c_abi(slice: &[u32], opt: Option<u32>) -> u32 {
  let first = slice[0];
  first.wrapping_add(opt.unwrap_or_default())
}

#[cfg(test)]
extern "C" fn test_only_extern() {
  panic!("ignored under cfg(test)");
}
"#;
  let diagnostics = run_safety("crates/demo/src/ffi.rs", valid);
  assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn flags_string_and_str_errors_in_results_and_associated_error_types() {
  let invalid = r"
pub fn bare_string() -> Result<u32, String> {
  Ok(1)
}

pub fn borrowed_str(s: &str) -> Result<u32, &str> {
  let _ = s;
  Ok(1)
}

pub fn elided_str(s: &str) -> Result<u32, &'_ str> {
  let _ = s;
  Ok(1)
}

pub fn static_str() -> std::result::Result<(), &'static str> {
  Ok(())
}

pub fn core_alloc_string() -> core::result::Result<u32, alloc::string::String> {
  Ok(1)
}

pub fn wrapped_result() -> Option<Result<u32, std::string::String>> {
  None
}

pub trait Parser {
  type Error = &'_ str;
  fn parse(&self) -> Result<(), String>;
}

pub struct Value;

impl Value {
  pub fn decode(&self) -> Result<Self, &'static str> {
    Ok(Self)
  }
}

impl TryFrom<u32> for Value {
  type Error = String;

  fn try_from(_v: u32) -> Result<Self, Self::Error> {
    Ok(Self)
  }
}

impl TryFrom<u64> for Value {
  type Error = &str;

  fn try_from(_v: u64) -> Result<Self, Self::Error> {
    Ok(Self)
  }
}
";
  let diagnostics = run_safety("crates/demo/src/parse.rs", invalid);
  assert_eq!(diagnostics.len(), 11, "{diagnostics:?}");
  assert!(diagnostics.iter().all(|d| d.rule == "rust-no-string-error"), "{diagnostics:?}");
  for diagnostic in &diagnostics {
    let span = diagnostic.span.expect("span");
    let text = &invalid[span.start()..span.end()];
    assert!(text.contains("String") || text.contains("str"), "unexpected span text: {text:?}");
  }
}

#[test]
fn allows_structured_errors_box_dyn_error_string_ok_and_one_arg_result_aliases() {
  let valid = r"
pub struct MyError;
pub type LocalResult<T> = std::result::Result<T, MyError>;

pub fn ok_is_string() -> Result<String, MyError> {
  Ok(String::new())
}

pub fn tuple_ok_with_string() -> Result<(Vec<String>, String), MyError> {
  Ok((Vec::new(), String::new()))
}

pub fn boxed_dyn_error() -> Result<(), Box<dyn std::error::Error>> {
  Ok(())
}

pub fn one_arg_alias() -> LocalResult<String> {
  Ok(String::new())
}

pub mod io_alias {
  pub type Result<T> = std::result::Result<T, super::MyError>;

  pub fn one_arg_result_alias() -> Result<String> {
    Ok(String::new())
  }
}

pub struct Adapter;

impl Iterator for Adapter {
  type Item = String;

  fn next(&mut self) -> Option<Self::Item> {
    None
  }
}

#[cfg(test)]
fn test_helper() -> Result<(), String> {
  Ok(())
}
";
  let diagnostics = run_safety("crates/demo/src/parse.rs", valid);
  assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn flags_secret_and_auth_token_fields_on_debug_derived_structs_and_enums() {
  let invalid = r"
#[derive(Debug)]
pub struct AuthRecord {
  pub client_secret: String,
  pub db_password: String,
  pub unix_passwd: String,
  pub user_credential: String,
  pub primary_api_key: String,
  pub tls_private_key: String,
  pub aws_access_key: String,
  pub session_cookie: String,
  pub bearer_header: String,
  pub auth_token: String,
  pub session_token: String,
  pub health_token: String,
  pub dev_token: String,
  pub access_token: String,
  pub refresh_token: String,
  pub bearer_token: String,
  pub csrf_token: String,
  pub launch_token: String,
  pub id_token: String,
  pub pending_launch_tokens: Vec<String>,
  pub r#secret: String,
}

#[cfg_attr(unix, derive(core::fmt::Debug))]
pub enum AuthEvent {
  Issued { session_token: String, request_id: u64 },
}
";
  let diagnostics = run_safety("crates/demo/src/auth.rs", invalid);
  assert_eq!(diagnostics.len(), 22, "{diagnostics:?}");
  assert!(diagnostics.iter().all(|d| d.rule == "rust-redact-debug-secrets"), "{diagnostics:?}");
  let fields: BTreeSet<&str> = diagnostics
    .iter()
    .map(|d| {
      let span = d.span.expect("span");
      &invalid[span.start()..span.end()]
    })
    .collect();
  assert!(fields.contains("client_secret"), "{fields:?}");
  assert!(fields.contains("pending_launch_tokens"), "{fields:?}");
  assert!(fields.contains("r#secret"), "{fields:?}");
  assert!(fields.contains("session_token"), "{fields:?}");
  assert!(!fields.contains("request_id"), "{fields:?}");
}

#[test]
fn allows_manual_debug_redaction_lexer_tokens_and_cfg_test_debug_derives() {
  let valid = r#"
pub struct RedactedAuth {
  session_token: String,
  api_key: String,
}

impl std::fmt::Debug for RedactedAuth {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.debug_struct("RedactedAuth")
      .field("session_token", &"<redacted>")
      .field("api_key", &"<redacted>")
      .finish()
  }
}

#[derive(Clone, Debug)]
pub struct LexerToken {
  pub token: String,
  pub tokens: Vec<String>,
  pub next_token: usize,
  pub token_kind: u8,
  pub css_token: String,
  pub cache_key: String,
  pub public_key: String,
  pub secretive: bool,
}

#[cfg_attr(test, derive(Debug))]
pub struct TestOnlyDebug {
  pub api_key: String,
}

#[derive(Debug)]
pub struct WithTestField {
  pub label: String,
  #[cfg(test)]
  pub password: String,
}

#[derive(Debug)]
pub struct Token(pub String);

#[derive(Debug)]
pub enum AuthError {
  MissingApiKey(String),
  Bearer,
}
"#;
  let diagnostics = run_safety("crates/demo/src/lexer.rs", valid);
  assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

#[test]
fn enforces_s0_and_s1_safety_rules_with_cli_and_check_file_lsp_parity() {
  let archive = r#"
-- tools/pkg/src/lib.rs --
#[derive(Debug)]
pub struct ToolCredentials {
  pub api_key: String,
}

pub fn parse_tool() -> Result<(), String> {
  Ok(())
}
-- crates/pkg/src/lib.rs --
pub extern "C" fn ffi_step(opt: Option<u32>) -> u32 {
  opt.unwrap()
}
-- crates/pkg/src/lib_test.rs --
#[derive(Debug)]
struct TestSecret {
  password: String,
}

extern "C" fn test_ffi() {
  panic!("allowed in test file");
}

fn test_parse() -> Result<(), String> {
  let _ = TestSecret { password: String::new() };
  let _ = test_ffi;
  Ok(())
}
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));
  let config = TarskiConfig {
    targets: vec![
      TargetSpec {
        id: "s0".to_owned(),
        paths: vec!["tools/**".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "s1".to_owned(),
        paths: vec!["crates/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
    ],
    ..TarskiConfig::default()
  };

  let all_diagnostics = check_vfs_raw(&vfs, &config).expect("vfs check");
  let safety_rules: BTreeSet<&str> =
    BTreeSet::from(["rust-extern-c-no-panic", "rust-no-string-error", "rust-redact-debug-secrets"]);

  for target in ["tools/pkg/src/lib.rs", "crates/pkg/src/lib.rs", "crates/pkg/src/lib_test.rs"] {
    let target_path = RepoPath::new(target);
    let cli_for_file: Vec<Diagnostic> = all_diagnostics
      .iter()
      .filter(|d| d.file == target_path && safety_rules.contains(d.rule.as_str()))
      .cloned()
      .collect();
    let lsp_for_file: Vec<Diagnostic> = check_file(&vfs, &config, &target_path)
      .expect("check_file")
      .into_iter()
      .filter(|d| safety_rules.contains(d.rule.as_str()))
      .collect();
    assert_eq!(cli_for_file, lsp_for_file, "CLI vs check_file mismatch for {target}");
  }

  let s0_rules: BTreeSet<&str> = all_diagnostics
    .iter()
    .filter(|d| d.file.as_str() == "tools/pkg/src/lib.rs")
    .map(|d| d.rule.as_str())
    .collect();
  assert!(s0_rules.contains("rust-redact-debug-secrets"), "{all_diagnostics:?}");
  assert!(s0_rules.contains("rust-no-string-error"), "{all_diagnostics:?}");

  let s1_rules: BTreeSet<&str> = all_diagnostics
    .iter()
    .filter(|d| d.file.as_str() == "crates/pkg/src/lib.rs")
    .map(|d| d.rule.as_str())
    .collect();
  assert!(s1_rules.contains("rust-extern-c-no-panic"), "{all_diagnostics:?}");

  let test_safety: Vec<&Diagnostic> = all_diagnostics
    .iter()
    .filter(|d| {
      d.file.as_str() == "crates/pkg/src/lib_test.rs" && safety_rules.contains(d.rule.as_str())
    })
    .collect();
  assert!(test_safety.is_empty(), "{test_safety:?}");
}
