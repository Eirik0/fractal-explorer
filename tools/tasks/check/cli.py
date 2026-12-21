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
from tools.ci.config import CiConfig, load_config
from tools.tasks.check.cache import (
  DEFAULT_CACHE_DIR_REL,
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
  TARSKI_MANIFEST_REL,
  VSIX_ENTRY_REL,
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
  err_stream: TextIO | None = None,
) -> int:
  """Execute incremental `check`, `deep`, `fix`, or `fix-lint-rust`; return 0, 1, or 2."""
  stderr = sys.stderr if err_stream is None else err_stream
  resolved_root = config.REPO_ROOT if repo_root is None else repo_root
  opts = parse_cli_args(sys.argv[1:] if argv is None else argv, default_root=resolved_root)
  if opts is None:
    stderr.write(f"{USAGE}\n")
    return 2

  is_ci = os.environ.get("CI", "").strip().lower() in {"1", "true", "yes"}
  cache_dir = opts.repo_root / DEFAULT_CACHE_DIR_REL
  file_cache = FileHashCache.load(cache_dir / FILES_CACHE_FILENAME)
  use_color = os.environ.get("NO_COLOR", "") == "" and stderr.isatty()
  ctx = _RunCtx(opts, cache_dir, file_cache, is_ci, use_color, stderr)
  try:
    cfg_rel = config.DEFAULT_CONFIG_PATH.relative_to(config.REPO_ROOT)
    cfg = load_config(opts.repo_root / cfg_rel, opts.repo_root)
    return _execute_mode(ctx, cfg)
  except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as err:
    stderr.write(f"check runner error: {err}\n")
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
    ns = parser.parse_args(raw_args, namespace=_ParsedNs())
  except SystemExit:
    return None
  valid_jobs = ns.jobs.isascii() and ns.jobs.isdigit() and int(ns.jobs) >= 1
  if ns.mode not in {"check", "deep", "fix", "fix-lint-rust"} or not valid_jobs or ns.root == "":
    return None
  root = Path(ns.root).resolve() if ns.root else resolved_default
  return CliOptions(ns.mode, ns.run_all, ns.explain, int(ns.jobs), root)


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
  tok = argv[0]
  if Path(tok).is_absolute() or "/" in tok or "\\" in tok:
    full = Path(tok) if Path(tok).is_absolute() else (repo_root / tok)
    if not full.is_file():
      msg = f"Executable not found: {full}"
      raise FileNotFoundError(msg)
    exe = str(full)
  else:
    exe = git_cli.resolve_executable(tok)
  proc = subprocess.run(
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
  return CommandResult(proc.returncode, proc.stdout, proc.stderr)


class _ParsedNs(argparse.Namespace):
  mode: str = ""
  run_all: bool = False
  explain: bool = False
  jobs: str = "4"
  root: str | None = None


@dataclasses.dataclass(frozen=True)
class _RunCtx:
  opts: CliOptions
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
    key: val
    for key, val in raw_items
    if key not in git_cli.GIT_REPO_ENV_VARS and not (os.name == "nt" and val == "")
  }


def _execute_mode(ctx: _RunCtx, config: CiConfig) -> int:
  started = time.monotonic()
  all_files, dir_digest = walk_repo_tree(ctx.opts.repo_root)
  t_bin = resolve_local_tarski_path(ctx.opts.repo_root)
  if ctx.opts.mode == "check":
    nodes = build_check_nodes(config, ctx.opts.repo_root, all_files, t_bin, dir_digest=dir_digest)
    out_keys = [
      display_output_path(p, ctx.opts.repo_root) for n in nodes for p in n.expected_outputs
    ]
    ctx.file_cache.prune_missing((*all_files, *out_keys))
    state = _init_check_state(ctx, config, nodes, t_bin)
  elif ctx.opts.mode == "deep":
    nodes = build_deep_nodes(config, ctx.opts.repo_root, all_files, t_bin, dir_digest=dir_digest)
    state = _init_check_state(ctx, config, nodes, t_bin)
  else:
    ctx.file_cache.prune_missing(all_files)
    stages = build_fix_stages(
      config, ctx.opts.repo_root, all_files, t_bin, rust_only=(ctx.opts.mode == "fix-lint-rust")
    )
    state = _init_fix_state(config, stages, t_bin)
  return _run_dag(ctx, state, started)


