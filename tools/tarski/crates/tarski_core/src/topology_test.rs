use std::collections::{BTreeMap, BTreeSet};

use super::collect_static_import_pairs;
use crate::CheckDomain;
use crate::config::{
  ContractSpec,
  GeneralConfig,
  NamingConfig,
  ReplacementHints,
  Stratum,
  TargetSpec,
  TarskiConfig,
  TopologyConfig,
  collect_dir_stems,
  tokenize_subwords,
};
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError};
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;

#[test]
fn strips_test_suite_suffix_before_checking_filename_identifier_subwords() {
  let vfs = RepoVfs::from_utf8_memory([
    ("crates/core/tests/it/cfg_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/render_cfg_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/render_cfg.rs", "pub fn ok() {}\n"),
    ("crates/core/src/test_attributes.rs", "pub fn ok() {}\n"),
    ("crates/core/src/test_attributes_test.rs", "#[test]\nfn ok() {}\n"),
  ]);
  let config = TarskiConfig {
    naming: NamingConfig {
      allowed_compounds: vec![tokenize_subwords("cfg_test")],
      allowed_directories: BTreeSet::from(["src".to_owned()]),
      banned_subwords: BTreeMap::from([(
        "cfg".to_owned(),
        ReplacementHints::new(vec!["config".to_owned()]),
      )]),
      scoped: Vec::new(),
    },
    ..TarskiConfig::default()
  };

  let batch: Vec<String> = check_topology_domain(&vfs, &config)
    .expect("batch topology")
    .into_iter()
    .filter(|d| d.rule == "identifier-subword")
    .map(|d| d.file.as_str().to_owned())
    .collect();
  assert_eq!(
    batch,
    vec![
      "crates/core/src/render_cfg.rs",
      "crates/core/src/render_cfg_test.rs",
      "crates/core/tests/it/cfg_test.rs",
    ]
  );

  for expected_path in ["crates/core/src/render_cfg_test.rs", "crates/core/tests/it/cfg_test.rs"] {
    let repo_path = RepoPath::new(expected_path);
    let naming_count = crate::check_file(&vfs, &config, &repo_path)
      .expect("check_file")
      .into_iter()
      .filter(|d| d.rule == "identifier-subword")
      .count();
    assert_eq!(naming_count, 1, "expected identifier-subword on {expected_path}");
  }
}

