"""Imperative-Shell CLI and concurrent topological DAG executor for `tools.tasks.check`."""

import argparse
import concurrent.futures
import dataclasses
import os
import shlex
import subprocess
import sys
import time
from collections.abc import Mapping, Sequence
from pathlib import Path
from typing import TextIO

from tools.ci import config, git_cli
from tools.ci.config import load_config
from tools.ci.schema import CiConfig
from tools.tasks.check.cache import (
  DEFAULT_CACHE_DIR_PATH,
  FILES_CACHE_FILENAME,
  CacheVerdict,
  FileHashCache,
  StampTarget,
  compute_node_digest,
  delete_stamp,
  display_output_path,
  evaluate_stamp,
  save_stamp,
  walk_repo_tree,
)
from tools.tasks.check.graph import (
  TARSKI_MANIFEST_PATH,
  VSIX_ENTRY_PATH,
  VSIX_TSC_COMMAND,
  NodeSpec,
  build_check_nodes,
  build_deep_nodes,
  build_fix_stages,
  parse_machine_applicable_packages,
  resolve_local_tarski_path,
  scope_clippy_features_for_package,
)


COMMAND_TIMEOUT_SECONDS = 900.0
DEFAULT_MAX_WORKERS = 8
STAGE1_GENERATOR_IDS = frozenset({"fix-contracts", "fix-ci"})
USAGE = (
  "Usage: python -m tools.tasks.check <check | deep | fix | fix-lint-rust> "
  "[--all] [--explain] [-j N | --jobs N] [--root <dir>]"
)


@dataclasses.dataclass(frozen=True)
class CliOptions:
  """Parsed CLI flags for the incremental Target-DAG runner."""

  mode: str
  run_all: bool
  explain: bool
  jobs: int
  repo_root: Path


@dataclasses.dataclass(frozen=True)
class CommandResult:
  """Captured process outcome for a single check or fix command."""

  returncode: int
  stdout: str
  stderr: str


def run_cli(
  argv: Sequence[str] | None = None,
  *,
  repo_root: Path | None = None,
  error_stream: TextIO | None = None,
) -> int:
  """Execute incremental `check`, `deep`, `fix`, or `fix-lint-rust`; return 0, 1, or 2."""
  stderr = sys.stderr if error_stream is None else error_stream
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  options = parse_cli_args(sys.argv[1:] if argv is None else argv, default_root=resolved_root)
  if options is None:
    stderr.write(f"{USAGE}\n")
    return 2

  is_ci = os.environ.get("CI", "").strip().lower() in {"1", "true", "yes"}
  cache_dir = options.repo_root / DEFAULT_CACHE_DIR_PATH
  file_cache = FileHashCache.load(cache_dir / FILES_CACHE_FILENAME)
  use_color = os.environ.get("NO_COLOR", "") == "" and stderr.isatty()
  context = _RunContext(options, cache_dir, file_cache, is_ci, use_color, stderr)
  try:
    config_relative_path = config.DEFAULT_CONFIG_PATH.relative_to(config.REPO_ROOT)
    loaded_config = load_config(options.repo_root / config_relative_path, options.repo_root)
    return _execute_mode(context, loaded_config)
  except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
    stderr.write(f"check runner error: {error}\n")
    return 1
  finally:
    if not is_ci:
      file_cache.save()


def parse_cli_args(
  raw_args: Sequence[str],
  *,
  default_root: Path | None = None,
) -> CliOptions | None:
  """Parse command-line options for check/fix execution without exiting the process."""
  resolved_default = config.REPO_ROOT if default_root is None else default_root
  default_jobs = str(min(DEFAULT_MAX_WORKERS, max(2, os.cpu_count() or 4)))
  parser = argparse.ArgumentParser(prog="check", add_help=False, allow_abbrev=False)
  parser.add_argument("mode")
  parser.add_argument("--all", dest="run_all", action="store_true")
  parser.add_argument("--explain", action="store_true")
  parser.add_argument("-j", "--jobs", default=default_jobs)
  parser.add_argument("--root", default=None)
  try:
    parsed_args = parser.parse_args(raw_args, namespace=_ParsedArgs())
  except SystemExit:
    return None
  valid_jobs = (
    parsed_args.jobs.isascii() and parsed_args.jobs.isdigit() and int(parsed_args.jobs) >= 1
  )
  if (
    parsed_args.mode not in {"check", "deep", "fix", "fix-lint-rust"}
    or not valid_jobs
    or parsed_args.root == ""
  ):
    return None
  root = Path(parsed_args.root).resolve() if parsed_args.root else resolved_default
  return CliOptions(
    parsed_args.mode, parsed_args.run_all, parsed_args.explain, int(parsed_args.jobs), root
  )


