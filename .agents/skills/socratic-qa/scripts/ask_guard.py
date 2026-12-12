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
MIN_QUESTION_CHARS = 12
MAX_QUESTION_CHARS = 300
MIN_OPTION_CHARS = 3
MAX_OPTION_CHARS = 360
MAX_INTERROGATIVES = 1

TRIVIAL_BINARY_ANSWERS = frozenset({"yes", "no"})
MULTI_SELECT_KEYS = ("is_multi_select", "isMultiSelect", "multiSelect", "allowMultiple")
PAIRED_BUNDLING_MARKERS: tuple[tuple[str, str], ...] = (
  ("part 1", "part 2"),
  ("(1)", "(2)"),
  ("(a)", "(b)"),
)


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


def decode_json_value(raw: str) -> object:
  """Decode JSON text at the standalone hook boundary without leaking Any."""
  return cast("object", json.loads(raw))  # pyright: ignore[reportAny]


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


def evaluate_questions(questions: Sequence[object]) -> GuardDecision:
  """Validate an ask_question questions list against atomic 1-at-a-time S3 invariants."""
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
      "Multi-select checkboxes are disabled; auto-apply uncontested items and ask contested "
      "trade-offs 1 at a time."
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
      "Keep question text single-line; place multi-line code snippets in the prose explanation "
      "above ask_question."
    )
  trimmed = raw_question.strip()
  if len(trimmed) < MIN_QUESTION_CHARS or len(trimmed) > MAX_QUESTION_CHARS:
    return (
      f"Keep question text between {MIN_QUESTION_CHARS} and {MAX_QUESTION_CHARS} chars "
      f"(got {len(trimmed)})."
    )
  return _check_question_atomicity(_strip_backtick_spans(trimmed))


def _check_question_atomicity(prose: str) -> str | None:
  if _count_interrogatives(prose) > MAX_INTERROGATIVES:
    return "Ask 1 atomic question per call (found multiple '?' questions outside code spans)."
  lowered = prose.lower()
  for left, right in PAIRED_BUNDLING_MARKERS:
    if _contains_bundling_marker(lowered, left) and _contains_bundling_marker(lowered, right):
      return (
        f"Unbundle multi-part '{left}' / '{right}' clauses into sequential 1-at-a-time decisions."
      )
  return None


def _contains_bundling_marker(lowered: str, marker: str) -> bool:
  needs_word_boundary = marker[0].isalnum() and marker[-1].isalnum()
  start = 0
  while (pos := lowered.find(marker, start)) >= 0:
    if not needs_word_boundary:
      return True
    before_ok = pos == 0 or not lowered[pos - 1].isalnum()
    end = pos + len(marker)
    after_ok = end == len(lowered) or not lowered[end].isalnum()
    if before_ok and after_ok:
      return True
    start = pos + 1
  return False


def _validate_options(raw_options: object) -> str | None:
  if not isinstance(raw_options, Sequence) or isinstance(raw_options, (str, bytes)):
    return "Options must be a list of 2 to 4 concrete choices."
  items = cast("Sequence[object]", raw_options)
  if len(items) < MIN_OPTIONS or len(items) > MAX_OPTIONS:
    return f"Provide {MIN_OPTIONS} to {MAX_OPTIONS} options (received {len(items)})."

  extracted, parse_err = _extract_option_list(items)
  if parse_err is not None:
    return parse_err
  return _check_option_uniqueness_and_non_triviality(
    extracted
  ) or _check_option_prefixes_and_bounds(extracted)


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
          "Keep option labels single-line; move code examples into the prose explanation above "
          "ask_question."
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
      f"Prefix options[0] with '{RECOMMENDED_CANONICAL}' after multi-lens Socratic falsification."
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


def _split_recommended_body(option: str) -> str | None:
  if not option.startswith(RECOMMENDED_HEAD):
    return None
  if len(option) > len(RECOMMENDED_HEAD) and option[len(RECOMMENDED_HEAD)] not in {")", " "}:
    return None
  close_idx = option.find(") ")
  if close_idx < len(RECOMMENDED_HEAD):
    return None
  return option[close_idx + 2 :].strip()


def _strip_backtick_spans(text: str) -> str:
  out: list[str] = []
  idx = 0
  length = len(text)
  while idx < length:
    if text[idx] != "`":
      out.append(text[idx])
      idx += 1
      continue
    tick_end = idx
    while tick_end < length and text[tick_end] == "`":
      tick_end += 1
    fence = text[idx:tick_end]
    close_idx = text.find(fence, tick_end)
    if close_idx < 0:
      out.append(fence)
      idx = tick_end
    else:
      out.append(" ")
      idx = close_idx + len(fence)
  return "".join(out)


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
    "RETRY REQUIRED via ask_question (never print a fake Markdown option menu in plain chat text): "
    f"{violation} Follow .agents/skills/socratic-qa/SKILL.md: present concise trade-off context "
    "in prose if not already printed in this turn, then immediately re-call ask_question with 1 "
    "specific question.",
  )


if __name__ == "__main__":
  sys.exit(run_hook())
