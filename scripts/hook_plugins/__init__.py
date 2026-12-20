"""Hook plugins run by scripts/hook_dispatch.py, in ORDER for every event.

A name whose module is absent is not installed yet and is skipped. Order per
event follows from this list: PreToolUse phase_guard, todo_gate,
command_observer, jev_search, jev_depth, audit; Post* todo_gate, failure_tracking (pause
notice) before jev_failure (next step); audit last so it sees every deny.
"""
from __future__ import annotations

ORDER = [
    "phase_guard",
    "todo_gate",
    "command_observer",
    "jev_search",
    "jev_depth",
    "session_startup",
    "directives",
    "session_log_cleanup",
    "worktree_cleanup",
    "failure_tracking",
    "jev_failure",
    "jev_effort",
    "jev_handoff",
    "review_approval",
    "audit",
]

# How a plugin whose module exists but fails to import is treated: (switch, events, policy).
# Unlisted names fail open on every event.
IMPORT_FAILURE = {
    "phase_guard": ("phase_guard", {"PreToolUse"}, "closed"),
    "todo_gate": ("workflow_gate", {"UserPromptSubmit", "PreToolUse"}, "enforce"),
}


def import_failure_policy(name: str, config: dict) -> str:
    """closed or open for a plugin that could not be imported."""
    policy = IMPORT_FAILURE.get(name, (None, None, "open"))[2]
    if policy == "enforce":
        workflow = config.get("workflow") if isinstance(config.get("workflow"), dict) else {}
        return "closed" if workflow.get("todo_gate", "enforce") == "enforce" else "open"
    return policy
