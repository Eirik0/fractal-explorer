"""Shared single-axis ask_question modal validator for socratic-qa and review-loop."""

import re
from collections.abc import Mapping, Sequence
from typing import cast


RECOMMENDED_CANONICAL = "(Recommended) "
TOSS_UP_CANONICAL = "(Toss-Up \u2014 Default) "
MODAL_PROHIBITED_PREFIX = "Do not use ask_question "

MIN_OPTIONS = 2
MAX_OPTIONS = 4
MIN_DECISION_OPTIONS = MIN_OPTIONS
MAX_DECISION_OPTIONS = MAX_OPTIONS
MIN_CARTESIAN_OPTIONS = 4
MIN_CARTESIAN_AXES = 2
MIN_QUESTION_CHARS = 12
MAX_QUESTION_CHARS = 260
MIN_OPTION_CHARS = 3
MAX_OPTION_CHARS = 240
MAX_OPTION_LABEL_CHARS = MAX_OPTION_CHARS - max(
  len(RECOMMENDED_CANONICAL),
  len(TOSS_UP_CANONICAL),
)
MAX_QUESTION_INTERROGATIVES = 1

TRIVIAL_BINARY_ANSWERS = frozenset({"yes", "no"})
PAIRED_BUNDLING_MARKERS: tuple[tuple[str, str], ...] = (
  ("part 1", "part 2"),
  ("(1)", "(2)"),
  ("(a)", "(b)"),
  ("[1]", "[2]"),
)
CARTESIAN_DELIMITERS: tuple[str, ...] = (" + ", " / ", " \u2014 ", " - ", " | ")
_CANONICAL_RECOMMENDED_PREFIX_RE = re.compile(
  r"^(?:\(Recommended(?:\)| [^\n()]*\))|\(Toss-Up (?:\u2014|-) Default\)) "
)
_DISALLOWED_NON_FIRST_PREFIX_RE = re.compile(
  r"^\(\s*(?:recommended|toss-up)",
  re.IGNORECASE,
)
_INTERROGATIVE_RE = re.compile(r"(?<!\?)\?(?=$|\s|[)\]'\"])")
_LEADING_RECOMMENDED_TAG_RE = re.compile(
  r"^(?:"
  r"\(\s*(?:recommended|toss-up)[^()]*\)\s*[:\-\u2014]*\s*"
  r"|(?:recommended|toss-up(?:\s*[\-\u2014]\s*default)?):\s*"
  r")",
  re.IGNORECASE,
)
_META_PROCEED_RE = re.compile(
  r"^(?:"
  r"what\s+would\s+you\s+like\s+to\s+do\s+next\b"
  r"|how\s+(?:should|would)\s+(?:we|you(?:\s+like\s+to)?)\s+proceed\b"
  r"|ready\s+to\s+(?:commit|proceed|push)\b"
  r"|confirm\s+(?:that|the)\b"
  r")",
  re.IGNORECASE,
)
_MARKER_REGEXES: dict[str, re.Pattern[str]] = {
  marker: (
    re.compile(rf"(?<![0-9a-z]){re.escape(marker)}(?![0-9a-z])")
    if marker[0].isalnum() and marker[-1].isalnum()
    else re.compile(rf"(?:^|[\s:;,]){re.escape(marker)}(?:$|[\s:;,])")
  )
  for pair in PAIRED_BUNDLING_MARKERS
  for marker in pair
}


def is_single_axis_modal_ready(question: str, options: Sequence[str]) -> bool:
  """Return whether question and options satisfy all single-axis ask_question bounds."""
  return validate_question_text(question) is None and validate_options(options) is None


def validate_question_text(raw_question: object) -> str | None:
  """Validate a question field and return an actionable error message, or None when valid."""
  if not isinstance(raw_question, str):
    return "Question text must be a non-empty string."
  if "\n" in raw_question or "\r" in raw_question:
    return (
      "Keep question text single-line; place multi-line code snippets in the prose briefing "
      "directly above ask_question."
    )
  trimmed = raw_question.strip()
  if len(trimmed) < MIN_QUESTION_CHARS or len(trimmed) > MAX_QUESTION_CHARS:
    return (
      f"Keep question text between {MIN_QUESTION_CHARS} and {MAX_QUESTION_CHARS} chars "
      f"(got {len(trimmed)})."
    )
  return _check_question_atomicity(trimmed)


