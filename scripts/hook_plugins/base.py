"""The contract between scripts/hook_dispatch.py and its plugins.

A plugin is a module in this package listed in ORDER (__init__.py) with:

    NAME = "todo_gate"                  # shown in notes and deny messages
    SWITCH = "workflow_gate"            # hooks.<key> in config.json; None = always on
    EVENTS = {"UserPromptSubmit", "PreToolUse"}
    AGENTS = None                       # or {"claude-code", "codex"}
    TOOLS = None                        # regex fullmatched against tool_name on tool events
    SOURCES = None                      # SessionStart sources, e.g. {"startup", "resume"}
    POLICY = "closed"                   # or "open", or a callable policy(ctx) -> "closed"|"open"
    BUDGET = 10                         # seconds; the dispatcher also caps it at the event deadline
    RUNS_AFTER_DENY = False             # True still runs after an earlier plugin denied (sees ctx.denied)

    def run(ctx: Context) -> Result | None: ...

Plugins report only through Result: anything they print, or a child process
writes to the inherited descriptors, is captured and dropped. A child process
should take its timeout from ctx.remaining(BUDGET).
"""
from __future__ import annotations

import time
from dataclasses import dataclass, field
from typing import Any

TOOL_EVENTS = {"PreToolUse", "PostToolUse", "PostToolUseFailure"}


@dataclass
class Context:
    agent: str
    event: str
    payload: dict[str, Any]
    raw: str
    config: dict[str, Any]
    deadline: float
    # Values one plugin leaves for a later one in the same event (e.g. a failure signature).
    shared: dict[str, Any] = field(default_factory=dict)
    denied: bool = False
    deny_reasons: list[str] = field(default_factory=list)

    @property
    def tool_name(self) -> str:
        name = self.payload.get("tool_name")
        return name if isinstance(name, str) else ""

    @property
    def session_id(self) -> str | None:
        value = self.payload.get("session_id")
        return value if isinstance(value, str) and value else None

    @property
    def cwd(self) -> str | None:
        value = self.payload.get("cwd")
        return value if isinstance(value, str) and value else None

    def remaining(self, cap: float | None = None) -> float:
        """Seconds left before the event deadline, at most cap; never negative."""
        left = max(0.0, self.deadline - time.monotonic())
        return min(left, cap) if cap is not None else left


@dataclass
class Result:
    deny: str | None = None          # PreToolUse/UserPromptSubmit: block with this message
    context: list[str] = field(default_factory=list)  # lines for the agent (additionalContext or plain stdout)
    feedback: str | None = None      # PostToolUse*: exit 2 with this message on stderr
