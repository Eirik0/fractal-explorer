"""Thin standard-library run_workflow bridge delegating review-loop to uv Python 3.15+."""

import json
import os
import shutil
import subprocess
import sys
from collections.abc import Awaitable, Callable, Mapping, Sequence
from pathlib import Path
from typing import cast


SCRIPTS_DIR = Path(__file__).resolve().parent
DEFAULT_REPO_ROOT = SCRIPTS_DIR.parents[3]
ASK_TRAJECTORY_LIMIT = 20
TRAJECTORY_HISTORY_LIMIT = 5
WORKFLOW_STEP_TIMEOUT_SECONDS = 180

type _LogFn = Callable[..., None]
type _PhaseFn = Callable[[str], None]
type _AgentFn = Callable[..., Awaitable[Mapping[str, object]]]
type _TrajectoryFn = Callable[..., Awaitable[Sequence[Mapping[str, object]]]]
type _ParallelFn = Callable[
  [
    Sequence[Mapping[str, object]],
    Callable[[Mapping[str, object]], Awaitable[Mapping[str, object]]],
  ],
  Awaitable[list[Mapping[str, object]]],
]


async def run_review_via_uv(
  runtime: Mapping[str, object],
  repo_root: Path = DEFAULT_REPO_ROOT,
) -> None:
  """Orchestrate run_workflow agents while running all review_loop Python in locked Python 3.15+."""
  log = cast("_LogFn", runtime["log"])
  phase = cast("_PhaseFn", runtime["phase"])
  agent = cast("_AgentFn", runtime["agent"])
  parallel = cast("_ParallelFn", runtime["parallel"])

  phase("Collect Diff, Structural Digest, & Static Checks")
  trajectory_steps = await _collect_raw_trajectory(runtime)
  ask_steps = await _collect_ask_trajectory(runtime)
  prep_payload: dict[str, object] = {
    "args": runtime.get("args"),
    "trajectory_steps": trajectory_steps,
  }
  if ask_steps:
    prep_payload["ask_steps"] = ask_steps
  prep = _invoke_workflow_cli("prepare", prep_payload, repo_root)
  if bool(prep.get("done")):
    _emit_report(cast("Mapping[str, object]", prep["report"]))
    return

  log(str(prep["summary_log"]))
  tasks = cast("list[Mapping[str, object]]", prep["tasks"])

  phase("Parallel Fresh-Context Reviews")
  results = await parallel(
    tasks,
    lambda task: agent(
      str(task["prompt"]),
      schema=cast("Mapping[str, object]", task["schema"]),
      role=str(task["role_title"]),
      type_name="research",
      model=str(task["model"]),
    ),
  )

  phase("Aggregate & Arbitrate Findings")
  agg = _invoke_workflow_cli(
    "aggregate",
    {"state": prep["state"], "stage1_results": results},
    repo_root,
  )
  final = agg if bool(agg.get("done")) else await _run_stage2_arbiter(agent, agg, repo_root)
  log(str(final["final_log"]))
  _emit_report(cast("Mapping[str, object]", final["report"]))


def resolve_uv_executable(*, env: Mapping[str, str] | None = None) -> str:
  """Resolve an absolute CWD-excluding uv executable from PATH or mise shim directories."""
  source_env = os.environ if env is None else env
  cwd_resolved = _try_resolve_dir(Path.cwd())
  for directory in _iter_uv_search_dirs(source_env):
    resolved = _try_resolve_dir(directory)
    if resolved is None or resolved == cwd_resolved:
      continue
    found = shutil.which(str(directory / "uv"))
    if found is not None:
      return found
  msg = "Executable 'uv' not found in absolute PATH or mise shim directories"
  raise FileNotFoundError(msg)


async def _collect_raw_trajectory(runtime: Mapping[str, object]) -> list[dict[str, object]]:
  raw_args = runtime.get("args")
  if not isinstance(raw_args, Mapping):
    return []
  args_map = cast("Mapping[str, object]", raw_args)
  raw_fixes = args_map.get("prior_fixes")
  if (
    _has_explicit_prior_digest(args_map.get("prior_digest"))
    or raw_fixes is None
    or not str(raw_fixes).strip()
  ):
    return []
  trajectory_obj = runtime.get("trajectory")
  if not callable(trajectory_obj):
    return []
  trajectory_fn = cast("_TrajectoryFn", trajectory_obj)
  steps = await trajectory_fn(tools=["run_workflow"], last=TRAJECTORY_HISTORY_LIMIT)
  return [
    {"output": step.get("output")}
    for step in steps
    if isinstance(step, Mapping) and isinstance(step.get("output"), str)
  ]


def _has_explicit_prior_digest(raw_digest: object) -> bool:
  if isinstance(raw_digest, Mapping):
    return True
  return isinstance(raw_digest, str) and bool(raw_digest.strip())


