"""Starts a detached cleanup of merged, idle, clean worktrees (scripts/worktree_cleanup.py)
at session start and after a merge-like shell command; never waits for it."""
from __future__ import annotations

from hook_plugins.base import Context, Result

NAME = "worktree_cleanup"
SWITCH = "worktree_cleanup"
EVENTS = {"SessionStart", "PostToolUse"}
AGENTS = None
# Applies to PostToolUse only; the hook then checks for a merge-like command.
TOOLS = r"Bash|shell|exec_command|local_shell|container\.exec"
SOURCES = None
POLICY = "open"
BUDGET = 3
RUNS_AFTER_DENY = False


def run(ctx: Context) -> Result | None:
    import worktree_cleanup
    worktree_cleanup.handle(ctx.payload)
    return None
