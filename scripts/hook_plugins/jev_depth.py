"""Jev depth check: before scripts/verify.sh or harness dispatch, one line when Jev's depth differs.

Off unless hooks.jev_depth is true. Recognises the command locally; Jev gets only
counts and labels (jev_moments.depth_facts), never the command or a path. It
never denies: a verify or dispatch runs as typed, with at most a context line.
"""
from __future__ import annotations

import json
import os
from pathlib import Path, PurePosixPath
import shlex

from hook_plugins.base import Context, Result

NAME = "jev_depth"
SWITCH = "jev_depth"
DEFAULT = False
EVENTS = {"PreToolUse"}
AGENTS = None
TOOLS = r"Bash|shell|exec_command|functions\.exec_command|local_shell|container\.exec"
SOURCES = None
POLICY = "open"
BUDGET = 7
RUNS_AFTER_DENY = False

SHELLS = {"sh", "bash", "dash", "zsh"}
SEPARATORS = set(";&|()")
# dispatch subcommands that choose or launch workers; status and the like are not a depth choice.
DISPATCH_ACTIONS = {"create", "run", "execute"}
PLAN_LIMIT = 256_000


def command_of(payload: dict) -> str | None:
    tool_input = payload.get("tool_input") if isinstance(payload.get("tool_input"), dict) else {}
    command = tool_input.get("command", tool_input.get("cmd"))
    if isinstance(command, list) and all(isinstance(part, str) for part in command):
        return shlex.join(command)
    return command if isinstance(command, str) else None


def segments(command: str) -> list[list[str]]:
    lexer = shlex.shlex(command, posix=True, punctuation_chars=True)
    lexer.whitespace_split = True
    found, current = [], []
    for token in lexer:
        if token and set(token) <= SEPARATORS:
            found.append(current)
            current = []
        else:
            current.append(token)
    found.append(current)
    return [segment for segment in found if segment]


def option(words: list[str], name: str) -> str | None:
    for index, word in enumerate(words):
        if word == name and index + 1 < len(words):
            return words[index + 1]
        if word.startswith(name + "="):
            return word.split("=", 1)[1]
    return None


def classify(words: list[str], depth: int = 0) -> tuple[str, list[str]] | None:
    """('verify'|'dispatch', the words after the program) for one simple command, else None."""
    while words and ("=" in words[0] and not words[0].startswith("=") or PurePosixPath(words[0]).name == "env"):
        words = words[1:]
    if words and PurePosixPath(words[0]).name in SHELLS:
        words = words[1:]
        while words and words[0].startswith("-"):
            inline = "c" in words[0][1:] and not words[0].startswith("--")
            words = words[1:]
            if inline and words and depth < 2:
                return scan(words[0], depth + 1)
    if len(words) >= 2 and PurePosixPath(words[0]).name == "harness-runtime" and words[1] == "exec":
        words = words[2:]
    if not words:
        return None
    if words[0] == "scripts/verify.sh" or words[0].endswith("/scripts/verify.sh"):
        return "verify", words[1:]
    if PurePosixPath(words[0]).name == "harness" and len(words) >= 2 and words[1] == "dispatch" \
            and (len(words) == 2 or words[2] in DISPATCH_ACTIONS):
        return "dispatch", words[2:]
    return None


def scan(command: str, depth: int = 0) -> tuple[str, list[str]] | None:
    try:
        parts = segments(command)
    except ValueError:
        return None
    for words in parts:
        found = classify(words, depth)
        if found:
            return found
    return None


def plan_counts(path: Path) -> dict | None:
    """Worker counts from a dispatch --plan file; None when it cannot be read."""
    try:
        if path.stat().st_size > PLAN_LIMIT:
            return None
        workers = json.loads(path.read_text(encoding="utf-8")).get("workers")
    except (OSError, ValueError, AttributeError):
        return None
    if not isinstance(workers, list):
        return None
    return {"workers": len(workers),
            "edit": sum(isinstance(item, dict) and item.get("access") == "edit" for item in workers)}


def run(ctx: Context) -> Result | None:
    command = command_of(ctx.payload)
    found = scan(command) if command else None
    if not found or not ctx.session_id:
        return None
    import jev_moments
    if not jev_moments.enabled():
        return None
    kind, words = found
    cwd = Path(ctx.cwd or os.getcwd())
    project = option(words, "--project")
    project = (cwd / os.path.expanduser(project)).resolve() if project else cwd.resolve()
    workers = None
    if kind == "dispatch":
        plan = option(words, "--plan")
        workers = plan_counts(cwd / os.path.expanduser(plan)) if plan else None
    line = jev_moments.verification_depth(project, ctx.session_id, kind, "--light" in words, workers)
    return Result(context=[line]) if line else None
