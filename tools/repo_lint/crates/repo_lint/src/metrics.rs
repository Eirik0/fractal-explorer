//! Non-blocking evolutionary, co-change, surface-ratio, suppression, and bundle-size telemetry.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use oxc_allocator::Allocator;
use oxc_ast::ast::{Declaration, ModuleDeclaration};
use oxc_parser::Parser;
use oxc_span::SourceType;
use repo_lint_core::config::{
  RepoLintConfig,
  Stratum,
  classify_stratum,
  collect_directory_stems,
  has_ext,
  parse_baseline_waiver_set,
};
use repo_lint_core::diagnostics::{LintError, normalize_rel_path};
use repo_lint_core::hygiene::{has_cfg_test_attrs, is_test_like_path, item_is_cfg_test};
use repo_lint_core::topology::collect_static_import_pairs;
use repo_lint_core::vfs::RepoVfs;
use syn::visit::Visit;
use syn::{Attribute, ImplItem, Item, Visibility};

use crate::repo_io::{discover_repo_files, run_git_stdout};

pub(crate) const S1_PROD_RADAR_LINE_THRESHOLD: usize = 500;
pub(crate) const S0_S2_RADAR_LINE_THRESHOLD: usize = 600;
const NEAR_CEILING_STEM_MARGIN: usize = 2;
const MIN_CO_CHANGE_COMMITS: usize = 3;
const MAX_CO_CHANGE_COMMIT_FILES: usize = 25;
const TOP_REPORT_LIMIT: usize = 8;

pub(crate) type LargeModuleRow = (usize, String);
type CoChangeRow = (usize, String, String);

pub(crate) fn run_metrics(repo_root: &Path, cfg: &RepoLintConfig) -> Result<String, LintError> {
  let files = discover_repo_files(repo_root)?;
  let vfs = RepoVfs::from_disk_paths(repo_root, &files, Vec::new())?;
  let live_files: BTreeSet<&str> = files.iter().map(String::as_str).collect();
  let static_pairs = collect_static_import_pairs(&vfs);
  let ignored_revs = load_blame_ignore_revs(repo_root);
  let co_change =
    compute_git_co_change_and_locality(repo_root, &live_files, &ignored_revs, &static_pairs);
  let top_stems = compute_top_directory_stems(&files, cfg);
  let code_metrics = collect_code_metrics(&vfs)?;
  let baseline_total = read_baseline_count(&vfs, &cfg.general.baseline_path)?;
  let bundle_dir = cfg.project.ui_bundle_dir.as_deref();
  let bundle_lines = collect_ui_bundle_sizes(repo_root, bundle_dir);
  let large_s1 = collect_s1_large_prod_modules(&vfs, cfg)?;
  let large_s0_s2 = collect_s0_s2_large_modules(&vfs, cfg)?;
  let cap = cfg.general.max_directory_stems;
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
    code_metrics.rust_pub, code_metrics.rust_priv
  ));
  lines.push(format!(
    "  TypeScript: {} exported vs. {} private",
    code_metrics.ts_pub, code_metrics.ts_priv
  ));

  lines.push("\n[4] Active Suppression & Waiver Inventory:".to_owned());
  lines.push(format!("  Rust #[expect(...)]:         {}", code_metrics.rust_expects));
  lines.push(format!("  Rust #[cfg(test)] prod fns:  {}", code_metrics.rust_cfg_test_prod_fns));
  lines.push(format!(
    "  allowed_suppression_paths:   {}",
    cfg.topology.allowed_suppression_paths.len()
  ));
  let baseline_label = format!("{}:", cfg.general.baseline_path);
  lines.push(format!("  {baseline_label:<28} {baseline_total}"));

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
pub(crate) fn collect_near_ceiling_directories(
  files: &[String],
  cfg: &RepoLintConfig,
) -> Vec<(usize, String)> {
  let cap = cfg.general.max_directory_stems;
  if cap == 0 {
    return Vec::new();
  }
  let threshold = near_ceiling_stem_threshold(cap);
  compute_top_directory_stems(files, cfg)
    .into_iter()
    .filter(|(count, _)| *count >= threshold)
    .collect()
}

pub(crate) fn collect_s1_large_prod_modules(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
) -> Result<Vec<LargeModuleRow>, LintError> {
  collect_large_modules(vfs, cfg, S1_PROD_RADAR_LINE_THRESHOLD, is_s1_radar_candidate)
}

