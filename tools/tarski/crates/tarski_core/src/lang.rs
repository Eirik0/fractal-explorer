//! Unified single-parse per-language frontend registry (`css`, `html`, `markdown`, `python`,
//! `rust`, `ts`).
//!
//! Each supported file extension parses at most once per `check_languages_for_domains` or
//! `check_language_file` invocation, delegating cross-language geometry and proof invariants into
//! `crate::rules`.

mod css;
mod html;
mod markdown;
mod python;
mod rust;
mod ts;

use std::collections::{BTreeMap, BTreeSet};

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
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::rules::CheckDomain;
use crate::rules::comments::is_test_like_path;
use crate::rules::proof_symbols::{
  ProofCorpus,
  check_proof_document_symbols_file,
  check_proof_symbol_parity,
  load_proof_corpus,
};
use crate::rules::proofs::ProofRefTracker;
use crate::toml_scan::collect_cargo_dep_tables;
use crate::vfs::RepoVfs;

pub(crate) const ANALYZED_SOURCE_EXTENSIONS: &[&str] = &["css", "html", "md", "py", "rs", "ts"];

pub(crate) fn check_languages_for_domains(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  domains: &BTreeSet<CheckDomain>,
) -> Result<Vec<Diagnostic>, TarskiError> {
  let run_topology = domains.contains(&CheckDomain::Topology);
  let run_proofs = domains.contains(&CheckDomain::Proofs);
  let run_rust = domains.contains(&CheckDomain::Rust);
  let run_ts = domains.contains(&CheckDomain::Ts);
  let run_python = domains.contains(&CheckDomain::Python);
  let run_css = domains.contains(&CheckDomain::Css);
  let run_html = domains.contains(&CheckDomain::Html);
  let needs_file_loop = run_topology || run_proofs || run_rust || run_ts || run_python || run_html;

  let files = vfs.files();
  let mut diagnostics = Vec::new();
  let proof_corpus = if run_proofs {
    load_proof_corpus(vfs, &config.proofs, &mut diagnostics)?
  } else {
    ProofCorpus::default()
  };

  if needs_file_loop {
    let crate_roots = if run_rust { collect_crate_roots(files) } else { BTreeSet::new() };
    let crate_external_deps =
      if run_rust { load_all_crate_external_deps(vfs)? } else { BTreeMap::new() };
    let mut pass = LanguagePass {
      config,
      crate_roots: &crate_roots,
      domains,
      mounted_paths_by_crate: CrateMountMap::new(),
      proof_tracker: ProofRefTracker::new(&proof_corpus, &config.proofs),
      diagnostics,
    };

    for file_path in files {
      let external_crates = if run_rust {
        lookup_external_crates(file_path.as_str(), &crate_external_deps)
      } else {
        None
      };
      pass.dispatch_file(vfs, file_path, external_crates)?;
    }

    diagnostics = pass.diagnostics;
    if run_proofs {
      let cited_theorems = pass.proof_tracker.into_cited();
      check_proof_symbol_parity(
        vfs,
        &proof_corpus,
        &config.proofs,
        &cited_theorems,
        &mut diagnostics,
      )?;
    }
  }

  if run_css {
    check_css_vfs(vfs, &mut diagnostics)?;
  }
  Ok(diagnostics)
}

pub(crate) fn check_language_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
) -> Result<Vec<Diagnostic>, TarskiError> {
  if !vfs.is_file(path) {
    return Ok(Vec::new());
  }
  let proofs_prefix = config.proofs.dir_prefix();
  let is_proof_document = path.as_str().starts_with(&proofs_prefix) && path.has_extension("md");
  let marker = config.proofs.marker();
  let needs_proof_corpus = is_proof_document
    || vfs
      .read_bytes(path)
      .and_then(|bytes| std::str::from_utf8(bytes).ok())
      .is_some_and(|source| source.contains(&marker));

  let mut diagnostics = Vec::new();
  let proof_corpus = if needs_proof_corpus {
    let loaded = load_proof_corpus(vfs, &config.proofs, &mut diagnostics)?;
    diagnostics.retain(|diagnostic| &diagnostic.file == path);
    loaded
  } else {
    ProofCorpus::default()
  };

  let crate_roots = collect_crate_roots(vfs.files());
  let external_crates = load_enclosing_crate_external_deps(vfs, path)?;
  let all_domains = CheckDomain::all_set();
  let mut pass = LanguagePass {
    config,
    crate_roots: &crate_roots,
    domains: &all_domains,
    mounted_paths_by_crate: CrateMountMap::new(),
    proof_tracker: ProofRefTracker::new(&proof_corpus, &config.proofs),
    diagnostics,
  };
  pass.dispatch_file(vfs, path, external_crates.as_ref())?;
  check_css_file(vfs, path, &mut pass.diagnostics)?;
  if is_proof_document {
    check_proof_document_symbols_file(
      vfs,
      &proof_corpus,
      &config.proofs,
      path,
      &mut pass.diagnostics,
    )?;
  }
  Ok(pass.diagnostics)
}