def _init_check_state(
  ctx: _RunCtx,
  config: CiConfig,
  nodes: Sequence[NodeSpec],
  t_bin: Path,
) -> _DagState:
  verdicts = {n.id: _evaluate_node(ctx, n) for n in nodes}
  if ctx.opts.explain:
    for n in nodes:
      _emit_explain(ctx, n.id, verdicts[n.id])
  exec_map = {n.id: n for n in nodes}
  stale_ids = {n.id for n in nodes if not verdicts[n.id].hit}
  pending: dict[str, set[str]] = {}
  dependents: dict[str, set[str]] = {}
  for nid in stale_ids:
    deps: set[str] = {dep for dep in exec_map[nid].needs if dep in stale_ids}
    pending[nid] = deps
    for dep in deps:
      dependents.setdefault(dep, set()).add(nid)
  cached = len(nodes) - len(stale_ids)
  return _DagState(
    config, exec_map, verdicts, pending, dependents, {}, set(), [], t_bin, False, cached
  )


def _init_fix_state(
  config: CiConfig,
  stages: Sequence[tuple[NodeSpec, ...]],
  t_bin: Path,
) -> _DagState:
  exec_map: dict[str, NodeSpec] = {}
  pending: dict[str, set[str]] = {}
  dependents: dict[str, set[str]] = {}
  prev_ids: tuple[str, ...] = ()
  for stage in stages:
    for node in stage:
      linked = dataclasses.replace(node, needs=prev_ids)
      exec_map[linked.id] = linked
      pending[linked.id] = set(prev_ids)
      for dep in prev_ids:
        dependents.setdefault(dep, set()).add(linked.id)
    prev_ids = tuple(n.id for n in stage)
  return _DagState(config, exec_map, {}, pending, dependents, {}, set(), [], t_bin, True)


def _run_dag(ctx: _RunCtx, state: _DagState, started: float) -> int:
  with concurrent.futures.ThreadPoolExecutor(max_workers=ctx.opts.jobs) as pool:
    if not _enqueue_ready(ctx, pool, state):
      return 1
    while state.in_flight:
      done, _ = concurrent.futures.wait(
        state.in_flight, return_when=concurrent.futures.FIRST_COMPLETED
      )
      for fut in done:
        nid = state.in_flight.pop(fut)
        rc, elapsed_s, out = fut.result()
        _emit_outcome(ctx, nid, rc, elapsed_s, out)
        if rc == 0:
          _on_node_pass(ctx, state, nid)
          if not _enqueue_ready(ctx, pool, state):
            return 1
        else:
          state.failed_count += 1
          _mark_failed(ctx, state, nid)

  if state.is_fix and not state.failed_count and not ctx.is_ci:
    for node in state.passed:
      _restamp_fix_node(ctx, node, force_rehash=False)
  elapsed = time.monotonic() - started
  ran = len(state.passed)
  if state.failed_count:
    skip_n = len(state.skipped)
    check_detail = (
      f"{state.failed_count} failed, {ran} passed, {state.cached_count} cached, {skip_n} skipped"
    )
    detail = f"{ran} ran, {state.cached_count} cached" if state.is_fix else check_detail
    ctx.stderr.write(f"{ctx.opts.mode}: FAILED ({detail}) in {elapsed:.2f}s\n")
    return 1
  ctx.stderr.write(f"{ctx.opts.mode}: {ran} ran, {state.cached_count} cached in {elapsed:.2f}s\n")
  return 0


