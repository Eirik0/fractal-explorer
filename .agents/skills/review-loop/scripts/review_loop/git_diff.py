"""Git diff collection, status parsing, and inline prompt budget packing."""

import dataclasses
import re
import subprocess
from pathlib import Path


SKILL_DIR = Path(__file__).resolve().parents[2]
DEFAULT_REPO_ROOT = SKILL_DIR.parents[2]

MAX_INLINE_DIFF_CHARS = 65_000
MAX_UNTRACKED_FILE_BYTES = 100_000
BINARY_PROBE_BYTES = 8_192

LOCKFILE_NAMES = frozenset({"Cargo.lock", "package-lock.json"})
SAFE_BASE_REF_RE = re.compile(r"^[A-Za-z0-9_.~^/@{}-]+$")
DIFF_FILE_SPLIT_RE = re.compile(r"(?m)^(?=diff --git )")
DIFF_HEADER_PATH_RE = re.compile(r"^diff --git a/(.+?) b/(.+)$", re.MULTILINE)


@dataclasses.dataclass(frozen=True)
class DiffBundle:
  """Collected changed file paths, human-readable labels, and packed unified diff text."""

  changed_files: list[str]
  file_labels: list[str]
  inline_diff: str
  omitted_files: list[str]


def run_git(repo_root: Path, *git_args: str) -> str:
  """Execute a read-only git command rooted at repo_root."""
  return subprocess.check_output(  # noqa: S603
    ["git", "-C", str(repo_root), "-c", "core.quotePath=false", *git_args],  # noqa: S607
    text=True,
    encoding="utf-8",
    errors="replace",
  )


def validate_base_ref(repo_root: Path, base: str) -> None:
  """Validate that base is a safe git revision or commit range and resolves cleanly."""
  if not base or base.startswith("-") or not SAFE_BASE_REF_RE.match(base):
    msg = f"Invalid git base revision '{base}'"
    raise ValueError(msg)

  endpoints = base.split("...") if "..." in base else base.split("..")
  for rev in endpoints:
    if not rev:
      continue
    result = subprocess.run(  # noqa: S603
      ["git", "-C", str(repo_root), "rev-parse", "--verify", "--quiet", f"{rev}^{{commit}}"],  # noqa: S607
      check=False,
      capture_output=True,
      text=True,
    )
    if result.returncode != 0:
      msg = f"Unknown git commit revision '{rev}' in base '{base}'"
      raise ValueError(msg)


def _parse_name_status_nul(repo_root: Path, base: str) -> tuple[list[str], list[str]]:
  tokens = run_git(repo_root, "diff", "-M", "--name-status", "-z", base).split("\0")
  changed_files: list[str] = []
  file_labels: list[str] = []
  index = 0

  while index < len(tokens) - 1:
    status = tokens[index]
    if not status:
      index += 1
      continue
    if status.startswith(("R", "C")) and index + 2 < len(tokens):
      old_path, new_path = tokens[index + 1], tokens[index + 2]
      verb = "renamed" if status.startswith("R") else "copied"
      changed_files.append(new_path)
      file_labels.append(f"{new_path} ({verb} from {old_path})")
      index += 3
    else:
      path = tokens[index + 1]
      changed_files.append(path)
      file_labels.append(_label_single_status(status, path))
      index += 2

  return changed_files, file_labels


def _label_single_status(status: str, path: str) -> str:
  if status.startswith("D"):
    return f"{path} (deleted)"
  if status.startswith("A"):
    return f"{path} (added)"
  return path


def _is_readable_text_file(repo_root: Path, rel_path: str) -> bool:
  path = repo_root / rel_path
  if path.name in LOCKFILE_NAMES or not path.is_file():
    return False
  with path.open("rb") as handle:
    sample = handle.read(BINARY_PROBE_BYTES)
  return b"\x00" not in sample


