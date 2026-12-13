"""Shared zero-regex single-axis ask_question modal validator for socratic-qa and review-loop."""

from collections.abc import Mapping, Sequence
from typing import cast


RECOMMENDED_HEAD = "(Recommended"
RECOMMENDED_CANONICAL = "(Recommended) "
RECOMMENDED_TAG_LOWER = "(recommended"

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
MAX_OPTION_LABEL_CHARS = MAX_OPTION_CHARS - len(RECOMMENDED_CANONICAL)
MAX_QUESTION_INTERROGATIVES = 1

TRIVIAL_BINARY_ANSWERS = frozenset({"yes", "no"})
PAIRED_BUNDLING_MARKERS: tuple[tuple[str, str], ...] = (
  ("part 1", "part 2"),
  ("(1)", "(2)"),
  ("(a)", "(b)"),
  ("[1]", "[2]"),
)
CARTESIAN_DELIMITERS: tuple[str, ...] = (" + ", " / ", " \u2014 ", " - ", " | ")
MARKER_BOUNDARY_PUNCTUATION = frozenset({":", ";", ","})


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

  extracted, parse_err = _extract_option_list(items)
  if parse_err is not None:
    return parse_err
  return (
    _check_option_uniqueness_and_non_triviality(extracted)
    or _check_option_prefixes_and_bounds(extracted)
    or _check_option_single_axis_purity(extracted)
  )


def strip_leading_recommended_tag(text: str) -> str:
  """Strip any leading '(Recommended...)' or 'Recommended:' prefix from a candidate option label."""
  current = text.strip()
  while current:
    lower = current.lower()
    if lower.startswith(RECOMMENDED_TAG_LOWER):
      close_idx = current.find(")")
      open_idx = current.find("(", 1)
      if close_idx > 0 and (open_idx < 0 or close_idx < open_idx):
        current = current[close_idx + 1 :].lstrip(" :-\u2014")
        continue
    if lower.startswith("recommended:"):
      current = current[len("recommended:") :].strip()
      continue
    break
  return current


def _check_question_atomicity(trimmed_question: str) -> str | None:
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
      val = entry_map.get(key)
      if isinstance(val, str):
        return val
  return None


def _check_option_uniqueness_and_non_triviality(options: Sequence[str]) -> str | None:
  normalized_bodies: list[str] = []
  for idx, opt in enumerate(options):
    first_body = _split_recommended_body(opt) if idx == 0 else None
    body = first_body if first_body is not None else opt.strip()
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
      f"Prefix options[0] with '{RECOMMENDED_CANONICAL}' after multi-angle critical falsification."
    )
  if len(first_body) < MIN_OPTION_CHARS or len(options[0]) > MAX_OPTION_CHARS:
    return (
      f"Keep options[0] <= {MAX_OPTION_CHARS} chars with a >= {MIN_OPTION_CHARS}-char body "
      f"(got {len(options[0])})."
    )

  for idx, opt in enumerate(options[1:], start=2):
    if opt.lstrip().lower().startswith(RECOMMENDED_TAG_LOWER):
      return f"Only options[0] may carry a leading '(Recommended)' prefix (found on option {idx})."
    if len(opt) < MIN_OPTION_CHARS or len(opt) > MAX_OPTION_CHARS:
      return (
        f"Keep option {idx} between {MIN_OPTION_CHARS} and {MAX_OPTION_CHARS} chars "
        f"(got {len(opt)})."
      )
  return None


def _check_option_single_axis_purity(options: Sequence[str]) -> str | None:
  bodies: list[str] = []
  for idx, opt in enumerate(options):
    first_body = _split_recommended_body(opt) if idx == 0 else None
    bodies.append(first_body if first_body is not None else opt.strip())

  for idx, body in enumerate(bodies, start=1):
    no_code = _strip_backtick_spans(body)
    if _count_interrogatives(no_code) > 0:
      return f"Option {idx} contains an embedded '?' question; keep options declarative."
    paired = _find_paired_bundling_violation(no_code)
    if paired is not None:
      return paired
    semi_err = _check_top_level_semicolon(body, subject=f"option {idx}")
    if semi_err is not None:
      return semi_err

  top_opts = [_strip_code_and_groups(body) for body in bodies]
  return _check_cartesian_option_matrix(top_opts)


