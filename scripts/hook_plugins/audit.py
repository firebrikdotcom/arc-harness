"""Workflow collection (scripts/workflow_audit.py) for every hook event.

Runs last and after a deny: a refused PreToolUse call is recorded as tool_denied with
the reasons. A refused prompt is not recorded, as before (the agent never saw it).
"""
from __future__ import annotations

from hook_plugins.base import Result

NAME = "audit"
SWITCH = "workflow_audit"
EVENTS = {"SessionStart", "SessionEnd", "UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure", "Stop"}
AGENTS = {"claude-code", "codex"}
TOOLS = None
SOURCES = None
POLICY = "open"
BUDGET = 5
RUNS_AFTER_DENY = True


def run(ctx):
    if ctx.denied and ctx.event != "PreToolUse":
        return None
    import workflow_audit as audit
    denied = list(ctx.deny_reasons) if ctx.denied else None
    lines = audit.collect(ctx.payload, ctx.agent, env_file=False, denied=denied)
    return Result(context=lines) if lines else None
