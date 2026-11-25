"""Retrieval reminder: before the first Grep or Glob of a session, suggest one scripts/jg.sh retrieval.

Runs this harness's scripts/retrieval-reminder.sh with the payload and turns the
additionalContext it prints into context. The script decides everything else
(Jev checkpoints on, registered target, once per session) and never blocks.
"""
from __future__ import annotations

import json
import subprocess
from pathlib import Path

from hook_plugins.base import Context, Result

NAME = "jev_search"
SWITCH = "retrieval_reminder"
EVENTS = {"PreToolUse"}
# Codex has no Grep or Glob tool.
AGENTS = {"claude-code"}
TOOLS = r"Grep|Glob"
SOURCES = None
POLICY = "open"
BUDGET = 8
RUNS_AFTER_DENY = False

SCRIPT = Path(__file__).resolve().parent.parent / "retrieval-reminder.sh"


def run(ctx: Context) -> Result | None:
    done = subprocess.run(["sh", str(SCRIPT)], input=ctx.raw, capture_output=True, text=True,
                          timeout=ctx.remaining(BUDGET))
    lines = []
    for line in done.stdout.splitlines():
        try:
            output = json.loads(line)
        except ValueError:
            continue
        text = output.get("hookSpecificOutput", {}).get("additionalContext") if isinstance(output, dict) else None
        if isinstance(text, str) and text.strip():
            lines.append(text.strip())
    return Result(context=lines) if lines else None
