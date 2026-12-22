use std::collections::{BTreeMap, BTreeSet};

use super::{check_cspell_and_dictionaries, check_cspell_and_dictionaries_file};
use crate::config::TarskiConfig;
use crate::diagnostics::Diagnostic;
use crate::testing::txtar::parse_txtar;
use crate::vfs::RepoVfs;
use crate::{CheckDomain, check_file, check_vfs_raw, fix_vfs_domains};

const VALID_CSPELL_ARCHIVE: &str = r#"
-- .cspell.json --
{
  "version": "0.2",
  "dictionaryDefinitions": [
    {
      "name": "project-systems",
      "path": "./tools/dictionaries/systems-and-languages.txt"
    },
    {
      "name": "project-tooling",
      "path": "./tools/dictionaries/tooling-and-ci.txt"
    }
  ],
  "dictionaries": [
    "filetypes",
    "project-systems",
    "project-tooling",
    "software-terms"
  ],
  "languageSettings": [
    {
      "languageId": "python",
      "dictionaries": ["python", "rust"]
    },
    {
      "languageId": "rust",
      "dictionaries": ["rust", "rust-crates"]
    }
  ],
  "overrides": [
    {
      "filename": "justfile",
      "dictionaries": ["python", "rust"]
    }
  ],
  "flagWords": ["colour->color", "grey->gray"],
  "ignorePaths": [".git", "Cargo.lock"]
}
-- tools/dictionaries/systems-and-languages.txt --
condvar
futex
-- tools/dictionaries/tooling-and-ci.txt --
nextest
tombi
"#;

#[test]
fn accepts_valid_global_cspell_configuration_and_lowercase_sorted_dictionaries() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(VALID_CSPELL_ARCHIVE));
  let mut diagnostics = Vec::new();
  check_cspell_and_dictionaries(&vfs, &mut diagnostics).expect("valid cspell");
  assert!(diagnostics.is_empty(), "expected zero diagnostics: {diagnostics:?}");
}

const BAD_CSPELL_ARCHIVE: &str = r#"
-- .cspell.json --
{
  "version": "0.2",
  "words": ["sample"],
  "dictionaryDefinitions": [
    "non-object-entry",
    {
      "name": "project-padded ",
      "path": "./tools/dictionaries/systems-and-languages.txt"
    },
    {
      "name": "project-tooling",
      "path": "./tools/dictionaries/tooling-and-ci.txt"
    },
    {
      "name": "project-ghost",
      "path": "./tools/dictionaries/missing.txt"
    }
  ],
  "dictionaries": ["software-terms", "filetypes"],
  "languageSettings": [
    {
      "languageId": "rust",
      "dictionaries": ["!project-tooling", "rust-crates", "rust"]
    },
    {
      "languageId": "css",
      "dictionaries": ["css"]
    }
  ],
  "flagWords": ["grey->gray", "colour->color"],
  "ignorePaths": [".git", "Cargo.lock", ".git"]
}
-- tools/dictionaries/systems-and-languages.txt --
futex
condvar
-- tools/dictionaries/tooling-and-ci.txt --
UpperCase
two words
futex
"#;

