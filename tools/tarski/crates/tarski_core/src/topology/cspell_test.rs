use std::collections::{BTreeMap, BTreeSet};

use super::{check_cspell_and_dictionaries, check_cspell_and_dictionaries_file};
use crate::config::TarskiConfig;
use crate::diagnostics::{Diagnostic, RepoPath, TarskiError, apply_text_edits};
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
fn accepts_valid_global_cspell_config_and_lowercase_sorted_dictionaries() {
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
  let config = TarskiConfig::default();
  let all_diagnostics = check_vfs_raw(&vfs, &config).expect("batch vfs check");

  for target in [
    ".cspell.json",
    "tools/dictionaries/systems-and-languages.txt",
    "tools/dictionaries/tooling-and-ci.txt",
  ] {
    let target_path = RepoPath::new(target);
    let single = check_file(&vfs, &config, &target_path).expect("single-file check");
    assert!(
      single.iter().all(|diagnostic| diagnostic.file == target_path),
      "neighbor diagnostics leaked into check_file({target}): {single:?}"
    );
    let mut expected: Vec<Diagnostic> =
      all_diagnostics.iter().filter(|diagnostic| diagnostic.file == target_path).cloned().collect();
    expected.sort();
    expected.dedup();
    assert_eq!(single, expected, "check_vfs_raw vs check_file mismatch for `{target}`");
  }

  let mut cspell_only = Vec::new();
  check_cspell_and_dictionaries_file(&vfs, &RepoPath::new(".cspell.json"), &mut cspell_only)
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

  let non_adjacent_duplicate = cspell_only
    .iter()
    .find(|d| d.rule == "config-sorted" && d.message.contains("in `.cspell.json` `ignorePaths`"))
    .expect("non-adjacent duplicate ignorePaths diagnostic");
  assert!(
    non_adjacent_duplicate.edits.is_empty(),
    "non-adjacent duplicate array must remain diagnostic-only without broken sort edits: {non_adjacent_duplicate:?}"
  );

  let mut earlier_dictionary_diagnostics = Vec::new();
  let systems_path = RepoPath::new("tools/dictionaries/systems-and-languages.txt");
  check_cspell_and_dictionaries_file(&vfs, &systems_path, &mut earlier_dictionary_diagnostics)
    .expect("earlier dictionary check");
  assert!(
    earlier_dictionary_diagnostics.iter().any(|d| d.rule == "config-sorted"
      && d.message.contains("also declared in `tools/dictionaries/tooling-and-ci.txt`")),
    "alphabetically earlier dictionary must see cross-dictionary duplicates in check_file: {earlier_dictionary_diagnostics:?}"
  );

  let mut later_dictionary_diagnostics = Vec::new();
  let tooling_path = RepoPath::new("tools/dictionaries/tooling-and-ci.txt");
  check_cspell_and_dictionaries_file(&vfs, &tooling_path, &mut later_dictionary_diagnostics)
    .expect("tooling dictionary check");
  assert_eq!(
    later_dictionary_diagnostics.iter().filter(|d| d.rule == "cspell-dictionary-format").count(),
    2,
    "{later_dictionary_diagnostics:?}"
  );
  assert!(
    later_dictionary_diagnostics.iter().any(|d| d.rule == "config-sorted"
      && d.message.contains("also declared in `tools/dictionaries/systems-and-languages.txt`")),
    "{later_dictionary_diagnostics:?}"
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
  let config = TarskiConfig::default();
  let domains = BTreeSet::from([CheckDomain::Topology]);
  let waivers = BTreeMap::new();

  let report = fix_vfs_domains(&vfs, &config, &domains, &waivers).expect("fix cspell");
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

  let fixed_dictionary = report
    .updated_files
    .get("tools/dictionaries/systems-and-languages.txt")
    .expect("updated dictionary");
  assert_eq!(fixed_dictionary, "condvar\nfutex\n");
}

#[test]
fn sorts_validated_dictionaries_preserving_crlf_and_lf_line_endings() {
  let dictionary_path = "tools/dictionaries/tooling-and-ci.txt";
  let dictionary_crlf = "zebra\r\nalpha\r\nalpha\r\n";
  let crlf_vfs = RepoVfs::from_utf8_memory([(dictionary_path, dictionary_crlf)]);
  let mut diagnostics = Vec::new();
  check_cspell_and_dictionaries(&crlf_vfs, &mut diagnostics).expect("crlf dictionary check");
  assert!(
    !diagnostics.is_empty() && !diagnostics[0].edits.is_empty(),
    "expected sort edits: {diagnostics:?}"
  );
  let fixed = apply_text_edits(dictionary_crlf, &diagnostics[0].edits).unwrap();
  assert_eq!(fixed, "alpha\r\nzebra\r\n");

  let lf_vfs = RepoVfs::from_utf8_memory([(dictionary_path, "alpha\nzebra\n")]);
  let mut lf_diagnostics = Vec::new();
  check_cspell_and_dictionaries(&lf_vfs, &mut lf_diagnostics).expect("sorted lf dictionary check");
  assert!(lf_diagnostics.is_empty(), "expected zero diagnostics: {lf_diagnostics:?}");
}

#[test]
fn rejects_os_breaking_paths_root_negations_and_non_object_cspell_roots() {
  let broken_paths_archive = r#"
-- .cspell.json --
{
  "version": "0.2",
  "dictionaryDefinitions": [
    {
      "name": "project-abs",
      "path": "/tools/dictionaries/systems-and-languages.txt"
    },
    {
      "name": "project-win",
      "path": "./tools\\dictionaries\\tooling-and-ci.txt"
    }
  ],
  "dictionaries": ["!project-abs", "project-abs", "project-win"]
}
-- tools/dictionaries/systems-and-languages.txt --
futex
-- tools/dictionaries/tooling-and-ci.txt --
tombi
"#;

  let vfs = RepoVfs::from_utf8_memory(parse_txtar(broken_paths_archive));
  let mut diagnostics = Vec::new();
  check_cspell_and_dictionaries(&vfs, &mut diagnostics).expect("valid jsonc syntax");
  let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
  assert!(messages.iter().any(|m| m.contains("project-abs") && m.contains("non-standard path")));
  assert!(messages.iter().any(|m| m.contains("project-win") && m.contains("non-standard path")));
  assert!(
    messages
      .iter()
      .any(|m| m
        .contains("Unregistered dictionary file `tools/dictionaries/systems-and-languages.txt`")),
    "leading-slash path must not satisfy registration parity: {messages:?}"
  );
  assert!(
    messages
      .iter()
      .any(|m| m.contains("Unregistered dictionary file `tools/dictionaries/tooling-and-ci.txt`")),
    "backslash path must not satisfy registration parity: {messages:?}"
  );
  assert!(
    messages.iter().any(|m| m.contains("not negated ('!project-abs')")),
    "root-level negated custom dictionary must be rejected: {messages:?}"
  );

  for invalid_root in ["[]\n", "null\n", "{}\nextra\n"] {
    let bad_vfs = RepoVfs::from_utf8_memory([(".cspell.json", invalid_root)]);
    let mut bad_diagnostics = Vec::new();
    let error = check_cspell_and_dictionaries(&bad_vfs, &mut bad_diagnostics)
      .expect_err("non-object or trailing-statement .cspell.json must fail parse");
    assert!(
      matches!(error, TarskiError::Parse { .. }),
      "expected TarskiError::Parse, got {error:?}"
    );
  }

  let trailing_comment_vfs = RepoVfs::from_utf8_memory([(".cspell.json", "{} // trailing")]);
  let mut ok_diagnostics = Vec::new();
  check_cspell_and_dictionaries(&trailing_comment_vfs, &mut ok_diagnostics)
    .expect("trailing comment on single root object must parse cleanly");
}

#[test]
fn detects_duplicate_jsonc_keys_and_checks_last_key_wins_in_batch_and_check_file() {
  let raw_cspell = r##"{
  "version": "0.2",
  "minWordLength": 3,
  "ignoreRegExpList": ["#[0-9a-fA-F]{3,8}\\b", "0x[0-9a-fA-F_]+"],
  "minWordLength": 3,
  "ignoreRegExpList": ["0x[0-9a-fA-F_]+", "#[0-9a-fA-F]{3,8}\\b"]
}
"##;
  let vfs = RepoVfs::from_utf8_memory([(".cspell.json", raw_cspell)]);
  let cspell_path = RepoPath::new(".cspell.json");
  let mut batch_diagnostics = Vec::new();
  check_cspell_and_dictionaries(&vfs, &mut batch_diagnostics).expect("batch cspell");
  let mut file_diagnostics = Vec::new();
  check_cspell_and_dictionaries_file(&vfs, &cspell_path, &mut file_diagnostics)
    .expect("file cspell");

  assert_eq!(file_diagnostics, batch_diagnostics);
  let duplicate_keys: Vec<&str> = batch_diagnostics
    .iter()
    .filter(|d| d.rule == "config-sorted" && d.message.contains("Duplicate JSONC key"))
    .map(|d| {
      let span = d.span.expect("duplicate key span");
      &raw_cspell[span.start()..span.end()]
    })
    .collect();
  assert_eq!(duplicate_keys, vec!["\"minWordLength\"", "\"ignoreRegExpList\""]);
  assert!(
    batch_diagnostics
      .iter()
      .any(|d| d.rule == "config-sorted" && d.message.contains("Unsorted entry")),
    "last-key-wins must still catch unsorted trailing ignoreRegExpList: {batch_diagnostics:?}"
  );
}
