"""Repeated-command observer: counts command digests in the session's active run
(scripts/observe_commands.py) and records a Jev tool-repeat checkpoint at the threshold."""
from __future__ import annotations

from hook_plugins.base import Context, Result

NAME = "command_observer"
SWITCH = "command_observer"
EVENTS = {"PreToolUse"}
AGENTS = None
# observe_commands.TOOLS
TOOLS = r"Bash|exec_command|functions\.exec_command"
SOURCES = None
POLICY = "open"
BUDGET = 10
RUNS_AFTER_DENY = False


def run(ctx: Context) -> Result | None:
    import observe_commands
    observe_commands.observe(ctx.payload, timeout=max(0.1, ctx.remaining(BUDGET)))
    return None
