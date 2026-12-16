"""Stratum S0 Python 3.15 repository config, stratum-isolation, layout, and CLI orchestrator."""

import ast
import dataclasses
import json
import os
import sys
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath
from typing import TextIO, cast

from tools.ci.config import REPO_ROOT
from tools.ci.decoders import load_toml_object
from tools.py_repo_lint.hygiene import check_comments_and_suppressions
from tools.py_repo_lint.outline import (
  check_class_outline,
  check_module_outline,
  check_signature_and_body_guards,
  check_test_file_properties,
  has_executable_python_ast,
)


DEFAULT_CONFIG_REL = "repo_lint.toml"
DEFAULT_AGENTS_MD_PATH = "AGENTS.md"
DEFAULT_AGENTS_MD_SOFT_MAX_BYTES = 15_000
DEFAULT_AGENTS_MD_HARD_MAX_BYTES = 22_000
PY_RULE_PREFIX = "py-"
IGNORED_DIRS = frozenset(
  {
    ".git",
    ".hypothesis",
    ".pytest_cache",
    ".ruff_cache",
    ".rumdl_cache",
    ".venv",
    "__pycache__",
    "node_modules",
    "target",
  }
)
USAGE = (
  "Usage: python -m tools.py_repo_lint [check] [--root <dir>] "
  "[--file <rel_path> [--stdin]] [--format=human|agent-jsonl]"
)


@dataclasses.dataclass(frozen=True)
class Diagnostic:
  """Single static-verification finding compatible with repo_lint agent-jsonl output."""

  file: str
  line: int
  rule: str
  severity: str
  message: str

  def to_jsonl(self) -> str:
    """Serialize this diagnostic as a compact single-line JSON record."""
    payload = {
      "file": self.file,
      "line": self.line,
      "message": self.message,
      "rule": self.rule,
      "severity": self.severity,
    }
    return json.dumps(payload, sort_keys=True)


@dataclasses.dataclass(frozen=True)
class TargetPathRule:
  """Declarative target stratum, inclusion globs, and exclusion globs from project.toml."""

  stratum: str
  paths: tuple[str, ...]
  exclude_paths: tuple[str, ...] = ()


@dataclasses.dataclass(frozen=True)
class PyLintConfig:
  """Subset of repo_lint.toml and repo_lint_waivers.toml consumed by S0/S2 Python verifiers."""

  allowed_suppression_paths: frozenset[str]
  baseline_path: Path
  py_baseline: dict[str, frozenset[str]]
  targets: tuple[TargetPathRule, ...] = ()
  shell_entrypoints: frozenset[str] = frozenset()
  agents_md_path: str = DEFAULT_AGENTS_MD_PATH
  agents_md_soft_max_bytes: int = DEFAULT_AGENTS_MD_SOFT_MAX_BYTES
  agents_md_hard_max_bytes: int = DEFAULT_AGENTS_MD_HARD_MAX_BYTES


@dataclasses.dataclass(frozen=True)
class _ParsedCliArgs:
  """Validated CLI arguments for full-repository or single-file Python S0 analysis."""

  fmt: str
  root_override: Path | None = None
  target_file: str | None = None
  use_stdin: bool = False


def main() -> None:
  """CLI entrypoint for Stratum S0 Python AST verification."""
  sys.exit(run_cli())


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path = REPO_ROOT,
  in_stream: TextIO | None = None,
  out_stream: TextIO | None = None,
  err_stream: TextIO | None = None,
) -> int:
  """Run Python S0 AST checks; return 0 when clean, 1 on violations/errors, or 2 on bad args."""
  stdin = sys.stdin if in_stream is None else in_stream
  stdout = sys.stdout if out_stream is None else out_stream
  stderr = sys.stderr if err_stream is None else err_stream
  parsed = _parse_cli_args(sys.argv[1:] if argv is None else argv)
  if parsed is None:
    stderr.write(f"{USAGE}\n")
    return 2

  active_root = parsed.root_override if parsed.root_override is not None else repo_root
  try:
    if parsed.target_file is not None:
      source_override = stdin.read() if parsed.use_stdin else None
      diagnostics = check_single_file(
        active_root,
        parsed.target_file,
        source_override=source_override,
      )
    else:
      diagnostics = check_repository(active_root)
  except (OSError, ValueError) as err:
    stderr.write(f"py_repo_lint error: {err}\n")
    return 1

  if parsed.fmt == "agent-jsonl":
    stdout.writelines(f"{diag.to_jsonl()}\n" for diag in diagnostics)
  else:
    _write_human_diagnostics(diagnostics, stderr)

  return 1 if diagnostics else 0


