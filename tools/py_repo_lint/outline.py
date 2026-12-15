"""Stratum S0 Python 3.15 AST Public-First, Call-DAG Stepdown, and executable-body verifier."""

import ast
import dataclasses
from collections.abc import Mapping, Sequence


MIN_DAG_ITEMS = 2
AMBIGUOUS_BOOL_PARAM_MIN = 2
MAX_TIER1_HYPOTHESIS_EXAMPLES = 60
CLASS_TIER_INIT = 0
CLASS_TIER_CLASSMETHOD = 1
CLASS_TIER_PUBLIC = 2
CLASS_TIER_PRIVATE = 3
CLASS_METHOD_TIERS = (
  CLASS_TIER_INIT,
  CLASS_TIER_CLASSMETHOD,
  CLASS_TIER_PUBLIC,
  CLASS_TIER_PRIVATE,
)


@dataclasses.dataclass
class _TarjanState:
  edges: Mapping[str, set[str]]
  indices: dict[str, int]
  lowlink: dict[str, int]
  stack: list[str]
  on_stack: set[str]
  component_of: dict[str, int]
  index_counter: int = 0
  comp_counter: int = 0


def check_module_outline(tree: ast.Module) -> tuple[tuple[int, str, str], ...]:
  """Verify top import band, tail __main__ guard, Public-First order, and Call-DAG Stepdown."""
  violations: list[tuple[int, str, str]] = []
  stmts = tree.body
  seen_non_import = False
  for idx, stmt in enumerate(stmts):
    if idx == 0 and _is_docstring_stmt(stmt):
      continue
    if _is_import_band_stmt(stmt):
      if seen_non_import:
        violations.append(
          (
            stmt.lineno,
            "py-import-band",
            "Top-level imports must remain in the top module import band.",
          )
        )
    else:
      seen_non_import = True

    if _is_main_guard(stmt) and idx != len(stmts) - 1:
      violations.append(
        (
          stmt.lineno,
          "py-tail-main",
          "`if __name__ == '__main__':` must be the final top-level statement.",
        )
      )

  violations.extend(_check_module_public_first_and_stepdown(stmts))
  return tuple(violations)


def check_class_outline(cls_node: ast.ClassDef) -> tuple[tuple[int, str, str], ...]:
  """Verify constructor-first, Public-First, and same-tier Call-DAG Stepdown inside a class body."""
  methods: list[tuple[str, int, ast.FunctionDef | ast.AsyncFunctionDef]] = []
  violations: list[tuple[int, str, str]] = []
  max_seen: tuple[int, int, str, int] | None = None

  for item in cls_node.body:
    if not isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
      continue
    is_dunder = item.name.startswith("__") and item.name.endswith("__")
    is_private = item.name.startswith("_") and not is_dunder
    tier, sub_rank = _classify_class_method_rank(item, is_private=is_private)
    methods.append((item.name, tier, item))
    if max_seen is not None and (tier, sub_rank) < (max_seen[0], max_seen[1]):
      prev_tier, _, prev_name, prev_line = max_seen
      if prev_tier == CLASS_TIER_PRIVATE and tier < CLASS_TIER_PRIVATE:
        violations.append(
          (
            item.lineno,
            "py-public-first",
            (
              f"Public method '{cls_node.name}.{item.name}' appears after private method "
              f"'{prev_name}' (line {prev_line})."
            ),
          )
        )
      else:
        violations.append(
          (
            item.lineno,
            "py-constructor-first",
            (
              f"Out-of-order method '{cls_node.name}.{item.name}' after '{prev_name}' "
              f"(line {prev_line}); order `__new__`/`__init__` -> public `@classmethod` "
              "factories -> public methods -> `_private` methods."
            ),
          )
        )
    elif max_seen is None or (tier, sub_rank) > (max_seen[0], max_seen[1]):
      max_seen = (tier, sub_rank, item.name, item.lineno)

  violations.extend(
    _check_function_tier_stepdown(methods, tiers=CLASS_METHOD_TIERS, is_method=True)
  )
  return tuple(violations)