#[test]
fn checks_directory_segments_and_non_code_filenames_with_allowed_directories_and_check_file_parity()
{
  let vfs = RepoVfs::from_utf8_memory([
    (".github/workflows/ci.yaml", "name: ci\n"),
    ("crates/core/src/lib.rs", "pub fn ok() {}\n"),
    ("crates/core/src/my_cfg/item.rs", "pub fn ok() {}\n"),
    ("crates/core/src/render_cfg_test/cases_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/dir_math/item.rs", "pub fn ok() {}\n"),
    ("docs/ws-notes.md", "# Notes\n"),
    ("docs/opt-in.md", "# Opt In\n"),
    ("tools/my-msg-tool/style.css", "body { color: #000; }\n"),
  ]);
  let config = TarskiConfig {
    naming: NamingConfig {
      allowed_compounds: vec![tokenize_subwords("cfg_test"), tokenize_subwords("opt_in")],
      allowed_directories: BTreeSet::from(["src".to_owned()]),
      banned_subwords: BTreeMap::from([
        ("cfg".to_owned(), ReplacementHints::new(vec!["config".to_owned()])),
        ("msg".to_owned(), ReplacementHints::new(vec!["message".to_owned()])),
        ("opt".to_owned(), ReplacementHints::new(vec!["option".to_owned(), "options".to_owned()])),
        ("src".to_owned(), ReplacementHints::new(vec!["source".to_owned()])),
        (
          "ws".to_owned(),
          ReplacementHints::new(vec![
            "websocket".to_owned(),
            "whitespace".to_owned(),
            "workspace".to_owned(),
          ]),
        ),
      ]),
      scoped: vec![crate::config::ScopedNamingRule {
        banned_subwords: BTreeMap::from([(
          "dir".to_owned(),
          ReplacementHints::new(vec!["direction".to_owned()]),
        )]),
        exclude_paths: Vec::new(),
        paths: vec!["crates/core/**".to_owned()],
      }],
    },
    ..TarskiConfig::default()
  };

  let batch: Vec<(String, String)> = check_topology_domain(&vfs, &config)
    .expect("batch topology")
    .into_iter()
    .filter(|d| d.rule == "identifier-subword")
    .map(|d| (d.file.as_str().to_owned(), d.message))
    .collect();
  assert_eq!(
    batch,
    vec![
      (
        "docs/ws-notes.md".to_owned(),
        "Subword 'ws' in 'ws-notes' is banned; use 'websocket', 'whitespace', or 'workspace'."
          .to_owned(),
      ),
      (
        "crates/core/src/dir_math".to_owned(),
        "Subword 'dir' in 'dir_math' is banned; use 'direction'.".to_owned(),
      ),
      (
        "crates/core/src/my_cfg".to_owned(),
        "Subword 'cfg' in 'my_cfg' is banned; use 'config'.".to_owned(),
      ),
      (
        "crates/core/src/render_cfg_test".to_owned(),
        "Subword 'cfg' in 'render_cfg' is banned; use 'config'.".to_owned(),
      ),
      (
        "tools/my-msg-tool".to_owned(),
        "Subword 'msg' in 'my-msg-tool' is banned; use 'message'.".to_owned(),
      ),
    ]
  );

  // `check_file` parity: ancestor directory subword diagnostics attach the directory waiver target.
  let config_file = RepoPath::new("crates/core/src/my_cfg/item.rs");
  let config_diagnostics: Vec<Diagnostic> = crate::check_file(&vfs, &config, &config_file)
    .expect("check_file")
    .into_iter()
    .filter(|d| d.rule == "identifier-subword")
    .collect();
  assert_eq!(config_diagnostics.len(), 1, "{config_diagnostics:?}");
  assert_eq!(config_diagnostics[0].file, config_file);
  assert_eq!(
    config_diagnostics[0].waiver_target.as_ref().map(RepoPath::as_str),
    Some("crates/core/src/my_cfg")
  );

  let suite_file = RepoPath::new("crates/core/src/render_cfg_test/cases_test.rs");
  let suite_diagnostics: Vec<Diagnostic> = crate::check_file(&vfs, &config, &suite_file)
    .expect("check_file suite")
    .into_iter()
    .filter(|d| d.rule == "identifier-subword")
    .collect();
  assert_eq!(suite_diagnostics.len(), 1, "{suite_diagnostics:?}");
  assert_eq!(suite_diagnostics[0].file, suite_file);
  assert_eq!(
    suite_diagnostics[0].waiver_target.as_ref().map(RepoPath::as_str),
    Some("crates/core/src/render_cfg_test")
  );

  let ok_file = RepoPath::new("docs/opt-in.md");
  let ok_diagnostics: Vec<Diagnostic> = crate::check_file(&vfs, &config, &ok_file)
    .expect("check_file opt-in")
    .into_iter()
    .filter(|d| d.rule == "identifier-subword")
    .collect();
  assert!(ok_diagnostics.is_empty(), "{ok_diagnostics:?}");
}

fn check_topology_domain(
  vfs: &RepoVfs,
  config: &TarskiConfig,
) -> Result<Vec<Diagnostic>, TarskiError> {
  crate::check_vfs_domains(vfs, config, &BTreeSet::from([CheckDomain::Topology]))
}

const EXTENDED_TOPOLOGY_ARCHIVE: &str = r#"
-- mystery_root_file.txt --
unclassified
-- Cargo.toml --
[workspace]
members = ["crates/base", "crates/facade"]
exclude = []

