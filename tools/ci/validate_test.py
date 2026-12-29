"""Unit tests for tools.ci.validate lane DAG, producer separation, and cache-warm parity checks."""

from pathlib import Path

import pytest

from tools.ci import config, schema


BASE_TOML = """
name = "Test CI"
always_trigger_paths = [".github/ci.toml"]

[env]
PYTHON_VERSION = "3.15.3"
RUST_NIGHTLY_TOOLCHAIN = "nightly-2026-12-03"

[toolchains.node]
name = "Setup Node"
uses = "$/.github/actions/setup-node"

[toolchains.cache-miri]
name = "Cache Miri"
uses = "actions/cache@55cc8345863c7cc4c66a329aec7e433d2d1c52a9"
comment = "v6.1.0"

[toolchains.cache-miri.with]
path = ".cache/miri-sysroot"
key = "miri-${{ env.RUST_NIGHTLY_TOOLCHAIN }}-${{ hashFiles('Cargo.toml') }}"

[toolchains.rust-miri]
name = "Setup Rust Miri"
uses = "$/.github/actions/setup-rust"
with = { toolchain = "${{ env.RUST_NIGHTLY_TOOLCHAIN }}", cache = "false" }

[path_groups]
node = ["package.json"]

[[matrix_os]]
name = "ubuntu"
os = "ubuntu-latest"

[[matrix_os]]
name = "windows"
os = "windows-latest"

[[jobs]]
id = "check-s0"
emoji = "🏛️"
toolchains = ["node"]
produces_tool = "tarski"
paths = ["@node"]
step_name = "S0"
run = ["echo s0"]

[[jobs]]
id = "check-consumer"
emoji = "📏"
tool_deps = ["tarski"]
paths = ["src/**"]
step_name = "Consumer"
run = ["echo consumer"]

[[jobs]]
id = "check-other"
emoji = "🐍"
toolchains = ["node", "cache-miri", "rust-miri"]
paths = ["@node"]
step_name = "Other"
run = ["echo other"]
"""


def _prepare_repo(root: Path) -> None:
  for action in ("setup-node", "setup-rust", "setup-tarski"):
    action_dir = root / ".github" / "actions" / action
    action_dir.mkdir(parents=True, exist_ok=True)
    (action_dir / "action.yaml").write_text(f"name: {action}\n", encoding="utf-8")
  (root / ".github" / "ci.toml").write_text("", encoding="utf-8")
  (root / "src").mkdir(exist_ok=True)
  (root / "package.json").write_text("{}\n", encoding="utf-8")
  (root / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
  (root / "rust-toolchain.toml").write_text('[toolchain]\nchannel = "1.96.0"\n', encoding="utf-8")


def test_validate_lanes_forbids_mixing_producer_or_non_consumer_with_tool_consumer(
  tmp_path: Path,
) -> None:
  _prepare_repo(tmp_path)
  mixed_producer_toml = (
    BASE_TOML
    + """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0", "check-consumer", "check-other"]
"""
  )
  with pytest.raises(ValueError, match="cannot mix 'tarski' producer 'check-s0'"):
    config.parse_config(mixed_producer_toml, repo_root=tmp_path, project_toml="")

  mixed_consumer_toml = (
    BASE_TOML
    + """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu", "windows"]
checks = ["check-s0"]

[[lanes]]
id = "static-mixed"
emoji = "🐍"
runners = ["ubuntu"]
checks = ["check-other", "check-consumer"]
"""
  )
  with pytest.raises(ValueError, match="mixes 'tarski' consumer"):
    config.parse_config(mixed_consumer_toml, repo_root=tmp_path, project_toml="")

  split_toml = (
    BASE_TOML
    + """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu", "windows"]
checks = ["check-s0"]

[[lanes]]
id = "static-other"
emoji = "🐍"
runners = ["ubuntu"]
checks = ["check-other"]

[[lanes]]
id = "static-consumer"
emoji = "🧫"
runners = ["ubuntu"]
checks = ["check-consumer"]
"""
  )
  parsed = config.parse_config(split_toml, repo_root=tmp_path, project_toml="")
  legs_by_id = {leg.yaml_id: leg for leg in schema.expand_lane_legs(parsed)}
  assert set(legs_by_id) == {"s0-tarski", "s0-tarski-windows", "static-other", "static-consumer"}
  assert legs_by_id["static-other"].dep_gates == ()
  assert legs_by_id["static-consumer"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="s0-tarski", gate_output="check-s0"),
  )


