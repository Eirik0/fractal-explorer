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
use tarski_core::config::{STALE_WAIVER_RULE, filter_and_check_waivers, filter_file_waivers};
use tarski_core::diagnostics::{Diagnostic, RepoPath, TarskiError};

use self::repo_io::{
  LoadedRepoSnapshot,
  discover_workspace_crate_names,
  load_config,
  load_repo_snapshot,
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
    Err(error) => {
      drop(writeln!(stderr, "tarski error: {error}"));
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
) -> Result<CommandOutcome, TarskiError> {
  match &cli.subcommand {
    Subcommand::Check { domains } => {
      Ok(CommandOutcome { diagnostics: run_check_domains(&cli.root, domains)?, failed: false })
    }
    Subcommand::Fix { domains, dry_run } => {
      let modified_paths = fix::run_fix_domains(&cli.root, domains, *dry_run)?;
      if !modified_paths.is_empty() && cli.format != OutputFormat::AgentJsonl {
        if *dry_run {
          let joined = modified_paths.iter().map(RepoPath::as_str).collect::<Vec<_>>().join(", ");
          drop(writeln!(
            stderr,
            "tarski fix --dry-run: would update {} file(s): {joined}",
            modified_paths.len(),
          ));
        } else {
          drop(writeln!(stderr, "tarski: fixed {} file(s).", modified_paths.len()));
        }
      }
      let dry_run_dirty = *dry_run && !modified_paths.is_empty();
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: dry_run_dirty })
    }
    Subcommand::CheckThresholds { base } => {
      let config = load_config(&cli.root)?;
      Ok(CommandOutcome {
        diagnostics: thresholds::check_thresholds(&cli.root, &config, base.as_deref())?,
        failed: false,
      })
    }
    Subcommand::CheckSymbols { artifacts } => Ok(CommandOutcome {
      diagnostics: symbols::check_symbols(&cli.root, artifacts)?,
      failed: false,
    }),
    Subcommand::EmitContracts { check_only } => {
      let config = load_config(&cli.root)?;
      Ok(CommandOutcome {
        diagnostics: contracts::emit_contracts(&cli.root, &config, *check_only)?,
        failed: false,
      })
    }
    Subcommand::Lsp => {
      let exit_code = lsp_host::run_lsp_stdio(&cli.root, &mut std::io::stdin().lock(), stdout)?;
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: exit_code != 0 })
    }
    Subcommand::Metrics => {
      let config = load_config(&cli.root)?;
      let report = metrics::run_metrics(&cli.root, &config)?;
      stdout
        .write_all(report.as_bytes())
        .map_err(|source| TarskiError::Io { path: PathBuf::from("stdout"), source })?;
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: false })
    }
    Subcommand::Digest { request_file } => {
      let request_json = match request_file {
        Some(path) => read_utf8(path)?,
        None => read_stdin_utf8()?,
      };
      let workspace_crates = discover_workspace_crate_names(&cli.root);
      let out_json = digest::run_digest_json(&cli.root, &request_json, &workspace_crates)?;
      stdout
        .write_all(out_json.as_bytes())
        .and_then(|()| stdout.write_all(b"\n"))
        .map_err(|source| TarskiError::Io { path: PathBuf::from("stdout"), source })?;
      Ok(CommandOutcome { diagnostics: Vec::new(), failed: false })
    }
  }
}

