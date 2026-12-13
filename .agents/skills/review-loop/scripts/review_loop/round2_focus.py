"""Language- and crate-scoped Round-2 focus and 1-hop reverse-import expansion."""

import ast
import re
from collections.abc import Mapping, Sequence
from pathlib import Path, PurePosixPath

from review_loop.decoders import load_project_review_config, load_toml_object
from review_loop.digest import StructuralDigest
from review_loop.git_diff import BINARY_PROBE_BYTES, DiffBundle, read_target_blob


GENERIC_MODULE_STEMS = frozenset({"__init__", "index", "lib", "main", "mod", "plugin"})
TS_IMPORT_SUFFIXES = (".ts", ".tsx", ".mts", ".cts", ".js", ".mjs")
_RUST_IMPORT_PREFIXES = (
  "use ",
  "pub use ",
  "pub(crate) use ",
  "pub(super) use ",
  "mod ",
  "pub mod ",
  "pub(crate) mod ",
  "pub(super) mod ",
  "extern crate ",
)
_TS_REL_SPECIFIER_RE = re.compile(r"""(?:from\s+|import\s*\(\s*)["'](\.[^"']+)["']""")


def expand_round2_routing_files(
  focus_files: Sequence[str],
  diff_bundle: DiffBundle,
  digest: StructuralDigest,
  tracked_files: Sequence[str],
  *,
  repo_root: Path,
) -> tuple[list[str], tuple[str, ...]]:
  """Expand Round-2 focus paths via Pass-2 deltas, contracts, and language/crate 1-hop importers."""
  changed_norm = [_normalize_rel_path(p) for p in diff_bundle.changed_files]
  seeds = {_normalize_rel_path(p) for p in focus_files if _normalize_rel_path(p)}
  seeds.update(digest.pass2_changed_files)
  if not seeds:
    return changed_norm, ()

  proj_cfg = load_project_review_config(repo_root)
  for contract in proj_cfg.contracts:
    sources_norm = {_normalize_rel_path(src) for src in contract.sources}
    if contract.output and (seeds & sources_norm):
      seeds.add(_normalize_rel_path(contract.output))

  candidate_paths = sorted({*(_normalize_rel_path(p) for p in tracked_files), *changed_norm})
  py_seeds = {path for path in seeds if path.endswith(".py")}
  rs_seeds = {path for path in seeds if path.endswith(".rs")}
  ts_seeds = {path for path in seeds if path.endswith(TS_IMPORT_SUFFIXES)}

  dependents: set[str] = set()
  if py_seeds:
    dependents.update(_find_python_importers(py_seeds, candidate_paths, diff_bundle, repo_root))
  if rs_seeds:
    dependents.update(_find_rust_importers(rs_seeds, candidate_paths, diff_bundle, repo_root))
  if ts_seeds:
    dependents.update(_find_ts_importers(ts_seeds, candidate_paths, diff_bundle, repo_root))

  expanded = sorted(seeds | dependents)
  return expanded, tuple(expanded)


def _find_python_importers(
  py_seeds: set[str],
  candidate_paths: Sequence[str],
  diff_bundle: DiffBundle,
  repo_root: Path,
) -> set[str]:
  seed_modules = _python_seed_module_names(py_seeds)
  if not seed_modules:
    return set()
  leaf_tokens = {mod.rsplit(".", 1)[-1] for mod in seed_modules}
  importers: set[str] = set()
  for candidate in candidate_paths:
    if candidate in py_seeds or not candidate.endswith(".py"):
      continue
    text = _read_text_blob(diff_bundle, repo_root, candidate)
    if text is None or not any(tok in text for tok in leaf_tokens):
      continue
    if _python_source_imports_seed(candidate, text, seed_modules):
      importers.add(candidate)
  return importers


def _python_seed_module_names(py_seeds: set[str]) -> set[str]:
  modules: set[str] = set()
  for rel in py_seeds:
    without_py = rel.removesuffix(".py")
    if without_py != "__init__":
      mod_rel = without_py.removesuffix("/__init__")
      modules.add(mod_rel.replace("/", "."))
    if "/scripts/" in f"/{without_py}":
      after_scripts = without_py.rsplit("/scripts/", 1)[-1]
      if after_scripts and after_scripts != "__init__":
        modules.add(after_scripts.removesuffix("/__init__").replace("/", "."))
  return modules


def _python_source_imports_seed(rel_path: str, text: str, seed_modules: set[str]) -> bool:
  try:
    tree = ast.parse(text)
  except SyntaxError:
    return False
  for node in ast.walk(tree):
    if isinstance(node, ast.Import) and any(alias.name in seed_modules for alias in node.names):
      return True
    if isinstance(node, ast.ImportFrom):
      base_mod = _resolve_python_from_base(rel_path, node.module or "", node.level)
      if base_mod is None:
        continue
      if base_mod in seed_modules:
        return True
      for alias in node.names:
        qualified = f"{base_mod}.{alias.name}" if base_mod else alias.name
        if qualified in seed_modules:
          return True
  return False


def _resolve_python_from_base(rel_path: str, raw_mod: str, level: int) -> str | None:
  if level == 0:
    return raw_mod
  parent = PurePosixPath(rel_path).parent.as_posix()
  stack = [] if parent == "." else [seg for seg in parent.split("/") if seg]
  for _ in range(level - 1):
    if not stack:
      return None
    stack.pop()
  prefix = ".".join(stack)
  if prefix and raw_mod:
    return f"{prefix}.{raw_mod}"
  return prefix or raw_mod


