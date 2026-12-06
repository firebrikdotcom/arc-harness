"""Session start: refresh the owner's directives block in the global guides (scripts/install-directives.py).

The on/off switch is `directives.sources` in config.json, not a `hooks.*` key: a hooks key
unknown to an older pinned release (or to the dashboard) would make that release reject the
whole file. With no sources this plugin does nothing, so a test or another installation with
an empty config never removes the owner's block; run the installer once to remove it.

When the refresh changed the block, the new text is also returned as context, because the
agent may have read its guide before this hook ran.
"""
from __future__ import annotations

from pathlib import Path

from hook_plugins.base import Context, Result

NAME = "directives"
SWITCH = None
EVENTS = {"SessionStart"}
AGENTS = None
TOOLS = None
SOURCES = None
POLICY = "open"
BUDGET = 5
RUNS_AFTER_DENY = False
# Context larger than this is replaced by a pointer to the guide.
MAX_CONTEXT = 8000


def run(ctx: Context) -> Result | None:
    section = ctx.config.get("directives")
    sources = section.get("sources") if isinstance(section, dict) else None
    if not sources:
        return None
    import importlib.util
    script = Path(__file__).resolve().parent.parent / "install-directives.py"
    spec = importlib.util.spec_from_file_location("install_directives", script)
    installer = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(installer)
    try:
        report, block = installer.install(Path.home(), list(sources))
    except installer.DirectiveError as error:
        return Result(context=[f"HARNESS DIRECTIVES: not refreshed ({error}); the guides keep their previous block."])
    if not any(line.startswith(("refreshed:", "removed:")) for line in report):
        return None
    text = "\n".join(block[1:-1]) if block else "(none)"
    if len(text) > MAX_CONTEXT:
        text = "Read the harness-directives block in ~/.claude/CLAUDE.md or ~/.codex/AGENTS.md."
    return Result(context=["HARNESS DIRECTIVES: the owner's directives changed since your guide was written; they now read:", text])
