use repo_lint_core::config::ContractSpec;

use super::generate_contract_ts;

#[test]
fn emits_deep_readonly_tagged_interfaces_unit_enums_and_safe_constants() {
  let rust_src = r#"
pub const MAX_ITERATIONS: u32 = 1_000_000;
pub const MIN_ZOOM_EXP: i32 = -50;
pub const MAX_SAFE_PIXELS: usize = 9_007_199_254_740_991;

#[derive(Serialize)]
pub enum RenderStrategyDescriptor {
  #[serde(rename = "0")]
  Scanline,
  #[serde(rename = "1")]
  MarianiSilver,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadConfig {
  pub current_threads: u32,
  pub matrix: Vec<Vec<u32>>,
  #[serde(skip_serializing_if = "Option::is_none")]
  pub hint_label: Option<String>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum ClientMessage {
  ThreadSettings { thread_count: u32 },
  ResetView,
}

#[derive(Serialize)]
#[serde(tag = "type")]
pub enum ServerMessage {
  #[serde(rename = "ServerInit", rename_all = "camelCase")]
  Init {
    strategy: RenderStrategyDescriptor,
    thread_config: ThreadConfig,
  },
}
"#;
  let spec = ContractSpec {
    constants: vec![
      "MAX_ITERATIONS".to_owned(),
      "MIN_ZOOM_EXP".to_owned(),
      "MAX_SAFE_PIXELS".to_owned(),
    ],
    output: "src/protocol_api.ts".to_owned(),
    sources: vec!["wire.rs".to_owned()],
    types: vec!["ClientMessage".to_owned(), "ServerMessage".to_owned()],
  };
  let ts = generate_contract_ts(&spec, &[("wire.rs".to_owned(), rust_src.to_owned())])
    .expect("valid contract");
  assert!(!ts.contains('\r'));
  assert!(ts.contains("export const MAX_ITERATIONS = 1000000;"));
  assert!(ts.contains("export const MIN_ZOOM_EXP = -50;"));
  assert!(ts.contains("export const RENDER_STRATEGY_SCANLINE = \"0\";"));
  assert!(ts.contains("export const CLIENT_THREAD_SETTINGS = \"threadSettings\";"));
  assert!(ts.contains("export const SERVER_INIT = \"ServerInit\";"));
  assert!(ts.contains(
    "export type RenderStrategyDescriptor =\n  | typeof RENDER_STRATEGY_SCANLINE\n  | typeof RENDER_STRATEGY_MARIANI_SILVER;"
  ));
  assert!(ts.contains("export type ServerMessage = ServerInit;"));
  assert!(ts.contains("readonly currentThreads: number;"));
  assert!(ts.contains("readonly threadCount: number;"));
  assert!(ts.contains("readonly matrix: readonly (readonly number[])[];"));
  assert!(ts.contains("readonly hintLabel?: string;"));
  assert!(ts.contains("export interface ClientThreadSettings {"));
  assert!(ts.contains("export interface ServerInit {"));
}

#[test]
fn rejects_flatten_untagged_64bit_ints_unsafe_consts_and_bare_options() {
  let cases = [
    (
      "#[serde(tag = \"type\")] enum Bad { A { #[serde(flatten)] x: Inner } } struct Inner { a: u32 }",
      "flatten",
    ),
    ("#[serde(untagged)] enum Bad { A { a: u32 } }", "untagged"),
    ("struct Bad { count: usize }", "64-bit/pointer-sized"),
    ("struct Bad { multi_word: u32 }", "multi-word DTO field"),
    ("struct Bad { label: Option<String> }", "skip_serializing_if"),
    ("struct Bad { unknown: ForeignType }", "not a known DTO"),
    (
      "#[serde(tag = \"type\", rename_all = \"camelCase\")] enum Bad { Var { snake_field: u32 } }",
      "multi-word DTO field",
    ),
  ];
  for (src, expected_substr) in cases {
    let spec = ContractSpec {
      constants: Vec::new(),
      output: "out.ts".to_owned(),
      sources: vec!["bad.rs".to_owned()],
      types: vec!["Bad".to_owned()],
    };
    let err = generate_contract_ts(&spec, &[("bad.rs".to_owned(), src.to_owned())])
      .expect_err("expected contract validation failure");
    assert!(err.to_string().contains(expected_substr), "expected '{expected_substr}' in '{err}'");
  }

  let big_const_spec = ContractSpec {
    constants: vec!["TOO_BIG".to_owned()],
    output: "out.ts".to_owned(),
    sources: vec!["bad.rs".to_owned()],
    types: Vec::new(),
  };
  let err = generate_contract_ts(
    &big_const_spec,
    &[("bad.rs".to_owned(), "pub const TOO_BIG: u64 = 9_007_199_254_740_992;".to_owned())],
  )
  .expect_err("exceeds 2^53 - 1");
  assert!(err.to_string().contains("2^53 - 1"));
}
