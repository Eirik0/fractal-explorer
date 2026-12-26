//! Non-blocking evolutionary, co-change, surface-ratio, suppression, and bundle-size telemetry.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, ModuleDeclaration};
use oxc_parser::Parser;
use oxc_span::SourceType;
use syn::visit::Visit;
use syn::{Attribute, ImplItem, Item, Visibility};
use tarski_core::config::{
  Stratum,
  TarskiConfig,
  classify_stratum,
  collect_dir_stems,
  parse_waiver_set,
};
use tarski_core::diagnostics::{RepoPath, TarskiError, normalize_relative_path};
use tarski_core::rules::{has_cfg_test_attributes, is_test_like_path, item_is_cfg_test};
use tarski_core::topology::collect_static_import_pairs;
use tarski_core::vfs::{IgnorePolicy, RepoVfs};

use crate::repo_io::{discover_repo_files, run_git_stdout};

pub(crate) const S1_PROD_RADAR_LINE_THRESHOLD: usize = 500;
pub(crate) const S0_S2_RADAR_LINE_THRESHOLD: usize = 600;
const NEAR_CEILING_STEM_MARGIN: usize = 2;
const MIN_CO_CHANGE_COMMITS: usize = 3;
const MAX_CO_CHANGE_COMMIT_FILES: usize = 25;
const TOP_REPORT_LIMIT: usize = 8;

type LargeModuleRow = (usize, RepoPath);
type CoChangeRow = (usize, RepoPath, RepoPath);

pub(crate) fn run_metrics(repo_root: &Path, config: &TarskiConfig) -> Result<String, TarskiError> {
  let ignore_policy = IgnorePolicy::from_use_gitignore(config.general.use_gitignore);
  let files = discover_repo_files(repo_root, ignore_policy)?;
  let vfs = RepoVfs::from_disk_paths(repo_root, &files)?;
  let live_files: BTreeSet<&RepoPath> = files.iter().collect();
  let static_pairs = collect_static_import_pairs(&vfs);
  let ignored_revs = load_blame_ignore_revs(repo_root);
  let co_change =
    compute_git_co_change_and_locality(repo_root, &live_files, &ignored_revs, &static_pairs);
  let top_stems = compute_top_dir_stems(&files, config);
  let code_metrics = collect_code_metrics(&vfs)?;
  let waivers_total = read_waiver_count(&vfs, &config.general.waivers_path)?;
  let bundle_dir = config.project.ui_bundle_dir.as_deref();
  let bundle_lines = collect_ui_bundle_sizes(repo_root, bundle_dir);
  let large_s1 = collect_s1_large_prod_modules(&vfs, config)?;
  let large_s0_s2 = collect_s0_s2_large_modules(&vfs, config)?;
  let cap = config.general.max_dir_stems;
  let near_threshold = near_ceiling_stem_threshold(cap);

  let mut lines = vec![
    "=== Repository Architectural & Bundle Telemetry ===".to_owned(),
    format!(
      "Commits analyzed (excluding .git-blame-ignore-revs): {} (avg {:.1} files/commit)",
      co_change.total_commits, co_change.avg_files_per_commit
    ),
    "\n[1] High Co-Change Pairs With 0 Static Import Edge:".to_owned(),
  ];
  if co_change.rows.is_empty() {
    lines.push(format!("  (none >= {MIN_CO_CHANGE_COMMITS} shared commits)"));
  } else {
    for (count, left, right) in co_change.rows.iter().take(TOP_REPORT_LIMIT) {
      lines.push(format!("  {count:>3}x  {left} <-> {right}"));
    }
  }

  lines.push(format!(
    "\n[2] Top General Directory Stem Counts (ceiling = {cap}, near-ceiling >= {near_threshold}):"
  ));
  for (count, dir) in top_stems.iter().take(TOP_REPORT_LIMIT) {
    let badge = if cap > 0 && *count >= near_threshold { "  [near-ceiling]" } else { "" };
    lines.push(format!("  {count:>2} / {cap:<2}  {dir}{badge}"));
  }

  lines.push("\n[3] Production Public vs. Private Callable/Type Surface:".to_owned());
  lines.push(format!(
    "  Rust:       {} pub/restricted vs. {} private",
    code_metrics.rust_pub, code_metrics.rust_private
  ));
  lines.push(format!(
    "  TypeScript: {} exported vs. {} private",
    code_metrics.ts_pub, code_metrics.ts_private
  ));

  lines.push("\n[4] Active Suppression & Waiver Inventory:".to_owned());
  lines.push(format!("  Rust #[expect(...)]:         {}", code_metrics.rust_expects));
  lines.push(format!("  Rust #[cfg(test)] prod fns:  {}", code_metrics.rust_cfg_test_prod_fns));
  lines.push(format!(
    "  allowed_suppression_paths:   {}",
    config.topology.allowed_suppression_paths.len()
  ));
  let waivers_label = format!("{}:", config.general.waivers_path);
  lines.push(format!("  {waivers_label:<28} {waivers_total}"));

  let bundle_header = match bundle_dir {
    Some(dir) if !dir.is_empty() => format!("\n[5] Production UI Bundle Byte Sizes ({dir}):"),
    _ => "\n[5] Production UI Bundle Byte Sizes:".to_owned(),
  };
  lines.push(bundle_header);
  for line in bundle_lines {
    lines.push(format!("  {line}"));
  }

  push_large_module_section(
    &mut lines,
    "[6] S1 Production Modules",
    S1_PROD_RADAR_LINE_THRESHOLD,
    &large_s1,
  );
  push_large_module_section(
    &mut lines,
    "[7] S0/S2 Modules",
    S0_S2_RADAR_LINE_THRESHOLD,
    &large_s0_s2,
  );
  lines.push(String::new());
  Ok(lines.join("\n"))
}