def validate_options(raw_options: object) -> str | None:
  """Validate an options list and return an actionable error message, or None when valid."""
  if not isinstance(raw_options, Sequence) or isinstance(raw_options, (str, bytes)):
    return "Options must be a list of 2 to 4 concrete choices."
  items = cast("Sequence[object]", raw_options)
  if len(items) < MIN_OPTIONS or len(items) > MAX_OPTIONS:
    return f"Provide {MIN_OPTIONS} to {MAX_OPTIONS} options (received {len(items)})."

  extracted, parse_error = _extract_option_list(items)
  if parse_error is not None:
    return parse_error
  return (
    _check_option_uniqueness_and_non_triviality(extracted)
    or _check_option_prefixes_and_bounds(extracted)
    or _check_option_single_axis_purity(extracted)
  )


def strip_leading_recommended_tag(text: str) -> str:
  """Strip any leading '(Recommended...)', '(Toss-Up...)', or label prefix from an option."""
  current = text.strip()
  while match := _LEADING_RECOMMENDED_TAG_RE.match(current):
    current = current[match.end() :].strip()
  return current


def is_modal_prohibited_violation(violation: str) -> bool:
  """Return whether violation prohibits calling ask_question rather than asking for a retry."""
  return violation.startswith(MODAL_PROHIBITED_PREFIX)


def _check_question_atomicity(trimmed_question: str) -> str | None:
  if _META_PROCEED_RE.match(trimmed_question) is not None:
    return (
      "Do not use ask_question for meta 'what next / how to proceed / confirm' prompts; "
      "execute dominated work directly or pause locally in plain text."
    )
  prose = _strip_backtick_spans(trimmed_question)
  if _count_interrogatives(prose) > MAX_QUESTION_INTERROGATIVES:
    return "Ask 1 atomic question per call (found multiple '?' questions outside code spans)."
  paired = _find_paired_bundling_violation(prose)
  if paired is not None:
    return paired
  return _check_top_level_semicolon(trimmed_question, subject="question")


def _extract_option_list(items: Sequence[object]) -> tuple[list[str], str | None]:
  extracted: list[str] = []
  for entry in items:
    label = _extract_option_label(entry)
    if label is None:
      return [], "Every option must be a non-empty string."
    if "\n" in label or "\r" in label:
      return (
        [],
        (
          "Keep option labels single-line; move code examples and trade-offs into the prose "
          "briefing directly above ask_question."
        ),
      )
    extracted.append(label.strip())
  return extracted, None


def _extract_option_label(entry: object) -> str | None:
  if isinstance(entry, str):
    return entry
  if isinstance(entry, Mapping):
    entry_map = cast("Mapping[str, object]", entry)
    for key in ("text", "label"):
      value = entry_map.get(key)
      if isinstance(value, str):
        return value
  return None


def _check_option_uniqueness_and_non_triviality(options: Sequence[str]) -> str | None:
  normalized_bodies: list[str] = []
  for i, option in enumerate(options):
    first_body = _split_recommended_body(option) if i == 0 else None
    body = first_body if first_body is not None else option.strip()
    folded = " ".join(body.lower().split())
    if folded == "other" or folded.startswith(("other:", "other (")):
      return "Omit manual 'Other' options; the Antigravity UI appends 'Other' automatically."
    normalized_bodies.append(folded)

  if len(set(normalized_bodies)) != len(normalized_bodies):
    return "Every option must be distinct."
  if len(normalized_bodies) == MIN_OPTIONS and set(normalized_bodies) <= TRIVIAL_BINARY_ANSWERS:
    return (
      "Do not use ask_question for bare Yes/No confirmations; ask trivial yes/no questions in "
      "plain text."
    )
  return None


def _check_option_prefixes_and_bounds(options: Sequence[str]) -> str | None:
  first_body = _split_recommended_body(options[0])
  if first_body is None:
    return (
      f"Prefix options[0] with '{RECOMMENDED_CANONICAL}' (or '{TOSS_UP_CANONICAL}' for true "
      "50/50 ties) after multi-angle critical falsification."
    )
  if len(first_body) < MIN_OPTION_CHARS or len(options[0]) > MAX_OPTION_CHARS:
    return (
      f"Keep options[0] <= {MAX_OPTION_CHARS} chars with a >= {MIN_OPTION_CHARS}-char body "
      f"(got {len(options[0])})."
    )

  for i, option in enumerate(options[1:], start=2):
    if _DISALLOWED_NON_FIRST_PREFIX_RE.match(option.lstrip()) is not None:
      return (
        f"Only options[0] may carry a leading '(Recommended)' or '(Toss-Up \u2014 Default)' "
        f"prefix (found on option {i})."
      )
    if len(option) < MIN_OPTION_CHARS or len(option) > MAX_OPTION_CHARS:
      return (
        f"Keep option {i} between {MIN_OPTION_CHARS} and {MAX_OPTION_CHARS} chars "
        f"(got {len(option)})."
      )
  return None