pub(crate) fn collect_s0_s2_large_modules(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
) -> Result<Vec<LargeModuleRow>, LintError> {
  collect_large_modules(vfs, cfg, S0_S2_RADAR_LINE_THRESHOLD, is_s0_s2_radar_candidate)
}

#[must_use]
pub(crate) const fn near_ceiling_stem_threshold(ceiling: usize) -> usize {
  ceiling.saturating_sub(NEAR_CEILING_STEM_MARGIN)
}

#[must_use]
pub(crate) fn is_s1_radar_candidate(cfg: &RepoLintConfig, rel: &str) -> bool {
  classify_stratum(&cfg.targets, rel) == Some(Stratum::S1) && is_radar_source_file(cfg, rel)
}

#[must_use]
pub(crate) fn is_s0_s2_radar_candidate(cfg: &RepoLintConfig, rel: &str) -> bool {
  matches!(classify_stratum(&cfg.targets, rel), Some(Stratum::S0 | Stratum::S2))
    && is_radar_source_file(cfg, rel)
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
    for (line_count, rel) in rows {
      lines.push(format!("  {line_count:>4} lines  {rel}"));
    }
  }
}

fn collect_large_modules(
  vfs: &RepoVfs,
  cfg: &RepoLintConfig,
  threshold: usize,
  predicate: fn(&RepoLintConfig, &str) -> bool,
) -> Result<Vec<LargeModuleRow>, LintError> {
  let mut rows = Vec::new();
  for rel in vfs.files() {
    if predicate(cfg, rel) {
      let src = vfs.read_utf8(rel)?;
      let line_count = src.lines().count();
      if line_count > threshold {
        rows.push((line_count, rel.to_owned()));
      }
    }
  }
  rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
  Ok(rows)
}

fn is_radar_source_file(cfg: &RepoLintConfig, rel: &str) -> bool {
  !is_test_like_path(rel)
    && !cfg.contracts.iter().any(|c| c.output == rel)
    && ["rs", "ts", "py", "css", "html", "wgsl"].iter().any(|ext| has_ext(rel, ext))
}

struct CoChangeSummary {
  rows: Vec<CoChangeRow>,
  avg_files_per_commit: f64,
  total_commits: usize,
}

#[derive(Default)]
struct CodeMetricsTotals {
  rust_pub: usize,
  rust_priv: usize,
  ts_pub: usize,
  ts_priv: usize,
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
  live_files: &BTreeSet<&str>,
  ignored_revs: &BTreeSet<String>,
  static_pairs: &BTreeSet<(String, String)>,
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

