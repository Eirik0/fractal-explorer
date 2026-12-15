"""Unit tests for tools.py_repo_lint.outline Public-First and Call-DAG Stepdown checks."""

import ast

from tools.py_repo_lint.outline import (
  check_class_outline,
  check_module_outline,
  check_signature_and_body_guards,
  has_executable_python_ast,
)


def test_outline_accepts_tdz_defaults_mutual_recursion_and_distinguishes_protocol_stubs() -> None:
  valid = ast.parse(
    "from typing import Protocol\n\n"
    "class _Port(Protocol):\n"
    "  def poll(self) -> int: ...\n\n"
    "def _default_seed() -> int:\n"
    "  return _seed_leaf()\n\n"
    "def _seed_leaf() -> int:\n"
    "  return 7\n\n"
    "def run(seed: int = _default_seed()) -> int:\n"
    "  return _alpha(seed)\n\n"
    "def _alpha(n: int) -> int:\n"
    "  return 0 if n <= 0 else _beta(n - 1)\n\n"
    "def _beta(n: int) -> int:\n"
    "  return _alpha(n - 1)\n\n"
    'if __name__ == "__main__":\n'
    "  run()\n"
  )
  assert check_module_outline(valid) == ()
  assert not has_executable_python_ast(
    "from typing import Protocol\n\nclass Port(Protocol):\n  def run(self) -> None: ...\n"
  )
  assert has_executable_python_ast("def run() -> int:\n  return 1\n")


def test_outline_flags_module_and_class_public_first_and_stepdown_violations() -> None:
  bad_mod = ast.parse(
    "def _helper() -> int:\n"
    "  return 1\n\n"
    'if __name__ == "__main__":\n'
    "  _helper()\n\n"
    "import sys\n\n"
    "def leaf_pub() -> int:\n"
    "  return _helper()\n\n"
    "def entry_pub() -> int:\n"
    "  return leaf_pub() + len(sys.argv)\n"
  )
  mod_rules = [rule for _, rule, _ in check_module_outline(bad_mod)]
  assert mod_rules == [
    "py-tail-main",
    "py-import-band",
    "py-public-first",
    "py-public-first",
    "py-call-stepdown",
  ]

  cls_tree = ast.parse(
    "class Worker:\n"
    "  def _leaf(self) -> int:\n"
    "    return 1\n\n"
    "  def _root(self) -> int:\n"
    "    return self._leaf()\n\n"
    "  def start(self) -> int:\n"
    "    return self._root()\n"
  )
  cls_node = cls_tree.body[0]
  assert isinstance(cls_node, ast.ClassDef)
  cls_rules = [rule for _, rule, _ in check_class_outline(cls_node)]
  assert cls_rules == ["py-public-first", "py-call-stepdown"]


def test_class_outline_enforces_py_constructor_first_and_classmethod_stepdown() -> None:
  valid_cls = ast.parse(
    "class Snapshot:\n"
    "  def __new__(cls) -> 'Snapshot':\n"
    "    return super().__new__(cls)\n\n"
    "  def __init__(self) -> None:\n"
    "    self.value = 1\n\n"
    "  @classmethod\n"
    "  def from_json(cls, raw: str) -> 'Snapshot':\n"
    "    return cls.from_mapping({'v': raw})\n\n"
    "  @classmethod\n"
    "  def from_mapping(cls, data: dict[str, str]) -> 'Snapshot':\n"
    "    _ = data\n"
    "    return cls()\n\n"
    "  def to_dict(self) -> dict[str, int]:\n"
    "    return {'v': self._normalize()}\n\n"
    "  def _normalize(self) -> int:\n"
    "    return self.value\n"
  ).body[0]
  assert isinstance(valid_cls, ast.ClassDef)
  assert check_class_outline(valid_cls) == ()

  bad_cls = ast.parse(
    "class BadSnapshot:\n"
    "  def to_dict(self) -> dict[str, int]:\n"
    "    return {}\n\n"
    "  @classmethod\n"
    "  def from_leaf(cls) -> 'BadSnapshot':\n"
    "    return cls()\n\n"
    "  @classmethod\n"
    "  def from_root(cls) -> 'BadSnapshot':\n"
    "    return cls.from_leaf()\n\n"
    "  def __init__(self) -> None:\n"
    "    self.x = 1\n"
  ).body[0]
  assert isinstance(bad_cls, ast.ClassDef)
  bad_rules = [rule for _, rule, _ in check_class_outline(bad_cls)]
  assert bad_rules == [
    "py-constructor-first",
    "py-constructor-first",
    "py-constructor-first",
    "py-call-stepdown",
  ]


def test_signature_and_body_guards_enforce_keyword_only_bools_and_flat_named_defs() -> None:
  valid = ast.parse(
    "def configure(name: str, *, fast: bool = False, strict: bool = True) -> bool:\n"
    "  return _combine(fast, strict) and bool(name)\n\n"
    "class Runner:\n"
    "  def execute(self, force: bool, *, dry_run: bool = False) -> bool:\n"
    "    return self._apply(force, dry_run)\n\n"
    "  def _apply(self, a: bool, b: bool) -> bool:\n"
    "    return a or b\n\n"
    "def _combine(a: bool, b: bool) -> bool:\n"
    "  predicate = lambda x: bool(x)\n"
    "  return predicate(a and b)\n"
  )
  assert check_signature_and_body_guards(valid) == ()

  invalid = ast.parse(
    "def run_flags(fast: bool, strict: bool) -> int:\n"
    "  def nested() -> int:\n"
    "    return 1\n"
    "  return nested() + int(fast) + int(strict)\n\n"
    "class Service:\n"
    "  def toggle(self, render: bool, split: bool = False) -> None:\n"
    "    def inner() -> None:\n"
    "      return None\n"
    "    inner()\n"
  )
  rules = [rule for _, rule, _ in check_signature_and_body_guards(invalid)]
  assert rules == [
    "no-ambiguous-bool-params",
    "no-nested-named-fns",
    "no-ambiguous-bool-params",
    "no-nested-named-fns",
  ]
