use std::collections::BTreeMap;

use oxc_allocator::Allocator;
use oxc_parser::Parser;
use oxc_span::SourceType;

use super::check;
use crate::config::{NamingConfig, ReplacementHints, TarskiConfig};
use crate::diagnostics::RepoPath;

#[test]
fn checks_ts_declarations_private_fields_params_catch_and_aliased_imports() {
  let source = r#"
import { externalBuf, other as localBuf } from "./external.ts";

export interface BadCfg<TVal> {
  readonly msgCount: number;
  readPos(prevVal: number): number;
}

export class FrameBuf {
  readonly #curBuf: Uint8Array;

  constructor(srcBuf: Uint8Array) {
    this.#curBuf = srcBuf;
  }

  public readMsg(): number {
    try {
      const { externalErr: parsedError, rawVal } = { externalErr: 1, rawVal: 2 };
      return parsedError + rawVal + externalBuf.length + localBuf.length + this.#curBuf.length;
    } catch (err) {
      return Number(err);
    }
  }
}
"#;
  let path = RepoPath::new("ui/src/frame_view.ts");
  let diagnostics = run_ts_naming(&path, source, &sample_config());
  let flagged: Vec<&str> = diagnostics
    .iter()
    .filter(|diagnostic| diagnostic.rule == "identifier-subword")
    .map(|diagnostic| {
      let span = diagnostic.span.expect("span");
      &source[span.start()..span.end()]
    })
    .collect();
  assert_eq!(
    flagged,
    vec![
      "localBuf", "BadCfg", "TVal", "msgCount", "readPos", "prevVal", "prevVal", "FrameBuf",
      "#curBuf", "#curBuf", "srcBuf", "srcBuf", "readMsg", "rawVal", "err",
    ]
  );
}

#[test]
fn exempts_member_accesses_non_aliased_imports_and_object_literal_keys() {
  let source = r#"
import { cfgValue, type ConfigurationChangeEvent } from "external-pkg";

export function buildPayload(event: ConfigurationChangeEvent): Record<string, unknown> {
  const active = event.affectsConfiguration("tarski.enable");
  return {
    cfg: cfgValue,
    msg: active,
    ws: true,
  };
}
"#;
  let path = RepoPath::new("ui/src/clean.ts");
  let diagnostics = run_ts_naming(&path, source, &sample_config());
  assert!(diagnostics.is_empty(), "external TS surfaces must stay exempt: {diagnostics:?}");
}

#[test]
fn checks_aliased_named_and_namespace_exports_while_exempting_plain_reexports() {
  let source = r#"
import { externalBuf } from "./external.ts";

const cleanConfig = 1;
export { cleanConfig as cfg };
export { externalBuf } from "./external.ts";
export { externalBuf as localCfg } from "./external.ts";
export * as badWs from "./external.ts";
export const used = externalBuf;
"#;
  let path = RepoPath::new("ui/src/exports.ts");
  let diagnostics = run_ts_naming(&path, source, &sample_config());
  let flagged: Vec<&str> = diagnostics
    .iter()
    .filter(|diagnostic| diagnostic.rule == "identifier-subword")
    .map(|diagnostic| {
      let span = diagnostic.span.expect("span");
      &source[span.start()..span.end()]
    })
    .collect();
  assert_eq!(flagged, vec!["cfg", "localCfg", "badWs"]);
}

fn run_ts_naming(
  path: &RepoPath,
  source: &str,
  config: &TarskiConfig,
) -> Vec<crate::diagnostics::Diagnostic> {
  let allocator = Allocator::default();
  let parsed = Parser::new(&allocator, source, SourceType::ts()).parse();
  let mut diagnostics = Vec::new();
  check(path, source, &parsed.program, config, &mut diagnostics);
  diagnostics
}

fn sample_config() -> TarskiConfig {
  TarskiConfig {
    naming: NamingConfig {
      allowed_compounds: Vec::new(),
      allowed_directories: std::collections::BTreeSet::new(),
      banned_subwords: BTreeMap::from([
        ("buf".to_owned(), ReplacementHints::new(vec!["buffer".to_owned()])),
        ("cfg".to_owned(), ReplacementHints::new(vec!["config".to_owned()])),
        ("configuration".to_owned(), ReplacementHints::new(vec!["config".to_owned()])),
        ("cur".to_owned(), ReplacementHints::new(vec!["current".to_owned()])),
        ("err".to_owned(), ReplacementHints::new(vec!["error".to_owned()])),
        ("msg".to_owned(), ReplacementHints::new(vec!["message".to_owned()])),
        ("pos".to_owned(), ReplacementHints::new(vec!["offset".to_owned(), "position".to_owned()])),
        ("prev".to_owned(), ReplacementHints::new(vec!["previous".to_owned()])),
        ("src".to_owned(), ReplacementHints::new(vec!["source".to_owned()])),
        ("val".to_owned(), ReplacementHints::new(vec!["value".to_owned()])),
        (
          "ws".to_owned(),
          ReplacementHints::new(vec![
            "websocket".to_owned(),
            "whitespace".to_owned(),
            "workspace".to_owned(),
          ]),
        ),
      ]),
      scoped: Vec::new(),
    },
    ..TarskiConfig::default()
  }
}
