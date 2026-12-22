//! Isolated Stratum `S0` static verifier, contract generator, symbol auditor, and AST digest tool.

#![forbid(unsafe_code)]

mod contracts;
mod digest;
mod fix;
mod lsp_host;
mod metrics;
mod repo_io;
mod symbols;
mod thresholds;

use std::collections::BTreeSet;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde::Serialize;
use tarski_core::CheckDomain;
use tarski_core::config::{filter_and_check_baseline, filter_file_baseline};
use tarski_core::diagnostics::{Diagnostic, LintError};
use tarski_core::vfs::{RepoVfs, scan_empty_dirs_on_disk};

use self::repo_io::{
  discover_repo_files,
  discover_workspace_crate_names,
  load_baseline,
  load_config,
  read_utf8,
};

const USAGE: &str = "\
Usage:
  tarski check [--root <dir>] [--domain=<all|topology|proofs|rust|ts|python|css|html>[,...]] [--format=human|agent-jsonl|github]
  tarski fix [--root <dir>] [--domain=<all|topology|proofs|rust|ts|python|css|html>[,...]] [--dry-run] [--format=human|agent-jsonl|github]
  tarski check-thresholds [--root <dir>] [--base <ref>] [--format=human|agent-jsonl|github]
  tarski check-symbols [--root <dir>] [--format=human|agent-jsonl|github] <artifact>...
  tarski emit-contracts [--root <dir>] [--check] [--format=human|agent-jsonl|github]
  tarski lsp [--root <dir>]
  tarski metrics [--root <dir>]
  tarski digest [--root <dir>] [--request-file <path>]";

fn main() -> ExitCode {
  let args: Vec<String> = std::env::args().skip(1).collect();
  let use_color = should_use_stderr_color();
  let default_format = if std::env::var_os("GITHUB_ACTIONS").is_some_and(|v| v == "true") {
    OutputFormat::Github
  } else {
    OutputFormat::Human
  };
  let mut stdout = std::io::stdout().lock();
  let mut stderr = std::io::stderr().lock();
  match run_cli(&args, default_format, use_color, &mut stdout, &mut stderr) {
    0 => ExitCode::SUCCESS,
    2 => ExitCode::from(2),
    _ => ExitCode::from(1),
  }
}

