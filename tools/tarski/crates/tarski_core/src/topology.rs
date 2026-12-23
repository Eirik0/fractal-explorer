//! Repository topology router wiring naming, budgets, strata isolation, S1 dependency bounds,
//! Target-DAG, manifest freshness, test layout, doc/toolchain parity, config sorting, and cspell
//! verifiers.

mod config_fix;
mod config_sort;
mod cspell;
mod doc_parity;
mod manifest_freshness;
mod naming_and_budgets;
mod prop_hygiene;
mod strata_and_deps;
mod target_dag;
mod test_layout;
mod toolchain_parity;

pub(crate) use self::cspell::{DICTIONARIES_DIR_PREFIX, DICTIONARY_FILE_EXTENSION};
pub use self::strata_and_deps::collect_static_import_pairs;
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::vfs::RepoVfs;

pub(crate) const ROOT_PARITY_FILES: &[&str] = &[
  toolchain_parity::CLIPPY_CONFIG_NAME,
  cspell::CSPELL_CONFIG_NAME,
  toolchain_parity::CI_MANIFEST,
  toolchain_parity::RELEASE_WORKFLOW_MANIFEST,
  config_sort::OXLINTRC_CONFIG_NAME,
  config_sort::CARGO_MANIFEST_NAME,
  toolchain_parity::DENY_CONFIG_NAME,
  doc_parity::JUSTFILE_NAME,
  manifest_freshness::KNIP_CONFIG_NAME,
  toolchain_parity::MISE_MANIFEST,
  toolchain_parity::RUST_TOOLCHAIN_MANIFEST,
];
pub(crate) const TREE_WATCHED_FILENAMES: &[&str] =
  &[config_sort::CARGO_MANIFEST_NAME, "package.json", "tsconfig*.json"];
pub(crate) const TREE_WATCHED_EXTRA_EXTENSIONS: &[&str] =
  &["json", "svg", "toml", DICTIONARY_FILE_EXTENSION, "yaml", "yml"];

pub(crate) fn check_topology_non_rust(
  vfs: &RepoVfs,
  config: &TarskiConfig,
) -> Result<Vec<Diagnostic>, TarskiError> {
  let files = vfs.files();
  let mut diagnostics = Vec::new();

  naming_and_budgets::check_filenames_barrels_and_extensions(config, files, &mut diagnostics);
  naming_and_budgets::check_file_budgets(vfs, config, &mut diagnostics);
  naming_and_budgets::check_dir_stems_and_empty_dirs(vfs, config, &mut diagnostics);
  naming_and_budgets::check_dir_naming(vfs, config, &mut diagnostics);
  strata_and_deps::check_stratum_import_isolation(vfs, config, &mut diagnostics)?;
  strata_and_deps::check_s1_dependency_bounds(vfs, config, None, &mut diagnostics)?;
  target_dag::check_target_dag_and_portability(vfs, config, &mut diagnostics)?;
  manifest_freshness::check_manifest_freshness(vfs, config, &mut diagnostics)?;
  test_layout::check_colocated_tests_and_it_roots(vfs, config, &mut diagnostics)?;
  test_layout::check_prod_tsconfig_test_exclusions(vfs, config, &mut diagnostics)?;
  prop_hygiene::check_property_test_hygiene(vfs, &mut diagnostics)?;
  toolchain_parity::check_toolchain_and_duplicate_crate_parity(vfs, &mut diagnostics)?;
  doc_parity::check_agents_md_budget(vfs, config, &mut diagnostics);
  doc_parity::check_markdown_links(vfs, config, &mut diagnostics)?;
  doc_parity::check_doc_path_parity(vfs, config, &mut diagnostics)?;
  doc_parity::check_doc_command_parity(vfs, config, &mut diagnostics)?;
  config_sort::check_config_sorting(vfs, config, &mut diagnostics)?;
  cspell::check_cspell_and_dictionaries(vfs, &mut diagnostics)?;

  Ok(diagnostics)
}

pub(crate) fn check_topology_file(
  vfs: &RepoVfs,
  config: &TarskiConfig,
  path: &RepoPath,
) -> Result<Vec<Diagnostic>, TarskiError> {
  let mut diagnostics = Vec::new();
  naming_and_budgets::check_filenames_barrels_and_extensions(
    config,
    std::slice::from_ref(path),
    &mut diagnostics,
  );
  naming_and_budgets::check_dir_naming_for_file(vfs, config, path, &mut diagnostics);
  naming_and_budgets::check_single_file_budget(vfs, config, path, &mut diagnostics);
  strata_and_deps::check_single_stratum_import_file(vfs, config, path, &mut diagnostics)?;
  strata_and_deps::check_s1_dependency_bounds(vfs, config, Some(path), &mut diagnostics)?;
  target_dag::check_target_dag_and_portability_file(vfs, config, path, &mut diagnostics)?;
  manifest_freshness::check_manifest_freshness_file(vfs, config, path, &mut diagnostics)?;
  test_layout::check_test_layout_file(vfs, config, path, &mut diagnostics)?;
  prop_hygiene::check_property_test_hygiene_file(vfs, path, &mut diagnostics)?;
  toolchain_parity::check_toolchain_parity_file(vfs, path, &mut diagnostics)?;
  doc_parity::check_doc_parity_file(vfs, config, path, &mut diagnostics)?;
  config_sort::check_config_sorting_file(vfs, config, path, &mut diagnostics)?;
  cspell::check_cspell_and_dictionaries_file(vfs, path, &mut diagnostics)?;
  Ok(diagnostics)
}

#[cfg(test)]
#[path = "topology_test.rs"]
mod tests;
