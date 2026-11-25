"""Jev's next step after a failed shell command (`Jev next step: …` as feedback).

Uses the outcome failure_tracking left in ctx.shared["failure"], or inspects the
payload itself when that plugin is switched off. As before the dispatcher, it stays
silent when the call paused the run or the failure could not be recorded.
Gated by jev_moments.enabled() inside failure_budget.advise_next_step.
"""
from __future__ import annotations

from hook_plugins.base import Context, Result

NAME = "jev_failure"
SWITCH = "jev_failure"
EVENTS = {"PostToolUse", "PostToolUseFailure"}
AGENTS = None
TOOLS = r"Bash|shell|exec_command|local_shell|container\.exec"
SOURCES = None
POLICY = "open"
BUDGET = 25
RUNS_AFTER_DENY = False


def run(ctx: Context) -> Result | None:
    import failure_budget
    shared = ctx.shared.get("failure")
    if shared:
        if shared["paused"] or shared["returncode"] != 0:
            return None
        failure, tracked = shared["outcome"], True
    else:
        failure, tracked = failure_budget.inspect(ctx.payload), False
    if failure is None or not failure.failed:
        return None
    line = failure_budget.next_step_line(ctx.payload, failure, tracked=tracked)
    return Result(feedback=line) if line else None