def check_repository(
  repo_root: Path = REPO_ROOT,
  *,
  config_rel: str = DEFAULT_CONFIG_REL,
) -> tuple[Diagnostic, ...]:
  """Verify all Python files under repo_root against repo_lint.toml and repo_lint_waivers.toml."""
  cfg = load_py_lint_config(repo_root, config_rel=config_rel)
  py_files = _discover_python_files(repo_root)
  py_file_set = frozenset(py_files)
  s2_roots = _collect_s2_python_roots(py_files, cfg.targets)
  raw_diags: list[Diagnostic] = []
  fired_rules_by_file: dict[str, set[str]] = {}

  for rel_path in py_files:
    source = (repo_root / rel_path).read_text(encoding="utf-8")
    file_diags = _check_python_module(rel_path, source, cfg, py_file_set, s2_roots)
    for diag in file_diags:
      fired_rules_by_file.setdefault(diag.file, set()).add(diag.rule)
      if diag.rule not in cfg.py_baseline.get(diag.file, frozenset()):
        raw_diags.append(diag)

  for base_file, base_rules in sorted(cfg.py_baseline.items()):
    fired = fired_rules_by_file.get(base_file, set())
    raw_diags.extend(
      Diagnostic(
        file=base_file,
        line=1,
        rule="py-stale-baseline",
        severity="error",
        message=(
          f"Stale baseline entry '{stale_rule}' in {cfg.baseline_path.name}; "
          "remove it now that the file complies."
        ),
      )
      for stale_rule in sorted(base_rules - fired)
    )

  return tuple(sorted(raw_diags, key=lambda d: (d.file, d.line, d.rule, d.message)))


def check_single_file(
  repo_root: Path = REPO_ROOT,
  rel_path: str = "",
  *,
  source_override: str | None = None,
  config_rel: str = DEFAULT_CONFIG_REL,
) -> tuple[Diagnostic, ...]:
  """Verify one Python module (from disk or source_override) without stale-baseline noise."""
  norm_path = _normalize_rel_path(rel_path)
  if not norm_path.endswith(".py"):
    return ()

  cfg = load_py_lint_config(repo_root, config_rel=config_rel)
  if source_override is not None:
    source = source_override
  else:
    disk_path = repo_root / norm_path
    if not disk_path.is_file():
      return ()
    source = disk_path.read_text(encoding="utf-8")

  py_files = _discover_python_files(repo_root)
  py_file_set = frozenset(py_files) | frozenset({norm_path})
  is_s0 = _classify_python_stratum(norm_path, cfg.targets) == "s0"
  s2_roots = _collect_s2_python_roots(py_files, cfg.targets) if is_s0 else frozenset[str]()
  file_diags = _check_python_module(norm_path, source, cfg, py_file_set, s2_roots)

  waived = cfg.py_baseline.get(norm_path, frozenset())
  active = [diag for diag in file_diags if diag.rule not in waived]
  return tuple(sorted(active, key=lambda d: (d.file, d.line, d.rule, d.message)))


def load_py_lint_config(
  repo_root: Path = REPO_ROOT,
  *,
  config_rel: str = DEFAULT_CONFIG_REL,
) -> PyLintConfig:
  """Load Python S0 rules and py-* baseline waivers from repo_lint.toml, project.toml, and TOML."""
  raw_cfg = load_toml_object((repo_root / config_rel).read_text(encoding="utf-8"))
  general = cast("Mapping[str, object]", raw_cfg.get("general", {}))
  project_rel = _normalize_rel_path(str(general.get("project_manifest_path", "project.toml")))
  project_path = repo_root / project_rel
  raw_proj = (
    load_toml_object(project_path.read_text(encoding="utf-8"))
    if project_path.is_file()
    else cast("dict[str, object]", {})
  )

  allowed = _collect_string_set(
    raw_cfg, ("framework_topology",), "allowed_suppression_paths"
  ) | _collect_string_set(raw_proj, ("topology",), "allowed_suppression_paths")
  shells = _collect_string_set(
    raw_cfg, ("framework_topology",), "shell_entrypoints"
  ) | _collect_string_set(raw_proj, ("topology",), "shell_entrypoints")
  targets = _collect_target_rules(raw_proj)
  baseline_rel = str(general.get("baseline_path", "repo_lint_waivers.toml"))
  baseline_path = repo_root / baseline_rel
  py_baseline = _load_py_baseline(baseline_path) if baseline_path.is_file() else {}
  agents_rel = str(general.get("agents_md_path", DEFAULT_AGENTS_MD_PATH))
  soft_raw = general.get("agents_md_soft_max_bytes", DEFAULT_AGENTS_MD_SOFT_MAX_BYTES)
  hard_raw = general.get("agents_md_hard_max_bytes", DEFAULT_AGENTS_MD_HARD_MAX_BYTES)
  soft_max = soft_raw if isinstance(soft_raw, int) else DEFAULT_AGENTS_MD_SOFT_MAX_BYTES
  hard_max = hard_raw if isinstance(hard_raw, int) else DEFAULT_AGENTS_MD_HARD_MAX_BYTES
  return PyLintConfig(
    allowed_suppression_paths=allowed,
    baseline_path=baseline_path,
    py_baseline=py_baseline,
    targets=targets,
    shell_entrypoints=shells,
    agents_md_path=agents_rel,
    agents_md_soft_max_bytes=soft_max,
    agents_md_hard_max_bytes=hard_max,
  )


