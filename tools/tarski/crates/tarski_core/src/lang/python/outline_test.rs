use ruff_python_ast::PySourceType;

use super::check_python_module_and_classes;
use crate::diagnostics::{Diagnostic, RepoPath};

fn run_outline(src: &str) -> Vec<Diagnostic> {
  let parsed = ruff_python_parser::parse_unchecked_source(src, PySourceType::Python);
  assert!(parsed.has_no_syntax_errors(), "{:?}", parsed.errors());
  let mut diags = Vec::new();
  check_python_module_and_classes(
    &RepoPath::new("tools/sample.py"),
    src,
    &parsed.syntax().body,
    &mut diags,
  );
  diags
}

#[test]
fn accepts_tdz_defaults_dataclasses_protocols_type_checking_and_mutual_recursion() {
  let valid = "\
\"\"\"Module docstring.\"\"\"

from dataclasses import dataclass
from typing import TYPE_CHECKING, Protocol

if TYPE_CHECKING:
  import pathlib

@dataclass(frozen=True)
class _Options:
  limit: int

class _Port(Protocol):
  def poll(self) -> int: ...

def _default_seed() -> int:
  return _seed_leaf()

def _seed_leaf() -> int:
  return 7

def run(seed: int = _default_seed()) -> int:
  return _alpha(seed)

def _alpha(n: int) -> int:
  return 0 if n <= 0 else _beta(n - 1)

def _beta(n: int) -> int:
  return _alpha(n - 1)

if __name__ == \"__main__\":
  run()
";
  let diags = run_outline(valid);
  assert!(diags.is_empty(), "{diags:?}");
}

#[test]
fn flags_module_and_class_public_first_import_band_tail_main_and_stepdown_with_spans() {
  let bad_mod = "\
def _helper() -> int:
  return 1

if __name__ == \"__main__\":
  _helper()

import sys

def leaf_pub() -> int:
  return _helper()

def entry_pub() -> int:
  return leaf_pub() + len(sys.argv)
";
  let mod_diags = run_outline(bad_mod);
  assert!(mod_diags.iter().all(|d| d.span.is_some()), "{mod_diags:?}");
  let mod_rules: Vec<&str> = mod_diags.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(
    mod_rules,
    vec![
      "py-tail-main",
      "py-import-band",
      "py-public-first",
      "py-public-first",
      "py-call-stepdown",
    ]
  );

  let bad_cls = "\
class Worker:
  def _leaf(self) -> int:
    return 1

  def _root(self) -> int:
    return self._leaf()

  def start(self) -> int:
    return self._root()
";
  let cls_diags = run_outline(bad_cls);
  assert!(cls_diags.iter().all(|d| d.span.is_some()), "{cls_diags:?}");
  let cls_rules: Vec<&str> = cls_diags.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(cls_rules, vec!["py-public-first", "py-call-stepdown"]);
}

#[test]
fn enforces_py_constructor_first_and_classmethod_stepdown() {
  let valid_cls = "\
class Snapshot:
  def __new__(cls) -> 'Snapshot':
    return super().__new__(cls)

  def __init__(self) -> None:
    self.value = 1

  @classmethod
  def from_json(cls, raw: str) -> 'Snapshot':
    return cls.from_mapping({'v': raw})

  @classmethod
  def from_mapping(cls, data: dict[str, str]) -> 'Snapshot':
    _ = data
    return cls()

  def to_dict(self) -> dict[str, int]:
    return {'v': self._normalize()}

  def _normalize(self) -> int:
    return self.value
";
  assert_eq!(run_outline(valid_cls), Vec::new());

  let bad_cls = "\
class BadSnapshot:
  def to_dict(self) -> dict[str, int]:
    return {}

  @classmethod
  def from_leaf(cls) -> 'BadSnapshot':
    return cls()

  @classmethod
  def from_root(cls) -> 'BadSnapshot':
    return cls.from_leaf()

  def __init__(self) -> None:
    self.x = 1
";
  let bad_diags = run_outline(bad_cls);
  assert!(bad_diags.iter().all(|d| d.span.is_some()), "{bad_diags:?}");
  let bad_rules: Vec<&str> = bad_diags.iter().map(|d| d.rule.as_str()).collect();
  assert_eq!(
    bad_rules,
    vec![
      "py-constructor-first",
      "py-constructor-first",
      "py-constructor-first",
      "py-call-stepdown",
    ]
  );
}
