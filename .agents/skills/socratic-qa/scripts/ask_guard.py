"""Cross-platform PreToolUse guardrail for Antigravity ask_question."""

import contextlib
import dataclasses
import json
import sys
from collections.abc import Mapping, Sequence
from typing import TextIO, cast

from single_axis import (
  is_modal_prohibited_violation,
  validate_options,
  validate_question_text,
)


MULTI_SELECT_KEYS = ("is_multi_select", "isMultiSelect", "multiSelect", "allowMultiple")

__all__ = [
  "GuardDecision",
  "decode_json_value",
  "evaluate_questions",
  "run_hook",
]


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
      "Multi-select checkboxes are disabled; auto-apply dominated sub-items (reporting a "
      "1-sentence aggregate summary) and ask contested trade-offs 1 axis at a time."
    )

  violation = validate_question_text(item.get("question")) or validate_options(item.get("options"))
  if violation is not None:
    return _deny(violation)
  return GuardDecision("allow")


def _read_raw_stdin(in_stream: TextIO | None) -> str:
  stream = in_stream if in_stream is not None else sys.stdin
  buffer = getattr(stream, "buffer", None)
  if buffer is not None:
    raw_bytes = cast("bytes", buffer.read())
    return raw_bytes.decode("utf-8", errors="replace")
  return stream.read()


def _extract_ask_questions(payload: Mapping[str, object]) -> Sequence[object] | None:
  tool_call = payload.get("toolCall")
  if not isinstance(tool_call, Mapping):
    return None
  tool_map = cast("Mapping[str, object]", tool_call)
  if str(tool_map.get("name", "")) != "ask_question":
    return None
  args_object = tool_map.get("args")
  if isinstance(args_object, str):
    args_object = decode_json_value(args_object)
  if not isinstance(args_object, Mapping):
    return None
  raw_questions = cast("Mapping[str, object]", args_object).get("questions")
  if isinstance(raw_questions, str):
    raw_questions = decode_json_value(raw_questions)
  if not isinstance(raw_questions, Sequence) or isinstance(raw_questions, (str, bytes)):
    return None
  return cast("Sequence[object]", raw_questions)


def _deny(violation: str) -> GuardDecision:
  if is_modal_prohibited_violation(violation):
    return GuardDecision(
      "deny",
      f"DO NOT RE-CALL ask_question: {violation} Follow .agents/skills/socratic-qa/SKILL.md: "
      "auto-execute dominated or single-defensible work in Phase 0, or pause locally in plain "
      "text.",
    )
  return GuardDecision(
    "deny",
    "RETRY REQUIRED (never print a fake Markdown option menu in plain chat text): "
    f"{violation} Follow .agents/skills/socratic-qa/SKILL.md: print the focused briefing "
    "directly above and re-call ask_question with 1 unbundled single-axis question (pausing "
    "modal-free on genuine SPEC_CONFLICT blocks, open user questions, or ambiguous optimization "
    "objectives).",
  )


if __name__ == "__main__":
  sys.exit(run_hook())