fn run_cli(
  args: &[String],
  default_format: OutputFormat,
  use_stderr_color: bool,
  stdout: &mut dyn Write,
  stderr: &mut dyn Write,
) -> u8 {
  let Some(parsed) = parse_cli(args, default_format) else {
    drop(writeln!(stderr, "{USAGE}"));
    return 2;
  };

  match execute_command(&parsed, stdout, stderr) {
    Ok(outcome) => {
      emit_diagnostics(&outcome.diagnostics, parsed.format, use_stderr_color, stdout, stderr);
      u8::from(outcome.failed || !outcome.diagnostics.is_empty())
    }
    Err(err) => {
      drop(writeln!(stderr, "tarski error: {err}"));
      1
    }
  }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OutputFormat {
  AgentJsonl,
  Github,
  Human,
}

enum Subcommand {
  Check { domains: BTreeSet<CheckDomain> },
  CheckSymbols { artifacts: Vec<PathBuf> },
  CheckThresholds { base: Option<String> },
  Digest { request_file: Option<PathBuf> },
  EmitContracts { check_only: bool },
  Fix { domains: BTreeSet<CheckDomain>, dry_run: bool },
  Lsp,
  Metrics,
}

struct ParsedCli {
  root: PathBuf,
  format: OutputFormat,
  subcommand: Subcommand,
}

struct CommandOutcome {
  diagnostics: Vec<Diagnostic>,
  failed: bool,
}

fn execute_command(
  cli: &ParsedCli,
  stdout: &mut dyn Write,
  stderr: &mut dyn Write,
) -> Result<CommandOutcome, LintError> {
  match &cli.subcommand {
    Subcommand::Check { domains } => {
      Ok(CommandOutcome { diagnostics: run_check_domains(&cli.root, domains)?, failed: false })
    }
    Subcommand::Fix { domains, dry_run } => {
      let modified_paths = fix::run_fix_domains(&cli.root, domains, *dry_run)?;
      if !modified_paths.is_empty() && cli.format != OutputFormat::AgentJsonl {
        if *dry_run {
          drop(writeln!(
            stderr,
            "tarski fix --dry-run: would update {} file(s): {}",
            modified_paths.len(),
            modified_paths.join(", ")
          ));
        } else {
          drop(writeln!(stderr, "tarski: fixed {} file(s).", modified_paths.len()));
        }
      }
      let dry_run_dirty = *dry_run && !modified_paths.is_empty();
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: dry_run_dirty })
    }
    Subcommand::CheckThresholds { base } => {
      let cfg = load_config(&cli.root)?;
      Ok(CommandOutcome {
        diagnostics: thresholds::check_thresholds(&cli.root, &cfg, base.as_deref())?,
        failed: false,
      })
    }
    Subcommand::CheckSymbols { artifacts } => Ok(CommandOutcome {
      diagnostics: symbols::check_symbols(&cli.root, artifacts)?,
      failed: false,
    }),
    Subcommand::EmitContracts { check_only } => {
      let cfg = load_config(&cli.root)?;
      Ok(CommandOutcome {
        diagnostics: contracts::emit_contracts(&cli.root, &cfg, *check_only)?,
        failed: false,
      })
    }
    Subcommand::Lsp => {
      let exit_code = lsp_host::run_lsp_stdio(&cli.root, &mut std::io::stdin().lock(), stdout)?;
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: exit_code != 0 })
    }
    Subcommand::Metrics => {
      let cfg = load_config(&cli.root)?;
      let report = metrics::run_metrics(&cli.root, &cfg)?;
      stdout
        .write_all(report.as_bytes())
        .map_err(|source| LintError::Io { path: PathBuf::from("stdout"), source })?;
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: false })
    }
    Subcommand::Digest { request_file } => {
      let req_json = match request_file {
        Some(path) => read_utf8(path)?,
        None => read_stdin_utf8()?,
      };
      let workspace_crates = discover_workspace_crate_names(&cli.root);
      let out_json = digest::run_digest_json(&cli.root, &req_json, &workspace_crates)?;
      stdout
        .write_all(out_json.as_bytes())
        .and_then(|()| stdout.write_all(b"\n"))
        .map_err(|source| LintError::Io { path: PathBuf::from("stdout"), source })?;
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: false })
    }
  }
}

