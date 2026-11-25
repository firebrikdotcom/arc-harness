"""Session start: initialise the project and print the harness brief (scripts/hooks/auto-init.sh).

Runs this checkout's auto-init.sh as a subprocess and returns its output as context.
The dispatcher core already writes HARNESS_SESSION_ID to CLAUDE_ENV_FILE, which was
the only thing session_hook.py added to the environment file.
"""
from __future__ import annotations

from hook_plugins.base import Context, Result

NAME = "session_startup"
SWITCH = "session_startup"
EVENTS = {"SessionStart"}
AGENTS = None
TOOLS = None
SOURCES = {"startup", "resume", "clear"}
POLICY = "open"
BUDGET = 25
RUNS_AFTER_DENY = False


def run(ctx: Context) -> Result | None:
    import session_hook
    lines = session_hook.startup_lines(ctx.payload, ctx.raw, timeout=max(0.1, ctx.remaining(BUDGET)))
    return Result(context=lines) if lines else None
