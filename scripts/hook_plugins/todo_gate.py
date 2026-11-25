"""The todo gate (scripts/workflow_gate.py): plans, active todos, and decision checkpoints.

Closed on UserPromptSubmit and PreToolUse while workflow.todo_gate enforces (or a
.harness-enforce file marks the project); open otherwise. Collection is the audit
plugin's job: this plugin records only the gate's own workflow events.
"""
from __future__ import annotations

from pathlib import Path

from hook_plugins.base import Result

NAME = "todo_gate"
SWITCH = "workflow_gate"
EVENTS = {"UserPromptSubmit", "PreToolUse", "PostToolUse", "PostToolUseFailure"}
AGENTS = {"claude-code", "codex"}
TOOLS = None
SOURCES = None
BUDGET = 10
RUNS_AFTER_DENY = False
DENY_EVENTS = {"UserPromptSubmit", "PreToolUse"}
ENFORCE_MARKER = ".harness-enforce"


def POLICY(ctx) -> str:  # noqa: N802 - the dispatcher reads POLICY
    if ctx.event not in DENY_EVENTS:
        return "open"
    workflow = ctx.config.get("workflow") if isinstance(ctx.config.get("workflow"), dict) else {}
    if workflow.get("todo_gate", "enforce") != "audit":
        return "closed"
    if ctx.cwd:
        try:
            here = Path(ctx.cwd).resolve()
            if any((parent / ENFORCE_MARKER).exists() for parent in (here, *here.parents)):
                return "closed"
        except OSError:
            return "closed"
    return "open"


def audit_on(config: dict) -> bool:
    hooks = config.get("hooks") if isinstance(config.get("hooks"), dict) else {}
    return hooks.get("workflow_audit", True) is not False


def run(ctx):
    import workflow_gate as gate
    with gate.audit_switch(audit_on(ctx.config)):
        if ctx.event in DENY_EVENTS:
            try:
                return Result(context=gate.policy_lines(ctx.payload))
            except ValueError as error:
                return Result(deny="TODO GATE: " + gate.deny_reason(error))
            except Exception as error:
                if POLICY(ctx) == "closed":
                    return Result(deny="TODO GATE: " + gate.deny_reason(error))
                raise
        # The call has already run: a busy store cannot undo it, so recording its outcome is advisory.
        try:
            gate.decision_posttool(ctx.payload)  # a store error propagates: the dispatcher notes it
        except ValueError as error:
            return Result(feedback="TODO GATE: " + gate.deny_reason(error))
    return None
