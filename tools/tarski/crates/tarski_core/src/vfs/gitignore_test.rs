use proptest::prelude::*;

use super::GitignoreMatcher;

fn matcher_from_root(rules: &str) -> GitignoreMatcher {
  let mut matcher = GitignoreMatcher::new();
  matcher.push_gitignore_str("", rules);
  matcher
}

#[test]
fn matches_wildcards_comments_escapes_and_trailing_spaces() {
  let matcher = matcher_from_root(
    "\
# comment line

*.vsix
prefix_*
temp?.log
\\#hash.txt
\\!bang.txt
spaced\\   
trimmed   
foo\\*bar
\\\\
dangling\\\\
broken\\
foo\\/bar
foo\\\\/bar
dir\\/
",
  );
  assert!(matcher.is_path_ignored("tarski.vsix", false));
  assert!(matcher.is_path_ignored("tools/vscode-tarski/tarski.vsix", false));
  assert!(!matcher.is_path_ignored("tarski.vsix.backup", false));
  assert!(matcher.is_path_ignored("prefix_", false));
  assert!(matcher.is_path_ignored("prefix_123", false));
  assert!(matcher.is_path_ignored("temp1.log", false));
  assert!(!matcher.is_path_ignored("temp12.log", false));
  assert!(matcher.is_path_ignored("#hash.txt", false));
  assert!(matcher.is_path_ignored("!bang.txt", false));
  assert!(!matcher.is_path_ignored("# comment line", false));
  assert!(!matcher.is_path_ignored("comment line", false));
  assert!(matcher.is_path_ignored("spaced ", false));
  assert!(!matcher.is_path_ignored("spaced", false));
  assert!(matcher.is_path_ignored("trimmed", false));
  assert!(!matcher.is_path_ignored("trimmed   ", false));
  assert!(matcher.is_path_ignored("foo*bar", false));
  assert!(!matcher.is_path_ignored("foo_bar", false));
  assert!(matcher.is_path_ignored("\\", false));
  assert!(matcher.is_path_ignored("dangling\\", false));
  assert!(!matcher.is_path_ignored("broken\\", false));
  assert!(!matcher.is_path_ignored("broken", false));
  assert!(matcher.is_path_ignored("foo/bar", false));
  assert!(!matcher.is_path_ignored("sub/foo/bar", false));
  assert!(matcher.is_path_ignored("foo\\/bar", false));
  assert!(!matcher.is_path_ignored("dir", true));
  assert!(!matcher.is_path_ignored("dir/file.txt", false));
  assert_eq!(matcher_from_root("\\\nbroken\\\n").rule_count(), 0);

  let bom = String::from_utf8_lossy(&[0xEF, 0xBB, 0xBF]);
  let bom_rule = matcher_from_root(&format!("{bom}generated/\n"));
  assert!(bom_rule.is_path_ignored("generated/out.rs", false));
  let bom_comment = matcher_from_root(&format!("{bom}# bom comment\n*.tmp\n"));
  assert!(!bom_comment.is_path_ignored("# bom comment", false));
  assert!(bom_comment.is_path_ignored("scratch.tmp", false));
}

