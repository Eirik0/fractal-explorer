"""Cross-platform zero-regex PreToolUse guardrail for Antigravity ask_question."""

import contextlib
import dataclasses
import json
import sys
from collections.abc import Mapping, Sequence
from typing import TextIO, cast


RECOMMENDED_HEAD = "(Recommended"
RECOMMENDED_CANONICAL = "(Recommended) "
RECOMMENDED_TAG_LOWER = "(recommended"

MIN_OPTIONS = 2
MAX_OPTIONS = 4
MIN_CARTESIAN_OPTIONS = 4
MIN_CARTESIAN_AXES = 2
MIN_QUESTION_CHARS = 12
MAX_QUESTION_CHARS = 260
MIN_OPTION_CHARS = 3
MAX_OPTION_CHARS = 240
MAX_QUESTION_INTERROGATIVES = 1

TRIVIAL_BINARY_ANSWERS = frozenset({"yes", "no"})
MULTI_SELECT_KEYS = ("is_multi_select", "isMultiSelect", "multiSelect", "allowMultiple")
PAIRED_BUNDLING_MARKERS: tuple[tuple[str, str], ...] = (
  ("part 1", "part 2"),
  ("(1)", "(2)"),
  ("(a)", "(b)"),
  ("[1]", "[2]"),
)
CARTESIAN_DELIMITERS: tuple[str, ...] = (" + ", " / ", " \u2014 ", " - ", " | ")
MARKER_BOUNDARY_PUNCTUATION = frozenset({":", ";", ","})


@dataclasses.dataclass(frozen=True)
class GuardDecision:
  """Structured PreToolUse decision serialized to stdout JSON."""

  decision: str
  reason: str = ""

  def to_dict(self) -> dict[str, str]:
    """Convert decision into Antigravity PreToolUse JSON schema."""
    if self.reason:
      return {"decision": self.decision, "reason": self.reason}
    return {"decision": self.decision}


def run_hook(in_stream: TextIO | None = None, out_stream: TextIO | None = None) -> int:
  """Read PreToolUse JSON from stdin and write an exception-total GuardDecision JSON to stdout."""
  writer = out_stream if out_stream is not None else sys.stdout
  decision = GuardDecision("allow")
  try:
    raw = _read_raw_stdin(in_stream).strip()
    if raw:
      parsed = decode_json_value(raw)
      if isinstance(parsed, Mapping):
        questions = _extract_ask_questions(cast("Mapping[str, object]", parsed))
        if questions is not None:
          decision = evaluate_questions(questions)
  except Exception:
    decision = GuardDecision("allow")

  serialized = f"{json.dumps(decision.to_dict(), ensure_ascii=True)}\n"
  with contextlib.suppress(OSError):
    writer.write(serialized)
    writer.flush()
  return 0


def decode_json_value(raw: str) -> object:
  """Decode JSON text at the standalone hook boundary without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


def evaluate_questions(questions: Sequence[object]) -> GuardDecision:
  """Validate an ask_question questions list against single-axis S2 <-> S3 invariants."""
  if len(questions) != 1:
    return _deny(
      f"Decide 1 atomic sub-item per ask_question call (received {len(questions)} questions); "
      "step causal dependencies sequentially."
    )
  raw_item = questions[0]
  if not isinstance(raw_item, Mapping):
    return GuardDecision("allow")

  item = cast("Mapping[str, object]", raw_item)
  if any(bool(item.get(key)) for key in MULTI_SELECT_KEYS):
    return _deny(
      "Multi-select checkboxes are disabled; auto-apply dominated sub-items (listing each in the "
      "pre-dialog ledger) and ask contested trade-offs 1 axis at a time."
    )

  violation = _validate_question_text(item.get("question")) or _validate_options(
    item.get("options")
  )
  if violation is not None:
    return _deny(violation)
  return GuardDecision("allow")


def _read_raw_stdin(in_stream: TextIO | None) -> str:
  stream = in_stream if in_stream is not None else sys.stdin
  buf = getattr(stream, "buffer", None)
  if buf is not None:
    raw_bytes = cast("bytes", buf.read())
    return raw_bytes.decode("utf-8", errors="replace")
  return stream.read()


def _extract_ask_questions(payload: Mapping[str, object]) -> Sequence[object] | None:
  tool_call = payload.get("toolCall")
  if not isinstance(tool_call, Mapping):
    return None
  tool_map = cast("Mapping[str, object]", tool_call)
  if str(tool_map.get("name", "")) != "ask_question":
    return None
  args_obj = tool_map.get("args")
  if isinstance(args_obj, str):
    args_obj = decode_json_value(args_obj)
  if not isinstance(args_obj, Mapping):
    return None
  raw_questions = cast("Mapping[str, object]", args_obj).get("questions")
  if isinstance(raw_questions, str):
    raw_questions = decode_json_value(raw_questions)
  if not isinstance(raw_questions, Sequence) or isinstance(raw_questions, (str, bytes)):
    return None
  return cast("Sequence[object]", raw_questions)


def _validate_question_text(raw_question: object) -> str | None:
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


def _check_question_atomicity(trimmed_question: str) -> str | None:
  prose = _strip_backtick_spans(trimmed_question)
  if _count_interrogatives(prose) > MAX_QUESTION_INTERROGATIVES:
    return "Ask 1 atomic question per call (found multiple '?' questions outside code spans)."
  paired = _find_paired_bundling_violation(prose)
  if paired is not None:
    return paired
  return _check_top_level_semicolon(trimmed_question, subject="question")


def _validate_options(raw_options: object) -> str | None:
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
  bodies = [_option_body(opt, idx) for idx, opt in enumerate(options)]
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


def _option_body(option: str, idx: int) -> str:
  if idx == 0:
    first_body = _split_recommended_body(option)
    if first_body is not None:
      return first_body
  return option.strip()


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
        f"Unbundle multi-part '{left}' / '{right}' items into sequential 1-axis ask_question "
        "calls (or enter Phase 1 plain-text dialogue if axes are coupled)."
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


def _deny(violation: str) -> GuardDecision:
  return GuardDecision(
    "deny",
    "RETRY REQUIRED (never print a fake Markdown option menu in plain chat text): "
    f"{violation} Follow .agents/skills/socratic-qa/SKILL.md: if the problem frame or multiple "
    "coupled axes are open, stop in Phase 1 plain-text dialogue; otherwise print the focused "
    "briefing directly above and re-call ask_question with 1 unbundled single-axis question.",
  )


if __name__ == "__main__":
  sys.exit(run_hook())