struct LanguagePass<'a> {
  config: &'a TarskiConfig,
  crate_roots: &'a BTreeSet<String>,
  domains: &'a BTreeSet<CheckDomain>,
  mounted_paths_by_crate: CrateMountMap,
  proof_tracker: ProofRefTracker<'a>,
  diagnostics: Vec<Diagnostic>,
}

impl LanguagePass<'_> {
  fn dispatch_file(
    &mut self,
    vfs: &RepoVfs,
    path: &RepoPath,
    external_crates: Option<&BTreeSet<String>>,
  ) -> Result<(), TarskiError> {
    let extension = path.extension().unwrap_or_default();
    let run_proofs = self.domains.contains(&CheckDomain::Proofs);
    if extension.eq_ignore_ascii_case("rs") {
      let run_rust = self.domains.contains(&CheckDomain::Rust);
      if run_rust {
        let content = vfs.read_utf8(path)?;
        let rust_context =
          RustFileContext { config: self.config, crate_roots: self.crate_roots, external_crates };
        check_rust_file(
          (path, content),
          &rust_context,
          &mut self.mounted_paths_by_crate,
          run_proofs.then_some(&mut self.proof_tracker),
          &mut self.diagnostics,
        );
      } else if run_proofs {
        let content = vfs.read_utf8(path)?;
        if content.contains(self.proof_tracker.marker()) {
          check_rust_proof_refs((path, content), &mut self.proof_tracker, &mut self.diagnostics);
        }
      }
    } else if extension.eq_ignore_ascii_case("ts") {
      let run_ts = self.domains.contains(&CheckDomain::Ts);
      if run_ts {
        let content = vfs.read_utf8(path)?;
        check_ts_file(
          path,
          content,
          self.config,
          run_proofs.then_some(&mut self.proof_tracker),
          &mut self.diagnostics,
        );
      } else if run_proofs {
        let content = vfs.read_utf8(path)?;
        if content.contains(self.proof_tracker.marker()) {
          check_ts_proof_refs(path, content, &mut self.proof_tracker, &mut self.diagnostics);
        }
      }
    } else if extension.eq_ignore_ascii_case("html") && self.domains.contains(&CheckDomain::Html) {
      let content = vfs.read_utf8(path)?;
      check_html_hygiene(path, content, &mut self.diagnostics);
    } else if extension.eq_ignore_ascii_case("py") {
      let run_python = self.domains.contains(&CheckDomain::Python);
      if run_python {
        let content = vfs.read_utf8(path)?;
        check_python_file(
          path,
          content,
          self.config,
          run_proofs.then_some(&mut self.proof_tracker),
          &mut self.diagnostics,
        );
      } else if run_proofs {
        let content = vfs.read_utf8(path)?;
        if content.contains(self.proof_tracker.marker()) {
          check_python_proof_refs(path, content, &mut self.proof_tracker, &mut self.diagnostics);
        }
      }
    } else if extension.eq_ignore_ascii_case("md") {
      let run_topology = self.domains.contains(&CheckDomain::Topology);
      if run_topology || run_proofs {
        let content = vfs.read_utf8(path)?;
        check_markdown_file(
          (path, content),
          self.config,
          run_topology,
          run_proofs.then_some(&self.proof_tracker),
          &mut self.diagnostics,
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
  fn for_file(&self, crate_dir: &str, rs_path: &str) -> &BTreeSet<String> {
    if is_external_crate_target_path(crate_dir, rs_path)
      && let Some(with_lib) = &self.with_own_lib
    {
      return with_lib;
    }
    &self.base
  }
}

fn collect_crate_roots(files: &[RepoPath]) -> BTreeSet<String> {
  files
    .iter()
    .filter_map(|path| path.as_str().strip_suffix("/Cargo.toml"))
    .map(str::to_owned)
    .collect()
}

fn load_all_crate_external_deps(
  vfs: &RepoVfs,
) -> Result<BTreeMap<String, CrateExternalDeps>, TarskiError> {
  let mut map = BTreeMap::new();
  for path in vfs.files() {
    if let Some(dir) = path.as_str().strip_suffix("/Cargo.toml") {
      let deps = parse_crate_external_deps(vfs, dir, path)?;
      map.insert(dir.to_owned(), deps);
    }
  }
  Ok(map)
}

fn load_enclosing_crate_external_deps(
  vfs: &RepoVfs,
  rs_path: &RepoPath,
) -> Result<Option<BTreeSet<String>>, TarskiError> {
  let is_prod_rs = rs_path.has_extension("rs") && !is_test_like_path(rs_path.as_str());
  if !is_prod_rs {
    return Ok(None);
  }
  let rs_path_str = rs_path.as_str();
  let enclosing = vfs
    .files()
    .iter()
    .filter_map(|candidate| {
      candidate.as_str().strip_suffix("/Cargo.toml").map(|dir| (dir, candidate))
    })
    .filter(|(dir, _)| rs_path_str.starts_with(&format!("{dir}/")))
    .max_by_key(|(dir, _)| dir.len());
  match enclosing {
    Some((crate_dir, manifest_path)) => {
      match parse_crate_external_deps(vfs, crate_dir, manifest_path) {
        Ok(crate_deps) => Ok(Some(crate_deps.for_file(crate_dir, rs_path_str).clone())),
        Err(TarskiError::Parse { ref path, .. }) if path != rs_path => Ok(None),
        Err(error) => Err(error),
      }
    }
    None => Ok(None),
  }
}

fn lookup_external_crates<'a>(
  rs_path: &str,
  by_dir: &'a BTreeMap<String, CrateExternalDeps>,
) -> Option<&'a BTreeSet<String>> {
  by_dir
    .iter()
    .filter(|(dir, _)| rs_path.starts_with(&format!("{dir}/")))
    .max_by_key(|(dir, _)| dir.len())
    .map(|(dir, deps)| deps.for_file(dir, rs_path))
}

fn parse_crate_external_deps(
  vfs: &RepoVfs,
  crate_dir: &str,
  manifest_path: &RepoPath,
) -> Result<CrateExternalDeps, TarskiError> {
  let raw = vfs.read_utf8(manifest_path)?;
  let parsed: toml::Value = toml::from_str(raw).map_err(|error| TarskiError::Parse {
    path: manifest_path.clone(),
    message: error.to_string(),
  })?;
  let mut base = BTreeSet::from([
    "alloc".to_owned(),
    "core".to_owned(),
    "proc_macro".to_owned(),
    "std".to_owned(),
    "test".to_owned(),
  ]);
  for (_section, table) in collect_cargo_dep_tables(&parsed, true) {
    for key in table.keys() {
      base.insert(key.replace('-', "_"));
    }
  }
  let with_own_lib = own_lib_crate_name(vfs, crate_dir, &parsed).map(|lib_name| {
    let mut extended = base.clone();
    extended.insert(lib_name);
    extended
  });
  Ok(CrateExternalDeps { base, with_own_lib })
}

fn own_lib_crate_name(vfs: &RepoVfs, crate_dir: &str, parsed: &toml::Value) -> Option<String> {
  vfs.find_file(&format!("{crate_dir}/src/lib.rs"))?;
  parsed
    .get("lib")
    .and_then(toml::Value::as_table)
    .and_then(|lib| lib.get("name"))
    .and_then(toml::Value::as_str)
    .or_else(|| {
      parsed
        .get("package")
        .and_then(toml::Value::as_table)
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
    })
    .map(|name| name.replace('-', "_"))
}

fn is_external_crate_target_path(crate_dir: &str, rs_path: &str) -> bool {
  let Some(sub) = rs_path.strip_prefix(crate_dir).and_then(|rest| rest.strip_prefix('/')) else {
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