def _check_option_single_axis_purity(options: Sequence[str]) -> str | None:
  bodies: list[str] = []
  for i, option in enumerate(options):
    first_body = _split_recommended_body(option) if i == 0 else None
    bodies.append(first_body if first_body is not None else option.strip())

  for i, body in enumerate(bodies, start=1):
    no_code = _strip_backtick_spans(body)
    if _count_interrogatives(no_code) > 0:
      return f"Option {i} contains an embedded '?' question; keep options declarative."
    paired = _find_paired_bundling_violation(no_code)
    if paired is not None:
      return paired
    semicolon_error = _check_top_level_semicolon(body, subject=f"option {i}")
    if semicolon_error is not None:
      return semicolon_error

  top_options = [_strip_code_and_groups(body) for body in bodies]
  return _check_cartesian_option_matrix(top_options)


def _split_recommended_body(option: str) -> str | None:
  match = _CANONICAL_RECOMMENDED_PREFIX_RE.match(option)
  return option[match.end() :].strip() if match is not None else None


def _find_paired_bundling_violation(prose_without_code: str) -> str | None:
  lowered = prose_without_code.lower()
  for left, right in PAIRED_BUNDLING_MARKERS:
    if _MARKER_REGEXES[left].search(lowered) and _MARKER_REGEXES[right].search(lowered):
      return (
        f"Unbundle multi-part '{left}' / '{right}' items into sequential 1-axis ask_question calls."
      )
  return None


def _check_top_level_semicolon(raw_text: str, *, subject: str) -> str | None:
  if ";" in _strip_code_and_groups(raw_text):
    return (
      f"Unbundle semicolon-chained clauses in {subject} into sequential 1-axis decisions "
      "(parenthetical citations remain allowed)."
    )
  return None


def _check_cartesian_option_matrix(top_options: Sequence[str]) -> str | None:
  if len(top_options) < MIN_CARTESIAN_OPTIONS:
    return None
  for delimiter in CARTESIAN_DELIMITERS:
    if not all(delimiter in option for option in top_options):
      continue
    parts = [option.split(delimiter, 1) for option in top_options]
    heads = {part[0].strip().lower() for part in parts if part[0].strip()}
    tails = {part[1].strip().lower() for part in parts if part[1].strip()}
    if MIN_CARTESIAN_AXES <= len(heads) < len(top_options) and MIN_CARTESIAN_AXES <= len(
      tails
    ) < len(top_options):
      return (
        "Unbundle 2x2 Cartesian option matrices into sequential 1-axis ask_question calls "
        "so each axis is decided independently."
      )
  return None


def _strip_code_and_groups(text: str) -> str:
  out: list[str] = []
  i = 0
  length = len(text)
  group_depth = 0
  while i < length:
    char = text[i]
    if char == "`":
      i = _advance_past_backtick_span(text, i, out)
      continue
    if char in {"(", "["}:
      group_depth += 1
      out.append(" ")
    elif char in {")", "]"} and group_depth > 0:
      group_depth -= 1
      out.append(" ")
    else:
      out.append(" " if group_depth > 0 else char)
    i += 1
  return " ".join("".join(out).split())


def _strip_backtick_spans(text: str) -> str:
  out: list[str] = []
  i = 0
  length = len(text)
  while i < length:
    if text[i] != "`":
      out.append(text[i])
      i += 1
    else:
      i = _advance_past_backtick_span(text, i, out)
  return "".join(out)


def _advance_past_backtick_span(text: str, index: int, out: list[str]) -> int:
  length = len(text)
  tick_end = index
  while tick_end < length and text[tick_end] == "`":
    tick_end += 1
  fence = text[index:tick_end]
  close_index = text.find(fence, tick_end)
  if close_index < 0:
    out.append(fence)
    return tick_end
  out.append(" ")
  return close_index + len(fence)


def _count_interrogatives(prose: str) -> int:
  return len(_INTERROGATIVE_RE.findall(prose))