def run_process(
  argv: Sequence[str],
  *,
  repo_root: Path,
  env: Mapping[str, str] | None = None,
  timeout: float = COMMAND_TIMEOUT_SECONDS,
) -> CommandResult:
  """Execute one shell-free command with CWD-safe PATH binary resolution and bounded timeout."""
  if not argv:
    return CommandResult(1, "", "Empty command")
  token = argv[0]
  if Path(token).is_absolute() or "/" in token or "\\" in token:
    full = Path(token) if Path(token).is_absolute() else (repo_root / token)
    if not full.is_file():
      message = f"Executable not found: {full}"
      raise FileNotFoundError(message)
    exe = str(full)
  else:
    exe = git_cli.resolve_executable(token)
  completed = subprocess.run(
    [exe, *argv[1:]],
    cwd=repo_root,
    env=_build_sanitized_env(env),
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=timeout,
  )
  return CommandResult(completed.returncode, completed.stdout, completed.stderr)


class _ParsedArgs(argparse.Namespace):
  mode: str = ""
  run_all: bool = False
  explain: bool = False
  jobs: str = "4"
  root: str | None = None


@dataclasses.dataclass(frozen=True)
class _RunContext:
  options: CliOptions
  cache_dir: Path
  file_cache: FileHashCache
  is_ci: bool
  use_color: bool
  stderr: TextIO


@dataclasses.dataclass
class _DagState:
  config: CiConfig
  exec_map: dict[str, NodeSpec]
  verdicts: dict[str, CacheVerdict]
  pending: dict[str, set[str]]
  dependents: dict[str, set[str]]
  in_flight: dict[concurrent.futures.Future[tuple[int, float, str]], str]
  skipped: set[str]
  passed: list[NodeSpec]
  tarski_bin: Path
  is_fix: bool
  cached_count: int = 0
  failed_count: int = 0
  tarski_ready: bool = False
  stage1_refreshed: bool = False


def _build_sanitized_env(overrides: Mapping[str, str] | None) -> dict[str, str] | None:
  has_git_vars = bool(os.environ.keys() & git_cli.GIT_REPO_ENV_VARS)
  if not overrides and not has_git_vars:
    return None
  raw_items = (*os.environ.items(), *(overrides.items() if overrides else ()))
  return {
    key: value
    for key, value in raw_items
    if key not in git_cli.GIT_REPO_ENV_VARS and not (os.name == "nt" and value == "")
  }


def _execute_mode(context: _RunContext, ci_config: CiConfig) -> int:
  started = time.monotonic()
  all_files, dir_digest = walk_repo_tree(context.options.repo_root)
  tarski_bin = resolve_local_tarski_path(context.options.repo_root)
  if context.options.mode == "check":
    nodes = build_check_nodes(
      ci_config, context.options.repo_root, all_files, tarski_bin, dir_digest=dir_digest
    )
    out_keys = [
      display_output_path(p, context.options.repo_root) for n in nodes for p in n.expected_outputs
    ]
    context.file_cache.prune_missing((*all_files, *out_keys))
    state = _init_check_state(context, ci_config, nodes, tarski_bin)
  elif context.options.mode == "deep":
    nodes = build_deep_nodes(
      ci_config, context.options.repo_root, all_files, tarski_bin, dir_digest=dir_digest
    )
    state = _init_check_state(context, ci_config, nodes, tarski_bin)
  else:
    context.file_cache.prune_missing(all_files)
    stages = build_fix_stages(
      ci_config,
      context.options.repo_root,
      all_files,
      tarski_bin,
      rust_only=(context.options.mode == "fix-lint-rust"),
    )
    state = _init_fix_state(ci_config, stages, tarski_bin)
  return _run_dag(context, state, started)


def _init_check_state(
  context: _RunContext,
  ci_config: CiConfig,
  nodes: Sequence[NodeSpec],
  tarski_bin: Path,
) -> _DagState:
  verdicts = {n.id: _evaluate_node(context, n) for n in nodes}
  if context.options.explain:
    for n in nodes:
      _emit_explain(context, n.id, verdicts[n.id])
  exec_map = {n.id: n for n in nodes}
  stale_ids = {n.id for n in nodes if not verdicts[n.id].hit}
  pending: dict[str, set[str]] = {}
  dependents: dict[str, set[str]] = {}
  for node_id in stale_ids:
    deps: set[str] = {dep for dep in exec_map[node_id].needs if dep in stale_ids}
    pending[node_id] = deps
    for dep in deps:
      dependents.setdefault(dep, set()).add(node_id)
  cached = len(nodes) - len(stale_ids)
  return _DagState(
    ci_config, exec_map, verdicts, pending, dependents, {}, set(), [], tarski_bin, False, cached
  )