#[must_use]
pub(crate) fn collect_near_ceiling_dirs(
  files: &[RepoPath],
  config: &TarskiConfig,
) -> Vec<(usize, RepoPath)> {
  let cap = config.general.max_dir_stems;
  if cap == 0 {
    return Vec::new();
  }
  let threshold = near_ceiling_stem_threshold(cap);
  compute_top_dir_stems(files, config)
    .into_iter()
    .filter(|(count, _)| *count >= threshold)
    .collect()
}

pub(crate) fn collect_s1_large_prod_modules(
  vfs: &RepoVfs,
  config: &TarskiConfig,
) -> Result<Vec<LargeModuleRow>, TarskiError> {
  collect_large_modules(vfs, config, S1_PROD_RADAR_LINE_THRESHOLD, is_s1_radar_candidate)
}

pub(crate) fn collect_s0_s2_large_modules(
  vfs: &RepoVfs,
  config: &TarskiConfig,
) -> Result<Vec<LargeModuleRow>, TarskiError> {
  collect_large_modules(vfs, config, S0_S2_RADAR_LINE_THRESHOLD, is_s0_s2_radar_candidate)
}

#[must_use]
pub(crate) fn is_s1_radar_candidate(config: &TarskiConfig, path: &RepoPath) -> bool {
  classify_stratum(&config.targets, path.as_str()) == Some(Stratum::S1)
    && is_radar_source_file(config, path)
}

#[must_use]
pub(crate) fn is_s0_s2_radar_candidate(config: &TarskiConfig, path: &RepoPath) -> bool {
  matches!(classify_stratum(&config.targets, path.as_str()), Some(Stratum::S0 | Stratum::S2))
    && is_radar_source_file(config, path)
}

const fn near_ceiling_stem_threshold(ceiling: usize) -> usize {
  ceiling.saturating_sub(NEAR_CEILING_STEM_MARGIN)
}

fn push_large_module_section(
  lines: &mut Vec<String>,
  heading: &str,
  threshold: usize,
  rows: &[LargeModuleRow],
) {
  lines.push(format!("\n{heading} > {threshold} Lines (Non-Blocking Split Radar):"));
  if rows.is_empty() {
    lines.push(format!("  (none > {threshold} lines)"));
  } else {
    for (line_count, path) in rows {
      lines.push(format!("  {line_count:>4} lines  {path}"));
    }
  }
}

fn collect_large_modules(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  threshold: usize,
  predicate: fn(&TarskiConfig, &RepoPath) -> bool,
) -> Result<Vec<LargeModuleRow>, TarskiError> {
  let mut rows = Vec::new();
  for path in vfs.files() {
    if predicate(config, path) {
      let source = vfs.read_utf8(path)?;
      let line_count = source.lines().count();
      if line_count > threshold {
        rows.push((line_count, path.clone()));
      }
    }
  }
  rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
  Ok(rows)
}

fn is_radar_source_file(config: &TarskiConfig, path: &RepoPath) -> bool {
  !is_test_like_path(path.as_str())
    && !config.contracts.iter().any(|c| &c.output == path)
    && ["rs", "ts", "py", "css", "html", "wgsl"]
      .iter()
      .any(|extension| path.has_extension(extension))
}

struct CoChangeSummary {
  rows: Vec<CoChangeRow>,
  avg_files_per_commit: f64,
  total_commits: usize,
}