def _enqueue_ready(
  ctx: _RunCtx,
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
        _refresh_fix_inputs_after_generators(ctx, state)
    for nid in ready:
      del state.pending[nid]
      node = state.exec_map[nid]
      if state.is_fix:
        verdict = _evaluate_node(ctx, node)
        state.verdicts[nid] = verdict
        if ctx.opts.explain:
          _emit_explain(ctx, nid, verdict)
        if verdict.hit:
          state.cached_count += 1
          _unlock_children(state, nid)
          continue
      if node.uses_tarski and not state.tarski_ready:
        if (err := _ensure_tarski_built(ctx.opts.repo_root, state.tarski_bin)) is not None:
          ctx.stderr.write(f"{ctx.opts.mode}: tarski build failed:\n{err}\n")
          return False
        state.tarski_ready = True
      types_ts_ran = any(p.id == "check-types-ts" for p in state.passed)
      state.in_flight[pool.submit(_exec_node, ctx, node, skip_vsix_tsc=types_ts_ran)] = nid
  return True


def _refresh_fix_inputs_after_generators(ctx: _RunCtx, state: _DagState) -> None:
  all_files, _ = walk_repo_tree(ctx.opts.repo_root)
  ctx.file_cache.prune_missing(all_files)
  rebuilt = build_fix_stages(
    state.config,
    ctx.opts.repo_root,
    all_files,
    state.tarski_bin,
    rust_only=(ctx.opts.mode == "fix-lint-rust"),
  )
  fresh_inputs = {n.id: n.input_files for stage in rebuilt for n in stage}
  for nid, cur in list(state.exec_map.items()):
    if nid in fresh_inputs:
      state.exec_map[nid] = dataclasses.replace(cur, input_files=fresh_inputs[nid])
  state.passed = [
    dataclasses.replace(n, input_files=fresh_inputs[n.id]) if n.id in fresh_inputs else n
    for n in state.passed
  ]
  for node in state.passed:
    if not ctx.is_ci:
      _restamp_fix_node(ctx, node, force_rehash=True)


def _on_node_pass(ctx: _RunCtx, state: _DagState, nid: str) -> None:
  node = state.exec_map[nid]
  state.passed.append(node)
  if not ctx.is_ci:
    if state.is_fix:
      _restamp_fix_node(ctx, node, force_rehash=True)
    else:
      verdict = state.verdicts[nid]
      out_hashes = ctx.file_cache.hash_paths(
        ctx.opts.repo_root, node.expected_outputs, force_rehash=True
      )
      save_stamp(
        ctx.cache_dir / f"{nid}.json", nid, verdict.digest, verdict.stamped_inputs, out_hashes
      )
  _unlock_children(state, nid)


def _unlock_children(state: _DagState, nid: str) -> None:
  for child in state.dependents.get(nid, ()):
    if child in state.pending:
      state.pending[child].discard(nid)


def _mark_failed(ctx: _RunCtx, state: _DagState, failed_id: str) -> None:
  for victim in (failed_id, *state.dependents.get(failed_id, ())):
    if victim != failed_id and victim not in state.skipped:
      state.skipped.add(victim)
      state.pending.pop(victim, None)
      _mark_failed(ctx, state, victim)
    if not ctx.is_ci:
      delete_stamp(ctx.cache_dir / f"{victim}.json")


def _evaluate_node(ctx: _RunCtx, node: NodeSpec) -> CacheVerdict:
  raw_in = ctx.file_cache.hash_files(ctx.opts.repo_root, node.input_files)
  out_hashes = ctx.file_cache.hash_paths(ctx.opts.repo_root, node.expected_outputs)
  digest, stamped_in = compute_node_digest(
    node.id,
    commands=node.commands,
    env=node.env,
    raw_inputs=raw_in,
    extra_tokens=node.extra_tokens,
  )
  force = (
    "CI"
    if ctx.is_ci
    else ("--all" if ctx.opts.run_all else ("uncached" if node.always_run else None))
  )
  target = StampTarget(
    ctx.opts.repo_root,
    ctx.cache_dir / f"{node.id}.json",
    expected_outputs=node.expected_outputs,
    output_hashes=out_hashes,
    require_vsix_archive=node.require_vsix_archive,
  )
  return evaluate_stamp(target, digest, stamped_in, force_reason=force)


def _restamp_fix_node(ctx: _RunCtx, node: NodeSpec, *, force_rehash: bool) -> None:
  raw_in = ctx.file_cache.hash_files(
    ctx.opts.repo_root, node.input_files, force_rehash=force_rehash
  )
  digest, stamped_in = compute_node_digest(
    node.id,
    commands=node.commands,
    env=node.env,
    raw_inputs=raw_in,
    extra_tokens=node.extra_tokens,
  )
  save_stamp(ctx.cache_dir / f"{node.id}.json", node.id, digest, stamped_in)


def _exec_node(
  ctx: _RunCtx,
  node: NodeSpec,
  *,
  skip_vsix_tsc: bool = False,
) -> tuple[int, float, str]:
  started = time.monotonic()
  try:
    if node.clippy_fix is not None:
      res = _run_check_first_clippy(
        node.clippy_fix[0], node.clippy_fix[1], node.env, ctx.opts.repo_root
      )
      return res.returncode, time.monotonic() - started, _combine_output(res)
    chunks: list[str] = []
    for cmd in node.commands:
      if (
        skip_vsix_tsc
        and node.skip_vsix_tsc_if_built
        and cmd == VSIX_TSC_COMMAND
        and (ctx.opts.repo_root / VSIX_ENTRY_REL).is_file()
      ):
        continue
      argv = shlex.split(cmd, posix=True)
      if (
        node.id == "check-spelling"
        and ctx.opts.run_all
        and "--cache" in argv
        and "--cache-reset" not in argv
      ):
        argv.append("--cache-reset")
      res = run_process(argv, repo_root=ctx.opts.repo_root, env=node.env)
      if text := _combine_output(res):
        chunks.append(text)
      if res.returncode != 0:
        return res.returncode, time.monotonic() - started, "\n".join(chunks)
  except (OSError, subprocess.SubprocessError) as err:
    return 1, time.monotonic() - started, str(err)
  return 0, time.monotonic() - started, "\n".join(chunks)


def _run_check_first_clippy(
  manifest: str | None,
  feats: tuple[str, ...],
  env: Mapping[str, str],
  repo_root: Path,
) -> CommandResult:
  base = ("cargo", "clippy", "--locked", *(("--manifest-path", manifest) if manifest else ()))
  chk_tail = ["--workspace", "--all-targets", "--message-format=json", "--", "-D", "warnings"]
  chk = run_process((*base, *feats, *chk_tail), repo_root=repo_root, env=env)
  pkgs, rendered = parse_machine_applicable_packages(chk.stdout)
  if not pkgs:
    err_txt = "\n".join(rendered) or chk.stderr or chk.stdout
    return (
      CommandResult(0, "", "")
      if chk.returncode == 0
      else CommandResult(chk.returncode, "", err_txt)
    )
  errs: list[str] = []
  fix_tail = ["--all-targets", "--allow-dirty", "--allow-staged"]
  for pkg in pkgs:
    pkg_feats = scope_clippy_features_for_package(feats, pkg)
    res = run_process(
      (*base, "--fix", "-p", pkg, *pkg_feats, *fix_tail), repo_root=repo_root, env=env
    )
    if text := _combine_output(res):
      errs.append(text)
    if res.returncode != 0:
      return CommandResult(res.returncode, "", "\n".join(errs))

  verify = run_process((*base, *feats, *chk_tail), repo_root=repo_root, env=env)
  if verify.returncode == 0:
    return CommandResult(0, "", "\n".join(errs))
  _, post_rendered = parse_machine_applicable_packages(verify.stdout)
  post_err = "\n".join(post_rendered) or verify.stderr or verify.stdout
  return CommandResult(verify.returncode, "", "\n".join([*errs, post_err]).strip())


def _ensure_tarski_built(repo_root: Path, tarski_bin: Path) -> str | None:
  if os.environ.get("TARSKI_BIN", "").strip() and tarski_bin.is_file():
    return None
  t_dir = repo_root / "tools/tarski"
  if tarski_bin.is_file():
    mtime = tarski_bin.stat().st_mtime
    crates = list((t_dir / "crates").rglob("*")) if (t_dir / "crates").is_dir() else []
    stale = any(
      p.is_file() and p.suffix in {".rs", ".toml", ".lock"} and p.stat().st_mtime > mtime
      for p in (t_dir / "Cargo.toml", t_dir / "Cargo.lock", *crates)
    )
    if not t_dir.is_dir() or not stale:
      return None
  cmd = [
    "cargo",
    "build",
    "--quiet",
    "--locked",
    "--manifest-path",
    TARSKI_MANIFEST_REL,
    "--bin",
    "tarski",
  ]
  res = run_process(cmd, repo_root=repo_root)
  return None if res.returncode == 0 else (_combine_output(res) or f"exit {res.returncode}")


def _emit_explain(ctx: _RunCtx, nid: str, verdict: CacheVerdict) -> None:
  code, label = ("32", "HIT ") if verdict.hit else ("33", "RUN ")
  tag = f"\x1b[{code}m{label}\x1b[0m" if ctx.use_color else label
  ctx.stderr.write(f"  {tag} {nid}: {verdict.reason}\n")


def _emit_outcome(ctx: _RunCtx, nid: str, rc: int, elapsed_s: float, output: str) -> None:
  if rc == 0:
    ok_tag = "\x1b[32mOK  \x1b[0m" if ctx.use_color else "OK  "
    ctx.stderr.write(f"  {ok_tag} {nid} ({elapsed_s:.2f}s)\n")
    return
  fail_tag = "\x1b[31mFAIL\x1b[0m" if ctx.use_color else "FAIL"
  ctx.stderr.write(f"  {fail_tag} {nid} (exit {rc}, {elapsed_s:.2f}s)\n")
  if output:
    ctx.stderr.write(f"{output}\n")


def _combine_output(res: CommandResult) -> str:
  return "\n".join(part.strip() for part in (res.stdout, res.stderr) if part.strip())