def check_signature_and_body_guards(tree: ast.Module) -> tuple[tuple[int, str, str], ...]:
  """Verify public positional bool-parameter caps and flat named-def bodies across a module."""
  violations: list[tuple[int, str, str]] = []
  for stmt in tree.body:
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)) and not stmt.name.startswith("_"):
      bool_count = _count_positional_bool_params(stmt, is_method=False)
      if bool_count >= AMBIGUOUS_BOOL_PARAM_MIN:
        violations.append(
          (
            stmt.lineno,
            "no-ambiguous-bool-params",
            (
              f"Public function '{stmt.name}' has {bool_count} positional `bool` parameters; "
              "use keyword-only `*` flags or an enum/dataclass."
            ),
          )
        )
    elif isinstance(stmt, ast.ClassDef) and not stmt.name.startswith("_"):
      for item in stmt.body:
        if not isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
          continue
        is_dunder = item.name.startswith("__") and item.name.endswith("__")
        if item.name.startswith("_") and not is_dunder:
          continue
        bool_count = _count_positional_bool_params(item, is_method=True)
        if bool_count >= AMBIGUOUS_BOOL_PARAM_MIN:
          violations.append(
            (
              item.lineno,
              "no-ambiguous-bool-params",
              (
                f"Public method '{stmt.name}.{item.name}' has {bool_count} positional `bool` "
                "parameters; use keyword-only `*` flags or an enum/dataclass."
              ),
            )
          )

  _walk_module_for_fn_bodies(tree, violations)
  return tuple(sorted(violations, key=lambda row: (row[0], row[1], row[2])))


def has_executable_python_ast(source: str) -> bool:
  """Return whether source defines at least one non-stub function or non-Protocol method body."""
  try:
    tree = ast.parse(source)
  except SyntaxError, ValueError:
    return False
  for node in tree.body:
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
      if not _is_stub_body(node.body):
        return True
    elif (
      isinstance(node, ast.ClassDef)
      and not _is_protocol_class_def(node)
      and any(
        isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)) and not _is_stub_body(child.body)
        for child in node.body
      )
    ):
      return True
  return False


def check_test_file_properties(tree: ast.Module) -> tuple[tuple[int, str, str], ...]:
  """Verify explicit Hypothesis max_examples bounds and contiguous tail-band placement in tests."""
  violations: list[tuple[int, str, str]] = []
  _check_test_stmt_sequence(tree.body, violations, first_prop=None)
  return tuple(sorted(violations, key=lambda row: (row[0], row[1], row[2])))


def _is_docstring_stmt(stmt: ast.stmt) -> bool:
  return (
    isinstance(stmt, ast.Expr)
    and isinstance(stmt.value, ast.Constant)
    and isinstance(stmt.value.value, str)
  )


def _is_import_band_stmt(stmt: ast.stmt) -> bool:
  if isinstance(stmt, (ast.Import, ast.ImportFrom)):
    return True
  return (
    isinstance(stmt, ast.If) and isinstance(stmt.test, ast.Name) and stmt.test.id == "TYPE_CHECKING"
  )