def _format_untracked_chunk(repo_root: Path, rel_path: str) -> tuple[str, bool]:
  path = repo_root / rel_path
  if not path.is_file() or path.name in LOCKFILE_NAMES:
    return "", False

  size = path.stat().st_size
  if size > MAX_UNTRACKED_FILE_BYTES:
    note = f"diff --git a/{rel_path} b/{rel_path}\nnew file ({size} bytes > {MAX_UNTRACKED_FILE_BYTES}; inspect via read_file)"
    return note, True

  raw = path.read_bytes()
  if b"\x00" in raw[:BINARY_PROBE_BYTES]:
    return f"diff --git a/{rel_path} b/{rel_path}\nnew binary file ({len(raw)} bytes)", False

  lines = raw.decode("utf-8", errors="replace").splitlines()
  if not lines:
    return f"diff --git a/{rel_path} b/{rel_path}\nnew empty file", False

  numbered = "\n".join(f"+{line}" for line in lines)
  header = f"diff --git a/{rel_path} b/{rel_path}\nnew file\n--- /dev/null\n+++ b/{rel_path}\n@@ -0,0 +1,{len(lines)} @@\n"
  return f"{header}{numbered}", False


def _extract_chunk_path(chunk: str, known_paths: set[str]) -> str:
  first_line = chunk.splitlines()[0] if chunk else ""
  for candidate in known_paths:
    if first_line.endswith(f" b/{candidate}"):
      return candidate
  match = DIFF_HEADER_PATH_RE.match(chunk)
  return match.group(2) if match else ""


def _diff_sort_key(item: tuple[str, str]) -> tuple[int, str]:
  rel_path = item[0]
  if rel_path.endswith((".md", ".yaml", ".yml", ".toml", ".json")):
    return (2, rel_path)
  if ".test." in rel_path or "/test_" in f"/{rel_path}" or rel_path.endswith("_tests.rs"):
    return (1, rel_path)
  return (0, rel_path)


def _collect_untracked(
  repo_root: Path,
  changed_files: list[str],
  file_labels: list[str],
  per_file_chunks: list[tuple[str, str]],
  omitted_files: list[str],
) -> None:
  raw_untracked = run_git(repo_root, "ls-files", "--others", "--exclude-standard", "-z").split("\0")
  for rel_path in raw_untracked:
    if not rel_path or not (repo_root / rel_path).is_file():
      continue
    if rel_path not in changed_files:
      changed_files.append(rel_path)
      file_labels.append(f"{rel_path} (untracked)")
    chunk, omitted = _format_untracked_chunk(repo_root, rel_path)
    if chunk:
      per_file_chunks.append((rel_path, chunk))
    if omitted and _is_readable_text_file(repo_root, rel_path):
      omitted_files.append(rel_path)


def collect_changes(base: str, repo_root: Path = DEFAULT_REPO_ROOT) -> DiffBundle:
  """Collect tracked and untracked changes against base within the inline diff budget."""
  validate_base_ref(repo_root, base)
  changed_files, file_labels = _parse_name_status_nul(repo_root, base)
  known_set = set(changed_files)
  raw_diff = run_git(repo_root, "diff", "-M", "--no-ext-diff", "--src-prefix=a/", "--dst-prefix=b/", "--unified=3", base)

  per_file_chunks: list[tuple[str, str]] = []
  omitted_files: list[str] = []
  for raw_chunk in DIFF_FILE_SPLIT_RE.split(raw_diff):
    chunk = raw_chunk.strip()
    if not chunk:
      continue
    rel_path = _extract_chunk_path(chunk, known_set)
    if Path(rel_path).name not in LOCKFILE_NAMES:
      per_file_chunks.append((rel_path, chunk))

  if ".." not in base:
    _collect_untracked(repo_root, changed_files, file_labels, per_file_chunks, omitted_files)

  inline_parts: list[str] = []
  used_chars = 0
  for rel_path, chunk in sorted(per_file_chunks, key=_diff_sort_key):
    addition = len(chunk) + 2
    if used_chars + addition <= MAX_INLINE_DIFF_CHARS:
      inline_parts.append(chunk)
      used_chars += addition
    elif rel_path and rel_path not in omitted_files and _is_readable_text_file(repo_root, rel_path):
      omitted_files.append(rel_path)

  return DiffBundle(
    changed_files=changed_files,
    file_labels=file_labels,
    inline_diff="\n\n".join(inline_parts),
    omitted_files=omitted_files,
  )
