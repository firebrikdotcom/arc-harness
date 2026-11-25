"""Repeated-failure stop: the same shell command failing the same way twice in a row pauses the run.

Wraps scripts/failure_budget.py. Leaves the call's outcome in ctx.shared["failure"]
for jev_failure, and returns the pause notice as feedback when this call paused the run.
"""
from __future__ import annotations

from hook_plugins.base import Context, Result

NAME = "failure_tracking"
SWITCH = "failure_tracking"
EVENTS = {"PostToolUse", "PostToolUseFailure"}
AGENTS = None
# failure_budget.SHELL_TOOLS, kept literal so loading the plugin stays cheap.
TOOLS = r"Bash|shell|exec_command|local_shell|container\.exec"
SOURCES = None
POLICY = "open"
BUDGET = 30
RUNS_AFTER_DENY = False


def run(ctx: Context) -> Result | None:
    import failure_budget
    failure = failure_budget.inspect(ctx.payload)
    if failure is None:
        return None
    result = failure_budget.record(ctx.payload, failure, timeout=max(0.1, ctx.remaining(BUDGET)))
    paused = result.returncode == 3
    ctx.shared["failure"] = {"outcome": failure, "tracked": True, "returncode": result.returncode, "paused": paused}
    if paused:
        return Result(feedback=result.stdout.strip())
    return None