def _check_module_public_first_and_stepdown(
  stmts: Sequence[ast.stmt],
) -> list[tuple[int, str, str]]:
  defs: list[tuple[int, str, bool, ast.stmt]] = []
  def_names: set[str] = set()
  for idx, stmt in enumerate(stmts):
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
      if isinstance(stmt, ast.ClassDef) and _is_colocated_type_class(stmt):
        continue
      is_private = stmt.name.startswith("_")
      defs.append((idx, stmt.name, is_private, stmt))
      def_names.add(stmt.name)

  if not defs:
    return []

  load_allowed = _compute_module_load_exempt_privates(stmts, def_names)
  violations: list[tuple[int, str, str]] = []
  first_call_time_private: tuple[str, int] | None = None
  for _, name, is_private, stmt in defs:
    if is_private:
      if name not in load_allowed and first_call_time_private is None:
        first_call_time_private = (name, stmt.lineno)
    elif first_call_time_private is not None:
      priv_name, priv_line = first_call_time_private
      violations.append(
        (
          stmt.lineno,
          "py-public-first",
          (
            f"Public item '{name}' appears after call-time private helper "
            f"'{priv_name}' (line {priv_line})."
          ),
        )
      )

  fn_defs = [
    (name, int(is_private), stmt)
    for _, name, is_private, stmt in defs
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef))
  ]
  violations.extend(_check_function_tier_stepdown(fn_defs, tiers=(0, 1), is_method=False))
  return violations


def _classify_class_method_rank(
  item: ast.FunctionDef | ast.AsyncFunctionDef,
  *,
  is_private: bool,
) -> tuple[int, int]:
  if is_private:
    return CLASS_TIER_PRIVATE, 0
  if item.name == "__new__":
    return CLASS_TIER_INIT, 0
  if item.name == "__init__":
    return CLASS_TIER_INIT, 1
  if any(_tail_attr_name(dec) == "classmethod" for dec in item.decorator_list):
    return CLASS_TIER_CLASSMETHOD, 0
  return CLASS_TIER_PUBLIC, 0


def _is_colocated_type_class(cls_node: ast.ClassDef) -> bool:
  type_bases = {"NamedTuple", "Namespace", "Protocol", "TypedDict"}
  has_type_base = any(_tail_attr_name(base) in type_bases for base in cls_node.bases)
  has_dataclass_dec = any(_is_dataclass_decorator(dec) for dec in cls_node.decorator_list)
  if not (has_type_base or has_dataclass_dec):
    return False
  if has_type_base and "Protocol" in {_tail_attr_name(base) for base in cls_node.bases}:
    return True
  return not any(
    isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)) for item in cls_node.body
  )


def _is_dataclass_decorator(expr: ast.expr) -> bool:
  target = expr.func if isinstance(expr, ast.Call) else expr
  return _tail_attr_name(target) == "dataclass"


def _compute_module_load_exempt_privates(
  stmts: Sequence[ast.stmt],
  def_names: set[str],
) -> set[str]:
  fn_map: dict[str, ast.FunctionDef | ast.AsyncFunctionDef] = {
    stmt.name: stmt
    for stmt in stmts
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)) and stmt.name.startswith("_")
  }
  last_public_idx = max(
    (
      idx
      for idx, stmt in enumerate(stmts)
      if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
      and not stmt.name.startswith("_")
    ),
    default=-1,
  )
  if last_public_idx < 0:
    return set()

  eager_refs: set[str] = set()
  eager_calls: set[str] = set()
  for idx, stmt in enumerate(stmts):
    is_def = isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef))
    if (idx <= last_public_idx or not is_def) and not _is_main_guard(stmt):
      refs, calls = _collect_eager_stmt_refs(stmt, def_names)
      eager_refs.update(refs)
      eager_calls.update(calls)

  exempt = {name for name in eager_refs if name.startswith("_")}
  worklist = [name for name in eager_calls if name in fn_map]
  while worklist:
    current = worklist.pop()
    exempt.add(current)
    for callee in _collect_body_calls(fn_map[current], set(fn_map), is_method=False):
      if callee not in exempt:
        exempt.add(callee)
        worklist.append(callee)
  return exempt


def _is_main_guard(stmt: ast.stmt) -> bool:
  if not isinstance(stmt, ast.If) or not isinstance(stmt.test, ast.Compare):
    return False
  cmp = stmt.test
  return (
    isinstance(cmp.left, ast.Name)
    and cmp.left.id == "__name__"
    and len(cmp.ops) == 1
    and isinstance(cmp.ops[0], ast.Eq)
    and len(cmp.comparators) == 1
    and isinstance(cmp.comparators[0], ast.Constant)
    and cmp.comparators[0].value == "__main__"
  )