def test_validate_cache_warm_enforces_env_paths_hash_files_and_workspace_subpath(
  tmp_path: Path,
) -> None:
  _prepare_repo(tmp_path)
  (tmp_path / ".github" / "actions" / "setup-tarski" / "action.yaml").write_text(
    "name: tarski\nruns:\n  using: composite\n  steps:\n"
    "    - run: echo ${{ hashFiles('rust-toolchain.toml', 'src/**') }}\n",
    encoding="utf-8",
  )
  lanes_block = """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu", "windows"]
checks = ["check-s0"]

[[lanes]]
id = "static-other"
emoji = "🐍"
runners = ["ubuntu"]
checks = ["check-other"]

[[lanes]]
id = "static-consumer"
emoji = "🧫"
runners = ["ubuntu"]
checks = ["check-consumer"]
"""
  valid_warm = """
[toolchains.warm-tarski]
name = "Warm tarski"
uses = "$/.github/actions/setup-tarski"

[cache_warm]
name = "Cache Warm"
branches = ["main"]
env = ["RUST_NIGHTLY_TOOLCHAIN", "RUST_STABLE_TOOLCHAIN"]
paths = ["Cargo.toml", "rust-toolchain.toml", "src/**"]

[[cache_warm.jobs]]
id = "warm-tarski"
emoji = "🏛️"
runners = ["ubuntu", "windows"]
toolchains = ["warm-tarski"]

[[cache_warm.jobs]]
id = "warm-nightly"
emoji = "🌙"
runners = ["ubuntu"]

[[cache_warm.jobs.caches]]
id = "miri-cache"
toolchain = "cache-miri"
setup_toolchains = ["rust-miri"]
step_name = "Build miri"
env = { MIRI_SYSROOT = "${{ github.workspace }}/.cache/miri-sysroot" }
run = ['cargo +"$RUST_NIGHTLY_TOOLCHAIN" miri setup']
"""
  parsed = config.parse_config(
    BASE_TOML + lanes_block + valid_warm, repo_root=tmp_path, project_toml=""
  )
  assert parsed.cache_warm is not None
  assert len(parsed.cache_warm.jobs) == 2

  with pytest.raises(ValueError, match="cache_warm must be a TOML table"):
    config.parse_config(
      'cache_warm = "off"\n' + BASE_TOML + lanes_block,
      repo_root=tmp_path,
      project_toml="",
    )

  crates_dir = tmp_path / "crates" / "demo"
  crates_dir.mkdir(parents=True, exist_ok=True)
  (crates_dir / "Cargo.toml").write_text("[package]\nname = 'demo'\n", encoding="utf-8")
  (tmp_path / ".github" / "actions" / "setup-tarski" / "action.yaml").write_text(
    "name: tarski\nruns:\n  using: composite\n  steps:\n"
    "    - run: echo ${{ hashFiles('crates/*/Cargo.toml', '**/*.toml') }}\n",
    encoding="utf-8",
  )
  glob_covered = valid_warm.replace(
    'paths = ["Cargo.toml", "rust-toolchain.toml", "src/**"]',
    'paths = ["Cargo.toml", "crates/**/*.toml", "**/*.toml"]',
  )
  assert (
    config.parse_config(
      BASE_TOML + lanes_block + glob_covered, repo_root=tmp_path, project_toml=""
    ).cache_warm
    is not None
  )
  shallow_glob_uncovered = valid_warm.replace(
    'paths = ["Cargo.toml", "rust-toolchain.toml", "src/**"]',
    'paths = ["Cargo.toml", "crates/*"]',
  )
  with pytest.raises(ValueError, match=r"hashFiles input 'crates/\*/Cargo\.toml' is not covered"):
    config.parse_config(
      BASE_TOML + lanes_block + shallow_glob_uncovered, repo_root=tmp_path, project_toml=""
    )

  (tmp_path / ".github" / "actions" / "setup-tarski" / "action.yaml").write_text(
    "name: tarski\nruns:\n  using: composite\n  steps:\n"
    "    - run: echo ${{ hashFiles('rust-toolchain.toml', 'src/**') }}\n",
    encoding="utf-8",
  )

  full_paths = 'paths = ["Cargo.toml", "rust-toolchain.toml", "src/**"]'
  error_cases: tuple[tuple[str, str], ...] = (
    (
      valid_warm.replace(full_paths, 'paths = ["rust-toolchain.toml", "src/**"]'),
      r"hashFiles input 'Cargo\.toml' is not covered",
    ),
    (
      valid_warm.replace(full_paths, 'paths = ["Cargo.toml", "src/**"]'),
      r"hashFiles input 'rust-toolchain\.toml' is not covered",
    ),
    (
      valid_warm.replace(full_paths, 'paths = ["Cargo.toml", "rust-toolchain.toml", "src/*"]'),
      r"hashFiles input 'src/\*\*' is not covered",
    ),
    (
      valid_warm.replace(
        'env = ["RUST_NIGHTLY_TOOLCHAIN", "RUST_STABLE_TOOLCHAIN"]',
        'env = ["RUST_STABLE_TOOLCHAIN"]',
      ),
      "references env 'RUST_NIGHTLY_TOOLCHAIN' missing from cache_warm.env",
    ),
    (
      valid_warm.replace(
        'env = ["RUST_NIGHTLY_TOOLCHAIN", "RUST_STABLE_TOOLCHAIN"]',
        'env = ["RUST_NIGHTLY_TOOLCHAIN"]',
      ),
      "references env 'RUST_STABLE_TOOLCHAIN' missing from cache_warm.env",
    ),
    (
      valid_warm.replace(
        'env = ["RUST_NIGHTLY_TOOLCHAIN", "RUST_STABLE_TOOLCHAIN"]',
        'env = ["NO_SUCH_ENV"]',
      ),
      "unknown top-level env key 'NO_SUCH_ENV'",
    ),
    (
      valid_warm.replace(".cache/miri-sysroot", ".cache/wrong-sysroot"),
      "must match toolchain 'cache-miri' cache path",
    ),
    (
      valid_warm.replace('runners = ["ubuntu", "windows"]', 'runners = ["macos"]'),
      "unknown runner 'macos'",
    ),
    (
      valid_warm.replace('branches = ["main"]', "branches = []"),
      "must declare at least one branch",
    ),
  )
  for warm_variant, pattern in error_cases:
    with pytest.raises(ValueError, match=pattern):
      config.parse_config(
        BASE_TOML + lanes_block + warm_variant, repo_root=tmp_path, project_toml=""
      )


