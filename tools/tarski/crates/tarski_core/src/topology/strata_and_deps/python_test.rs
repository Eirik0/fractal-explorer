use super::PythonStratumIndex;
use crate::config::{Stratum, TargetSpec};
use crate::diagnostics::RepoPath;

#[test]
fn rejects_s0_to_s2_python_imports_while_allowing_intra_s0_and_s2_to_s0() {
  let targets = vec![
    TargetSpec {
      id: "ci-tools".to_owned(),
      paths: vec!["tools/ci/**".to_owned()],
      stratum: Stratum::S0,
      ..TargetSpec::default()
    },
    TargetSpec {
      id: "governance".to_owned(),
      paths: vec![".agents/**".to_owned(), "playbooks/**".to_owned()],
      stratum: Stratum::S2,
      ..TargetSpec::default()
    },
  ];
  let files: Vec<RepoPath> = [
    "tools/ci/__init__.py",
    "tools/ci/helper.py",
    "tools/ci/runner.py",
    ".agents/skills/review-loop/scripts/review_loop/__init__.py",
    ".agents/skills/review-loop/scripts/review_loop/arbiter/__init__.py",
    ".agents/skills/review-loop/scripts/review_loop/digest.py",
    ".agents/skills/git-workflow/scripts/git_guard.py",
    "playbooks/audit.py",
  ]
  .into_iter()
  .map(RepoPath::new)
  .collect();
  let index = PythonStratumIndex::new(&files, &targets);

  let bad_s0 = "\
import git_guard
from review_loop.digest import build_structural_digest
import audit
from tools.ci import helper
";
  let runner_path = RepoPath::new("tools/ci/runner.py");
  let mut diagnostics = Vec::new();
  index.check_file(&runner_path, Stratum::S0, bad_s0, &mut diagnostics);
  assert_eq!(diagnostics.len(), 3, "{diagnostics:?}");
  assert!(diagnostics.iter().all(|d| d.rule == "stratum-isolation" && d.span.is_some()));

  let clean_s0 = "\
import pathlib
from typing import git_guard
from tools.ci import arbiter, helper
import arbiter
";
  let mut clean_diagnostics = Vec::new();
  index.check_file(&runner_path, Stratum::S0, clean_s0, &mut clean_diagnostics);
  assert_eq!(clean_diagnostics, Vec::new(), "{clean_diagnostics:?}");
}
