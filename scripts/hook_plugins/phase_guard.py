"""Phase guard: runs the project's own scripts/hooks/require-phase.sh on write and shell calls.

The guard belongs to the checkout the call works in (the git root of the payload's
cwd), so a stale worktree keeps its own rules and its guard-version check. It runs
only where that checkout ships the guard, and not for Claude Code while the
checkout's .claude/settings.json still installs require-phase.sh itself (that hook
already judged the call and counted its step).

Codex calls are put in the shape the script reads: a shell call (shell,
exec_command, ...) becomes a Bash call with one command string. apply_patch goes
to the script as is when the script understands it; an older script judges each
file of the patch as a Write.
"""
from __future__ import annotations

import json
import os
import re
import shlex
import signal
import subprocess
from pathlib import Path

from hook_plugins.base import Context, Result

NAME = "phase_guard"
SWITCH = "phase_guard"
EVENTS = {"PreToolUse"}
AGENTS = None
CLAUDE_TOOLS = ("Write", "Edit", "MultiEdit", "NotebookEdit", "Bash")
SHELL_TOOLS = ("shell", "exec_command", "local_shell", "container.exec")
PATCH_TOOL = "apply_patch"
TOOLS = r"(functions\.)?(" + "|".join(re.escape(name) for name in CLAUDE_TOOLS + SHELL_TOOLS + (PATCH_TOOL,)) + ")"
SOURCES = None
POLICY = "closed"
# harness status and harness step run inside the script; the event allows 45 seconds.
BUDGET = 30
RUNS_AFTER_DENY = False

SCRIPT = "scripts/hooks/require-phase.sh"
PATCH_FILE = re.compile(r"^\*\*\* (?:Add File|Update File|Delete File|Move to): (.+?)\s*$", re.M)


def project_root(cwd: str | None) -> Path | None:
    """The git top level of the call's working directory, or None outside a repository."""
    start = cwd if cwd and os.path.isdir(cwd) else os.getcwd()
    try:
        done = subprocess.run(["git", "-C", start, "rev-parse", "--show-toplevel"], capture_output=True,
                              text=True, timeout=5, stdin=subprocess.DEVNULL)
    except (OSError, subprocess.SubprocessError):
        return None
    top = done.stdout.strip()
    return Path(top) if done.returncode == 0 and top else None


def legacy_hook_installed(root: Path) -> bool:
    try:
        return "require-phase.sh" in (root / ".claude" / "settings.json").read_text(errors="replace")
    except OSError:
        return False


def base_tool(name: str) -> str:
    return name[len("functions."):] if name.startswith("functions.") else name


def shell_command(tool_input: dict) -> str:
    """One command string from command or cmd, a string or an argv list (bash -lc SCRIPT keeps SCRIPT)."""
    command = tool_input.get("command", tool_input.get("cmd", ""))
    if isinstance(command, list):
        words = [str(word) for word in command]
        if len(words) >= 3 and os.path.basename(words[0]) in {"sh", "bash", "zsh", "dash"} and words[1] in {"-c", "-lc", "-cl"}:
            return words[2]
        return shlex.join(words)
    return command if isinstance(command, str) else ""


def patch_text(tool_input: dict) -> str:
    for key in ("input", "patch", "command"):
        value = tool_input.get(key)
        if isinstance(value, str) and value:
            return value
    return ""


def patch_files(text: str) -> list[str]:
    return list(dict.fromkeys(name.strip() for name in PATCH_FILE.findall(text)))


def working_dir(payload: dict, tool_input: dict) -> str | None:
    cwd = payload.get("cwd") if isinstance(payload.get("cwd"), str) else None
    workdir = tool_input.get("workdir")
    if isinstance(workdir, str) and workdir:
        return os.path.join(cwd, workdir) if cwd and not os.path.isabs(workdir) else workdir
    return cwd


def script_reads_patches(script: Path) -> bool:
    try:
        return PATCH_TOOL in script.read_text(errors="replace")
    except OSError:
        return False


def payloads(ctx: Context, script: Path) -> list[str]:
    """The stdin payloads the script judges for this call; one, except for a patch on an older script."""
    tool = base_tool(ctx.tool_name)
    if ctx.agent == "claude-code" and tool in CLAUDE_TOOLS and tool == ctx.tool_name:
        return [ctx.raw]
    payload = dict(ctx.payload)
    tool_input = payload.get("tool_input") if isinstance(payload.get("tool_input"), dict) else {}
    cwd = working_dir(payload, tool_input)
    if cwd:
        payload["cwd"] = cwd
    if tool in ("Bash",) + SHELL_TOOLS:
        payload.update(tool_name="Bash", tool_input={"command": shell_command(tool_input)})
        return [json.dumps(payload)]
    if tool == PATCH_TOOL:
        text = patch_text(tool_input)
        if script_reads_patches(script):
            payload.update(tool_name=PATCH_TOOL, tool_input={"input": text})
            return [json.dumps(payload)]
        files = patch_files(text)
        # A patch naming no file still reaches the script, which refuses a Write without a path.
        return [json.dumps({**payload, "tool_name": "Write", "tool_input": {"file_path": name}}) for name in files or [""]]
    payload["tool_name"] = tool
    return [json.dumps(payload)]


def judge(script: Path, root: Path, stdin: str, timeout: float) -> str | None:
    """None when the script allows the call, else the deny message."""
    env = {**os.environ, "CLAUDE_PROJECT_DIR": str(root)}
    process = subprocess.Popen(["sh", str(script)], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                               stderr=subprocess.PIPE, cwd=str(root), env=env, text=True, start_new_session=True)
    try:
        _, err = process.communicate(stdin, timeout=timeout)
    except BaseException:
        # The script's own children (harness status, harness step) go with it.
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except OSError:
            pass
        process.wait()
        raise
    if process.returncode == 0:
        return None
    message = err.strip()
    if process.returncode == 2:
        return message or "HARNESS BLOCK: the phase guard refused this call."
    return f"HARNESS BLOCK: phase guard failed (exit {process.returncode}). {message}".strip()


def run(ctx: Context) -> Result | None:
    root = project_root(ctx.cwd)
    if root is None:
        return None
    script = root / SCRIPT
    if not script.is_file() or not (root / "scripts" / "guard-version").is_file():
        return None
    if ctx.agent == "claude-code" and legacy_hook_installed(root):
        return None
    for stdin in payloads(ctx, script):
        denial = judge(script, root, stdin, ctx.remaining(BUDGET))
        if denial:
            return Result(deny=denial)
    return None
