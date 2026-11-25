#!/usr/bin/env python3
"""PostToolUse / PostToolUseFailure hook: stop a run that keeps failing the same way.

For every shell call it reports the outcome to `harness failure` in the payload's
session and project. A failure is keyed by the command and signed by its
normalized error (numbers, hashes, and temporary paths removed), so the same
command failing with the same error twice in a row pauses the run; a different
error restarts the count and a success clears it. Neither the command nor the
error text is stored, only digests and a short first line for the pause notice.
Exits 2 with the pause notice on stderr when the run pauses, else 0.

A failed non-inspection command that does not pause the run asks Jev for the
next step (progress_assessment) when HARNESS_JEV_CHECKPOINTS=1 and Jev is
active. Only fixed action labels and curated task/step summaries are sent,
never the command or its output. A confident choice reaches the agent with
exit 2; otherwise the agent decides and the hook stays silent.
"""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

import hook_input
from run_paths import session_id

SHELL_TOOLS = {"Bash", "shell", "exec_command", "local_shell", "container.exec"}
VOLATILE = (
    (re.compile(r"/tmp/[^\s:'\"]+"), "/tmp/X"),
    (re.compile(r"\b[0-9a-f]{7,64}\b"), "H"),
    (re.compile(r"\d+(\.\d+)?"), "N"),
    (re.compile(r"[ \t]+"), " "),
)
from jev_moments import NEXT_STEPS


def advise_next_step(payload: dict, project: Path, signature: str, tracked: bool = True) -> str | None:
    """Jev's confident next step after a failed action, or None when the agent decides.

    tracked says whether the repeated-failure stop counts this command (it does not
    when the failure_tracking hook is switched off), so Jev is not told a repeat pauses.
    """
    import jev_context
    import jev_moments
    sid = payload.get("session_id")
    kind = jev_context.action_type(payload)
    if not isinstance(sid, str) or not sid or kind == "inspection" or not jev_moments.enabled():
        # A failed search or listing usually means "no match", not a problem to triage.
        return None
    context = jev_moments.load_context(sid)
    facts = [*jev_moments.session_facts(context)[:2], "Failed action type: " + kind,
             *jev_context.action_facts(payload)]
    if tracked:
        facts.append("The same command has not failed this way twice in a row; a repeat would pause the run")
    return jev_moments.ask(project=project, session_id=sid, family="progress_assessment",
                           goal="Choose the next step after a failed command", facts=facts, choices=NEXT_STEPS,
                           scope=jev_moments.scope_of(context, failure=signature), origin="failure_followup")


def normalize(text: str) -> str:
    for pattern, replacement in VOLATILE:
        text = pattern.sub(replacement, text)
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    return "\n".join(lines[-20:])


def digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def outcome(payload: dict) -> tuple[bool, str]:
    """(failed, error text) from either runtime's post-tool payload."""
    response = payload.get("tool_response")
    response = response if isinstance(response, dict) else {}
    code = response.get("exit_code", response.get("exitCode"))
    failed = (payload.get("hook_event_name") == "PostToolUseFailure" or response.get("is_error") is True
              or response.get("isError") is True or (type(code) is int and code != 0))
    parts = [payload.get("error"), response.get("stderr"), response.get("output"), response.get("stdout")]
    return failed, "\n".join(part for part in parts if isinstance(part, str) and part)


@dataclass
class Failure:
    """One shell call's outcome as the repeated-failure stop sees it."""
    failed: bool
    command_key: str
    signature: str | None  # digest of the normalized error, for failures only
    detail: str            # first error line, for failures only
    cwd: str


def inspect(payload: dict) -> Failure | None:
    """The tracked outcome of a post-tool payload, or None for a call the stop ignores
    (not a shell tool, empty or harness bookkeeping command, missing directory)."""
    if payload.get("tool_name") not in SHELL_TOOLS:
        return None
    tool_input = payload.get("tool_input") if isinstance(payload.get("tool_input"), dict) else {}
    command = tool_input.get("command", tool_input.get("cmd", ""))
    command = " ".join(map(str, command)) if isinstance(command, list) else str(command)
    if not command.strip() or re.search(r"(^|[\s/])harness\s+(continue|status|step|workflow|failure|brief)\b", command):
        return None
    cwd = payload.get("cwd") or os.getcwd()
    if not os.path.isdir(cwd):
        return None
    failed, error = outcome(payload)
    key = digest(" ".join(command.split()))
    if not failed:
        return Failure(False, key, None, "", cwd)
    first = next((line.strip() for line in error.splitlines() if line.strip()), "no error text")
    return Failure(True, key, digest(normalize(error)), first[:200], cwd)


def record(payload: dict, failure: Failure, timeout: float = 30) -> subprocess.CompletedProcess:
    """Report the outcome to `harness failure` in the payload's session; exit 3 means the run paused."""
    args = ["failure", "clear", "--command-key", failure.command_key]
    if failure.failed:
        args = ["failure", "record", "--command-key", failure.command_key, "--signature", failure.signature,
                "--detail", failure.detail]
    environment = dict(os.environ)
    sid = session_id(payload.get("session_id"))
    if sid:
        environment["HARNESS_SESSION_ID"] = sid
    harness = Path(__file__).resolve().parent / "harness"
    return subprocess.run([str(harness), *args], cwd=failure.cwd, env=environment, capture_output=True, text=True,
                          timeout=timeout)


def evaluate(payload: dict, timeout: float = 30) -> tuple[Failure | None, int | None, str | None]:
    """(outcome, `harness failure` exit code, pause notice) for one post-tool payload.
    The notice is set only when this call paused the run."""
    failure = inspect(payload)
    if failure is None:
        return None, None, None
    result = record(payload, failure, timeout)
    notice = result.stdout.strip() if result.returncode == 3 else None
    return failure, result.returncode, notice


def next_step_line(payload: dict, failure: Failure, tracked: bool = True) -> str | None:
    """`Jev next step: …` for a failed call when Jev is confident, else None; advice errors are swallowed."""
    if not failure.failed:
        return None
    try:
        action = advise_next_step(payload, Path(failure.cwd).resolve(), failure.signature, tracked)
    except Exception:
        # Advice is optional: an unavailable store or provider must not affect the failed call.
        return None
    return f"Jev next step: {action}. {NEXT_STEPS[action]}" if action in NEXT_STEPS else None


def main() -> int:
    try:
        raw = hook_input.read()
    except ValueError:
        return 0
    payload = json.loads(raw or "{}")
    failure, code, notice = evaluate(payload)
    if failure is None:
        return 0
    if code == 3:
        # Exit 2 hands the pause notice to the agent with the failed call's result.
        print(notice, file=sys.stderr)
        return 2
    if failure.failed and code == 0:
        line = next_step_line(payload, failure)
        if line:
            print(line, file=sys.stderr)
            return 2
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, TypeError, subprocess.SubprocessError):
        raise SystemExit(0)