def test_config_includes_merges_sibling_toml_and_rejects_traversal_and_duplicates(
  tmp_path: Path,
) -> None:
  _prepare_repo(tmp_path)
  lanes_path = tmp_path / ".github" / "ci-workflows.toml"
  lanes_path.write_text(
    """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0"]

[[lanes]]
id = "static-other"
emoji = "🐍"
runners = ["ubuntu"]
checks = ["check-other"]

[[lanes]]
id = "static-consumer"
emoji = "🧫"
runners = ["ubuntu"]
checks = ["check-consumer"]
""",
    encoding="utf-8",
  )
  covered_base = BASE_TOML.replace(
    'always_trigger_paths = [".github/ci.toml"]',
    'always_trigger_paths = [".github/ci.toml", ".github/ci-workflows.toml"]',
  )
  parsed = config.parse_config(
    'includes = ["ci-workflows.toml"]\n' + covered_base,
    repo_root=tmp_path,
    project_toml="",
  )
  assert [lane.id for lane in parsed.lanes] == ["s0-tarski", "static-other", "static-consumer"]

  with pytest.raises(ValueError, match="must be covered by always_trigger_paths"):
    config.parse_config(
      'includes = ["ci-workflows.toml"]\n' + BASE_TOML,
      repo_root=tmp_path,
      project_toml="",
    )

  with pytest.raises(ValueError, match="must stay inside"):
    config.parse_config('includes = ["../escape.toml"]\n' + BASE_TOML, repo_root=tmp_path)

  duplicate_path = tmp_path / ".github" / "duplicate.toml"
  duplicate_path.write_text('name = "Duplicate"\n', encoding="utf-8")
  with pytest.raises(ValueError, match="Duplicate top-level key"):
    config.parse_config('includes = ["duplicate.toml"]\n' + BASE_TOML, repo_root=tmp_path)


