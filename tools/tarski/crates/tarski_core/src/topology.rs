//! Repository topology router wiring naming, budgets, strata isolation, S1 dependency bounds,
//! Target-DAG, manifest freshness, test layout, doc/toolchain parity, config sorting, and cspell
//! verifiers.

mod config_fix;
mod config_sort;
mod cspell;
mod doc_parity;
mod manifest_freshness;
mod naming_and_budgets;
mod prop_tests;
mod strata_and_deps;
mod target_dag;
mod test_layout;
mod toolchain_parity;

pub(crate) use self::cspell::{DICTIONARIES_DIR_PREFIX, DICTIONARY_FILE_EXT};
pub use self::strata_and_deps::collect_static_import_pairs;
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, LintError, RepoPath};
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
  &["json", "toml", DICTIONARY_FILE_EXT, "yaml", "yml"];

pub(crate) fn check_topology_non_rust(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
) -> Result<Vec<Diagnostic>, LintError> {
  let files = vfs.files();
  let mut diags = Vec::new();

  naming_and_budgets::check_filenames_barrels_and_extensions(cfg, files, &mut diags);
  naming_and_budgets::check_file_budgets(vfs, cfg, &mut diags);
  naming_and_budgets::check_directory_stems_and_empty_dirs(vfs, cfg, &mut diags);
  naming_and_budgets::check_directory_naming(vfs, &mut diags);
  strata_and_deps::check_stratum_import_isolation(vfs, cfg, &mut diags)?;
  strata_and_deps::check_s1_dependency_bounds(vfs, cfg, None, &mut diags)?;
  target_dag::check_target_dag_and_portability(vfs, cfg, &mut diags)?;
  manifest_freshness::check_manifest_freshness(vfs, cfg, &mut diags)?;
  test_layout::check_colocated_tests_and_it_roots(vfs, cfg, &mut diags)?;
  test_layout::check_prod_tsconfig_test_exclusions(vfs, cfg, &mut diags)?;
  prop_tests::check_property_test_hygiene(vfs, &mut diags)?;
  toolchain_parity::check_toolchain_and_duplicate_crate_parity(vfs, &mut diags)?;
  doc_parity::check_agents_md_budget(vfs, cfg, &mut diags);
  doc_parity::check_markdown_links(vfs, cfg, &mut diags)?;
  doc_parity::check_doc_path_parity(vfs, cfg, &mut diags)?;
  doc_parity::check_doc_command_parity(vfs, cfg, &mut diags)?;
  config_sort::check_config_sorting(vfs, cfg, &mut diags)?;
  cspell::check_cspell_and_dictionaries(vfs, &mut diags)?;

  Ok(diags)
}

pub(crate) fn check_topology_file(
  vfs: &RepoVfs,
  cfg: &TarskiConfig,
  path: &RepoPath,
) -> Result<Vec<Diagnostic>, LintError> {
  let mut diags = Vec::new();
  naming_and_budgets::check_filenames_barrels_and_extensions(
    cfg,
    std::slice::from_ref(path),
    &mut diags,
  );
  naming_and_budgets::check_directory_naming_for_file(vfs, path, &mut diags);
  naming_and_budgets::check_single_file_budget(vfs, cfg, path, &mut diags);
  strata_and_deps::check_single_stratum_import_file(vfs, cfg, path, &mut diags)?;
  strata_and_deps::check_s1_dependency_bounds(vfs, cfg, Some(path), &mut diags)?;
  target_dag::check_target_dag_and_portability_file(vfs, cfg, path, &mut diags)?;
  manifest_freshness::check_manifest_freshness_file(vfs, cfg, path, &mut diags)?;
  test_layout::check_test_layout_file(vfs, cfg, path, &mut diags)?;
  prop_tests::check_property_test_hygiene_file(vfs, path, &mut diags)?;
  toolchain_parity::check_toolchain_parity_file(vfs, path, &mut diags)?;
  doc_parity::check_doc_parity_file(vfs, cfg, path, &mut diags)?;
  config_sort::check_config_sorting_file(vfs, cfg, path, &mut diags)?;
  cspell::check_cspell_and_dictionaries_file(vfs, path, &mut diags)?;
  Ok(diags)
}

#[cfg(test)]
#[path = "topology_test.rs"]
mod tests;
