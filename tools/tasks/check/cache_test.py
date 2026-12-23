"""Unit and property tests for content-addressed caching in `tools.tasks.check.cache`."""

import hashlib
import os
from pathlib import Path

from hypothesis import given, settings, strategies as st

from tools.ci import git_cli
from tools.tasks.check import cache


def test_file_hash_cache_stat_fast_path_force_rehash_prune_and_corrupt_load(tmp_path: Path) -> None:
  repo = tmp_path / "repo"
  source_a = repo / "src" / "alpha.txt"
  source_b = repo / "src" / "beta.txt"
  source_a.parent.mkdir(parents=True)
  source_a.write_text("hello-1", encoding="utf-8")
  source_b.write_text("world-1", encoding="utf-8")

  cache_path = repo / ".cache" / "check" / "_files.json"
  file_cache = cache.FileHashCache.load(cache_path)
  first = file_cache.hash_files(repo, ("src/alpha.txt", "src/beta.txt", "src/missing.txt"))
  expected_a1 = hashlib.sha256(b"hello-1").hexdigest()
  assert first == {
    "src/alpha.txt": expected_a1,
    "src/beta.txt": hashlib.sha256(b"world-1").hexdigest(),
  }
  file_cache.save()
  assert cache_path.is_file()

  # Simulate a same-size, same-mtime overwrite to prove stat fast path vs force_rehash=True.
  original_stat = source_a.stat()
  source_a.write_text("hello-2", encoding="utf-8")
  os.utime(source_a, ns=(original_stat.st_atime_ns, original_stat.st_mtime_ns))

  reloaded = cache.FileHashCache.load(cache_path)
  assert reloaded.hash_files(repo, ("src/alpha.txt",))["src/alpha.txt"] == expected_a1
  forced = reloaded.hash_files(repo, ("src/alpha.txt",), force_rehash=True)
  assert forced["src/alpha.txt"] == hashlib.sha256(b"hello-2").hexdigest()

  source_b.unlink()
  reloaded.prune_missing(("src/alpha.txt",))
  reloaded.save()
  after_prune = cache.FileHashCache.load(cache_path)
  assert "src/beta.txt" not in cache_path.read_text(encoding="utf-8")
  assert (
    after_prune.hash_files(repo, ("src/alpha.txt",))["src/alpha.txt"] == forced["src/alpha.txt"]
  )

  cache_path.write_text("{corrupt-json", encoding="utf-8")
  assert cache.FileHashCache.load(cache_path).hash_files(repo, ("src/alpha.txt",)) == forced
  cache_path.write_text('{"schema_version": 999, "files": {}}', encoding="utf-8")
  assert cache.FileHashCache.load(cache_path).hash_files(repo, ("src/alpha.txt",)) == forced


def test_walk_repo_tree_ignores_cache_dirs_gitignored_paths_and_tracks_dirs(tmp_path: Path) -> None:
  repo = tmp_path / "git_repo"
  (repo / "src").mkdir(parents=True)
  (repo / "src" / "lib.rs").write_text("pub fn ok() {}\n", encoding="utf-8")
  (repo / "docs").mkdir()
  (repo / "docs" / "readme.md").write_text("# Doc\n", encoding="utf-8")
  (repo / ".gitignore").write_text("mutants.out/\n*.coverage\n.env\n", encoding="utf-8")
  for ignored in (".cache/check", "node_modules/pkg", "target/debug", "mutants.out/run"):
    ig_dir = repo / ignored
    ig_dir.mkdir(parents=True)
    (ig_dir / "ignored.txt").write_text("skip", encoding="utf-8")
  (repo / ".env").write_text("SECRET=1\n", encoding="utf-8")
  (repo / "src" / "local.coverage").write_text("cov", encoding="utf-8")

  assert git_cli.run_git(repo, "init", "-q").returncode == 0
  files_1, dir_digest_1 = cache.walk_repo_tree(repo)
  assert files_1 == (".gitignore", "docs/readme.md", "src/lib.rs")

  empty_dir = repo / "src" / "empty_subdir"
  empty_dir.mkdir()
  files_2, dir_digest_2 = cache.walk_repo_tree(repo)
  assert files_2 == files_1
  assert dir_digest_2 != dir_digest_1


