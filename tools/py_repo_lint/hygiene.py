"""Stratum S0 Python comment-token suppression and hygiene scanner."""

import io
import re
import tokenize


MIN_BANNER_REPEAT = 5
BANNER_CHARS = frozenset("=-*~_")
PYRIGHT_MODE_DIRECTIVES = frozenset({"basic", "off", "standard", "strict"})
_NOQA_RE = re.compile(r"(?<![^\s#])# ?(?:(?:ruff|flake8) ?: ?)?noqa(?=$|:| #)", re.IGNORECASE)
_PYRIGHT_HEADER_RE = re.compile(r"(?<![^\s#])# ?pyright ?: ?([^#]+)", re.IGNORECASE)
_PYRIGHT_IGNORE_SEGMENT_RE = re.compile(r"(?<![^\s#])(# ?pyright ?: ?ignore\b[^#]*)", re.IGNORECASE)
_PYRIGHT_REPORT_ANY_ONLY_RE = re.compile(r"^# pyright: ignore\s*\[\s*reportAny\s*\]$")
_TYPE_IGNORE_RE = re.compile(r"(?<![^\s#])# ?type ?: ?ignore\b", re.IGNORECASE)
_UNTRACKED_TODO_RE = re.compile(r"(?<![0-9A-Za-z])(?:TODO|FIXME)(?=$|[: (])")
_TOKENIZE_ERRORS = (tokenize.TokenError, SyntaxError, UnicodeError, ValueError)


def check_comments_and_suppressions(
  source: str,
  *,
  allow_report_any: bool = False,
) -> tuple[tuple[int, str, str], ...]:
  """Scan comment tokens for unauthorized suppressions, ASCII banners, and untracked TODOs."""
  violations: list[tuple[int, str, str]] = []
  try:
    tokens = list(tokenize.generate_tokens(io.StringIO(source).readline))
  except _TOKENIZE_ERRORS:
    return ()

  for tok in tokens:
    if tok.type != tokenize.COMMENT:
      continue
    line_no = tok.start[0]
    text = tok.string
    _, is_unauth = _classify_comment_suppression(text, allow_report_any=allow_report_any)
    if is_unauth:
      violations.append(
        (line_no, "py-no-suppression", "Naked Python lint/type suppression comment is forbidden.")
      )
    if _is_ascii_banner_comment(text):
      violations.append(
        (
          line_no,
          "py-comment-hygiene",
          "ASCII divider banner comment is forbidden; rely on cohesive modules.",
        )
      )
    if _has_untracked_todo(text):
      violations.append(
        (
          line_no,
          "py-comment-hygiene",
          "Untracked TODO/FIXME comment is forbidden; track work under docs/plans/.",
        )
      )
  return tuple(violations)


def count_python_suppressions(source: str, *, allow_report_any: bool = False) -> tuple[int, int]:
  """Count (boundary_decoder_suppressions, unauthorized_suppressions) across comment tokens."""
  lowered = source.lower()
  if "noqa" not in lowered and "ignore" not in lowered and "pyright" not in lowered:
    return 0, 0
  boundary_sup = 0
  other_sup = 0
  try:
    for tok in tokenize.generate_tokens(io.StringIO(source).readline):
      if tok.type == tokenize.COMMENT:
        is_boundary, is_other = _classify_comment_suppression(
          tok.string, allow_report_any=allow_report_any
        )
        boundary_sup += int(is_boundary)
        other_sup += int(is_other)
  except _TOKENIZE_ERRORS:
    return boundary_sup, other_sup
  return boundary_sup, other_sup


def _classify_comment_suppression(
  comment_text: str,
  *,
  allow_report_any: bool,
) -> tuple[bool, bool]:
  normalized = " ".join(comment_text.split())
  has_type_ignore = _TYPE_IGNORE_RE.search(normalized) is not None
  has_noqa = _NOQA_RE.search(normalized) is not None
  has_pyright_file = _has_pyright_file_directive(normalized)
  pyright_ignores = [
    match.group(1).strip() for match in _PYRIGHT_IGNORE_SEGMENT_RE.finditer(normalized)
  ]
  has_pyright_ignore = bool(pyright_ignores)
  if (
    allow_report_any
    and has_pyright_ignore
    and not has_pyright_file
    and not has_type_ignore
    and not has_noqa
    and all(_PYRIGHT_REPORT_ANY_ONLY_RE.match(seg) is not None for seg in pyright_ignores)
  ):
    return True, False
  return False, has_type_ignore or has_pyright_ignore or has_pyright_file or has_noqa


def _has_pyright_file_directive(normalized_comment: str) -> bool:
  for match in _PYRIGHT_HEADER_RE.finditer(normalized_comment):
    for raw_tok in match.group(1).lower().split(","):
      token = raw_tok.strip()
      if token in PYRIGHT_MODE_DIRECTIVES or (
        "=" in token and token.partition("=")[0].strip().startswith("report")
      ):
        return True
  return False


def _is_ascii_banner_comment(comment: str) -> bool:
  body = comment.lstrip("#").strip()
  if len(body) < MIN_BANNER_REPEAT:
    return False
  return any(ch * MIN_BANNER_REPEAT in body for ch in BANNER_CHARS)


def _has_untracked_todo(comment: str) -> bool:
  body = comment.lstrip("#").strip()
  return _UNTRACKED_TODO_RE.search(body) is not None
