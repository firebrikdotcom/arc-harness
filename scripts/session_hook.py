#!/usr/bin/env python3
"""Bind a native lifecycle payload before invoking an existing shell hook."""

from __future__ import annotations

import os
from pathlib import Path
import shlex
import subprocess
import sys
import json

from run_paths import session_id

AUTO_INIT = Path(__file__).resolve().parent / "hooks" / "auto-init.sh"


def environment_for(payload: dict) -> dict:
    """This process's environment bound to the payload's session (HARNESS_SESSION_ID)."""
    environment = dict(os.environ)
    sid = session_id(payload.get("session_id"))
    if sid:
        environment["HARNESS_SESSION_ID"] = sid
    return environment


def startup_lines(payload: dict, raw: str, timeout: float | None = None) -> list[str]:
    """What auto-init.sh prints for this SessionStart payload (auto-init status and the
    harness brief), as lines; its stderr is dropped. The script always exits 0."""
    result = subprocess.run(["sh", str(AUTO_INIT)], input=raw, text=True, env=environment_for(payload),
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=timeout)
    return result.stdout.splitlines()


def main() -> int:
    raw = sys.stdin.read(1_000_001)
    if len(raw) > 1_000_000:
        return 0
    payload = json.loads(raw or "{}")
    environment = environment_for(payload)
    sid = session_id(payload.get("session_id"))
    if sid:
        env_file = environment.get("CLAUDE_ENV_FILE")
        if env_file and payload.get("hook_event_name") == "SessionStart":
            with open(env_file, "a") as output:
                output.write("\nexport HARNESS_SESSION_ID=" + shlex.quote(sid) + "\n")
    script = Path(sys.argv[1]).resolve()
    if script != AUTO_INIT:
        raise ValueError("unsupported native session hook")
    return subprocess.run(["sh", str(script)], input=raw, text=True, env=environment).returncode


if __name__ == "__main__":
    raise SystemExit(main())