def test_evaluate_stamp_output_digests_external_paths_vsix_and_explain_diffs(
  tmp_path: Path,
) -> None:
  repo = tmp_path / "repo"
  repo.mkdir()
  external_out = tmp_path / "external_target" / "debug" / "tarski"
  stamp_path = repo / ".cache" / "check" / "check-node.json"
  out_file = repo / "target" / "ui-dist" / "index.html"
  file_cache = cache.FileHashCache.load(repo / ".cache" / "check" / "_files.json")
  digest_1, stamped_1 = cache.compute_node_digest(
    "check-node",
    commands=("echo ok",),
    env={"A": "1"},
    raw_inputs={"a.ts": "111", "b.ts": "222"},
  )

  # External missing output formats cleanly without ValueError from Path.relative_to.
  miss_external = cache.evaluate_stamp(
    cache.StampTarget(repo, stamp_path, expected_outputs=(external_out,)),
    digest_1,
    stamped_1,
  )
  assert not miss_external.hit
  assert miss_external.reason == f"missing output: {external_out.as_posix()}"

  miss_no_out = cache.evaluate_stamp(
    cache.StampTarget(repo, stamp_path, expected_outputs=(out_file,)),
    digest_1,
    stamped_1,
  )
  assert not miss_no_out.hit
  assert miss_no_out.reason == "missing output: target/ui-dist/index.html"

  out_file.parent.mkdir(parents=True)
  out_file.write_text("<!doctype html>\n", encoding="utf-8")
  external_out.parent.mkdir(parents=True)
  external_out.write_text("bin-v1", encoding="utf-8")

  miss_no_vsix = cache.evaluate_stamp(
    cache.StampTarget(repo, stamp_path, require_vsix_archive=True),
    digest_1,
    stamped_1,
  )
  assert not miss_no_vsix.hit
  assert miss_no_vsix.reason == "missing output: target/vscode-tarski/*.vsix"

  vsix_file = repo / "target" / "vscode-tarski" / "tarski-0.1.0.vsix"
  vsix_file.parent.mkdir(parents=True)
  vsix_file.write_bytes(b"vsix")

  outputs_v1 = file_cache.hash_paths(repo, (out_file, external_out), force_rehash=True)
  full_target = cache.StampTarget(
    repo,
    stamp_path,
    expected_outputs=(out_file, external_out),
    output_hashes=outputs_v1,
    require_vsix_archive=True,
  )
  miss_no_stamp = cache.evaluate_stamp(full_target, digest_1, stamped_1)
  assert not miss_no_stamp.hit
  assert miss_no_stamp.reason == "no cache stamp"

  cache.save_stamp(stamp_path, "check-node", digest_1, stamped_1, outputs_v1)
  hit = cache.evaluate_stamp(full_target, digest_1, stamped_1)
  assert hit.hit
  assert hit.reason == "up to date"

  # Out-of-band modification of a declared output invalidates the producer stamp.
  out_file.write_text("<!doctype html><!-- stale -->\n", encoding="utf-8")
  outputs_v2 = file_cache.hash_paths(repo, (out_file, external_out), force_rehash=True)
  stale_out = cache.evaluate_stamp(
    cache.StampTarget(
      repo, stamp_path, expected_outputs=(out_file, external_out), output_hashes=outputs_v2
    ),
    digest_1,
    stamped_1,
  )
  assert not stale_out.hit
  assert stale_out.reason == "stale output: target/ui-dist/index.html"


def test_evaluate_stamp_forced_and_explain_input_diffs(tmp_path: Path) -> None:
  repo = tmp_path / "repo"
  repo.mkdir()
  stamp_path = repo / ".cache" / "check" / "check-node.json"
  digest_1, stamped_1 = cache.compute_node_digest(
    "check-node",
    commands=("echo ok",),
    env={"A": "1"},
    raw_inputs={"a.ts": "111", "b.ts": "222"},
  )
  cache.save_stamp(stamp_path, "check-node", digest_1, stamped_1)

  base_target = cache.StampTarget(repo, stamp_path)
  forced = cache.evaluate_stamp(base_target, digest_1, stamped_1, force_reason="--all")
  assert not forced.hit
  assert forced.reason == "forced: --all"

  digest_2, stamped_2 = cache.compute_node_digest(
    "check-node",
    commands=("echo changed",),
    env={"A": "1"},
    raw_inputs={"a.ts": "999", "c.ts": "333", "d.ts": "444", "e.ts": "555", "f.ts": "666"},
  )
  diff_verdict = cache.evaluate_stamp(base_target, digest_2, stamped_2)
  assert not diff_verdict.hit
  assert "config/env/structure changed" in diff_verdict.reason
  assert "changed: a.ts" in diff_verdict.reason
  assert "added: c.ts, d.ts, e.ts (+1 more)" in diff_verdict.reason
  assert "deleted: b.ts" in diff_verdict.reason

  stamp_path.write_text('{"schema_version": 2, "digest": 123}', encoding="utf-8")
  assert cache.read_stamp(stamp_path) is None
  cache.delete_stamp(stamp_path)
  assert not stamp_path.exists()


_TOKEN_TEXT = st.text(
  min_size=1,
  max_size=16,
  alphabet="abcdefghijklmnopqrstuvwxyz0123456789_/-.",
)


@settings(max_examples=25)
@given(
  inputs=st.dictionaries(_TOKEN_TEXT, _TOKEN_TEXT, min_size=1, max_size=8),
  env=st.dictionaries(_TOKEN_TEXT, _TOKEN_TEXT, min_size=0, max_size=5),
)
def test_compute_node_digest_is_order_independent_and_mutation_sensitive(
  inputs: dict[str, str],
  env: dict[str, str],
) -> None:
  rev_inputs = dict(reversed(list(inputs.items())))
  rev_env = dict(reversed(list(env.items())))
  digest_a, stamped_a = cache.compute_node_digest(
    "node-a",
    commands=("command --one", "command --two"),
    env=env,
    raw_inputs=inputs,
    extra_tokens=("x=1",),
  )
  digest_b, stamped_b = cache.compute_node_digest(
    "node-a",
    commands=("command --one", "command --two"),
    env=rev_env,
    raw_inputs=rev_inputs,
    extra_tokens=("x=1",),
  )
  assert digest_a == digest_b
  assert stamped_a == stamped_b

  digest_other_command, _ = cache.compute_node_digest(
    "node-a", commands=("command --one",), env=env, raw_inputs=inputs, extra_tokens=("x=1",)
  )
  assert digest_other_command != digest_a
