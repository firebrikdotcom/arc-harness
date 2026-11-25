"""Starts a detached sweep that removes base64 images from idle session logs
(scripts/slim_session_logs.py) at session start and end; never waits for it."""
from __future__ import annotations

from hook_plugins.base import Context, Result

NAME = "session_log_cleanup"
SWITCH = "session_log_cleanup"
EVENTS = {"SessionStart", "SessionEnd"}
AGENTS = None
TOOLS = None
SOURCES = None
POLICY = "open"
BUDGET = 3
RUNS_AFTER_DENY = False


def run(ctx: Context) -> Result | None:
    import slim_session_logs
    slim_session_logs.spawn()
    return None