def _split_recommended_body(option: str) -> str | None:
  if not option.startswith(RECOMMENDED_HEAD):
    return None
  if len(option) > len(RECOMMENDED_HEAD) and option[len(RECOMMENDED_HEAD)] not in {")", " "}:
    return None
  close_idx = option.find(") ")
  if close_idx < len(RECOMMENDED_HEAD):
    return None
  return option[close_idx + 2 :].strip()


def _find_paired_bundling_violation(prose_without_code: str) -> str | None:
  lowered = prose_without_code.lower()
  for left, right in PAIRED_BUNDLING_MARKERS:
    if _contains_bundling_marker(lowered, left) and _contains_bundling_marker(lowered, right):
      return (
        f"Unbundle multi-part '{left}' / '{right}' items into sequential 1-axis ask_question calls."
      )
  return None


def _contains_bundling_marker(lowered: str, marker: str) -> bool:
  is_word_marker = marker[0].isalnum() and marker[-1].isalnum()
  start = 0
  while (pos := lowered.find(marker, start)) >= 0:
    end = pos + len(marker)
    if is_word_marker:
      before_ok = pos == 0 or not lowered[pos - 1].isalnum()
      after_ok = end == len(lowered) or not lowered[end].isalnum()
    else:
      prev_ch = lowered[pos - 1] if pos > 0 else ""
      before_ok = pos == 0 or prev_ch.isspace() or prev_ch in MARKER_BOUNDARY_PUNCTUATION
      after_ok = (
        end == len(lowered) or lowered[end].isspace() or lowered[end] in MARKER_BOUNDARY_PUNCTUATION
      )
    if before_ok and after_ok:
      return True
    start = pos + 1
  return False


def _check_top_level_semicolon(raw_text: str, *, subject: str) -> str | None:
  if ";" in _strip_code_and_groups(raw_text):
    return (
      f"Unbundle semicolon-chained clauses in {subject} into sequential 1-axis decisions "
      "(parenthetical citations remain allowed)."
    )
  return None


def _check_cartesian_option_matrix(top_opts: Sequence[str]) -> str | None:
  if len(top_opts) < MIN_CARTESIAN_OPTIONS:
    return None
  for delim in CARTESIAN_DELIMITERS:
    if not all(delim in opt for opt in top_opts):
      continue
    parts = [opt.split(delim, 1) for opt in top_opts]
    heads = {part[0].strip().lower() for part in parts if part[0].strip()}
    tails = {part[1].strip().lower() for part in parts if part[1].strip()}
    if MIN_CARTESIAN_AXES <= len(heads) < len(top_opts) and MIN_CARTESIAN_AXES <= len(tails) < len(
      top_opts
    ):
      return (
        "Unbundle 2x2 Cartesian option matrices into sequential 1-axis ask_question calls "
        "so each axis is decided independently."
      )
  return None


def _strip_code_and_groups(text: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(text)
  group_depth = 0
  while idx < length:
    ch = text[idx]
    if ch == "`":
      idx = _advance_past_backtick_span(text, idx, out)
      continue
    if ch in {"(", "["}:
      group_depth += 1
      out.append(" ")
    elif ch in {")", "]"} and group_depth > 0:
      group_depth -= 1
      out.append(" ")
    else:
      out.append(" " if group_depth > 0 else ch)
    idx += 1
  return " ".join("".join(out).split())


def _strip_backtick_spans(text: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(text)
  while idx < length:
    if text[idx] != "`":
      out.append(text[idx])
      idx += 1
    else:
      idx = _advance_past_backtick_span(text, idx, out)
  return "".join(out)


def _advance_past_backtick_span(text: str, idx: int, out: list[str]) -> int:
  length = len(text)
  tick_end = idx
  while tick_end < length and text[tick_end] == "`":
    tick_end += 1
  fence = text[idx:tick_end]
  close_idx = text.find(fence, tick_end)
  if close_idx < 0:
    out.append(fence)
    return tick_end
  out.append(" ")
  return close_idx + len(fence)


def _count_interrogatives(prose: str) -> int:
  count = 0
  length = len(prose)
  for idx, ch in enumerate(prose):
    if ch != "?":
      continue
    prev_ch = prose[idx - 1] if idx > 0 else ""
    next_ch = prose[idx + 1] if idx + 1 < length else ""
    if prev_ch != "?" and (not next_ch or next_ch.isspace() or next_ch in {")", "]", '"', "'"}):
      count += 1
  return count