fn run_check_domains(
  repo_root: &Path,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, LintError> {
  let cfg = load_config(repo_root)?;
  let baseline = load_baseline(repo_root, &cfg.general.baseline_path)?;
  let files = discover_repo_files(repo_root)?;
  let empty_dirs = if domains.contains(&CheckDomain::Topology) {
    scan_empty_dirs_on_disk(repo_root, &cfg.topology.checked_dir_roots)?
  } else {
    Vec::new()
  };
  let vfs = RepoVfs::from_disk_paths(repo_root, &files, empty_dirs)?;

  let mut raw_diags = tarski_core::check_vfs_domains(&vfs, &cfg, domains)?;
  if domains.contains(&CheckDomain::Topology) {
    raw_diags.extend(contracts::emit_contracts(repo_root, &cfg, true)?);
  }

  let is_full_check = domains.len() == CheckDomain::ALL.len();
  if is_full_check {
    return Ok(filter_and_check_baseline(raw_diags, &baseline, &cfg.general.baseline_path));
  }

  if !domains.contains(&CheckDomain::Topology) || baseline.is_empty() {
    return Ok(filter_file_baseline(raw_diags, &baseline));
  }

  let mut active = filter_file_baseline(raw_diags.clone(), &baseline);
  let missing: BTreeSet<CheckDomain> =
    CheckDomain::ALL.into_iter().filter(|d| !domains.contains(d)).collect();
  raw_diags.extend(tarski_core::check_vfs_domains(&vfs, &cfg, &missing)?);
  active.extend(
    filter_and_check_baseline(raw_diags, &baseline, &cfg.general.baseline_path)
      .into_iter()
      .filter(|diag| diag.rule == "stale-baseline"),
  );
  active.sort();
  active.dedup();
  Ok(active)
}

fn parse_cli(args: &[String], default_format: OutputFormat) -> Option<ParsedCli> {
  let mut root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
  let mut format = default_format;
  let mut check_only = false;
  let mut dry_run = false;
  let mut base: Option<String> = None;
  let mut request_file: Option<PathBuf> = None;
  let mut domain_specs: Vec<String> = Vec::new();
  let mut positional: Vec<String> = Vec::new();

  let mut idx = 0;
  while idx < args.len() {
    let arg = &args[idx];
    if let Some(fmt_val) = arg.strip_prefix("--format=") {
      format = parse_format(fmt_val)?;
    } else if arg == "--domain" {
      idx += 1;
      domain_specs.push(args.get(idx)?.clone());
    } else if let Some(dom_val) = arg.strip_prefix("--domain=") {
      domain_specs.push(dom_val.to_owned());
    } else if arg == "--root" {
      idx += 1;
      root = PathBuf::from(args.get(idx)?);
    } else if arg == "--base" {
      idx += 1;
      base = Some(args.get(idx)?.clone());
    } else if let Some(b) = arg.strip_prefix("--base=") {
      base = Some(b.to_owned());
    } else if arg == "--request-file" {
      idx += 1;
      request_file = Some(PathBuf::from(args.get(idx)?));
    } else if arg == "--check" {
      check_only = true;
    } else if arg == "--dry-run" {
      dry_run = true;
    } else if arg.starts_with('-') {
      return None;
    } else {
      positional.push(arg.clone());
    }
    idx += 1;
  }

  let flags = CliFlags { check_only, dry_run, base, request_file, domain_specs };
  let subcommand = build_subcommand(&positional, flags)?;
  Some(ParsedCli { root, format, subcommand })
}

struct CliFlags {
  check_only: bool,
  dry_run: bool,
  base: Option<String>,
  request_file: Option<PathBuf>,
  domain_specs: Vec<String>,
}

impl CliFlags {
  const fn has_no_extra_flags(&self) -> bool {
    !self.check_only
      && !self.dry_run
      && self.base.is_none()
      && self.request_file.is_none()
      && self.domain_specs.is_empty()
  }
}

fn build_subcommand(positional: &[String], flags: CliFlags) -> Option<Subcommand> {
  let no_domains = flags.domain_specs.is_empty();
  let cmd_name = positional.first().map_or("check", String::as_str);
  match cmd_name {
    "check"
      if positional.len() <= 1
        && !flags.check_only
        && !flags.dry_run
        && flags.base.is_none()
        && flags.request_file.is_none() =>
    {
      Some(Subcommand::Check { domains: parse_domains(&flags.domain_specs)? })
    }
    "fix"
      if positional.len() == 1
        && !flags.check_only
        && flags.base.is_none()
        && flags.request_file.is_none() =>
    {
      Some(Subcommand::Fix { domains: parse_domains(&flags.domain_specs)?, dry_run: flags.dry_run })
    }
    "check-thresholds"
      if positional.len() == 1
        && !flags.check_only
        && !flags.dry_run
        && flags.request_file.is_none()
        && no_domains =>
    {
      Some(Subcommand::CheckThresholds { base: flags.base })
    }
    "check-symbols" if positional.len() >= 2 && flags.has_no_extra_flags() => {
      Some(Subcommand::CheckSymbols {
        artifacts: positional[1..].iter().map(PathBuf::from).collect(),
      })
    }
    "emit-contracts"
      if positional.len() == 1
        && !flags.dry_run
        && flags.base.is_none()
        && flags.request_file.is_none()
        && no_domains =>
    {
      Some(Subcommand::EmitContracts { check_only: flags.check_only })
    }
    "lsp" if positional.len() == 1 && flags.has_no_extra_flags() => Some(Subcommand::Lsp),
    "metrics" if positional.len() == 1 && flags.has_no_extra_flags() => Some(Subcommand::Metrics),
    "digest"
      if positional.len() == 1
        && !flags.check_only
        && !flags.dry_run
        && flags.base.is_none()
        && no_domains =>
    {
      Some(Subcommand::Digest { request_file: flags.request_file })
    }
    _ => None,
  }
}

fn parse_domains(specs: &[String]) -> Option<BTreeSet<CheckDomain>> {
  if specs.is_empty() {
    return Some(CheckDomain::all_set());
  }
  let mut domains = BTreeSet::new();
  for spec in specs {
    for raw in spec.split(',') {
      let token = raw.trim();
      if token.is_empty() {
        return None;
      }
      if token == "all" {
        domains.extend(CheckDomain::ALL);
      } else {
        domains.insert(CheckDomain::parse(token)?);
      }
    }
  }
  Some(domains)
}

fn parse_format(raw: &str) -> Option<OutputFormat> {
  match raw {
    "human" => Some(OutputFormat::Human),
    "agent-jsonl" => Some(OutputFormat::AgentJsonl),
    "github" => Some(OutputFormat::Github),
    _ => None,
  }
}

#[derive(Serialize)]
struct AgentJsonlDiagnostic<'a> {
  #[serde(flatten)]
  diag: &'a Diagnostic,
  fixable: bool,
}