def analyze_python_file(
  rel_path: str,
  source: str,
  *,
  allow_report_any: bool = False,
  forbidden_s2_roots: frozenset[str] = frozenset(),
) -> tuple[Diagnostic, ...]:
  """Run Python 3.15 AST outline, stratum-import, suppression, and comment checks on one module."""
  norm_path = _normalize_rel_path(rel_path)
  diagnostics = _to_diagnostics(
    norm_path,
    check_comments_and_suppressions(source, allow_report_any=allow_report_any),
  )

  try:
    tree = ast.parse(source, filename=norm_path)
  except (SyntaxError, ValueError) as err:
    line_no = err.lineno if isinstance(err, SyntaxError) and err.lineno else 1
    msg = err.msg if isinstance(err, SyntaxError) and err.msg else str(err)
    diagnostics.append(
      Diagnostic(
        file=norm_path,
        line=line_no,
        rule="py-syntax-error",
        severity="error",
        message=f"Python syntax error: {msg}",
      )
    )
    return tuple(diagnostics)

  if forbidden_s2_roots:
    diagnostics.extend(_check_s0_stratum_imports(norm_path, tree, forbidden_s2_roots))
  if not _is_test_like_path(norm_path):
    diagnostics.extend(_to_diagnostics(norm_path, check_module_outline(tree)))
    diagnostics.extend(_to_diagnostics(norm_path, check_signature_and_body_guards(tree)))
    for node in tree.body:
      if isinstance(node, ast.ClassDef):
        diagnostics.extend(_to_diagnostics(norm_path, check_class_outline(node)))
  else:
    diagnostics.extend(_to_diagnostics(norm_path, check_test_file_properties(tree)))
  return tuple(diagnostics)


def _check_python_module(
  rel_path: str,
  source: str,
  cfg: PyLintConfig,
  py_file_set: frozenset[str],
  s2_roots: frozenset[str],
) -> list[Diagnostic]:
  forbidden_roots = (
    s2_roots if _classify_python_stratum(rel_path, cfg.targets) == "s0" else frozenset[str]()
  )
  file_diags = list(
    analyze_python_file(
      rel_path,
      source,
      allow_report_any=rel_path in cfg.allowed_suppression_paths,
      forbidden_s2_roots=forbidden_roots,
    )
  )
  if _should_require_colocated_test(rel_path, source, cfg.shell_entrypoints) and not (
    _has_covering_py_test(rel_path, py_file_set)
  ):
    file_diags.append(
      Diagnostic(
        file=rel_path,
        line=1,
        rule="py-colocated-test",
        severity="error",
        message=f"Executable module '{rel_path}' requires a co-located `<stem>_test.py` sibling.",
      )
    )
  return file_diags


def _parse_cli_args(raw_args: Sequence[str]) -> _ParsedCliArgs | None:
  fmt = "human"
  root_override: Path | None = None
  target_file: str | None = None
  use_stdin = False
  positional: list[str] = []

  idx = 0
  while idx < len(raw_args):
    arg = raw_args[idx]
    root_match = _consume_flag_value(raw_args, idx, "--root")
    file_match = _consume_flag_value(raw_args, idx, "--file")
    if root_match is not None:
      val, idx = root_match
      if not val:
        return None
      root_override = Path(val)
    elif file_match is not None:
      val, idx = file_match
      if not val:
        return None
      target_file = val
    elif arg.startswith("--format="):
      fmt = arg.removeprefix("--format=")
      idx += 1
    elif arg == "--stdin":
      use_stdin = True
      idx += 1
    elif arg.startswith("-"):
      return None
    else:
      positional.append(arg)
      idx += 1

  valid = (
    fmt in {"human", "agent-jsonl"}
    and positional in ([], ["check"])
    and (not use_stdin or target_file is not None)
  )
  if not valid:
    return None
  return _ParsedCliArgs(
    fmt=fmt,
    root_override=root_override,
    target_file=target_file,
    use_stdin=use_stdin,
  )


