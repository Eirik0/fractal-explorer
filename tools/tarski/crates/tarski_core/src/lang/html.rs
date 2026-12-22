//! Zero-dependency strict-HTML analyzer wired into both `check_vfs_raw` and `check_file`.

mod parser;
mod rules;

use self::parser::parse_html;
use self::rules::analyze_html;
use crate::diagnostics::{Diagnostic, RepoPath};

/// Run strict-HTML parsing and rule verification against `content`.
pub(super) fn check_html_hygiene(rel: &RepoPath, content: &str, diags: &mut Vec<Diagnostic>) {
  let doc = parse_html(content);
  analyze_html(rel, content, &doc, diags);
}

#[cfg(test)]
#[path = "html_test.rs"]
mod tests;