#[derive(Default)]
struct CodeMetricsTotals {
  rust_pub: usize,
  rust_private: usize,
  ts_pub: usize,
  ts_private: usize,
  rust_expects: usize,
  rust_cfg_test_prod_fns: usize,
}

fn load_blame_ignore_revs(repo_root: &Path) -> BTreeSet<String> {
  let path = repo_root.join(".git-blame-ignore-revs");
  let Ok(raw) = fs::read_to_string(path) else {
    return BTreeSet::new();
  };
  raw
    .lines()
    .map(str::trim)
    .filter(|ln| !ln.is_empty() && !ln.starts_with('#'))
    .map(str::to_owned)
    .collect()
}

fn compute_git_co_change_and_locality(
  repo_root: &Path,
  live_files: &BTreeSet<&RepoPath>,
  ignored_revs: &BTreeSet<String>,
  static_pairs: &BTreeSet<(RepoPath, RepoPath)>,
) -> CoChangeSummary {
  let Ok(raw_log) = run_git_stdout(
    repo_root,
    &["log", "--no-merges", "-n", "200", "--format=COMMIT:%H", "--name-only"],
  ) else {
    return CoChangeSummary { rows: Vec::new(), avg_files_per_commit: 0.0, total_commits: 0 };
  };

  let commits = parse_commit_file_sets(&raw_log, ignored_revs);
  if commits.is_empty() {
    return CoChangeSummary { rows: Vec::new(), avg_files_per_commit: 0.0, total_commits: 0 };
  }
  let total_files: usize = commits.iter().map(BTreeSet::len).sum();
  #[expect(clippy::cast_precision_loss, reason = "diagnostic commit-count telemetry display only")]
  let avg = (total_files as f64) / (commits.len() as f64);

  let mut pair_counts: BTreeMap<(RepoPath, RepoPath), usize> = BTreeMap::new();
  for file_set in &commits {
    let code_files: Vec<&RepoPath> = file_set
      .iter()
      .filter(|f| {
        live_files.contains(f)
          && !is_test_like_path(f.as_str())
          && (f.has_extension("rs") || f.has_extension("ts") || f.has_extension("py"))
      })
      .collect();
    if code_files.len() > MAX_CO_CHANGE_COMMIT_FILES {
      continue;
    }
    for (i, &left) in code_files.iter().enumerate() {
      for &right in &code_files[i + 1..] {
        let key = (left.clone(), right.clone());
        if !static_pairs.contains(&key) {
          *pair_counts.entry(key).or_insert(0) += 1;
        }
      }
    }
  }

  let mut rows: Vec<CoChangeRow> = pair_counts
    .into_iter()
    .filter(|(_, c)| *c >= MIN_CO_CHANGE_COMMITS)
    .map(|((l, r), c)| (c, l, r))
    .collect();
  rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.cmp(&b.2)));
  CoChangeSummary { rows, avg_files_per_commit: avg, total_commits: commits.len() }
}

fn parse_commit_file_sets(
  raw_log: &str,
  ignored_revs: &BTreeSet<String>,
) -> Vec<BTreeSet<RepoPath>> {
  let mut out = Vec::new();
  let mut skip_current = false;
  let mut current = BTreeSet::new();
  for line in raw_log.lines() {
    let trimmed = line.trim();
    if let Some(sha) = trimmed.strip_prefix("COMMIT:") {
      if !skip_current && !current.is_empty() {
        out.push(std::mem::take(&mut current));
      } else {
        current.clear();
      }
      skip_current = ignored_revs.contains(sha.trim());
    } else if !skip_current && let Ok(repo_path) = RepoPath::try_new(trimmed) {
      current.insert(repo_path);
    }
  }
  if !skip_current && !current.is_empty() {
    out.push(current);
  }
  out
}

fn compute_top_dir_stems(files: &[RepoPath], config: &TarskiConfig) -> Vec<(usize, RepoPath)> {
  let mut rows: Vec<(usize, RepoPath)> =
    collect_dir_stems(files, config).into_iter().map(|(dir, set)| (set.len(), dir)).collect();
  rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
  rows
}

fn collect_code_metrics(vfs: &RepoVfs) -> Result<CodeMetricsTotals, TarskiError> {
  let mut totals = CodeMetricsTotals::default();
  for path in vfs.files() {
    let is_test = is_test_like_path(path.as_str());
    if path.has_extension("rs") {
      let source = vfs.read_utf8(path)?;
      if let Ok(parsed) = syn::parse_file(source) {
        let mut visitor = ExpectCounter { count: 0 };
        visitor.visit_file(&parsed);
        totals.rust_expects += visitor.count;
        if !is_test {
          count_rust_surface(&parsed.items, &mut totals);
          totals.rust_cfg_test_prod_fns += count_cfg_test_fns_in_items(&parsed.items);
        }
      }
    } else if !is_test && path.has_extension("ts") {
      let source = vfs.read_utf8(path)?;
      count_ts_surface(path.as_str(), source, &mut totals);
    }
  }
  Ok(totals)
}