fn emit_diagnostics(
  diags: &[Diagnostic],
  format: OutputFormat,
  use_stderr_color: bool,
  stdout: &mut dyn Write,
  stderr: &mut dyn Write,
) {
  match format {
    OutputFormat::AgentJsonl => {
      for diag in diags {
        let record = AgentJsonlDiagnostic { diag, fixable: !diag.edits.is_empty() };
        if let Ok(line) = serde_json::to_string(&record) {
          drop(writeln!(stdout, "{line}"));
        }
      }
    }
    OutputFormat::Github => {
      for diag in diags {
        let level = if diag.severity == "error" { "error" } else { "warning" };
        let file = escape_github_property(diag.file.as_str());
        let title = escape_github_property(&diag.rule);
        let msg = escape_github_message(&diag.message);
        drop(writeln!(stdout, "::{level} file={file},line={},title={title}::{msg}", diag.line));
      }
      if !diags.is_empty() {
        drop(writeln!(stderr, "{}", format_violation_summary(diags)));
      }
    }
    OutputFormat::Human => {
      let (red, bold, reset) =
        if use_stderr_color { ("\x1b[31m", "\x1b[1m", "\x1b[0m") } else { ("", "", "") };
      for diag in diags {
        drop(writeln!(
          stderr,
          "{red}{}{reset}[{bold}{}{reset}] {}:{}: {}",
          diag.severity, diag.rule, diag.file, diag.line, diag.message
        ));
      }
      if !diags.is_empty() {
        drop(writeln!(stderr, "{}", format_violation_summary(diags)));
      }
    }
  }
}

fn format_violation_summary(diags: &[Diagnostic]) -> String {
  let fixable_count = diags.iter().filter(|diag| !diag.edits.is_empty()).count();
  if fixable_count > 0 {
    format!(
      "tarski: {} violation(s) found ({fixable_count} auto-fixable with `tarski fix` / `just fix`).",
      diags.len()
    )
  } else {
    format!("tarski: {} violation(s) found.", diags.len())
  }
}

fn escape_github_property(raw: &str) -> String {
  raw
    .replace('%', "%25")
    .replace('\r', "%0D")
    .replace('\n', "%0A")
    .replace(':', "%3A")
    .replace(',', "%2C")
}

fn escape_github_message(raw: &str) -> String {
  raw.replace('%', "%25").replace('\r', "%0D").replace('\n', "%0A")
}

fn should_use_stderr_color() -> bool {
  if std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
    return false;
  }
  std::io::stderr().is_terminal()
}

fn read_stdin_utf8() -> Result<String, LintError> {
  let mut buf = String::new();
  std::io::stdin()
    .read_to_string(&mut buf)
    .map_err(|source| LintError::Io { path: PathBuf::from("stdin"), source })?;
  Ok(buf)
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