[workspace.dependencies]
base = { path = "crates/base" }
-- crates/base/Cargo.toml --
[package]
name = "base"
version = "0.1.0"
edition = "2024"
-- crates/base/src/lib.rs --
pub struct Base;
-- crates/facade/Cargo.toml --
[package]
name = "facade"
version = "0.1.0"
edition = "2024"

[dependencies]
base = { workspace = true }

[target.'cfg(unix)'.dependencies]
libc = "0.2"
-- crates/facade/src/lib.rs --
pub mod left;
pub mod right;
pub use self::{left::LeftItem, right::RightItem};
-- crates/facade/src/left.rs --
pub struct LeftItem;
-- crates/facade/src/right.rs --
use crate::LeftItem;
pub struct RightItem(pub LeftItem);
-- web-ui/tsconfig.json --
{
  "include": ["src/**/*"],
  "exclude": ["src/**/*_test/**"]
}
-- web-ui/src/widget.ts --
export interface Widget { readonly id: number; }
-- web-ui/src/widget_test.ts --
export const check = 1;
-- rust-toolchain.toml --
[toolchain]
channel = "stable"
-- mise.toml --
[tools]
"aqua:EmbarkStudios/cargo-deny" = "0.22.3"
"aqua:astral-sh/uv" = "0.13.13"
"aqua:casey/just" = "1.59.0"
"aqua:nextest-rs/nextest/cargo-nextest" = "0.9.152"
"core:node" = "26.13.1"
"core:python" = "3.15.3"
-- .github/ci.toml --
[env]
NODE_VERSION = "26.13.1"
PYTHON_VERSION = "3.15.3"
UV_VERSION = "0.13.0"

[toolchains.cargo-deny]
with = { tool = "cargo-deny@0.22.3" }
[toolchains.cargo-nextest]
with = { tool = "cargo-nextest@0.9.152" }
[toolchains.just]
with = { tool = "just@1.59.0" }
"#;

#[test]
fn collects_python_static_import_pairs_alongside_rust_and_ts() {
  let vfs = RepoVfs::from_utf8_memory([
    ("tools/a/core.py", "X = 1\n"),
    ("tools/b/runner.py", "import tools.a.core\nfrom ..a import core\n"),
    ("web-ui/src/a.ts", "export const A = 1;\n"),
    ("web-ui/src/b.ts", "import { A } from \"./a.ts\";\nexport const B = A;\n"),
  ]);
  let pairs = collect_static_import_pairs(&vfs);
  assert!(
    pairs.contains(&(RepoPath::new("tools/a/core.py"), RepoPath::new("tools/b/runner.py"))),
    "{pairs:?}"
  );
  assert!(
    pairs.contains(&(RepoPath::new("web-ui/src/a.ts"), RepoPath::new("web-ui/src/b.ts"))),
    "{pairs:?}"
  );
}