  let mut pair_counts: BTreeMap<(String, String), usize> = BTreeMap::new();
  for file_set in &commits {
    let code_files: Vec<&String> = file_set
      .iter()
      .filter(|f| {
        live_files.contains(f.as_str())
          && !is_test_like_path(f)
          && (has_ext(f, "rs") || has_ext(f, "ts") || has_ext(f, "py"))
      })
      .collect();
    if code_files.len() > MAX_CO_CHANGE_COMMIT_FILES {
      continue;
    }
    for (idx, &left) in code_files.iter().enumerate() {
      for &right in &code_files[idx + 1..] {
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

fn parse_commit_file_sets(raw_log: &str, ignored_revs: &BTreeSet<String>) -> Vec<BTreeSet<String>> {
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
    } else if !skip_current && !trimmed.is_empty() {
      current.insert(normalize_rel_path(trimmed));
    }
  }
  if !skip_current && !current.is_empty() {
    out.push(current);
  }
  out
}

fn compute_top_directory_stems(files: &[String], cfg: &RepoLintConfig) -> Vec<(usize, String)> {
  let mut rows: Vec<(usize, String)> =
    collect_directory_stems(files, cfg).into_iter().map(|(dir, set)| (set.len(), dir)).collect();
  rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
  rows
}

fn collect_code_metrics(vfs: &RepoVfs) -> Result<CodeMetricsTotals, LintError> {
  let mut totals = CodeMetricsTotals::default();
  for rel in vfs.files() {
    let is_test = is_test_like_path(rel);
    if has_ext(rel, "rs") {
      let src = vfs.read_utf8(rel)?;
      if let Ok(parsed) = syn::parse_file(src) {
        let mut visitor = ExpectCounter { count: 0 };
        visitor.visit_file(&parsed);
        totals.rust_expects += visitor.count;
        if !is_test {
          count_rust_surface(&parsed.items, &mut totals);
          totals.rust_cfg_test_prod_fns += count_cfg_test_fns_in_items(&parsed.items);
        }
      }
    } else if !is_test && has_ext(rel, "ts") {
      let src = vfs.read_utf8(rel)?;
      count_ts_surface(rel, src, &mut totals);
    }
  }
  Ok(totals)
}

fn count_rust_surface(items: &[Item], totals: &mut CodeMetricsTotals) {
  for item in items {
    if item_is_cfg_test(item) {
      continue;
    }
    let vis = match item {
      Item::Fn(i) => Some(&i.vis),
      Item::Struct(i) => Some(&i.vis),
      Item::Enum(i) => Some(&i.vis),
      Item::Trait(i) => Some(&i.vis),
      Item::Type(i) => Some(&i.vis),
      _ => None,
    };
    if let Some(v) = vis {
      if matches!(v, Visibility::Inherited) {
        totals.rust_priv += 1;
      } else {
        totals.rust_pub += 1;
      }
    }
  }
}

fn count_ts_surface(rel: &str, source: &str, totals: &mut CodeMetricsTotals) {
  let allocator = Allocator::default();
  let Ok(source_type) = SourceType::from_path(rel) else {
    return;
  };
  let parsed = Parser::new(&allocator, source, source_type).parse();
  for stmt in &parsed.program.body {
    if let Some(ModuleDeclaration::ExportDeclaration(exp)) = stmt.as_module_declaration() {
      if is_countable_ts_decl(&exp.declaration) {
        totals.ts_pub += 1;
      }
    } else if let Some(decl) = stmt.as_declaration()
      && is_countable_ts_decl(decl)
    {
      totals.ts_priv += 1;
    }
  }
}

const fn is_countable_ts_decl(decl: &Declaration<'_>) -> bool {
  matches!(
    decl,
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
  fn visit_attribute(&mut self, attr: &'ast Attribute) {
    if attr.path().is_ident("expect") {
      self.count += 1;
    }
    syn::visit::visit_attribute(self, attr);
  }
}

fn count_cfg_test_fns_in_items(items: &[Item]) -> usize {
  let mut count = 0usize;
  for item in items {
    match item {
      Item::Fn(item_fn) if has_cfg_test_attrs(&item_fn.attrs) => {
        count += 1;
      }
      Item::Impl(item_impl) => {
        let impl_is_test = has_cfg_test_attrs(&item_impl.attrs);
        for impl_item in &item_impl.items {
          if let ImplItem::Fn(method) = impl_item
            && (impl_is_test || has_cfg_test_attrs(&method.attrs))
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

fn read_baseline_count(vfs: &RepoVfs, baseline_rel: &str) -> Result<usize, LintError> {
  let norm = normalize_rel_path(baseline_rel);
  if !vfs.is_file(&norm) {
    return Ok(0);
  }
  parse_baseline_waiver_set(vfs.read_utf8(&norm)?, baseline_rel).map(|set| set.len())
}

fn collect_ui_bundle_sizes(repo_root: &Path, bundle_dir: Option<&str>) -> Vec<String> {
  let Some(dir_rel) = bundle_dir.filter(|dir| !dir.is_empty()) else {
    return vec!["(ui_bundle_dir not configured)".to_owned()];
  };
  let dist = repo_root.join(dir_rel);
  if !dist.is_dir() {
    return vec![format!("({dir_rel} not built; build UI bundle to measure asset sizes)")];
  }
  let mut entries = Vec::new();
  collect_bundle_files_rec(&dist, &dist, &mut entries);
  entries.sort();
  if entries.is_empty() {
    vec![format!("(no .js or .css assets found in {dir_rel})")]
  } else {
    entries
  }
}

fn collect_bundle_files_rec(root: &Path, cur: &Path, out: &mut Vec<String>) {
  let Ok(read_dir) = fs::read_dir(cur) else {
    return;
  };
  for entry in read_dir.flatten() {
    let path = entry.path();
    if path.is_dir() {
      collect_bundle_files_rec(root, &path, out);
    } else if let Some(ext) = path.extension().and_then(|e| e.to_str())
      && matches!(ext, "js" | "css")
      && let Ok(meta) = path.metadata()
      && let Ok(rel) = path.strip_prefix(root)
    {
      out.push(format!(
        "{:<40} {:>8} bytes",
        normalize_rel_path(&rel.to_string_lossy()),
        meta.len()
      ));
    }
  }
}

#[cfg(test)]
#[path = "metrics_test.rs"]
mod tests;