def _find_rust_importers(
  rs_seeds: set[str],
  candidate_paths: Sequence[str],
  diff_bundle: DiffBundle,
  repo_root: Path,
) -> set[str]:
  crate_map = _discover_rust_crates(candidate_paths, diff_bundle, repo_root)
  crate_dirs = sorted(crate_map, key=len, reverse=True)
  intra_stems: dict[str, set[str]] = {}
  cross_pkgs: set[tuple[str, str]] = set()

  for seed in rs_seeds:
    c_dir = _owning_crate_dir(seed, crate_dirs)
    stem = PurePosixPath(seed).stem
    if stem not in GENERIC_MODULE_STEMS:
      intra_stems.setdefault(c_dir, set()).add(stem)
    pkg_ident = crate_map.get(c_dir)
    if pkg_ident:
      cross_pkgs.add((c_dir, pkg_ident))

  importers: set[str] = set()
  for candidate in candidate_paths:
    if candidate in rs_seeds or not candidate.endswith(".rs"):
      continue
    candidate_crate = _owning_crate_dir(candidate, crate_dirs)
    tokens = set(intra_stems.get(candidate_crate, ())) | {
      pkg for c_dir, pkg in cross_pkgs if c_dir != candidate_crate
    }
    if not tokens:
      continue
    text = _read_text_blob(diff_bundle, repo_root, candidate)
    if text is None or not any(tok in text for tok in tokens):
      continue
    if _rust_imports_token(text, _build_word_pattern(tokens)):
      importers.add(candidate)
  return importers


def _discover_rust_crates(
  candidate_paths: Sequence[str],
  diff_bundle: DiffBundle,
  repo_root: Path,
) -> dict[str, str]:
  crates: dict[str, str] = {}
  for candidate in candidate_paths:
    if candidate != "Cargo.toml" and not candidate.endswith("/Cargo.toml"):
      continue
    raw_toml = _read_text_blob(diff_bundle, repo_root, candidate)
    if raw_toml is None:
      continue
    try:
      doc = load_toml_object(raw_toml)
    except ValueError:
      continue
    pkg = doc.get("package")
    if isinstance(pkg, Mapping):
      name = str(pkg.get("name", "")).strip()
      if name:
        c_dir = "" if candidate == "Cargo.toml" else candidate.removesuffix("/Cargo.toml")
        crates[c_dir] = name.replace("-", "_")
  return crates


def _owning_crate_dir(rel_path: str, crate_dirs: Sequence[str]) -> str:
  for c_dir in crate_dirs:
    if not c_dir or rel_path.startswith(f"{c_dir}/"):
      return c_dir
  if "/src/" in rel_path:
    return rel_path.partition("/src/")[0]
  if "/tests/" in rel_path:
    return rel_path.partition("/tests/")[0]
  return ""


def _build_word_pattern(tokens: set[str]) -> re.Pattern[str]:
  joined = "|".join(re.escape(tok) for tok in sorted(tokens))
  return re.compile(rf"(?<![0-9A-Za-z_])(?:{joined})(?![0-9A-Za-z_])")


def _rust_imports_token(text: str, token_pat: re.Pattern[str]) -> bool:
  in_stmt = False
  for raw_line in text.splitlines():
    stripped = raw_line.strip()
    if not stripped or stripped.startswith("//"):
      continue
    if in_stmt or stripped.startswith(_RUST_IMPORT_PREFIXES) or stripped.startswith("#[path"):
      if token_pat.search(stripped) is not None:
        return True
      in_stmt = not stripped.endswith((";", "{"))
  return False


def _find_ts_importers(
  ts_seeds: set[str],
  candidate_paths: Sequence[str],
  diff_bundle: DiffBundle,
  repo_root: Path,
) -> set[str]:
  leaf_stems = {PurePosixPath(s).stem.split(".", 1)[0] for s in ts_seeds}
  importers: set[str] = set()
  for candidate in candidate_paths:
    if candidate in ts_seeds or not candidate.endswith(TS_IMPORT_SUFFIXES):
      continue
    text = _read_text_blob(diff_bundle, repo_root, candidate)
    if text is None or not any(stem in text for stem in leaf_stems):
      continue
    if _ts_imports_seed_path(candidate, text, ts_seeds):
      importers.add(candidate)
  return importers


def _ts_imports_seed_path(rel_path: str, text: str, ts_seeds: set[str]) -> bool:
  parent_raw = PurePosixPath(rel_path).parent.as_posix()
  parent_dir = "" if parent_raw == "." else parent_raw
  for raw_line in text.splitlines():
    stripped = raw_line.strip()
    if stripped.startswith("//"):
      continue
    for match in _TS_REL_SPECIFIER_RE.finditer(stripped):
      resolved = _resolve_posix_join(parent_dir, match.group(1))
      candidates = (resolved, f"{resolved}.ts", resolved.removesuffix(".js") + ".ts")
      if any(option in ts_seeds for option in candidates):
        return True
  return False


def _resolve_posix_join(parent_dir: str, rel_spec: str) -> str:
  stack = [seg for seg in parent_dir.split("/") if seg and seg != "."]
  for seg in rel_spec.split("/"):
    if not seg or seg == ".":
      continue
    if seg == "..":
      if stack:
        stack.pop()
    else:
      stack.append(seg)
  return "/".join(stack)


def _read_text_blob(diff_bundle: DiffBundle, repo_root: Path, norm_path: str) -> str | None:
  raw = read_target_blob(diff_bundle, repo_root, norm_path)
  if raw is None or b"\x00" in raw[:BINARY_PROBE_BYTES]:
    return None
  return raw.decode("utf-8", errors="replace")


def _normalize_rel_path(path: str) -> str:
  return path.replace("\\", "/").removeprefix("./").lstrip("/")