#[test]
fn detects_mod_cycles_cross_stratum_imports_missing_tests_and_broken_links() {
  let archive = r#"
-- AGENTS.md --
See [missing](./docs/does_not_exist.md).
-- README.md --
See [missing-readme](./docs/readme_missing.md).
-- .agents/review_overlay.md --
See [missing-overlay](./overlay_missing.md).
-- crates/core/Cargo.toml --
[package]
name = "core"
version = "0.1.0"
edition = "2024"

[dependencies]
tokio = "1.0"
-- crates/core/src/lib.rs --
pub mod alpha;
pub mod beta;
-- crates/core/src/alpha.rs --
use crate::beta::Beta;
pub struct Alpha(pub Beta);
pub fn compute() -> u32 { 1 }
-- crates/core/src/beta.rs --
use crate::alpha::Alpha;
pub struct Beta;
pub fn helper(_a: &Alpha) -> u32 { 2 }
-- web-ui/src/index.ts --
import { tool } from "../../tools/linters/helper.ts";
export const x = tool;
-- tools/linters/helper.ts --
export const tool = 1;
-- tools/linters/stray.js --
export const bad = 1;
-- web-ui/src/dom_test_support.ts --
export const grabBag = 1;
-- web-ui/src/testing/fake_dom.ts --
export const cleanDomainFake = 1;
"#;
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(archive));

  let mut allowed_deps = BTreeMap::new();
  allowed_deps.insert("core".to_owned(), BTreeSet::new());

  let config = TarskiConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["helper".to_owned(), "support".to_owned(), "utils".to_owned()],
      binary_asset_extensions: Vec::new(),
      max_dir_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: RepoPath::new("project.toml"),
      use_gitignore: true,
      waivers_path: RepoPath::new("tarski_waivers.toml"),
    },
    targets: vec![
      TargetSpec {
        id: "linters".to_owned(),
        paths: vec!["tools/**".to_owned()],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/core/Cargo.toml".to_owned()),
        cargo_package: Some("core".to_owned()),
        id: "core".to_owned(),
        paths: vec!["crates/core/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "ui".to_owned(),
        paths: vec!["web-ui/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "governance".to_owned(),
        paths: vec![
          ".agents/**".to_owned(),
          "AGENTS.md".to_owned(),
          "README.md".to_owned(),
          "docs/**".to_owned(),
        ],
        stratum: Stratum::S2,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig { s1_crate_allowed_deps: allowed_deps, ..TopologyConfig::default() },
    ..TarskiConfig::default()
  };

  let diagnostics = check_topology_domain(&vfs, &config).expect("topology");
  let rules: BTreeSet<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("banned-extension"));
  assert!(rules.contains("banned-barrel"));
  assert!(rules.contains("banned-hub-stem"));
  assert!(rules.contains("filename-reserved-test-segment"));
  assert!(
    diagnostics
      .iter()
      .any(|d| d.rule == "banned-hub-stem" && d.file.as_str().ends_with("/dom_test_support.ts")),
    "any *_support.ts stem must trigger banned-hub-stem: {diagnostics:?}"
  );
  assert!(
    !diagnostics.iter().any(|d| d.file.as_str().ends_with("/testing/fake_dom.ts")),
    "domain-named testing/ module must pass: {diagnostics:?}"
  );
  assert!(rules.contains("stratum-isolation"));
  assert!(rules.contains("rust-mod-cycle"));
  assert!(rules.contains("s1-dependency-bound"));
  assert!(rules.contains("colocated-test"));
  assert!(rules.contains("markdown-links"));
  let link_files: BTreeSet<&str> =
    diagnostics.iter().filter(|d| d.rule == "markdown-links").map(|d| d.file.as_str()).collect();
  assert!(link_files.contains("AGENTS.md"));
  assert!(link_files.contains("README.md"));
  assert!(link_files.contains(".agents/review_overlay.md"));
}

#[test]
fn enforces_unclassified_strata_named_facades_tsconfig_exclusions_and_semver_parity() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(EXTENDED_TOPOLOGY_ARCHIVE));
  let config = sample_extended_topology_config();
  let diagnostics = check_topology_domain(&vfs, &config).expect("topology");
  let rules: BTreeSet<&str> = diagnostics.iter().map(|d| d.rule.as_str()).collect();

  assert!(rules.contains("target-dag-unowned"), "missing target-dag-unowned: {diagnostics:?}");
  assert!(rules.contains("stratum-isolation"), "missing root exclude isolation: {diagnostics:?}");
  assert!(rules.contains("s1-dependency-bound"), "missing target dep bound: {diagnostics:?}");
  assert!(
    !diagnostics.iter().any(|d| d.rule == "s1-dependency-bound" && d.message.contains("'base'")),
    "internal S1 crate `base` declared via [[targets]].deps must be allowed without s1_crate_allowed_deps: {diagnostics:?}"
  );
  assert!(rules.contains("prod-test-exclusion"), "missing *_test.ts leak: {diagnostics:?}");
  assert!(rules.contains("toolchain-parity"), "missing semver parity: {diagnostics:?}");
  assert!(
    !rules.contains("rust-mod-cycle"),
    "named pure facade falsely reported cycle: {diagnostics:?}"
  );
}