def _collect_eager_stmt_refs(stmt: ast.stmt, candidates: set[str]) -> tuple[set[str], set[str]]:
  roots: list[ast.AST] = []
  if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
    roots.extend(stmt.decorator_list)
    roots.extend(stmt.args.defaults)
    roots.extend(d for d in stmt.args.kw_defaults if d is not None)
  elif isinstance(stmt, ast.ClassDef):
    roots.extend(stmt.decorator_list)
    roots.extend(stmt.bases)
    roots.extend(kw.value for kw in stmt.keywords)
    for item in stmt.body:
      if not isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
        roots.append(item)
      elif isinstance(item, (ast.FunctionDef, ast.AsyncFunctionDef)):
        roots.extend(item.decorator_list)
        roots.extend(item.args.defaults)
        roots.extend(d for d in item.args.kw_defaults if d is not None)
  else:
    roots.append(stmt)

  refs: set[str] = set()
  calls: set[str] = set()
  for root in roots:
    _walk_stopping_at_callables(root, candidates, refs, calls)
  return refs, calls


def _walk_stopping_at_callables(
  node: ast.AST,
  candidates: set[str],
  refs: set[str],
  calls: set[str],
) -> None:
  if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)):
    return
  if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id in candidates:
    refs.add(node.id)
  if isinstance(node, ast.Call) and isinstance(node.func, ast.Name) and node.func.id in candidates:
    calls.add(node.func.id)
  for child in ast.iter_child_nodes(node):
    _walk_stopping_at_callables(child, candidates, refs, calls)


def _check_function_tier_stepdown(
  items: Sequence[tuple[str, int, ast.FunctionDef | ast.AsyncFunctionDef]],
  *,
  tiers: Sequence[int],
  is_method: bool,
) -> list[tuple[int, str, str]]:
  violations: list[tuple[int, str, str]] = []
  for tier_id in tiers:
    tier_items = [(name, node) for name, item_tier, node in items if item_tier == tier_id]
    if len(tier_items) < MIN_DAG_ITEMS:
      continue
    violations.extend(_check_single_tier_dag(tier_items, is_method=is_method))
  return violations


def _check_single_tier_dag(
  tier_items: Sequence[tuple[str, ast.FunctionDef | ast.AsyncFunctionDef]],
  *,
  is_method: bool,
) -> list[tuple[int, str, str]]:
  order_index: dict[str, int] = {}
  nodes_by_name: dict[str, ast.FunctionDef | ast.AsyncFunctionDef] = {}
  for idx, (name, node) in enumerate(tier_items):
    if name not in order_index:
      order_index[name] = idx
      nodes_by_name[name] = node

  tier_names = set(order_index)
  edges: dict[str, set[str]] = {
    name: _collect_body_calls(node, tier_names, is_method=is_method) - {name}
    for name, node in nodes_by_name.items()
  }
  scc_id = _tarjan_scc(tier_names, edges)

  violations: list[tuple[int, str, str]] = []
  for caller, callees in sorted(edges.items(), key=lambda item: order_index[item[0]]):
    for callee in sorted(callees, key=lambda c: order_index[c]):
      if scc_id[caller] != scc_id[callee] and order_index[caller] > order_index[callee]:
        caller_node = nodes_by_name[caller]
        callee_node = nodes_by_name[callee]
        violations.append(
          (
            caller_node.lineno,
            "py-call-stepdown",
            (
              f"Caller '{caller}' (line {caller_node.lineno}) must precede same-tier "
              f"helper '{callee}' (line {callee_node.lineno})."
            ),
          )
        )
  return violations