async def _collect_ask_trajectory(runtime: Mapping[str, object]) -> list[dict[str, object]]:
  trajectory_obj = runtime.get("trajectory")
  if not callable(trajectory_obj):
    return []
  trajectory_fn = cast("_TrajectoryFn", trajectory_obj)
  steps = await trajectory_fn(tools=["ask_question"], last=ASK_TRAJECTORY_LIMIT)
  extracted: list[dict[str, object]] = []
  for step in steps:
    if not isinstance(step, Mapping):
      continue
    entry = _sanitize_ask_step(step)
    if entry is not None:
      extracted.append(entry)
  return extracted


def _sanitize_ask_step(step: Mapping[str, object]) -> dict[str, object] | None:
  output = step.get("output")
  raw_args = step.get("args")
  if not isinstance(output, str) or not isinstance(raw_args, Mapping):
    return None
  raw_questions = cast("Mapping[str, object]", raw_args).get("questions")
  if not isinstance(raw_questions, Sequence) or isinstance(raw_questions, (str, bytes)):
    return None
  questions = cast("Sequence[object]", raw_questions)
  if not questions or not isinstance(questions[0], Mapping):
    return None
  q_text = str(cast("Mapping[str, object]", questions[0]).get("question", "")).strip()
  if not q_text:
    return None
  return {"question": q_text, "output": output}


async def _run_stage2_arbiter(
  agent: _AgentFn,
  agg: Mapping[str, object],
  repo_root: Path,
) -> dict[str, object]:
  arb_task = cast("Mapping[str, object]", agg["arbiter_task"])
  arb_raw = await agent(
    str(arb_task["prompt"]),
    schema=cast("Mapping[str, object]", arb_task["schema"]),
    role=str(arb_task["role_title"]),
    type_name="research",
    model=str(arb_task["model"]),
  )
  return _invoke_workflow_cli(
    "arbitrate",
    {"arbiter_state": agg["arbiter_state"], "arbiter_result": arb_raw},
    repo_root,
  )


def _invoke_workflow_cli(
  subcommand: str,
  payload: Mapping[str, object],
  repo_root: Path,
) -> dict[str, object]:
  completed = subprocess.run(
    [
      resolve_uv_executable(),
      "run",
      "--locked",
      "--project",
      str(DEFAULT_REPO_ROOT),
      "python",
      "-m",
      "review_loop.workflow",
      subcommand,
      "--root",
      str(repo_root),
    ],
    input=json.dumps(payload),
    cwd=DEFAULT_REPO_ROOT,
    env=_build_python315_env(),
    check=False,
    capture_output=True,
    text=True,
    encoding="utf-8",
    errors="replace",
    timeout=WORKFLOW_STEP_TIMEOUT_SECONDS,
  )
  if completed.returncode != 0:
    detail = completed.stderr.strip() or completed.stdout.strip()
    suffix = f": {detail}" if detail else ""
    msg = f"review_loop.workflow {subcommand} failed with exit code {completed.returncode}{suffix}"
    raise RuntimeError(msg)
  parsed = _decode_json_value(completed.stdout)
  if not isinstance(parsed, Mapping):
    msg = f"Expected JSON object from review_loop.workflow {subcommand}"
    raise TypeError(msg)
  return {str(k): v for k, v in cast("Mapping[object, object]", parsed).items()}


def _decode_json_value(raw: str) -> object:
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def _iter_uv_search_dirs(env: Mapping[str, str]) -> list[Path]:
  dirs: list[Path] = []
  for entry in env.get("PATH", "").split(os.pathsep):
    cleaned = entry.strip('"') if os.name == "nt" else entry
    if cleaned:
      dirs.append(Path(cleaned))
  local_app_data = env.get("LOCALAPPDATA", "").strip()
  if local_app_data:
    dirs.append(Path(local_app_data) / "mise" / "shims")
  dirs.append(Path.home() / ".local" / "share" / "mise" / "shims")
  return [directory for directory in dirs if directory.is_absolute()]


def _try_resolve_dir(directory: Path) -> Path | None:
  try:
    return directory.resolve()
  except OSError:
    return None


def _build_python315_env() -> dict[str, str]:
  env = dict(os.environ)
  required_paths = [
    str(DEFAULT_REPO_ROOT),
    str(SCRIPTS_DIR),
    str(DEFAULT_REPO_ROOT / ".agents" / "skills" / "socratic-qa" / "scripts"),
  ]
  existing = env.get("PYTHONPATH", "").strip()
  if existing:
    required_paths.append(existing)
  env["PYTHONPATH"] = os.pathsep.join(required_paths)
  return env


def _emit_report(report: Mapping[str, object]) -> None:
  sys.stdout.write(f"{json.dumps(report, indent=2)}\n")
  sys.stdout.flush()
