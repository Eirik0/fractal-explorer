//! Unified single-parse per-language frontend registry (`css`, `html`, `markdown`, `python`,
//! `rust`, `ts`).
//!
//! Each supported file extension parses at most once per `check_languages` or `check_language_file`
//! invocation, delegating cross-language geometry and proof invariants into `crate::rules`.

mod css;
mod html;
mod markdown;
mod python;
mod rust;
mod ts;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use self::css::{check_css_file, check_css_vfs};
use self::html::check_html_hygiene;
use self::markdown::check_markdown_file;
pub use self::python::count_python_suppressions;
use self::python::{check_python_file, check_python_proof_refs};
pub(crate) use self::python::{parse_python_315, python_file_has_executable_code};
use self::rust::{CrateMountMap, RustFileContext, check_rust_file, check_rust_proof_refs};
pub use self::ts::is_allowed_ts_boundary_suppression;
pub(crate) use self::ts::ts_file_uses_allowed_suppression;
use self::ts::{check_ts_file, check_ts_proof_refs};
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, LintError, normalize_rel_path};
use crate::rules::CheckDomain;
use crate::rules::comments::is_test_like_path;
use crate::rules::proof_symbols::{
  ProofCorpus,
  check_proof_document_symbols_file,
  check_proof_symbol_parity,
  load_proof_corpus,
};
use crate::rules::proofs::ProofRefTracker;
use crate::vfs::RepoVfs;

/// Run all per-language single-parse analyzers and cross-file CSS/proof parity checks across `vfs`.
///
/// # Errors
///
/// Returns `LintError` when a tracked source, manifest, or proof file fails UTF-8 or TOML parsing.
pub fn check_languages(vfs: &RepoVfs, cfg: &TarskiConfig) -> Result<Vec<Diagnostic>, LintError> {
  check_languages_for_domains(vfs, cfg, &CheckDomain::all_set())
}

pub(crate) fn check_languages_for_domains(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, LintError> {
  let run_topology = domains.contains(&CheckDomain::Topology);
  let run_proofs = domains.contains(&CheckDomain::Proofs);
  let run_rust = domains.contains(&CheckDomain::Rust);
  let run_ts = domains.contains(&CheckDomain::Ts);
  let run_python = domains.contains(&CheckDomain::Python);
  let run_css = domains.contains(&CheckDomain::Css);
  let run_html = domains.contains(&CheckDomain::Html);
  let needs_file_loop = run_topology || run_proofs || run_rust || run_ts || run_python || run_html;

  let files = vfs.files();
  let mut diags = Vec::new();
  let proof_corpus = if run_proofs {
    load_proof_corpus(vfs, &cfg.proofs, &mut diags)?
  } else {
    ProofCorpus::default()
  };

  if needs_file_loop {
    let crate_roots = if run_rust { collect_crate_roots(files) } else { BTreeSet::new() };
    let crate_ext_deps =
      if run_rust { load_all_crate_external_deps(vfs)? } else { BTreeMap::new() };
    let mut pass = LanguagePass {
      cfg,
      crate_roots: &crate_roots,
      domains,
      mounted_paths_by_crate: CrateMountMap::new(),
      proof_tracker: ProofRefTracker::new(&proof_corpus, &cfg.proofs),
      diags,
    };

    for rel in files {
      let ext_crates = if run_rust { lookup_external_crates(rel, &crate_ext_deps) } else { None };
      pass.dispatch_file(vfs, rel, ext_crates)?;
    }

    diags = pass.diags;
    if run_proofs {
      let cited_theorems = pass.proof_tracker.into_cited();
      check_proof_symbol_parity(vfs, &proof_corpus, &cfg.proofs, &cited_theorems, &mut diags)?;
    }
  }

  if run_css {
    check_css_vfs(vfs, &mut diags)?;
  }
  Ok(diags)
}

pub(crate) fn check_language_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  rel_path: &str,
) -> Result<Vec<Diagnostic>, LintError> {
  let norm = normalize_rel_path(rel_path);
  if !vfs.is_file(&norm) {
    return Ok(Vec::new());
  }
  let proofs_prefix = cfg.proofs.dir_prefix();
  let is_proof_doc = norm.starts_with(&proofs_prefix)
    && Path::new(&norm).extension().is_some_and(|e| e.eq_ignore_ascii_case("md"));
  let marker = cfg.proofs.marker();
  let needs_proof_corpus = is_proof_doc
    || vfs
      .read_bytes(&norm)
      .and_then(|bytes| std::str::from_utf8(bytes).ok())
      .is_some_and(|src| src.contains(&marker));

  let mut diags = Vec::new();
  let proof_corpus = if needs_proof_corpus {
    let loaded = load_proof_corpus(vfs, &cfg.proofs, &mut diags)?;
    diags.retain(|diag| diag.file == norm);
    loaded
  } else {
    ProofCorpus::default()
  };

  let crate_roots = collect_crate_roots(vfs.files());
  let ext_crates = load_enclosing_crate_external_deps(vfs, &norm)?;
  let all_domains = CheckDomain::all_set();
  let mut pass = LanguagePass {
    cfg,
    crate_roots: &crate_roots,
    domains: &all_domains,
    mounted_paths_by_crate: CrateMountMap::new(),
    proof_tracker: ProofRefTracker::new(&proof_corpus, &cfg.proofs),
    diags,
  };
  pass.dispatch_file(vfs, &norm, ext_crates.as_ref())?;
  check_css_file(vfs, &norm, &mut pass.diags)?;
  if is_proof_doc {
    check_proof_document_symbols_file(vfs, &proof_corpus, &cfg.proofs, &norm, &mut pass.diags)?;
  }
  Ok(pass.diags)
}