fn count_rust_surface(items: &[Item], totals: &mut CodeMetricsTotals) {
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    let visibility = match item {
      Item::Fn(i) => Some(&i.vis),
      Item::Struct(i) => Some(&i.vis),
      Item::Enum(i) => Some(&i.vis),
      Item::Trait(i) => Some(&i.vis),
      Item::Type(i) => Some(&i.vis),
      _ => None,
    };
    if let Some(v) = visibility {
      if matches!(v, Visibility::Inherited) {
        totals.rust_private += 1;
      } else {
        totals.rust_pub += 1;
      }
    }
  }
}

fn count_ts_surface(path: &str, source: &str, totals: &mut CodeMetricsTotals) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(path) else {
    return;
  };
  let parsed = Parser::new(&allocator, source, source_type).parse();
  for statement in &parsed.program.body {
    if let Some(ModuleDeclaration::ExportDeclaration(exp)) = statement.as_module_declaration() {
      if is_countable_ts_declaration(&exp.declaration) {
        totals.ts_pub += 1;
      }
    } else if let Some(declaration) = statement.as_declaration()
      && is_countable_ts_declaration(declaration)
    {
      totals.ts_private += 1;
    }
  }
}

const fn is_countable_ts_declaration(declaration: &Declaration<'_>) -> bool {
  matches!(
    declaration,
    Declaration::FunctionDeclaration(_)
      | Declaration::ClassDeclaration(_)
      | Declaration::TSInterfaceDeclaration(_)
      | Declaration::TSTypeAliasDeclaration(_)
  )
}

struct ExpectCounter {
  count: usize,
}

impl<'ast> Visit<'ast> for ExpectCounter {
  fn visit_attribute(&mut self, attribute: &'ast Attribute) {
    if attribute.path().is_ident("expect") {
      self.count += 1;
    }
    syn::visit::visit_attribute(self, attribute);
  }
}

fn count_cfg_test_fns_in_items(items: &[Item]) -> usize {
  let mut count = 0usize;
  for item in items {
    match item {
      Item::Fn(item_fn) if has_cfg_test_attributes(&item_fn.attrs) => {
        count += 1;
      }
      Item::Impl(item_impl) => {
        let impl_is_test = has_cfg_test_attributes(&item_impl.attrs);
        for impl_item in &item_impl.items {
          if let ImplItem::Fn(method) = impl_item
            && (impl_is_test || has_cfg_test_attributes(&method.attrs))
          {
            count += 1;
          }
        }
      }
      _ => {}
    }
  }
  count
}

fn read_waiver_count(vfs: &RepoVfs, waivers_path: &RepoPath) -> Result<usize, TarskiError> {
  if !vfs.is_file(waivers_path) {
    return Ok(0);
  }
  parse_waiver_set(vfs.read_utf8(waivers_path)?, waivers_path).map(|set| set.len())
}

fn collect_ui_bundle_sizes(repo_root: &Path, bundle_dir: Option<&str>) -> Vec<String> {
  let Some(dir_path) = bundle_dir.filter(|dir| !dir.is_empty()) else {
    return vec!["(ui_bundle_dir not configured)".to_owned()];
  };
  let dist = repo_root.join(dir_path);
  if !dist.is_dir() {
    return vec![format!("({dir_path} not built; build UI bundle to measure asset sizes)")];
  }
  let mut entries = Vec::new();
  collect_bundle_files_rec(&dist, &dist, &mut entries);
  entries.sort();
  if entries.is_empty() {
    vec![format!("(no .js or .css assets found in {dir_path})")]
  } else {
    entries
  }
}

fn collect_bundle_files_rec(root: &Path, current: &Path, out: &mut Vec<String>) {
  let Ok(read_dir) = fs::read_dir(current) else {
    return;
  };
  for entry in read_dir.flatten() {
    let path = entry.path();
    if path.is_dir() {
      collect_bundle_files_rec(root, &path, out);
    } else if let Some(extension) = path.extension().and_then(|e| e.to_str())
      && matches!(extension, "js" | "css")
      && let Ok(meta) = path.metadata()
      && let Ok(relative) = path.strip_prefix(root)
    {
      out.push(format!(
        "{:<40} {:>8} bytes",
        normalize_relative_path(&relative.to_string_lossy()),
        meta.len()
      ));
    }
  }
}

#[cfg(test)]
#[path = "metrics_test.rs"]
mod tests;
