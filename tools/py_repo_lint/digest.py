"""Stratum S0 Python 3.15 AST signature, import, and constant digest extractor for review-loop."""

import ast
import dataclasses
from pathlib import PurePosixPath

from tools.py_repo_lint.hygiene import count_python_suppressions


MAX_CONST_VALUE_LEN = 72
MAX_SIG_LEN = 110
MAX_SIG_RETURN_LEN = 40
MIN_CONST_NAME_LEN = 3


@dataclasses.dataclass(frozen=True)
class PythonDigest:
  """Extracted public signatures, import edges, and suppression counts for one Python source."""

  signatures: frozenset[str]
  imports: frozenset[str]
  boundary_decoder_suppressions: int
  unauthorized_suppressions: int


def extract_python_digest(
  source: str,
  *,
  include_signatures: bool,
  allow_report_any: bool = False,
) -> PythonDigest:
  """Extract public signatures, imports, and suppression counts for review-loop Stage 0."""
  boundary_sup, other_sup = count_python_suppressions(source, allow_report_any=allow_report_any)
  try:
    tree = ast.parse(source)
  except SyntaxError, ValueError:
    return PythonDigest(frozenset(), frozenset(), boundary_sup, other_sup)

  sigs: frozenset[str] = _extract_ast_signatures(tree) if include_signatures else frozenset()
  imports = _extract_ast_imports(tree)
  return PythonDigest(sigs, imports, boundary_sup, other_sup)


def extract_python_constants(rel_path: str, source: str) -> tuple[tuple[str, str], ...]:
  """Extract top-level UPPER_CASE scalar constants for review-loop peer boundary checks."""
  try:
    tree = ast.parse(source)
  except SyntaxError, ValueError:
    return ()
  norm_path = _normalize_rel_path(rel_path)
  found: list[tuple[str, str]] = []
  for node in tree.body:
    target_name, value_node = _unpack_constant_binding(node)
    if (
      target_name
      and value_node is not None
      and _is_upper_constant_name(target_name)
      and _is_scalar_constant_expr(value_node)
    ):
      rendered = ast.unparse(value_node)
      if len(rendered) <= MAX_CONST_VALUE_LEN:
        found.append((target_name, f"{norm_path}: {target_name} = {rendered}"))
  return tuple(found)


def _extract_ast_signatures(tree: ast.Module) -> frozenset[str]:
  sigs: set[str] = set()
  for node in tree.body:
    if isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef)) and not node.name.startswith("_"):
      sigs.add(_format_py_function_sig(node, owner=""))
    elif isinstance(node, ast.ClassDef) and not node.name.startswith("_"):
      bases = f"({', '.join(ast.unparse(b) for b in node.bases)})" if node.bases else ""
      sigs.add(_elide_signature_middle(f"class {node.name}{bases}"))
      for child in node.body:
        if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)) and not child.name.startswith(
          "_"
        ):
          sigs.add(_format_py_function_sig(child, owner=f"{node.name}."))
  return frozenset(sigs)


def _format_py_function_sig(node: ast.FunctionDef | ast.AsyncFunctionDef, *, owner: str) -> str:
  prefix = "async def" if isinstance(node, ast.AsyncFunctionDef) else "def"
  ret = f" -> {ast.unparse(node.returns)}" if node.returns is not None else ""
  raw = " ".join(f"{prefix} {owner}{node.name}({ast.unparse(node.args)}){ret}".split())
  return _elide_signature_middle(raw)


def _elide_signature_middle(compact: str) -> str:
  if len(compact) <= MAX_SIG_LEN:
    return compact
  if " -> " in compact and "(" in compact:
    head, _, ret_tail = compact.rpartition(" -> ")
    tail = f"...) -> {ret_tail[:MAX_SIG_RETURN_LEN]}"
    keep = max(1, MAX_SIG_LEN - len(tail))
    return f"{head[:keep]}{tail}"
  return f"{compact[: MAX_SIG_LEN - 3]}..."


def _extract_ast_imports(tree: ast.Module) -> frozenset[str]:
  imports: set[str] = set()
  for node in ast.walk(tree):
    if isinstance(node, ast.Import):
      for alias in node.names:
        imports.add(f"import {alias.name}"[:100])
    elif isinstance(node, ast.ImportFrom):
      dots = "." * node.level
      mod = f"{dots}{node.module or ''}"
      names = ", ".join(alias.name for alias in node.names)
      imports.add(f"from {mod} import {names}"[:100])
  return frozenset(imports)


def _unpack_constant_binding(node: ast.stmt) -> tuple[str, ast.expr | None]:
  if (
    isinstance(node, ast.Assign)
    and len(node.targets) == 1
    and isinstance(node.targets[0], ast.Name)
  ):
    return node.targets[0].id, node.value
  if isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
    return node.target.id, node.value
  return "", None


def _is_upper_constant_name(name: str) -> bool:
  return (
    len(name) >= MIN_CONST_NAME_LEN
    and name.isascii()
    and name[0].isalpha()
    and name.isupper()
    and all(ch.isalnum() or ch == "_" for ch in name)
  )


def _is_scalar_constant_expr(expr: ast.expr) -> bool:
  if isinstance(expr, ast.Constant):
    return isinstance(expr.value, (int, float, str)) and not isinstance(expr.value, bool)
  if (
    isinstance(expr, ast.UnaryOp)
    and isinstance(expr.op, ast.USub)
    and isinstance(expr.operand, ast.Constant)
  ):
    return isinstance(expr.operand.value, (int, float)) and not isinstance(expr.operand.value, bool)
  return False


def _normalize_rel_path(path: str) -> str:
  return PurePosixPath(path.replace("\\", "/")).as_posix().removeprefix("./").lstrip("/")
