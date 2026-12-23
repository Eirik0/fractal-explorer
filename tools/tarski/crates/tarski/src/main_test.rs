use std::collections::BTreeSet;

use tarski_core::CheckDomain;
use tarski_core::diagnostics::{Diagnostic, RepoPath, TextEdit};

use super::{OutputFormat, Subcommand, emit_diagnostics, parse_cli, run_cli};

#[test]
fn cli_returns_exit_code_two_on_unknown_flags_and_emits_jsonl_on_digest() {
  let mut out = Vec::new();
  let mut stderr = Vec::new();
  let bad_args = vec!["--unknown-flag".to_owned()];
  assert_eq!(run_cli(&bad_args, OutputFormat::Human, false, &mut out, &mut stderr), 2);
  assert!(String::from_utf8_lossy(&stderr).contains("Usage:"));

  for bad_domain in [
    vec!["check".to_owned(), "--domain=nonexistent".to_owned()],
    vec!["check".to_owned(), "--domain=css,".to_owned()],
    vec!["check".to_owned(), "--domain=".to_owned()],
    vec!["metrics".to_owned(), "--domain=css".to_owned()],
    vec!["check".to_owned(), "--dry-run".to_owned()],
    vec!["check".to_owned(), "--request-file".to_owned(), "unused.json".to_owned()],
  ] {
    assert_eq!(run_cli(&bad_domain, OutputFormat::Human, false, &mut out, &mut stderr), 2);
  }

  let temp_request =
    std::env::temp_dir().join(format!("tarski_cli_req_{}.json", std::process::id()));
  std::fs::write(&temp_request, "{}").expect("write empty digest request");
  out.clear();
  stderr.clear();
  let digest_args = vec![
    "digest".to_owned(),
    "--request-file".to_owned(),
    temp_request.to_string_lossy().into_owned(),
  ];
  assert_eq!(run_cli(&digest_args, OutputFormat::Human, false, &mut out, &mut stderr), 0);
  let rendered = String::from_utf8(out).expect("utf8 json");
  assert!(rendered.contains("\"signature_deltas\":[]"));
  drop(std::fs::remove_file(temp_request));
}

#[test]
fn parse_cli_handles_domain_lists_and_default_format_override() {
  let comma =
    parse_cli(&["check".to_owned(), "--domain=topology,proofs".to_owned()], OutputFormat::Github)
      .expect("comma domains");
  assert_eq!(comma.format, OutputFormat::Github);
  let Subcommand::Check { domains } = comma.subcommand else {
    panic!("expected check subcommand");
  };
  assert_eq!(domains, BTreeSet::from([CheckDomain::Topology, CheckDomain::Proofs]));

  let repeated = parse_cli(
    &[
      "check".to_owned(),
      "--domain".to_owned(),
      "css".to_owned(),
      "--domain".to_owned(),
      "html".to_owned(),
      "--format=human".to_owned(),
    ],
    OutputFormat::Github,
  )
  .expect("repeated domains");
  assert_eq!(repeated.format, OutputFormat::Human);
  let Subcommand::Check { domains } = repeated.subcommand else {
    panic!("expected check subcommand");
  };
  assert_eq!(domains, BTreeSet::from([CheckDomain::Css, CheckDomain::Html]));

  let all = parse_cli(&["check".to_owned(), "--domain=all".to_owned()], OutputFormat::Human)
    .expect("all domains");
  let Subcommand::Check { domains } = all.subcommand else {
    panic!("expected check subcommand");
  };
  assert_eq!(domains, CheckDomain::all_set());

  let fix_dry = parse_cli(
    &["fix".to_owned(), "--domain=rust,css".to_owned(), "--dry-run".to_owned()],
    OutputFormat::Human,
  )
  .expect("fix dry-run");
  let Subcommand::Fix { domains: fix_domains, dry_run } = fix_dry.subcommand else {
    panic!("expected fix subcommand");
  };
  assert!(dry_run);
  assert_eq!(fix_domains, BTreeSet::from([CheckDomain::Css, CheckDomain::Rust]));

  let lsp_parsed =
    parse_cli(&["lsp".to_owned(), "--root".to_owned(), ".".to_owned()], OutputFormat::Human)
      .expect("lsp subcommand");
  assert!(matches!(lsp_parsed.subcommand, Subcommand::Lsp));
  assert!(parse_cli(&["lsp".to_owned(), "--dry-run".to_owned()], OutputFormat::Human).is_none());
}

#[test]
fn github_format_emits_escaped_workflow_command_annotations() {
  let mut out = Vec::new();
  let mut stderr = Vec::new();
  let mut warning = Diagnostic::error(&RepoPath::new("docs/guide.md"), 4, "doc-note", "advisory");
  warning.severity = "warning".to_owned();
  let diagnostics = vec![
    Diagnostic::error(
      &RepoPath::new("ui/a,b:c.css"),
      12,
      "css-no-important",
      "100% forbidden\r\n next line",
    ),
    warning,
  ];
  emit_diagnostics(&diagnostics, OutputFormat::Github, false, &mut out, &mut stderr);
  let rendered = String::from_utf8(out).expect("utf8 github");
  assert_eq!(
    rendered,
    concat!(
      "::error file=ui/a%2Cb%3Ac.css,line=12,title=css-no-important::100%25 forbidden%0D%0A next line\n",
      "::warning file=docs/guide.md,line=4,title=doc-note::advisory\n",
    )
  );
  assert!(String::from_utf8_lossy(&stderr).contains("2 violation(s) found."));
}