#[test]
fn supports_bracket_expressions_ranges_negation_and_git_unclosed_brackets() {
  let matcher = matcher_from_root(
    "\
file_[abc].txt
range_[a-z].txt
negated_bang_[!a-z].txt
negated_caret_[^0-9].txt
close_first_[]a].txt
negated_close_[!]a].txt
dash_edges_[-a][a-].txt
reverse_range_[z-a].txt
unclosed_[abc.txt
unclosed_bang_[!.txt
unclosed_empty_[].txt
unclosed_slash_[\\
unclosed_item_slash_[a\\
non_posix_[a:digit:]].txt
literal_open_[[a].txt
negated_utf8_[!a][!a].txt
escaped_bracket_\\[a].txt
escaped_close_[Z-\\]].txt
escaped_single_[a\\]].txt
",
  );
  assert!(matcher.is_path_ignored("file_a.txt", false));
  assert!(matcher.is_path_ignored("file_c.txt", false));
  assert!(!matcher.is_path_ignored("file_d.txt", false));

  assert!(matcher.is_path_ignored("range_m.txt", false));
  assert!(!matcher.is_path_ignored("range_M.txt", false));

  assert!(matcher.is_path_ignored("negated_bang_5.txt", false));
  assert!(!matcher.is_path_ignored("negated_bang_k.txt", false));
  assert!(matcher.is_path_ignored("negated_caret_x.txt", false));
  assert!(!matcher.is_path_ignored("negated_caret_7.txt", false));

  assert!(matcher.is_path_ignored("close_first_].txt", false));
  assert!(matcher.is_path_ignored("close_first_a.txt", false));
  assert!(!matcher.is_path_ignored("close_first_b.txt", false));
  assert!(matcher.is_path_ignored("negated_close_b.txt", false));
  assert!(!matcher.is_path_ignored("negated_close_].txt", false));
  assert!(!matcher.is_path_ignored("negated_close_a.txt", false));

  assert!(matcher.is_path_ignored("dash_edges_--.txt", false));
  assert!(matcher.is_path_ignored("dash_edges_aa.txt", false));
  assert!(!matcher.is_path_ignored("dash_edges_bb.txt", false));

  assert!(!matcher.is_path_ignored("reverse_range_m.txt", false));
  assert!(!matcher.is_path_ignored("unclosed_[abc.txt", false));
  assert!(!matcher.is_path_ignored("unclosed_a.txt", false));
  assert!(!matcher.is_path_ignored("unclosed_bang_[!.txt", false));
  assert!(!matcher.is_path_ignored("unclosed_empty_[].txt", false));
  assert!(!matcher.is_path_ignored("unclosed_slash_[\\", false));
  assert!(!matcher.is_path_ignored("unclosed_item_slash_[a\\", false));
  assert_eq!(matcher_from_root("unclosed_[\ndir/unclosed_[\n").rule_count(), 0);
  assert!(matcher.is_path_ignored("non_posix_a].txt", false));
  assert!(!matcher.is_path_ignored("non_posix_7.txt", false));
  assert!(matcher.is_path_ignored("literal_open_[.txt", false));
  assert!(matcher.is_path_ignored("literal_open_a.txt", false));
  assert!(matcher.is_path_ignored("negated_utf8_\u{00e9}.txt", false));
  assert!(matcher.is_path_ignored("escaped_bracket_[a].txt", false));
  assert!(!matcher.is_path_ignored("escaped_bracket_a.txt", false));
  assert!(matcher.is_path_ignored("escaped_close_].txt", false));
  assert!(matcher.is_path_ignored("escaped_close_[.txt", false));
  assert!(!matcher.is_path_ignored("escaped_close_a.txt", false));
  assert!(matcher.is_path_ignored("escaped_single_].txt", false));
  assert!(matcher.is_path_ignored("escaped_single_a.txt", false));
  assert!(!matcher.is_path_ignored("escaped_single_b.txt", false));
}

#[test]
fn rejects_invalid_posix_classes_and_preserves_slashes_inside_brackets() {
  let matcher = matcher_from_root(
    "\
invalid_posix_[[:bogus:]].txt
unclosed_posix_[[:digit:].txt
slash_in_bracket_a[b/c]d
dir/slash_in_bracket_[[:digit:]/]x
dir/close_slash_[]/b]x
dir/neg_close_slash_[!]/b]x
dir/esc_close_slash_[a\\]/b]x
",
  );
  assert!(!matcher.is_path_ignored("invalid_posix_b].txt", false));
  assert!(!matcher.is_path_ignored("invalid_posix_:].txt", false));
  assert!(!matcher.is_path_ignored("unclosed_posix_5.txt", false));
  assert!(!matcher.is_path_ignored("unclosed_posix_d.txt", false));
  assert!(matcher.is_path_ignored("slash_in_bracket_abd", false));
  assert!(matcher.is_path_ignored("slash_in_bracket_acd", false));
  assert!(!matcher.is_path_ignored("sub/slash_in_bracket_abd", false));
  assert!(matcher.is_path_ignored("dir/slash_in_bracket_7x", false));
  assert!(!matcher.is_path_ignored("dir/slash_in_bracket_ax", false));
  assert!(matcher.is_path_ignored("dir/close_slash_]x", false));
  assert!(matcher.is_path_ignored("dir/close_slash_bx", false));
  assert!(matcher.is_path_ignored("dir/neg_close_slash_zx", false));
  assert!(!matcher.is_path_ignored("dir/neg_close_slash_]x", false));
  assert!(!matcher.is_path_ignored("dir/neg_close_slash_bx", false));
  assert!(matcher.is_path_ignored("dir/esc_close_slash_]x", false));
  assert!(matcher.is_path_ignored("dir/esc_close_slash_ax", false));
  assert!(!matcher.is_path_ignored("dir/esc_close_slash_zx", false));
}