struct LanguagePass<'a> {
  cfg: &'a TarskiConfig,
  crate_roots: &'a BTreeSet<String>,
  domains: &'a BTreeSet<CheckDomain>,
  mounted_paths_by_crate: CrateMountMap,
  proof_tracker: ProofRefTracker<'a>,
  diags: Vec<Diagnostic>,
}

impl LanguagePass<'_> {
  fn dispatch_file(
    &mut self,
    vfs: &RepoVfs,
    rel: &str,
    external_crates: Option<&BTreeSet<String>>,
  ) -> Result<(), LintError> {
    let ext = Path::new(rel).extension().and_then(|e| e.to_str()).unwrap_or_default();
    let run_proofs = self.domains.contains(&CheckDomain::Proofs);
    if ext.eq_ignore_ascii_case("rs") {
      let run_rust = self.domains.contains(&CheckDomain::Rust);
      if run_rust {
        let content = vfs.read_utf8(rel)?;
        let rust_ctx =
          RustFileContext { cfg: self.cfg, crate_roots: self.crate_roots, external_crates };
        check_rust_file(
          (rel, content),
          &rust_ctx,
          &mut self.mounted_paths_by_crate,
          run_proofs.then_some(&mut self.proof_tracker),
          &mut self.diags,
        );
      } else if run_proofs {
        let content = vfs.read_utf8(rel)?;
        if content.contains(self.proof_tracker.marker()) {
          check_rust_proof_refs((rel, content), &mut self.proof_tracker, &mut self.diags);
        }
      }
    } else if ext.eq_ignore_ascii_case("ts") {
      let run_ts = self.domains.contains(&CheckDomain::Ts);
      if run_ts {
        let content = vfs.read_utf8(rel)?;
        check_ts_file(
          rel,
          content,
          self.cfg,
          run_proofs.then_some(&mut self.proof_tracker),
          &mut self.diags,
        );
      } else if run_proofs {
        let content = vfs.read_utf8(rel)?;
        if content.contains(self.proof_tracker.marker()) {
          check_ts_proof_refs(rel, content, &mut self.proof_tracker, &mut self.diags);
        }
      }
    } else if ext.eq_ignore_ascii_case("html") && self.domains.contains(&CheckDomain::Html) {
      let content = vfs.read_utf8(rel)?;
      check_html_hygiene(rel, content, &mut self.diags);
    } else if ext.eq_ignore_ascii_case("py") {
      let run_python = self.domains.contains(&CheckDomain::Python);
      if run_python {
        let content = vfs.read_utf8(rel)?;
        check_python_file(
          rel,
          content,
          self.cfg,
          run_proofs.then_some(&mut self.proof_tracker),
          &mut self.diags,
        );
      } else if run_proofs {
        let content = vfs.read_utf8(rel)?;
        if content.contains(self.proof_tracker.marker()) {
          check_python_proof_refs(rel, content, &mut self.proof_tracker, &mut self.diags);
        }
      }
    } else if ext.eq_ignore_ascii_case("md") {
      let run_topology = self.domains.contains(&CheckDomain::Topology);
      if run_topology || run_proofs {
        let content = vfs.read_utf8(rel)?;
        check_markdown_file(
          (rel, content),
          self.cfg,
          run_topology,
          run_proofs.then_some(&self.proof_tracker),
          &mut self.diags,
        );
      }
    }
    Ok(())
  }
}

struct CrateExternalDeps {
  base: BTreeSet<String>,
  with_own_lib: Option<BTreeSet<String>>,
}

impl CrateExternalDeps {
  fn for_file(&self, crate_dir: &str, rel_rs: &str) -> &BTreeSet<String> {
    if is_external_crate_target_path(crate_dir, rel_rs)
      && let Some(with_lib) = &self.with_own_lib
    {
      return with_lib;
    }
    &self.base
  }
}