def _init_fix_state(
  ci_config: CiConfig,
  stages: Sequence[tuple[NodeSpec, ...]],
  tarski_bin: Path,
) -> _DagState:
  exec_map: dict[str, NodeSpec] = {}
  pending: dict[str, set[str]] = {}
  dependents: dict[str, set[str]] = {}
  previous_ids: tuple[str, ...] = ()
  for stage in stages:
    for node in stage:
      linked = dataclasses.replace(node, needs=previous_ids)
      exec_map[linked.id] = linked
      pending[linked.id] = set(previous_ids)
      for dep in previous_ids:
        dependents.setdefault(dep, set()).add(linked.id)
    previous_ids = tuple(n.id for n in stage)
  return _DagState(ci_config, exec_map, {}, pending, dependents, {}, set(), [], tarski_bin, True)


def _run_dag(context: _RunContext, state: _DagState, started: float) -> int:
  with concurrent.futures.ThreadPoolExecutor(max_workers=context.options.jobs) as pool:
    if not _enqueue_ready(context, pool, state):
      return 1
    while state.in_flight:
      done, _ = concurrent.futures.wait(
        state.in_flight, return_when=concurrent.futures.FIRST_COMPLETED
      )
      for future in done:
        node_id = state.in_flight.pop(future)
        exit_code, elapsed_s, out = future.result()
        _emit_outcome(context, node_id, exit_code, elapsed_s, out)
        if exit_code == 0:
          _on_node_pass(context, state, node_id)
          if not _enqueue_ready(context, pool, state):
            return 1
        else:
          state.failed_count += 1
          _mark_failed(context, state, node_id)

  if state.is_fix and not state.failed_count and not context.is_ci:
    for node in state.passed:
      _restamp_fix_node(context, node, force_rehash=False)
  elapsed = time.monotonic() - started
  ran = len(state.passed)
  if state.failed_count:
    skip_n = len(state.skipped)
    check_detail = (
      f"{state.failed_count} failed, {ran} passed, {state.cached_count} cached, {skip_n} skipped"
    )
    detail = f"{ran} ran, {state.cached_count} cached" if state.is_fix else check_detail
    context.stderr.write(f"{context.options.mode}: FAILED ({detail}) in {elapsed:.2f}s\n")
    return 1
  context.stderr.write(
    f"{context.options.mode}: {ran} ran, {state.cached_count} cached in {elapsed:.2f}s\n"
  )
  return 0


def _enqueue_ready(
  context: _RunContext,
  pool: concurrent.futures.ThreadPoolExecutor,
  state: _DagState,
) -> bool:
  while ready := sorted(k for k, deps in state.pending.items() if not deps):
    if (
      state.is_fix
      and not state.stage1_refreshed
      and not (set(ready) & STAGE1_GENERATOR_IDS)
      and not (set(state.in_flight.values()) & STAGE1_GENERATOR_IDS)
    ):
      state.stage1_refreshed = True
      if any(n.id in STAGE1_GENERATOR_IDS for n in state.passed):
        _refresh_fix_inputs_after_generators(context, state)
    for node_id in ready:
      del state.pending[node_id]
      node = state.exec_map[node_id]
      if state.is_fix:
        verdict = _evaluate_node(context, node)
        state.verdicts[node_id] = verdict
        if context.options.explain:
          _emit_explain(context, node_id, verdict)
        if verdict.hit:
          state.cached_count += 1
          _unlock_children(state, node_id)
          continue
      if node.uses_tarski and not state.tarski_ready:
        if (error := _ensure_tarski_built(context.options.repo_root, state.tarski_bin)) is not None:
          context.stderr.write(f"{context.options.mode}: tarski build failed:\n{error}\n")
          return False
        state.tarski_ready = True
      types_ts_ran = any(p.id == "check-types-ts" for p in state.passed)
      state.in_flight[pool.submit(_exec_node, context, node, skip_vsix_tsc=types_ts_ran)] = node_id
  return True