#[test]
fn supports_all_13_ascii_posix_character_classes() {
  let class_cases: &[(&str, &str, &str)] = &[
    ("alnum", "a", "-"),
    ("alpha", "Z", "9"),
    ("ascii", "~", "\u{00e9}"),
    ("blank", "\t", "\n"),
    ("cntrl", "\x07", "A"),
    ("digit", "7", "a"),
    ("graph", "!", " "),
    ("lower", "q", "Q"),
    ("print", " ", "\x07"),
    ("punct", ".", "a"),
    ("space", "\x0b", "a"),
    ("upper", "Q", "q"),
    ("xdigit", "F", "G"),
  ];
  for &(class_name, matching, non_matching) in class_cases {
    let class_matcher = matcher_from_root(&format!("sample_[[:{class_name}:]].txt\n"));
    assert!(
      class_matcher.is_path_ignored(&format!("sample_{matching}.txt"), false),
      "expected [[:{class_name}:]] to match {matching:?}"
    );
    assert!(
      !class_matcher.is_path_ignored(&format!("sample_{non_matching}.txt"), false),
      "expected [[:{class_name}:]] not to match {non_matching:?}"
    );
  }
}

#[test]
fn enforces_anchored_double_star_directory_only_and_negation_parent_rules() {
  let matcher = matcher_from_root(
    "\
/root_only.log
dir/anchored.txt
docs/**/draft.md
**/generated.rs
logs/**
build/
!build/keep.txt
dist/*
!dist/keep.txt
*.tmp
!important.tmp
",
  );
  assert!(matcher.is_path_ignored("root_only.log", false));
  assert!(!matcher.is_path_ignored("sub/root_only.log", false));

  assert!(matcher.is_path_ignored("dir/anchored.txt", false));
  assert!(!matcher.is_path_ignored("outer/dir/anchored.txt", false));

  assert!(matcher.is_path_ignored("docs/draft.md", false));
  assert!(matcher.is_path_ignored("docs/a/b/draft.md", false));
  assert!(!matcher.is_path_ignored("docs/my_draft.md", false));
  assert!(!matcher.is_path_ignored("other/draft.md", false));

  assert!(matcher.is_path_ignored("generated.rs", false));
  assert!(matcher.is_path_ignored("a/b/generated.rs", false));

  assert!(!matcher.is_path_ignored("logs", true));
  assert!(matcher.is_path_ignored("logs/app.txt", false));
  assert!(matcher.is_path_ignored("logs/nested/app.txt", false));

  assert!(!matcher.is_path_ignored("build", false));
  assert!(matcher.is_path_ignored("build", true));
  assert!(matcher.is_path_ignored("sub/build", true));
  assert!(
    matcher.is_path_ignored("build/keep.txt", false),
    "negated file inside an ignored parent directory must stay ignored"
  );

  assert!(!matcher.is_path_ignored("dist", true));
  assert!(matcher.is_path_ignored("dist/drop.txt", false));
  assert!(
    !matcher.is_path_ignored("dist/keep.txt", false),
    "negated file inside a non-ignored parent directory must be un-ignored"
  );

  assert!(matcher.is_path_ignored("sub/drop.tmp", false));
  assert!(!matcher.is_path_ignored("sub/important.tmp", false));
}

#[test]
fn scopes_nested_gitignore_files_and_always_prunes_git_and_walk_dirs() {
  let mut matcher = GitignoreMatcher::new();
  matcher.push_gitignore_str("", "*.log\n");
  matcher.push_gitignore_str("packages/app", "!keep.log\n/local.txt\n");

  assert!(matcher.is_path_ignored("root.log", false));
  assert!(matcher.is_path_ignored("packages/other/keep.log", false));
  assert!(!matcher.is_path_ignored("packages/app/keep.log", false));
  assert!(!matcher.is_path_ignored("packages/app/sub/keep.log", false));
  assert!(matcher.is_path_ignored("packages/app/local.txt", false));
  assert!(!matcher.is_path_ignored("packages/app/sub/local.txt", false));
  assert!(!matcher.is_path_ignored("packages/app_extra/local.txt", false));

  let empty = GitignoreMatcher::new();
  assert!(empty.is_path_ignored(".git", false));
  assert!(empty.is_path_ignored(".git/HEAD", false));
  assert!(empty.is_path_ignored(".venv/Lib/site-packages/basedpyright/package.json", false));
  assert!(empty.is_path_ignored("node_modules/pkg/index.js", false));
  assert!(empty.is_path_ignored("tools/tarski/target/debug/tarski", false));
  assert!(empty.is_entry_ignored(".git", true));
  assert!(empty.is_entry_ignored("target", true));
  assert!(!empty.is_entry_ignored("target_dag.rs", false));
  assert!(!empty.is_path_ignored("src/target_dag.rs", false));

  let saved = matcher.rule_count();
  assert_eq!(saved, 3);
  matcher.push_gitignore_str("packages/app/sub", "*.tmp\n");
  assert_eq!(matcher.rule_count(), 4);
  assert!(matcher.is_path_ignored("packages/app/sub/a.tmp", false));
  matcher.truncate(saved);
  assert_eq!(matcher.rule_count(), saved);
  assert!(!matcher.is_path_ignored("packages/app/sub/a.tmp", false));
}

fn rule_line_strategy() -> impl Strategy<Value = String> {
  prop_oneof![
    "[a-z0-9_.*?!\\[\\]\\-^/\\\\ ]{0,24}",
    Just("*.log".to_owned()),
    Just("!keep.log".to_owned()),
    Just("build/".to_owned()),
    Just("!build/keep.txt".to_owned()),
    Just("dist/*".to_owned()),
    Just("!dist/keep.txt".to_owned()),
    Just("docs/**/draft.md".to_owned()),
    Just("logs/**".to_owned()),
    Just("logs/**/".to_owned()),
    Just("logs/**/**".to_owned()),
    Just("**/**".to_owned()),
    Just("/root_[a-z][[:digit:]].txt".to_owned()),
    Just("neg_[!a-z]?.tmp".to_owned()),
    Just("a[b/c]d".to_owned()),
    Just("x[[:bogus:]]y".to_owned()),
    Just("unclosed_[abc.txt".to_owned()),
  ]
}