fn run_check_domains(
  repo_root: &Path,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, TarskiError> {
  let LoadedRepoSnapshot { vfs, config, waivers } =
    load_repo_snapshot(repo_root, domains.contains(&CheckDomain::Topology))?;

  let mut raw_diagnostics = tarski_core::check_vfs_domains(&vfs, &config, domains)?;
  if domains.contains(&CheckDomain::Topology) {
    raw_diagnostics.extend(contracts::emit_contracts(repo_root, &config, true)?);
  }

  let is_full_check = domains.len() == CheckDomain::ALL.len();
  if is_full_check {
    return Ok(filter_and_check_waivers(raw_diagnostics, &waivers, &config.general.waivers_path));
  }

  if !domains.contains(&CheckDomain::Topology) || waivers.is_empty() {
    return Ok(filter_file_waivers(raw_diagnostics, &waivers));
  }

  let mut active = filter_file_waivers(raw_diagnostics.clone(), &waivers);
  let missing: BTreeSet<CheckDomain> =
    CheckDomain::ALL.into_iter().filter(|d| !domains.contains(d)).collect();
  raw_diagnostics.extend(tarski_core::check_vfs_domains(&vfs, &config, &missing)?);
  active.extend(
    filter_and_check_waivers(raw_diagnostics, &waivers, &config.general.waivers_path)
      .into_iter()
      .filter(|diagnostic| diagnostic.rule == STALE_WAIVER_RULE),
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

  let mut index = 0;
  while index < args.len() {
    let arg = &args[index];
    if let Some(format_value) = arg.strip_prefix("--format=") {
      format = parse_format(format_value)?;
    } else if arg == "--domain" {
      index += 1;
      domain_specs.push(args.get(index)?.clone());
    } else if let Some(domain_value) = arg.strip_prefix("--domain=") {
      domain_specs.push(domain_value.to_owned());
    } else if arg == "--root" {
      index += 1;
      root = PathBuf::from(args.get(index)?);
    } else if arg == "--base" {
      index += 1;
      base = Some(args.get(index)?.clone());
    } else if let Some(b) = arg.strip_prefix("--base=") {
      base = Some(b.to_owned());
    } else if arg == "--request-file" {
      index += 1;
      request_file = Some(PathBuf::from(args.get(index)?));
    } else if arg == "--check" {
      check_only = true;
    } else if arg == "--dry-run" {
      dry_run = true;
    } else if arg.starts_with('-') {
      return None;
    } else {
      positional.push(arg.clone());
    }
    index += 1;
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
  let command_name = positional.first().map_or("check", String::as_str);
  match command_name {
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
  diagnostic: &'a Diagnostic,
  fixable: bool,
}

fn emit_diagnostics(
  diagnostics: &[Diagnostic],
  format: OutputFormat,
  use_stderr_color: bool,
  stdout: &mut dyn Write,
  stderr: &mut dyn Write,
) {
  match format {
    OutputFormat::AgentJsonl => {
      for diagnostic in diagnostics {
        let record = AgentJsonlDiagnostic { diagnostic, fixable: !diagnostic.edits.is_empty() };
        if let Ok(line) = serde_json::to_string(&record) {
          drop(writeln!(stdout, "{line}"));
        }
      }
    }
    OutputFormat::Github => {
      for diagnostic in diagnostics {
        let level = if diagnostic.severity == "error" { "error" } else { "warning" };
        let file = escape_github_property(diagnostic.file.as_str());
        let title = escape_github_property(&diagnostic.rule);
        let message = escape_github_message(&diagnostic.message);
        drop(writeln!(
          stdout,
          "::{level} file={file},line={},title={title}::{message}",
          diagnostic.line
        ));
      }
      if !diagnostics.is_empty() {
        drop(writeln!(stderr, "{}", format_violation_summary(diagnostics)));
      }
    }
    OutputFormat::Human => {
      let (red, bold, reset) =
        if use_stderr_color { ("\x1b[31m", "\x1b[1m", "\x1b[0m") } else { ("", "", "") };
      for diagnostic in diagnostics {
        drop(writeln!(
          stderr,
          "{red}{}{reset}[{bold}{}{reset}] {}:{}: {}",
          diagnostic.severity,
          diagnostic.rule,
          diagnostic.file,
          diagnostic.line,
          diagnostic.message
        ));
      }
      if !diagnostics.is_empty() {
        drop(writeln!(stderr, "{}", format_violation_summary(diagnostics)));
      }
    }
  }
}

fn format_violation_summary(diagnostics: &[Diagnostic]) -> String {
  let fixable_count = diagnostics.iter().filter(|diagnostic| !diagnostic.edits.is_empty()).count();
  if fixable_count > 0 {
    format!(
      "tarski: {} violation(s) found ({fixable_count} auto-fixable with `tarski fix` / `just fix`).",
      diagnostics.len()
    )
  } else {
    format!("tarski: {} violation(s) found.", diagnostics.len())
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

fn read_stdin_utf8() -> Result<String, TarskiError> {
  let mut buffer = String::new();
  std::io::stdin()
    .read_to_string(&mut buffer)
    .map_err(|source| TarskiError::Io { path: PathBuf::from("stdin"), source })?;
  Ok(buffer)
}

#[cfg(test)]
#[path = "main_test.rs"]
mod tests;