def test_validate_lanes_allows_disjoint_runner_shared_id_and_rejects_overlap_or_emoji_drift(
  tmp_path: Path,
) -> None:
  _prepare_repo(tmp_path)
  shared_id_toml = (
    BASE_TOML
    + """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu", "windows"]
checks = ["check-s0"]

[[lanes]]
id = "python"
emoji = "🐍"
runners = ["ubuntu"]
checks = ["check-other"]

[[lanes]]
id = "pytest"
emoji = "🧫"
runners = ["ubuntu"]
checks = ["check-consumer"]

[[lanes]]
id = "pytest"
emoji = "🧫"
runners = ["windows"]
checks = ["check-consumer"]
"""
  )
  parsed = config.parse_config(shared_id_toml, repo_root=tmp_path, project_toml="")
  legs_by_id = {leg.yaml_id: leg for leg in schema.expand_lane_legs(parsed)}
  assert set(legs_by_id) == {
    "s0-tarski",
    "s0-tarski-windows",
    "python",
    "pytest",
    "pytest-windows",
  }
  assert legs_by_id["pytest-windows"].dep_gates == (
    schema.LaneDepGate(dep_yaml_id="s0-tarski-windows", gate_output="check-s0"),
  )

  overlap_toml = shared_id_toml.replace(
    'id = "pytest"\nemoji = "🧫"\nrunners = ["windows"]',
    'id = "pytest"\nemoji = "🧫"\nrunners = ["ubuntu", "windows"]',
  )
  with pytest.raises(ValueError, match="Duplicate expanded lane job id 'pytest'"):
    config.parse_config(overlap_toml, repo_root=tmp_path, project_toml="")

  emoji_drift_toml = shared_id_toml.replace(
    'id = "pytest"\nemoji = "🧫"\nrunners = ["windows"]',
    'id = "pytest"\nemoji = "🐍"\nrunners = ["windows"]',
  )
  with pytest.raises(ValueError, match="declares conflicting emojis"):
    config.parse_config(emoji_drift_toml, repo_root=tmp_path, project_toml="")


def test_validate_lanes_enforces_shard_invariants(tmp_path: Path) -> None:
  _prepare_repo(tmp_path)
  sharded_toml = (
    BASE_TOML
    + """
[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0"]

[[lanes]]
id = "python"
emoji = "🐍"
runners = ["ubuntu"]
shards = 4
env = { CARGO_MUTANTS_SHARD = "${{ matrix.shard }}" }
checks = ["check-other"]

[[lanes]]
id = "pytest"
emoji = "🧫"
runners = ["ubuntu"]
checks = ["check-consumer"]
"""
  )
  parsed = config.parse_config(sharded_toml, repo_root=tmp_path, project_toml="")
  lanes_by_id = {lane.id: lane for lane in parsed.lanes}
  assert lanes_by_id["python"].shards == 4

  with pytest.raises(ValueError, match="shards must be a positive integer"):
    config.parse_config(
      sharded_toml.replace("shards = 4", "shards = 0"),
      repo_root=tmp_path,
      project_toml="",
    )

  with pytest.raises(ValueError, match="shards must be a positive integer"):
    config.parse_config(
      sharded_toml.replace("shards = 4", "shards = true"),
      repo_root=tmp_path,
      project_toml="",
    )

  with pytest.raises(ValueError, match="without wiring '\\$\\{\\{ matrix\\.shard \\}\\}'"):
    config.parse_config(
      sharded_toml.replace('env = { CARGO_MUTANTS_SHARD = "${{ matrix.shard }}" }\n', ""),
      repo_root=tmp_path,
      project_toml="",
    )

  with pytest.raises(ValueError, match="without declaring shards > 1"):
    config.parse_config(
      sharded_toml.replace("shards = 4\n", ""),
      repo_root=tmp_path,
      project_toml="",
    )

  producer_sharded_toml = sharded_toml.replace(
    'id = "s0-tarski"\nemoji = "🏛️"\nrunners = ["ubuntu"]\nchecks = ["check-s0"]',
    'id = "s0-tarski"\nemoji = "🏛️"\nrunners = ["ubuntu"]\nshards = 2\n'
    'env = { CI_SHARD = "${{ matrix.shard }}" }\nchecks = ["check-s0"]',
  )
  with pytest.raises(ValueError, match="cannot declare shards = 2 on a produces_tool lane"):
    config.parse_config(producer_sharded_toml, repo_root=tmp_path, project_toml="")