#[test]
fn enforces_file_budgets_with_exemptions_and_allows_multi_file_test_suite_dirs() {
  let oversized_lines = "pub const X: u32 = 1;\n".repeat(12);
  let fixtures = [
    ("Cargo.lock", oversized_lines.as_str()),
    (".github/workflows/ci.yaml", oversized_lines.as_str()),
    ("web-ui/src/protocol_api.ts", oversized_lines.as_str()),
    ("crates/core/src/big.rs", oversized_lines.as_str()),
    ("crates/core/src/big_test.rs", "#[test]\nfn ok() {}\n"),
    ("crates/core/src/engine.rs", "pub fn run() -> u32 { 1 }\n"),
    ("crates/core/src/engine_test/cases_a_test.rs", "#[test]\nfn case_a() {}\n"),
    ("crates/core/src/engine_test/cases_b_test.rs", "#[test]\nfn case_b() {}\n"),
    ("crates/core/src/dangling_test/orphan_test.rs", "#[test]\nfn bad() {}\n"),
    ("web-ui/src/view.ts", "export function render(): number { return 1; }\n"),
    ("web-ui/src/view_test/fixtures.ts", "export const SAMPLE = 1;\n"),
    ("web-ui/src/panel.ts", "export function show(): number { return 1; }\n"),
    ("web-ui/src/panel_test/cases_test.ts", "export const OK = 1;\n"),
  ];
  let vfs = RepoVfs::from_utf8_memory(fixtures);

  let config = TarskiConfig {
    contracts: vec![ContractSpec {
      constants: Vec::new(),
      manifest_constants: BTreeMap::new(),
      output: RepoPath::new("web-ui/src/protocol_api.ts"),
      sources: Vec::new(),
      types: Vec::new(),
    }],
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      max_dir_stems: 2,
      max_doc_fence_columns: 100,
      max_file_bytes: Some(180),
      max_file_lines: Some(10),
      project_manifest_path: RepoPath::new("project.toml"),
      waivers_path: RepoPath::new("tarski_waivers.toml"),
      ..GeneralConfig::default()
    },
    topology: TopologyConfig {
      checked_dir_roots: BTreeSet::from([RepoPath::new("crates/core/src")]),
      ..TopologyConfig::default()
    },
    ..TarskiConfig::default()
  };

  let stems = collect_dir_stems(vfs.files(), &config);
  assert_eq!(
    stems.get("crates/core/src"),
    Some(&BTreeSet::from(["big".to_owned(), "engine".to_owned()])),
    "multi-file `<stem>_test/` directories must not inflate parent stem counts"
  );
  assert!(!stems.contains_key("crates/core/src/engine_test"));

  let diagnostics = check_topology_domain(&vfs, &config).expect("topology");
  let budget_files: Vec<&str> =
    diagnostics.iter().filter(|d| d.rule == "file-budget").map(|d| d.file.as_str()).collect();
  assert_eq!(
    budget_files,
    vec!["crates/core/src/big.rs", "crates/core/src/big.rs"],
    "{diagnostics:?}"
  );
  assert!(
    !diagnostics
      .iter()
      .any(|d| d.rule == "colocated-test" && d.file.as_str() == "crates/core/src/engine.rs"),
    "`engine_test/*.rs` must satisfy `colocated-test` for `engine.rs`: {diagnostics:?}"
  );
  assert!(
    diagnostics
      .iter()
      .any(|d| d.rule == "colocated-test" && d.file.as_str() == "web-ui/src/view.ts"),
    "TS `<stem>_test/` with only non-`*_test.ts` helper must NOT satisfy `colocated-test`: {diagnostics:?}"
  );
  assert!(
    diagnostics.iter().any(|d| {
      d.rule == "test-helper-in-testing-dir"
        && d.file.as_str() == "web-ui/src/view_test/fixtures.ts"
    }),
    "non-test helper directly inside `<stem>_test/` must trigger `test-helper-in-testing-dir`: {diagnostics:?}"
  );
  assert!(
    !diagnostics
      .iter()
      .any(|d| d.rule == "colocated-test" && d.file.as_str() == "web-ui/src/panel.ts"),
    "TS `<stem>_test/*_test.ts` must satisfy `colocated-test`: {diagnostics:?}"
  );
  let orphan_files: Vec<&str> =
    diagnostics.iter().filter(|d| d.rule == "orphan-test").map(|d| d.file.as_str()).collect();
  assert_eq!(orphan_files, vec!["crates/core/src/dangling_test/orphan_test.rs"], "{diagnostics:?}");
  assert!(!diagnostics.iter().any(|d| d.rule == "dir-stems"), "{diagnostics:?}");
}