fn collect_crate_roots(files: &[String]) -> BTreeSet<String> {
  files.iter().filter_map(|rel| rel.strip_suffix("/Cargo.toml")).map(str::to_owned).collect()
}

fn load_all_crate_external_deps(
  vfs: &RepoVfs,
) -> Result<BTreeMap<String, CrateExternalDeps>, LintError> {
  let mut map = BTreeMap::new();
  for rel in vfs.files() {
    if rel.ends_with("/Cargo.toml")
      && let Some(dir) = rel.strip_suffix("/Cargo.toml")
    {
      let crate_dir = normalize_rel_path(dir);
      let deps = parse_crate_external_deps(vfs, &crate_dir, rel)?;
      map.insert(crate_dir, deps);
    }
  }
  Ok(map)
}

fn load_enclosing_crate_external_deps(
  vfs: &RepoVfs,
  rel_rs: &str,
) -> Result<Option<BTreeSet<String>>, LintError> {
  let is_prod_rs = Path::new(rel_rs).extension().is_some_and(|e| e.eq_ignore_ascii_case("rs"))
    && !is_test_like_path(rel_rs);
  if !is_prod_rs {
    return Ok(None);
  }
  let enclosing = vfs
    .files()
    .iter()
    .filter_map(|rel| rel.strip_suffix("/Cargo.toml").map(|dir| (dir, rel.as_str())))
    .filter(|(dir, _)| rel_rs.starts_with(&format!("{dir}/")))
    .max_by_key(|(dir, _)| dir.len());
  match enclosing {
    Some((dir, manifest_rel)) => {
      let crate_dir = normalize_rel_path(dir);
      let crate_deps = parse_crate_external_deps(vfs, &crate_dir, manifest_rel)?;
      Ok(Some(crate_deps.for_file(&crate_dir, rel_rs).clone()))
    }
    None => Ok(None),
  }
}

fn lookup_external_crates<'a>(
  rel_rs: &str,
  by_dir: &'a BTreeMap<String, CrateExternalDeps>,
) -> Option<&'a BTreeSet<String>> {
  by_dir
    .iter()
    .filter(|(dir, _)| rel_rs.starts_with(&format!("{dir}/")))
    .max_by_key(|(dir, _)| dir.len())
    .map(|(dir, deps)| deps.for_file(dir, rel_rs))
}

fn parse_crate_external_deps(
  vfs: &RepoVfs,
  crate_dir: &str,
  manifest_rel: &str,
) -> Result<CrateExternalDeps, LintError> {
  let raw = vfs.read_utf8(manifest_rel)?;
  let parsed: toml::Value = toml::from_str(raw)
    .map_err(|err| LintError::Parse { path: manifest_rel.to_owned(), message: err.to_string() })?;
  let mut base = BTreeSet::from([
    "alloc".to_owned(),
    "core".to_owned(),
    "proc_macro".to_owned(),
    "std".to_owned(),
    "test".to_owned(),
  ]);
  collect_dep_sections(&parsed, &mut base);
  if let Some(targets) = parsed.get("target").and_then(toml::Value::as_table) {
    for target_cfg in targets.values() {
      collect_dep_sections(target_cfg, &mut base);
    }
  }
  let with_own_lib = own_lib_crate_name(vfs, crate_dir, &parsed).map(|lib_name| {
    let mut extended = base.clone();
    extended.insert(lib_name);
    extended
  });
  Ok(CrateExternalDeps { base, with_own_lib })
}

fn collect_dep_sections(table_root: &toml::Value, deps: &mut BTreeSet<String>) {
  for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
    if let Some(table) = table_root.get(section).and_then(toml::Value::as_table) {
      for key in table.keys() {
        deps.insert(key.replace('-', "_"));
      }
    }
  }
}

fn own_lib_crate_name(vfs: &RepoVfs, crate_dir: &str, parsed: &toml::Value) -> Option<String> {
  if !vfs.is_file(&format!("{crate_dir}/src/lib.rs")) {
    return None;
  }
  parsed
    .get("lib")
    .and_then(toml::Value::as_table)
    .and_then(|lib| lib.get("name"))
    .and_then(toml::Value::as_str)
    .or_else(|| {
      parsed
        .get("package")
        .and_then(toml::Value::as_table)
        .and_then(|pkg| pkg.get("name"))
        .and_then(toml::Value::as_str)
    })
    .map(|name| name.replace('-', "_"))
}

fn is_external_crate_target_path(crate_dir: &str, rel_rs: &str) -> bool {
  let Some(sub) = rel_rs.strip_prefix(crate_dir).and_then(|rest| rest.strip_prefix('/')) else {
    return false;
  };
  sub == "src/main.rs"
    || sub.starts_with("examples/")
    || sub.starts_with("benches/")
    || sub.starts_with("src/bin/")
}

#[cfg(test)]
#[path = "lang_test.rs"]
mod tests;