fn canonical_path_strategy() -> impl Strategy<Value = String> {
  proptest::collection::vec("[a-z0-9._-]{1,8}", 1..=4).prop_map(|segments| segments.join("/"))
}

proptest! {
  #![proptest_config(ProptestConfig::with_cases(64))]

  #[test]
  fn prop_arbitrary_rules_and_paths_never_panic_and_always_prune_walk_dirs(
    with_bom in any::<bool>(),
    raw_rules in "[\x00-\x7f\u{00e9}]{0,128}",
    raw_path in "[a-zA-Z0-9._/\\-\\?\\*\\[\\]\u{00e9}]{0,64}",
    is_dir in any::<bool>(),
  ) {
    let rules = if with_bom {
      let bom = String::from_utf8_lossy(&[0xEF, 0xBB, 0xBF]);
      format!("{bom}{raw_rules}")
    } else {
      raw_rules
    };
    let mut matcher = GitignoreMatcher::new();
    matcher.push_gitignore_str("", &rules);
    let path_ignored = matcher.is_path_ignored(&raw_path, is_dir);
    let entry_ignored = matcher.is_entry_ignored(&raw_path, is_dir);
    prop_assert!(!entry_ignored || path_ignored);
    prop_assert!(matcher.is_path_ignored(".git/HEAD", false));
    prop_assert!(matcher.is_path_ignored(".venv/pkg/mod.py", false));
  }

  #[test]
  fn prop_path_ignore_matches_top_down_entry_walk(
    root_lines in proptest::collection::vec(rule_line_strategy(), 0..=8),
    nested_lines in proptest::collection::vec(rule_line_strategy(), 0..=4),
    path in canonical_path_strategy(),
    is_dir in any::<bool>(),
  ) {
    let mut matcher = GitignoreMatcher::new();
    matcher.push_gitignore_str("", &root_lines.join("\n"));
    let first_segment = path.split('/').next().unwrap_or("");
    if path.contains('/') {
      matcher.push_gitignore_str(first_segment, &nested_lines.join("\n"));
    }

    let mut top_down_ignored = false;
    for (slash_index, byte) in path.bytes().enumerate() {
      if byte == b'/' && matcher.is_entry_ignored(&path[..slash_index], true) {
        top_down_ignored = true;
        break;
      }
    }
    if !top_down_ignored {
      top_down_ignored = matcher.is_entry_ignored(&path, is_dir);
    }

    prop_assert_eq!(matcher.is_path_ignored(&path, is_dir), top_down_ignored);
  }

  #[test]
  fn prop_nested_rule_push_and_truncate_restores_exact_matcher_state(
    root_lines in proptest::collection::vec(rule_line_strategy(), 0..=6),
    nested_lines in proptest::collection::vec(rule_line_strategy(), 1..=6),
    probe_path in canonical_path_strategy(),
    is_dir in any::<bool>(),
  ) {
    let mut matcher = GitignoreMatcher::new();
    matcher.push_gitignore_str("", &root_lines.join("\n"));
    let baseline_count = matcher.rule_count();
    let baseline_ignored = matcher.is_path_ignored(&probe_path, is_dir);

    matcher.push_gitignore_str("nested_scope", &nested_lines.join("\n"));
    prop_assert!(matcher.rule_count() >= baseline_count);
    matcher.truncate(baseline_count);

    prop_assert_eq!(matcher.rule_count(), baseline_count);
    prop_assert_eq!(matcher.is_path_ignored(&probe_path, is_dir), baseline_ignored);
  }

  #[test]
  fn prop_repeated_double_stars_and_ignored_parents_preserve_git_invariants(
    prefix in "[a-z0-9_]{1,6}",
    leaf in "[a-z0-9_]{1,6}",
    child in "[a-z0-9_]{1,6}",
    probe in canonical_path_strategy(),
    is_dir in any::<bool>(),
  ) {
    let single_mid = matcher_from_root(&format!("{prefix}/**/{leaf}\n"));
    let repeated_mid = matcher_from_root(&format!("{prefix}/**/**/{leaf}\n"));
    prop_assert_eq!(
      single_mid.is_path_ignored(&probe, is_dir),
      repeated_mid.is_path_ignored(&probe, is_dir)
    );

    let single_tail = matcher_from_root(&format!("{prefix}/**\n"));
    let repeated_tail = matcher_from_root(&format!("{prefix}/**/**\n"));
    prop_assert_eq!(
      single_tail.is_path_ignored(&probe, is_dir),
      repeated_tail.is_path_ignored(&probe, is_dir)
    );
    let child_path = format!("{prefix}/{child}");
    prop_assert!(!single_tail.is_path_ignored(&prefix, true));
    prop_assert!(single_tail.is_path_ignored(&child_path, false));

    let dir_ignored = matcher_from_root(&format!("{prefix}/\n!{prefix}/{child}\n"));
    prop_assert!(dir_ignored.is_path_ignored(&prefix, true));
    prop_assert!(dir_ignored.is_path_ignored(&child_path, is_dir));
  }
}