#[test]
fn enforces_snake_case_and_kebab_case_dir_naming_boundaries() {
  let vfs = RepoVfs::from_utf8_memory([
    (".agents/skills/git-workflow/SKILL.md", "# Skill\n"),
    (".agents/skills/bad_skill/SKILL.md", "# Bad\n"),
    ("crates/my_crate/Cargo.toml", "[package]\nname = \"my_crate\"\nversion = \"0.1.0\"\n"),
    ("crates/my_crate/src/good_mod/item.rs", "pub struct Item;\n"),
    ("crates/my_crate/src/bad-mod/item.rs", "pub struct Bad;\n"),
    ("crates/bad-crate/Cargo.toml", "[package]\nname = \"bad\"\nversion = \"0.1.0\"\n"),
    ("tools/__init__.py", ""),
    ("tools/py_pkg/__init__.py", ""),
    ("tools/py_pkg/mod_a.py", "X = 1\n"),
    ("tools/sub_ws/Cargo.toml", "[workspace]\nmembers = []\n"),
    ("tools/sub_ws/.cargo/mutants.toml", "gitignore = true\n"),
    ("tools/sub_ws/.other/file.toml", "ok = true\n"),
    ("tools/no-manifest/.cargo/mutants.toml", "gitignore = true\n"),
    ("tools/vscode-client/package.json", "{}\n"),
    ("tools/vscode-client/src/core_dom/view.ts", "export const V = 1;\n"),
    ("tools/vscode-client/src/core-dom/view.ts", "export const B = 1;\n"),
    ("web-ui/src/panel_test/cases_test.ts", "export const T = 1;\n"),
  ]);
  let config = TarskiConfig::default();
  let diagnostics = check_topology_domain(&vfs, &config).expect("topology");
  let bad_dirs: Vec<&str> =
    diagnostics.iter().filter(|d| d.rule == "dir-naming").map(|d| d.file.as_str()).collect();
  assert_eq!(
    bad_dirs,
    vec![
      ".agents/skills/bad_skill",
      "crates/bad-crate",
      "crates/my_crate/src/bad-mod",
      "tools/no-manifest/.cargo",
      "tools/sub_ws/.other",
      "tools/vscode-client/src/core-dom",
    ],
    "unexpected dir-naming diagnostics: {diagnostics:?}"
  );

  let nested_cargo_path = RepoPath::new("tools/sub_ws/.cargo/mutants.toml");
  let nested_cargo_single =
    super::check_topology_file(&vfs, &config, &nested_cargo_path).expect("single nested .cargo");
  assert!(
    !nested_cargo_single.iter().any(|d| d.rule == "dir-naming"),
    "nested Cargo workspace .cargo must pass check_file: {nested_cargo_single:?}"
  );

  let view_path = RepoPath::new("tools/vscode-client/src/core-dom/view.ts");
  let single = super::check_topology_file(&vfs, &config, &view_path).expect("single file topology");
  assert!(single.iter().any(|d| d.rule == "dir-naming" && d.file == view_path), "{single:?}");

  let waivers = BTreeMap::from([(
    RepoPath::new("tools/vscode-client/src/core-dom"),
    BTreeSet::from(["dir-naming".to_owned()]),
  )]);
  let waived_single = crate::config::filter_file_waivers(single, &waivers);
  assert!(
    !waived_single.iter().any(|d| d.rule == "dir-naming"),
    "directory-keyed waiver must suppress dir-naming in check_file: {waived_single:?}"
  );

  let nested_path = RepoPath::new("tools/vscode-client/src/core-dom/BadSub/view.ts");
  let nested_vfs = vfs.with_overlay(&nested_path, b"export const N = 1;\n".to_vec());
  let nested_raw = super::check_topology_file(&nested_vfs, &config, &nested_path)
    .expect("nested single file topology");
  let nested_filtered = crate::config::filter_file_waivers(nested_raw, &waivers);
  let dir_diagnostics: Vec<_> = nested_filtered.iter().filter(|d| d.rule == "dir-naming").collect();
  assert_eq!(
    dir_diagnostics.len(),
    1,
    "waiving parent must not mask non-waived nested child: {dir_diagnostics:?}"
  );
  assert!(dir_diagnostics[0].message.contains("BadSub"));
}

