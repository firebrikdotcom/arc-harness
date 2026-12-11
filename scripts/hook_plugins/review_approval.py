"""Records a person's chat approval of a pending review (scripts/review_approval.py).

Always on: approval must not depend on the todo gate switch, since `harness review
submit` accepts chat approval only through this one-time receipt. The todo gate
also captures prompts; whichever runs first consumes the pending request, and the
second finds nothing pending. Codex prompts are captured by the todo gate only.
"""
from __future__ import annotations

import os
from pathlib import Path

from hook_plugins.base import Context, Result

NAME = "review_approval"
SWITCH = None
EVENTS = {"UserPromptSubmit"}
AGENTS = {"claude-code"}
TOOLS = None
SOURCES = None
POLICY = "open"
BUDGET = 5
RUNS_AFTER_DENY = True


def run(ctx: Context) -> Result | None:
    import review_approval
    from workflow_gate import runtime_notice

    prompt = ctx.payload.get("prompt")
    if not isinstance(prompt, str) or not ctx.cwd or not ctx.session_id or runtime_notice(ctx.payload):
        return None
    root = Path(__file__).resolve().parent.parent.parent
    try:
        review_approval.capture_prompt(
            harness_root=root,
            base_db=Path(os.environ.get("HARNESS_DB_ROOT") or root / ".harness-db"),
            project=ctx.cwd,
            session_id=ctx.session_id,
            prompt=prompt,
        )
    except (OSError, ValueError, KeyError):
        # Capture fails closed: no receipt, and ordinary work is not blocked.
        pass
    return None