def _refresh_fix_inputs_after_generators(context: _RunContext, state: _DagState) -> None:
  all_files, _ = walk_repo_tree(context.options.repo_root)
  context.file_cache.prune_missing(all_files)
  rebuilt = build_fix_stages(
    state.config,
    context.options.repo_root,
    all_files,
    state.tarski_bin,
    rust_only=(context.options.mode == "fix-lint-rust"),
  )
  fresh_inputs = {n.id: n.input_files for stage in rebuilt for n in stage}
  for node_id, current in list(state.exec_map.items()):
    if node_id in fresh_inputs:
      state.exec_map[node_id] = dataclasses.replace(current, input_files=fresh_inputs[node_id])
  state.passed = [
    dataclasses.replace(n, input_files=fresh_inputs[n.id]) if n.id in fresh_inputs else n
    for n in state.passed
  ]
  for node in state.passed:
    if not context.is_ci:
      _restamp_fix_node(context, node, force_rehash=True)


def _on_node_pass(context: _RunContext, state: _DagState, node_id: str) -> None:
  node = state.exec_map[node_id]
  state.passed.append(node)
  if not context.is_ci:
    if state.is_fix:
      _restamp_fix_node(context, node, force_rehash=True)
    else:
      verdict = state.verdicts[node_id]
      out_hashes = context.file_cache.hash_paths(
        context.options.repo_root, node.expected_outputs, force_rehash=True
      )
      save_stamp(
        context.cache_dir / f"{node_id}.json",
        node_id,
        verdict.digest,
        verdict.stamped_inputs,
        out_hashes,
      )
  _unlock_children(state, node_id)


def _unlock_children(state: _DagState, node_id: str) -> None:
  for child in state.dependents.get(node_id, ()):
    if child in state.pending:
      state.pending[child].discard(node_id)


def _mark_failed(context: _RunContext, state: _DagState, failed_id: str) -> None:
  for victim in (failed_id, *state.dependents.get(failed_id, ())):
    if victim != failed_id and victim not in state.skipped:
      state.skipped.add(victim)
      state.pending.pop(victim, None)
      _mark_failed(context, state, victim)
    if not context.is_ci:
      delete_stamp(context.cache_dir / f"{victim}.json")


def _evaluate_node(context: _RunContext, node: NodeSpec) -> CacheVerdict:
  raw_in = context.file_cache.hash_files(context.options.repo_root, node.input_files)
  out_hashes = context.file_cache.hash_paths(context.options.repo_root, node.expected_outputs)
  digest, stamped_in = compute_node_digest(
    node.id,
    commands=node.commands,
    env=node.env,
    raw_inputs=raw_in,
    extra_tokens=node.extra_tokens,
  )
  force = (
    "CI"
    if context.is_ci
    else ("--all" if context.options.run_all else ("uncached" if node.always_run else None))
  )
  target = StampTarget(
    context.options.repo_root,
    context.cache_dir / f"{node.id}.json",
    expected_outputs=node.expected_outputs,
    output_hashes=out_hashes,
    require_vsix_archive=node.require_vsix_archive,
  )
  return evaluate_stamp(target, digest, stamped_in, force_reason=force)


def _restamp_fix_node(context: _RunContext, node: NodeSpec, *, force_rehash: bool) -> None:
  raw_in = context.file_cache.hash_files(
    context.options.repo_root, node.input_files, force_rehash=force_rehash
  )
  digest, stamped_in = compute_node_digest(
    node.id,
    commands=node.commands,
    env=node.env,
    raw_inputs=raw_in,
    extra_tokens=node.extra_tokens,
  )
  save_stamp(context.cache_dir / f"{node.id}.json", node.id, digest, stamped_in)


def _exec_node(
  context: _RunContext,
  node: NodeSpec,
  *,
  skip_vsix_tsc: bool = False,
) -> tuple[int, float, str]:
  started = time.monotonic()
  try:
    if node.clippy_fix is not None:
      result = _run_check_first_clippy(
        node.clippy_fix[0], node.clippy_fix[1], node.env, context.options.repo_root
      )
      return result.returncode, time.monotonic() - started, _combine_output(result)
    chunks: list[str] = []
    for command in node.commands:
      if (
        skip_vsix_tsc
        and node.skip_vsix_tsc_if_built
        and command == VSIX_TSC_COMMAND
        and (context.options.repo_root / VSIX_ENTRY_PATH).is_file()
      ):
        continue
      argv = shlex.split(command, posix=True)
      if (
        node.id == "check-spelling"
        and context.options.run_all
        and "--cache" in argv
        and "--cache-reset" not in argv
      ):
        argv.append("--cache-reset")
      result = run_process(argv, repo_root=context.options.repo_root, env=node.env)
      if text := _combine_output(result):
        chunks.append(text)
      if result.returncode != 0:
        return result.returncode, time.monotonic() - started, "\n".join(chunks)
  except (OSError, subprocess.SubprocessError) as error:
    return 1, time.monotonic() - started, str(error)
  return 0, time.monotonic() - started, "\n".join(chunks)