def _collect_body_calls(
  fn_node: ast.FunctionDef | ast.AsyncFunctionDef,
  tier_names: set[str],
  *,
  is_method: bool,
) -> set[str]:
  self_param = _first_receiver_name(fn_node) if is_method else None
  refs: set[str] = set()
  for stmt in fn_node.body:
    _walk_same_tier_refs(stmt, tier_names, self_param, refs)
  return refs


def _first_receiver_name(fn_node: ast.FunctionDef | ast.AsyncFunctionDef) -> str | None:
  all_pos = [*fn_node.args.posonlyargs, *fn_node.args.args]
  if not all_pos:
    return None
  first = all_pos[0].arg
  return first if first in {"self", "cls"} else None


def _walk_same_tier_refs(
  node: ast.AST,
  tier_names: set[str],
  self_param: str | None,
  refs: set[str],
) -> None:
  if isinstance(node, ast.ClassDef):
    return
  if self_param is not None:
    if (
      isinstance(node, ast.Attribute)
      and isinstance(node.ctx, ast.Load)
      and isinstance(node.value, ast.Name)
      and node.value.id == self_param
      and node.attr in tier_names
    ):
      refs.add(node.attr)
  elif isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load) and node.id in tier_names:
    refs.add(node.id)

  for child in ast.iter_child_nodes(node):
    _walk_same_tier_refs(child, tier_names, self_param, refs)


def _tarjan_scc(nodes: set[str], edges: Mapping[str, set[str]]) -> dict[str, int]:
  state = _TarjanState(
    edges=edges,
    indices={},
    lowlink={},
    stack=[],
    on_stack=set(),
    component_of={},
  )
  for node in sorted(nodes):
    if node not in state.indices:
      _tarjan_strongconnect(node, state)
  return state.component_of


def _tarjan_strongconnect(node: str, state: _TarjanState) -> None:
  state.indices[node] = state.index_counter
  state.lowlink[node] = state.index_counter
  state.index_counter += 1
  state.stack.append(node)
  state.on_stack.add(node)

  for successor in sorted(state.edges.get(node, set())):
    if successor not in state.indices:
      _tarjan_strongconnect(successor, state)
      state.lowlink[node] = min(state.lowlink[node], state.lowlink[successor])
    elif successor in state.on_stack:
      state.lowlink[node] = min(state.lowlink[node], state.indices[successor])

  if state.lowlink[node] == state.indices[node]:
    while True:
      member = state.stack.pop()
      state.on_stack.remove(member)
      state.component_of[member] = state.comp_counter
      if member == node:
        break
    state.comp_counter += 1


def _count_positional_bool_params(
  fn_node: ast.FunctionDef | ast.AsyncFunctionDef,
  *,
  is_method: bool,
) -> int:
  positional = [*fn_node.args.posonlyargs, *fn_node.args.args]
  defaults_offset = len(positional) - len(fn_node.args.defaults)
  count = 0
  for idx, arg in enumerate(positional):
    if is_method and idx == 0 and arg.arg in {"self", "cls"} and arg.annotation is None:
      continue
    default_expr = fn_node.args.defaults[idx - defaults_offset] if idx >= defaults_offset else None
    if _is_bool_annotation(arg.annotation) or (
      isinstance(default_expr, ast.Constant) and isinstance(default_expr.value, bool)
    ):
      count += 1
  return count


def _is_bool_annotation(ann: ast.expr | None) -> bool:
  if isinstance(ann, ast.Name):
    return ann.id == "bool"
  return isinstance(ann, ast.Constant) and ann.value == "bool"


def _walk_module_for_fn_bodies(
  node: ast.AST,
  violations: list[tuple[int, str, str]],
) -> None:
  if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
    for stmt in node.body:
      _walk_fn_body_for_nested_defs(stmt, violations)
    return
  for child in ast.iter_child_nodes(node):
    _walk_module_for_fn_bodies(child, violations)