def test_validate_job_deps_enforces_existence_tier_parity_and_acyclic_graph(
  tmp_path: Path,
) -> None:
  _prepare_repo(tmp_path)
  valid_toml = (
    BASE_TOML
    + """
[[jobs]]
id = "check-deep-a"
emoji = "🔬"
tier = "deep"
toolchains = ["node"]
paths = ["@node"]
step_name = "Deep A"
run = ["echo a"]

[[jobs]]
id = "check-deep-b"
emoji = "🎭"
tier = "deep"
toolchains = ["node"]
job_deps = ["check-deep-a"]
paths = ["@node"]
step_name = "Deep B"
run = ["echo b"]

[[lanes]]
id = "s0-tarski"
emoji = "🏛️"
runners = ["ubuntu"]
checks = ["check-s0"]

[[lanes]]
id = "static-other"
emoji = "🐍"
runners = ["ubuntu"]
checks = ["check-other"]

[[lanes]]
id = "static-consumer"
emoji = "🧫"
runners = ["ubuntu"]
checks = ["check-consumer"]

[[lanes]]
id = "deep"
emoji = "🔬"
runners = ["ubuntu"]
checks = ["check-deep-a", "check-deep-b"]
"""
  )
  parsed = config.parse_config(valid_toml, repo_root=tmp_path, project_toml="")
  jobs_by_id = {job.id: job for job in parsed.jobs}
  assert jobs_by_id["check-deep-b"].job_deps == ("check-deep-a",)

  error_cases: tuple[tuple[str, str], ...] = (
    (
      valid_toml.replace('job_deps = ["check-deep-a"]', 'job_deps = ["check-deep-b"]'),
      "cannot list itself in job_deps",
    ),
    (
      valid_toml.replace('job_deps = ["check-deep-a"]', 'job_deps = ["check-missing"]'),
      "references unknown job_deps 'check-missing'",
    ),
    (
      valid_toml.replace('job_deps = ["check-deep-a"]', 'job_deps = ["check-other"]'),
      r"cannot declare job_deps 'check-other' \(tier 'check'\)",
    ),
    (
      valid_toml.replace(
        'id = "check-deep-a"\nemoji = "🔬"\ntier = "deep"\ntoolchains = ["node"]',
        'id = "check-deep-a"\nemoji = "🔬"\ntier = "deep"\ntoolchains = ["node"]\n'
        'job_deps = ["check-deep-b"]',
      ),
      "Cycle detected in CI job_deps graph",
    ),
    (
      valid_toml.replace(
        'produces_tool = "tarski"\n',
        'produces_tool = "tarski"\njob_deps = ["check-consumer"]\n',
      ),
      "Cycle detected in CI job_deps graph",
    ),
  )
  for variant, pattern in error_cases:
    with pytest.raises(ValueError, match=pattern):
      config.parse_config(variant, repo_root=tmp_path, project_toml="")