def _run_check_first_clippy(
  manifest: str | None,
  features: tuple[str, ...],
  env: Mapping[str, str],
  repo_root: Path,
) -> CommandResult:
  base = ("cargo", "clippy", "--locked", *(("--manifest-path", manifest) if manifest else ()))
  check_tail = ["--workspace", "--all-targets", "--message-format=json", "--", "-D", "warnings"]
  check_result = run_process((*base, *features, *check_tail), repo_root=repo_root, env=env)
  packages, rendered = parse_machine_applicable_packages(check_result.stdout)
  if not packages:
    error_text = "\n".join(rendered) or check_result.stderr or check_result.stdout
    return (
      CommandResult(0, "", "")
      if check_result.returncode == 0
      else CommandResult(check_result.returncode, "", error_text)
    )
  errors: list[str] = []
  fix_tail = ["--all-targets", "--allow-dirty", "--allow-staged"]
  for package in packages:
    package_features = scope_clippy_features_for_package(features, package)
    result = run_process(
      (*base, "--fix", "-p", package, *package_features, *fix_tail), repo_root=repo_root, env=env
    )
    if text := _combine_output(result):
      errors.append(text)
    if result.returncode != 0:
      return CommandResult(result.returncode, "", "\n".join(errors))

  verify = run_process((*base, *features, *check_tail), repo_root=repo_root, env=env)
  if verify.returncode == 0:
    return CommandResult(0, "", "\n".join(errors))
  _, post_rendered = parse_machine_applicable_packages(verify.stdout)
  post_error = "\n".join(post_rendered) or verify.stderr or verify.stdout
  return CommandResult(verify.returncode, "", "\n".join([*errors, post_error]).strip())


def _ensure_tarski_built(repo_root: Path, tarski_bin: Path) -> str | None:
  if os.environ.get("TARSKI_BIN", "").strip() and tarski_bin.is_file():
    return None
  tarski_dir = repo_root / "tools/tarski"
  if tarski_bin.is_file():
    mtime = tarski_bin.stat().st_mtime
    crates = list((tarski_dir / "crates").rglob("*")) if (tarski_dir / "crates").is_dir() else []
    stale = any(
      p.is_file() and p.suffix in {".rs", ".toml", ".lock"} and p.stat().st_mtime > mtime
      for p in (tarski_dir / "Cargo.toml", tarski_dir / "Cargo.lock", *crates)
    )
    if not tarski_dir.is_dir() or not stale:
      return None
  command = [
    "cargo",
    "build",
    "--quiet",
    "--locked",
    "--manifest-path",
    TARSKI_MANIFEST_PATH,
    "--bin",
    "tarski",
  ]
  result = run_process(command, repo_root=repo_root)
  return (
    None if result.returncode == 0 else (_combine_output(result) or f"exit {result.returncode}")
  )


def _emit_explain(context: _RunContext, node_id: str, verdict: CacheVerdict) -> None:
  code, label = ("32", "HIT ") if verdict.hit else ("33", "RUN ")
  tag = f"\x1b[{code}m{label}\x1b[0m" if context.use_color else label
  context.stderr.write(f"  {tag} {node_id}: {verdict.reason}\n")


def _emit_outcome(
  context: _RunContext, node_id: str, exit_code: int, elapsed_s: float, output: str
) -> None:
  if exit_code == 0:
    ok_tag = "\x1b[32mOK  \x1b[0m" if context.use_color else "OK  "
    context.stderr.write(f"  {ok_tag} {node_id} ({elapsed_s:.2f}s)\n")
    return
  fail_tag = "\x1b[31mFAIL\x1b[0m" if context.use_color else "FAIL"
  context.stderr.write(f"  {fail_tag} {node_id} (exit {exit_code}, {elapsed_s:.2f}s)\n")
  if output:
    context.stderr.write(f"{output}\n")


def _combine_output(result: CommandResult) -> str:
  return "\n".join(part.strip() for part in (result.stdout, result.stderr) if part.strip())