def _walk_fn_body_for_nested_defs(
  node: ast.AST,
  violations: list[tuple[int, str, str]],
) -> None:
  if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)):
    violations.append(
      (
        node.lineno,
        "no-nested-named-fns",
        (
          f"Nested named `def {node.name}` inside a function or method body is forbidden; "
          "lift to a module/class `_helper` or use a lambda."
        ),
      )
    )
    for stmt in node.body:
      _walk_fn_body_for_nested_defs(stmt, violations)
    return
  for child in ast.iter_child_nodes(node):
    _walk_fn_body_for_nested_defs(child, violations)


def _is_protocol_class_def(cls_node: ast.ClassDef) -> bool:
  for base in cls_node.bases:
    if isinstance(base, ast.Name) and base.id == "Protocol":
      return True
    if isinstance(base, ast.Attribute) and base.attr == "Protocol":
      return True
  return False


def _is_stub_body(body: Sequence[ast.stmt]) -> bool:
  non_doc = [
    stmt
    for idx, stmt in enumerate(body)
    if not (
      idx == 0
      and isinstance(stmt, ast.Expr)
      and isinstance(stmt.value, ast.Constant)
      and isinstance(stmt.value.value, str)
    )
  ]
  return (
    len(non_doc) == 1
    and isinstance(non_doc[0], ast.Expr)
    and isinstance(non_doc[0].value, ast.Constant)
    and non_doc[0].value.value is Ellipsis
  )


def _check_test_stmt_sequence(
  stmts: Sequence[ast.stmt],
  violations: list[tuple[int, str, str]],
  *,
  first_prop: tuple[str, int] | None,
) -> tuple[str, int] | None:
  for stmt in stmts:
    if isinstance(stmt, ast.ClassDef):
      first_prop = _check_test_stmt_sequence(stmt.body, violations, first_prop=first_prop)
      continue
    if not isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef)):
      continue
    if _has_hypothesis_given_decorator(stmt.decorator_list):
      if first_prop is None:
        first_prop = (stmt.name, stmt.lineno)
      max_examples = _extract_hypothesis_max_examples(stmt.decorator_list)
      if max_examples is None or not (1 <= max_examples <= MAX_TIER1_HYPOTHESIS_EXAMPLES):
        violations.append(
          (
            stmt.lineno,
            "prop-case-bound",
            (
              f"Hypothesis property test '{stmt.name}' must declare "
              f"`@settings(max_examples=1..{MAX_TIER1_HYPOTHESIS_EXAMPLES})`."
            ),
          )
        )
    elif stmt.name.startswith("test_") and first_prop is not None:
      prop_name, prop_line = first_prop
      violations.append(
        (
          stmt.lineno,
          "test-prop-tail-band",
          (
            f"Deterministic test '{stmt.name}' appears after Hypothesis `@given` test "
            f"'{prop_name}' (line {prop_line}); keep property tests in a contiguous tail band."
          ),
        )
      )
  return first_prop


def _has_hypothesis_given_decorator(decorators: Sequence[ast.expr]) -> bool:
  for dec in decorators:
    target = dec.func if isinstance(dec, ast.Call) else dec
    if _tail_attr_name(target) == "given":
      return True
  return False


def _extract_hypothesis_max_examples(decorators: Sequence[ast.expr]) -> int | None:
  for dec in decorators:
    if isinstance(dec, ast.Call) and _tail_attr_name(dec.func) == "settings":
      for kw in dec.keywords:
        if (
          kw.arg == "max_examples"
          and isinstance(kw.value, ast.Constant)
          and isinstance(kw.value.value, int)
          and not isinstance(kw.value.value, bool)
        ):
          return kw.value.value
  return None


def _tail_attr_name(expr: ast.expr) -> str:
  if isinstance(expr, ast.Name):
    return expr.id
  if isinstance(expr, ast.Attribute):
    return expr.attr
  return ""