#[test]
fn check_file_scopes_s1_dependency_bounds_to_focused_manifest() {
  let vfs = RepoVfs::from_utf8_memory([
    ("Cargo.toml", "[workspace\nbroken = "),
    ("crates/core/Cargo.toml", "[package\nbroken = "),
    ("web-ui/package.json", r#"{"name":"web-ui","dependencies":{"left-pad":"1.0.0"}}"#),
  ]);
  let mut config = sample_extended_topology_config();
  config.topology.zero_dep_npm_packages = vec![RepoPath::new("web-ui/package.json")];

  let package_path = RepoPath::new("web-ui/package.json");
  let diagnostics = crate::check_file(&vfs, &config, &package_path)
    .expect("broken workspace Cargo.toml must not abort check_file on package.json");
  assert!(
    diagnostics.iter().any(|d| d.rule == "s1-dependency-bound" && d.file == package_path),
    "expected s1-dependency-bound on package.json: {diagnostics:?}"
  );
}

fn sample_extended_topology_config() -> TarskiConfig {
  let mut allowed_deps = BTreeMap::new();
  allowed_deps.insert("base".to_owned(), BTreeSet::new());
  allowed_deps.insert("facade".to_owned(), BTreeSet::new());
  TarskiConfig {
    general: GeneralConfig {
      agents_md_hard_max_bytes: 22_000,
      agents_md_path: RepoPath::new("AGENTS.md"),
      agents_md_soft_max_bytes: 15_000,
      banned_barrel_filenames: vec!["index.ts".to_owned()],
      banned_extensions: vec![".js".to_owned()],
      banned_hub_stems: vec!["helper".to_owned(), "support".to_owned(), "utils".to_owned()],
      binary_asset_extensions: Vec::new(),
      max_dir_stems: 12,
      max_doc_fence_columns: 100,
      max_file_bytes: None,
      max_file_lines: None,
      project_manifest_path: RepoPath::new("project.toml"),
      use_gitignore: true,
      waivers_path: RepoPath::new("tarski_waivers.toml"),
    },
    targets: vec![
      TargetSpec {
        id: "workspace-config".to_owned(),
        paths: vec![
          ".github/**".to_owned(),
          "Cargo.toml".to_owned(),
          "mise.toml".to_owned(),
          "rust-toolchain.toml".to_owned(),
        ],
        stratum: Stratum::S0,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/base/Cargo.toml".to_owned()),
        cargo_package: Some("base".to_owned()),
        id: "base".to_owned(),
        paths: vec!["crates/base/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        cargo_manifest: Some("crates/facade/Cargo.toml".to_owned()),
        cargo_package: Some("facade".to_owned()),
        deps: vec!["base".to_owned()],
        id: "facade".to_owned(),
        paths: vec!["crates/facade/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
      TargetSpec {
        id: "ui".to_owned(),
        paths: vec!["web-ui/**".to_owned()],
        stratum: Stratum::S1,
        ..TargetSpec::default()
      },
    ],
    topology: TopologyConfig {
      production_tsconfigs: vec![RepoPath::new("web-ui/tsconfig.json")],
      s1_crate_allowed_deps: allowed_deps,
      ..TopologyConfig::default()
    },
    ..TarskiConfig::default()
  }
}

#[test]
fn manifest_constants_freshness_matches_all_six_invariants_across_toml_forms_and_check_file() {
  let policy = "[general]\nagents_md_hard_max_bytes = 22000\nagents_md_path = \"AGENTS.md\"\nagents_md_soft_max_bytes = 15000\nmax_dir_stems = 12\nmax_doc_fence_columns = 100\nproject_manifest_path = \"project.toml\"\nwaivers_path = \"tarski_waivers.toml\"\n";
  let project = "\
[build]
bad_float = nan
ok = 1024
too_big = 9007199254740992

[[contracts]]
constants = [\"DUP_INLINE\"]
manifest_constants = { DUP_INLINE = \"build.ok\", lowerInline = \"build.ok\" }
output = \"ui/a_api.ts\"
sources = [\"crates/a.rs\"]
types = []

[[contracts]]
constants = []
manifest_constants.BAD_FLOAT = \"build.missing\"
# Indented to pin leading-whitespace ByteSpan offset math in find_toml_key_entry.
  manifest_constants.lowerDotted = \"build.ok\"
output = \"ui/b_api.ts\"
sources = [\"crates/a.rs\"]
types = []

[[contracts]]
constants = [\"DUP_SUB\"]
output = \"ui/c_api.ts\"
sources = [\"crates/a.rs\"]
types = []

[contracts.manifest_constants]
BAD_FLOAT = \"build.bad_float\"
DUP_SUB = \"build.ok\"
LIVE_OK = \"build.ok\"
TOO_BIG = \"build.too_big\"
lowerSub = \"build.ok\"

[after]
value = 1
";
  let vfs = RepoVfs::from_utf8_memory([
    ("tarski.toml", policy),
    ("project.toml", project),
    ("crates/a.rs", "pub const X: u32 = 1;\n"),
    ("ui/a_api.ts", "export const X = 1;\n"),
    ("ui/b_api.ts", "export const X = 1;\n"),
    ("ui/c_api.ts", "export const X = 1;\n"),
  ]);
  let config = crate::config::load_config_from_vfs(&vfs).unwrap();
  let project_path = RepoPath::new("project.toml");
  let vfs_diagnostics: Vec<_> =
    crate::check_vfs_domains(&vfs, &config, &BTreeSet::from([CheckDomain::Topology]))
      .unwrap()
      .into_iter()
      .filter(|d| d.file == project_path && d.rule == "stale-manifest-path")
      .collect();
  let file_diagnostics: Vec<_> = crate::check_file(&vfs, &config, &project_path)
    .unwrap()
    .into_iter()
    .filter(|d| d.rule == "stale-manifest-path")
    .collect();
  assert_eq!(file_diagnostics, vfs_diagnostics);

  let expected: &[(&str, &str)] = &[
    ("manifest_constants.DUP_INLINE", "DUP_INLINE"),
    ("manifest_constants.lowerInline", "lowerInline"),
    ("does not resolve to any key", "\"build.missing\""),
    ("manifest_constants.lowerDotted", "lowerDotted"),
    ("must resolve to a finite float", "\"build.bad_float\""),
    ("manifest_constants.DUP_SUB", "DUP_SUB"),
    ("manifest_constants.TOO_BIG", "\"build.too_big\""),
    ("manifest_constants.lowerSub", "lowerSub"),
  ];
  assert_eq!(file_diagnostics.len(), expected.len(), "{file_diagnostics:?}");
  for &(needle, snippet) in expected {
    let diagnostic = file_diagnostics
      .iter()
      .find(|d| d.message.contains(needle))
      .unwrap_or_else(|| panic!("missing diagnostic for {needle}: {file_diagnostics:?}"));
    let span = diagnostic.span.expect("exact span");
    assert_eq!(&project[span.start()..span.end()], snippet, "wrong span for {needle}");
  }
}