def _consume_flag_value(
  raw_args: Sequence[str],
  idx: int,
  flag: str,
) -> tuple[str, int] | None:
  arg = raw_args[idx]
  if arg == flag:
    if idx + 1 >= len(raw_args):
      return "", idx + 1
    return raw_args[idx + 1], idx + 2
  prefix = f"{flag}="
  if arg.startswith(prefix):
    return arg.removeprefix(prefix), idx + 1
  return None


def _write_human_diagnostics(diagnostics: Sequence[Diagnostic], stream: TextIO) -> None:
  use_color = _should_use_color(stream)
  red = "\x1b[31m" if use_color else ""
  bold = "\x1b[1m" if use_color else ""
  reset = "\x1b[0m" if use_color else ""
  stream.writelines(
    f"{red}{diag.severity}{reset}[{bold}{diag.rule}{reset}] "
    f"{diag.file}:{diag.line}: {diag.message}\n"
    for diag in diagnostics
  )
  if diagnostics:
    stream.write(f"py_repo_lint: {len(diagnostics)} violation(s) found.\n")


def _should_use_color(stream: TextIO) -> bool:
  if os.environ.get("NO_COLOR", "") != "":
    return False
  isatty = getattr(stream, "isatty", None)
  return bool(callable(isatty) and isatty())


def _discover_python_files(repo_root: Path) -> list[str]:
  discovered: list[str] = []
  for current_root, dirnames, filenames in os.walk(repo_root):
    dirnames[:] = sorted(d for d in dirnames if d not in IGNORED_DIRS)
    root_path = Path(current_root)
    for filename in sorted(filenames):
      if filename.endswith(".py"):
        rel = (root_path / filename).relative_to(repo_root).as_posix()
        discovered.append(rel)
  return sorted(discovered)


def _collect_s2_python_roots(
  py_files: Sequence[str],
  targets: Sequence[TargetPathRule],
) -> frozenset[str]:
  if not targets:
    return frozenset()
  roots: set[str] = set()
  for rel in py_files:
    if _classify_python_stratum(rel, targets) != "s2":
      continue
    posix = PurePosixPath(rel)
    if posix.name == "__init__.py":
      roots.add(posix.parent.name)
    elif "/scripts/" in f"/{rel}":
      after_scripts = rel.rpartition("/scripts/")[2]
      top_seg = after_scripts.split("/", 1)[0]
      roots.add(top_seg.removesuffix(".py"))
    else:
      roots.add(posix.stem)
  roots.discard("")
  return frozenset(roots)


def _classify_python_stratum(
  rel_path: str,
  targets: Sequence[TargetPathRule],
) -> str | None:
  for stratum in ("s2", "s0", "s1"):
    if any(
      target.stratum == stratum
      and _matches_any_glob(rel_path, target.paths)
      and not _matches_any_glob(rel_path, target.exclude_paths)
      for target in targets
    ):
      return stratum
  return None


def _matches_any_glob(rel_path: str, patterns: Sequence[str]) -> bool:
  posix = PurePosixPath(rel_path)
  return any(bool(pat) and posix.full_match(pat) for pat in patterns)


def _should_require_colocated_test(
  rel_path: str,
  source: str,
  shell_entrypoints: frozenset[str],
) -> bool:
  if (
    _is_test_like_path(rel_path)
    or rel_path.endswith(("__init__.py", "__main__.py"))
    or rel_path in shell_entrypoints
  ):
    return False
  return has_executable_python_ast(source)


def _has_covering_py_test(rel_path: str, py_file_set: frozenset[str]) -> bool:
  stem_path = rel_path.removesuffix(".py")
  if _has_py_test_file_or_dir(stem_path, py_file_set):
    return True
  if "/" in stem_path:
    parent_dir = stem_path.rsplit("/", 1)[0]
    if _has_py_test_file_or_dir(parent_dir, py_file_set):
      return True
  return False


def _has_py_test_file_or_dir(stem_path: str, py_file_set: frozenset[str]) -> bool:
  if f"{stem_path}_test.py" in py_file_set:
    return True
  dir_prefix = f"{stem_path}_test/"
  return any(
    candidate.startswith(dir_prefix) and candidate.endswith("_test.py") for candidate in py_file_set
  )