#[test]
fn agent_jsonl_and_human_outputs_surface_fixable_hints() {
  let css_path = RepoPath::new("ui/a.css");
  let fixable = Diagnostic::error(&css_path, 2, "css-property-order", "unsorted")
    .with_edit(TextEdit::new(&css_path, 0, 4, "top: 0;"));
  let non_fixable = Diagnostic::error(&css_path, 5, "css-no-important", "forbidden");
  let mixed = vec![fixable, non_fixable.clone()];

  let mut jsonl_out = Vec::new();
  let mut jsonl_stderr = Vec::new();
  emit_diagnostics(&mixed, OutputFormat::AgentJsonl, false, &mut jsonl_out, &mut jsonl_stderr);
  let lines: Vec<serde_json::Value> = String::from_utf8(jsonl_out)
    .expect("utf8 jsonl")
    .lines()
    .map(|line| serde_json::from_str(line).expect("valid json line"))
    .collect();
  assert_eq!(lines.len(), 2);
  assert_eq!(lines[0]["rule"], "css-property-order");
  assert_eq!(lines[0]["fixable"], true);
  assert_eq!(lines[1]["rule"], "css-no-important");
  assert_eq!(lines[1]["fixable"], false);

  let mut human_out = Vec::new();
  let mut human_stderr = Vec::new();
  emit_diagnostics(&mixed, OutputFormat::Human, false, &mut human_out, &mut human_stderr);
  let mixed_summary = String::from_utf8(human_stderr).expect("utf8 human err");
  assert!(
    mixed_summary.contains("2 violation(s) found (1 auto-fixable with `tarski fix` / `just fix`)."),
    "{mixed_summary}"
  );

  let mut non_fix_out = Vec::new();
  let mut non_fix_stderr = Vec::new();
  emit_diagnostics(
    &[non_fixable],
    OutputFormat::Human,
    false,
    &mut non_fix_out,
    &mut non_fix_stderr,
  );
  let plain_summary = String::from_utf8(non_fix_stderr).expect("utf8 plain err");
  assert!(plain_summary.contains("tarski: 1 violation(s) found.\n"), "{plain_summary}");
  assert!(!plain_summary.contains("auto-fixable"), "{plain_summary}");
}

#[test]
fn topology_domain_sweeps_complement_domains_for_stale_waiver_without_leaking_other_errors() {
  let root = std::env::temp_dir().join(format!("tarski_stale_waiver_test_{}", std::process::id()));
  drop(std::fs::remove_dir_all(&root));
  std::fs::create_dir_all(root.join("ui")).expect("create ui dir");
  std::fs::write(
    root.join("tarski.toml"),
    concat!(
      "[general]\n",
      "agents_md_hard_max_bytes = 22000\n",
      "agents_md_path = \"AGENTS.md\"\n",
      "agents_md_soft_max_bytes = 15000\n",
      "max_dir_stems = 12\n",
      "max_doc_fence_columns = 100\n",
      "waivers_path = \"tarski_waivers.toml\"\n",
    ),
  )
  .expect("write policy");
  std::fs::write(
    root.join("tarski_waivers.toml"),
    concat!(
      "[entries]\n",
      "\"ui/a.css\" = [\"css-no-important\"]\n",
      "\"ui/clean.ts\" = [\"ts-class-encapsulation\"]\n",
    ),
  )
  .expect("write waivers");
  std::fs::write(root.join("ui/a.css"), ".x { color: white !important; }\n").expect("write a.css");
  std::fs::write(root.join("ui/b.css"), ".y { color: white !important; }\n").expect("write b.css");
  std::fs::write(root.join("ui/clean.ts"), "export const ok = 1;\n").expect("write clean.ts");

  let root_str = root.to_string_lossy().into_owned();
  let mut out = Vec::new();
  let mut stderr = Vec::new();
  let topology_args = vec![
    "check".to_owned(),
    "--root".to_owned(),
    root_str.clone(),
    "--domain=topology,proofs".to_owned(),
    "--format=agent-jsonl".to_owned(),
  ];
  assert_eq!(run_cli(&topology_args, OutputFormat::Human, false, &mut out, &mut stderr), 1);
  let topology_out = String::from_utf8(out).expect("utf8 jsonl");
  assert!(topology_out.contains("\"rule\":\"stale-waiver\""), "{topology_out}");
  assert!(topology_out.contains("\"file\":\"ui/clean.ts\""), "{topology_out}");
  assert!(
    !topology_out.contains("ui/a.css"),
    "active waiver must not be flagged stale: {topology_out}"
  );
  assert!(
    !topology_out.contains("ui/b.css"),
    "unrelated CSS error must not leak into topology: {topology_out}"
  );

  let mut css_out = Vec::new();
  let mut css_stderr = Vec::new();
  let css_args = vec![
    "check".to_owned(),
    "--root".to_owned(),
    root_str,
    "--domain=css".to_owned(),
    "--format=agent-jsonl".to_owned(),
  ];
  assert_eq!(run_cli(&css_args, OutputFormat::Human, false, &mut css_out, &mut css_stderr), 1);
  let css_text = String::from_utf8(css_out).expect("utf8 css jsonl");
  assert!(css_text.contains("ui/b.css"), "{css_text}");
  assert!(!css_text.contains("ui/a.css"), "waived CSS rule must stay suppressed: {css_text}");
  assert!(!css_text.contains("stale-waiver"), "{css_text}");

  drop(std::fs::remove_dir_all(&root));
}