#[test]
fn enforces_format_parity_global_attachment_and_symmetric_single_file_isolation() {
  let vfs = RepoVfs::from_utf8_memory(parse_txtar(BAD_CSPELL_ARCHIVE));
  let cfg = TarskiConfig::default();
  let all_diagnostics = check_vfs_raw(&vfs, &cfg).expect("batch vfs check");

  for target in [
    ".cspell.json",
    "tools/dictionaries/systems-and-languages.txt",
    "tools/dictionaries/tooling-and-ci.txt",
  ] {
    let single = check_file(&vfs, &cfg, target).expect("single-file check");
    assert!(
      single.iter().all(|diagnostic| diagnostic.file == target),
      "neighbor diagnostics leaked into check_file({target}): {single:?}"
    );
    let mut expected: Vec<Diagnostic> =
      all_diagnostics.iter().filter(|diagnostic| diagnostic.file == target).cloned().collect();
    expected.sort();
    expected.dedup();
    assert_eq!(single, expected, "check_vfs_raw vs check_file mismatch for `{target}`");
  }

  let mut cspell_only = Vec::new();
  check_cspell_and_dictionaries_file(&vfs, ".cspell.json", &mut cspell_only)
    .expect("cspell single");
  let messages: Vec<&str> = cspell_only.iter().map(|d| d.message.as_str()).collect();
  assert!(messages.iter().any(|m| m.contains("Inline `words` list")));
  assert!(messages.iter().any(|m| m.contains("must be a `{ name, path }` object")));
  assert!(messages.iter().any(|m| m.contains("Invalid dictionary `name` 'project-padded '")));
  assert!(messages.iter().any(|m| m.contains("missing or non-standard path")));
  assert!(messages.iter().any(|m| {
    m.contains("Unregistered dictionary file `tools/dictionaries/systems-and-languages.txt`")
  }));
  assert!(
    messages
      .iter()
      .any(|m| m.contains("must be attached globally in root `.cspell.json` `dictionaries`"))
  );
  assert!(messages.iter().any(|m| {
    m.contains(
      "not scoped or negated ('!project-tooling') inside `languageSettings[0].dictionaries`",
    )
  }));
  assert!(messages.iter().any(|m| m.contains("Unsorted `dictionaryDefinitions` entry")));
  assert!(messages.iter().any(|m| m.contains("Unsorted `languageSettings` entry")));

  let non_adj_dup = cspell_only
    .iter()
    .find(|d| d.rule == "config-sorted" && d.message.contains("in `.cspell.json` `ignorePaths`"))
    .expect("non-adjacent duplicate ignorePaths diagnostic");
  assert!(
    non_adj_dup.edits.is_empty(),
    "non-adjacent duplicate array must remain diagnostic-only without broken sort edits: {non_adj_dup:?}"
  );

  let mut earlier_dict_diags = Vec::new();
  check_cspell_and_dictionaries_file(
    &vfs,
    "tools/dictionaries/systems-and-languages.txt",
    &mut earlier_dict_diags,
  )
  .expect("earlier dict check");
  assert!(
    earlier_dict_diags.iter().any(|d| d.rule == "config-sorted"
      && d.message.contains("also declared in `tools/dictionaries/tooling-and-ci.txt`")),
    "alphabetically earlier dictionary must see cross-dictionary duplicates in check_file: {earlier_dict_diags:?}"
  );

  let mut later_dict_diags = Vec::new();
  check_cspell_and_dictionaries_file(
    &vfs,
    "tools/dictionaries/tooling-and-ci.txt",
    &mut later_dict_diags,
  )
  .expect("tooling dict check");
  assert_eq!(
    later_dict_diags.iter().filter(|d| d.rule == "cspell-dictionary-format").count(),
    2,
    "{later_dict_diags:?}"
  );
  assert!(
    later_dict_diags.iter().any(|d| d.rule == "config-sorted"
      && d.message.contains("also declared in `tools/dictionaries/systems-and-languages.txt`")),
    "{later_dict_diags:?}"
  );
}

#[test]
fn fix_vfs_domains_sorts_cspell_jsonc_string_arrays_including_globs_and_valid_dictionaries() {
  let fixable_archive = r#"
-- .cspell.json --
{
  "version": "0.2",
  "dictionaryDefinitions": [
    {
      "name": "project-systems",
      "path": "./tools/dictionaries/systems-and-languages.txt"
    }
  ],
  "dictionaries": [
    "software-terms",
    // custom global dictionary
    "project-systems",
    "filetypes"
  ],
  "flagWords": ["grey->gray", "colour->color"],
  "ignorePaths": ["uv.lock", "target/*", ".git"],
  "ignoreRegExpList": ["/https?:\\/\\/\\S+/g", "/\\b0x[0-9a-f]+\\b/gi"]
}
-- tools/dictionaries/systems-and-languages.txt --
futex
condvar
condvar
"#;

  let vfs = RepoVfs::from_utf8_memory(parse_txtar(fixable_archive));
  let cfg = TarskiConfig::default();
  let domains = BTreeSet::from([CheckDomain::Topology]);
  let baseline = BTreeMap::new();

  let report = fix_vfs_domains(&vfs, &cfg, &domains, &baseline).expect("fix cspell");
  let cspell_remaining: Vec<_> = report
    .remaining_diagnostics
    .iter()
    .filter(|d| d.rule.starts_with("cspell-") || d.rule == "config-sorted")
    .collect();
  assert!(cspell_remaining.is_empty(), "expected clean convergence: {cspell_remaining:?}");

  let fixed_cspell = report.updated_files.get(".cspell.json").expect("updated .cspell.json");
  assert!(
    fixed_cspell.contains("// custom global dictionary\n    \"project-systems\","),
    "attached JSONC comment must stay with `project-systems`:\n{fixed_cspell}"
  );
  assert!(fixed_cspell.contains("\"flagWords\": [\"colour->color\", \"grey->gray\"]"));
  assert!(fixed_cspell.contains("\"ignorePaths\": [\".git\", \"target/*\", \"uv.lock\"]"));
  assert!(fixed_cspell.contains(
    "\"ignoreRegExpList\": [\"/\\\\b0x[0-9a-f]+\\\\b/gi\", \"/https?:\\\\/\\\\/\\\\S+/g\"]"
  ));

  let fixed_dict = report
    .updated_files
    .get("tools/dictionaries/systems-and-languages.txt")
    .expect("updated dictionary");
  assert_eq!(fixed_dict, "condvar\nfutex\n");
}