def _check_s0_stratum_imports(
  norm_path: str,
  tree: ast.Module,
  forbidden_s2_roots: frozenset[str],
) -> list[Diagnostic]:
  diags: list[Diagnostic] = []
  for node in ast.walk(tree):
    if isinstance(node, ast.Import):
      for alias in node.names:
        root = alias.name.split(".", 1)[0]
        if root in forbidden_s2_roots:
          diags.append(
            Diagnostic(
              file=norm_path,
              line=node.lineno,
              rule="py-stratum-isolation",
              severity="error",
              message=f"Stratum S0 Python module cannot import Stratum S2 module '{alias.name}'.",
            )
          )
    elif isinstance(node, ast.ImportFrom) and node.level == 0 and node.module:
      root = node.module.split(".", 1)[0]
      if root in forbidden_s2_roots or any(a.name in forbidden_s2_roots for a in node.names):
        diags.append(
          Diagnostic(
            file=norm_path,
            line=node.lineno,
            rule="py-stratum-isolation",
            severity="error",
            message=f"Stratum S0 Python module cannot import Stratum S2 module '{node.module}'.",
          )
        )
  return diags


def _to_diagnostics(
  norm_path: str,
  violations: Sequence[tuple[int, str, str]],
) -> list[Diagnostic]:
  return [
    Diagnostic(file=norm_path, line=line, rule=rule, severity="error", message=message)
    for line, rule, message in violations
  ]


def _is_test_like_path(norm_path: str) -> bool:
  wrapped = f"/{norm_path}"
  parent_parts = PurePosixPath(norm_path).parent.parts
  return (
    norm_path.endswith("_test.py")
    or any(seg.endswith("_test") and len(seg) > len("_test") for seg in parent_parts)
    or wrapped.endswith("/conftest.py")
    or "/tests/" in wrapped
    or "test_support." in norm_path
  )


def _load_py_baseline(baseline_path: Path) -> dict[str, frozenset[str]]:
  shared_py_ast_rules = {
    "no-ambiguous-bool-params",
    "no-nested-named-fns",
    "prop-case-bound",
    "test-prop-tail-band",
  }
  raw = load_toml_object(baseline_path.read_text(encoding="utf-8"))
  entries = cast("Mapping[str, object]", raw.get("entries", {}))
  result: dict[str, frozenset[str]] = {}
  for file_key, raw_rules in entries.items():
    norm_file = _normalize_rel_path(str(file_key))
    is_py_file = norm_file.endswith(".py")
    rules = frozenset(
      rule_name
      for r in cast("Sequence[object]", raw_rules)
      if (rule_name := str(r)).startswith(PY_RULE_PREFIX)
      or (is_py_file and rule_name in shared_py_ast_rules)
    )
    if rules:
      result[norm_file] = rules
  return result


def _collect_string_set(
  doc: Mapping[str, object],
  sections: tuple[str, ...],
  key: str,
) -> frozenset[str]:
  items: list[str] = []
  for sec_name in sections:
    sec = doc.get(sec_name)
    if isinstance(sec, Mapping):
      raw_seq = cast("Mapping[str, object]", sec).get(key, ())
      if isinstance(raw_seq, Sequence) and not isinstance(raw_seq, (str, bytes)):
        items.extend(_normalize_rel_path(str(entry)) for entry in cast("Sequence[object]", raw_seq))
  return frozenset(items)


def _collect_target_rules(project_doc: Mapping[str, object]) -> tuple[TargetPathRule, ...]:
  raw_targets = project_doc.get("targets")
  if not isinstance(raw_targets, Sequence) or isinstance(raw_targets, (str, bytes)):
    return ()
  rules: list[TargetPathRule] = []
  for raw_item in cast("Sequence[object]", raw_targets):
    if not isinstance(raw_item, Mapping):
      continue
    entry = cast("Mapping[str, object]", raw_item)
    stratum = str(entry.get("stratum", "")).strip().lower()
    raw_paths = entry.get("paths", ())
    raw_excludes = entry.get("exclude_paths", ())
    paths = (
      tuple(_normalize_rel_path(str(p)) for p in cast("Sequence[object]", raw_paths))
      if isinstance(raw_paths, Sequence) and not isinstance(raw_paths, (str, bytes))
      else ()
    )
    excludes = (
      tuple(_normalize_rel_path(str(p)) for p in cast("Sequence[object]", raw_excludes))
      if isinstance(raw_excludes, Sequence) and not isinstance(raw_excludes, (str, bytes))
      else ()
    )
    if stratum in {"s0", "s1", "s2"} and paths:
      rules.append(TargetPathRule(stratum=stratum, paths=paths, exclude_paths=excludes))
  return tuple(rules)


def _normalize_rel_path(path: str) -> str:
  return PurePosixPath(path.replace("\\", "/")).as_posix().removeprefix("./").lstrip("/")


if __name__ == "__main__":
  main()
