"""Jev's effort choice for a new prompt, as one line of context.

Independent of the todo gate switch; jev_moments.enabled() still decides whether Jev is asked.
"""
from __future__ import annotations

from hook_plugins.base import Result

NAME = "jev_effort"
SWITCH = "jev_effort"
EVENTS = {"UserPromptSubmit"}
AGENTS = {"claude-code", "codex"}
TOOLS = None
SOURCES = None
POLICY = "open"
BUDGET = 12
RUNS_AFTER_DENY = False


def run(ctx):
    import workflow_gate as gate
    if gate.runtime_notice(ctx.payload):
        return None
    line = gate.prompt_effort_line(ctx.payload)
    return Result(context=[line]) if line else None
