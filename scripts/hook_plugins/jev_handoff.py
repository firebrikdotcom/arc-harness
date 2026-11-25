"""Jev's handoff judgment at Stop: recorded in shadow, never shown or followed."""
from __future__ import annotations

NAME = "jev_handoff"
SWITCH = "jev_handoff"
EVENTS = {"Stop"}
AGENTS = {"claude-code", "codex"}
TOOLS = None
SOURCES = None
POLICY = "open"
BUDGET = 6
RUNS_AFTER_DENY = False


def run(ctx):
    import workflow_gate as gate
    gate.record_handoff(ctx.payload)
    return None
