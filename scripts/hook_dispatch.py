#!/usr/bin/env python3
"""One hook entry point per agent event: runs the enabled plugins in scripts/hook_plugins.

Usage: hook_dispatch.py --agent claude-code|codex  (payload JSON on stdin)

Switches are read from config.json on every event, so a flip applies to the next
event without reinstalling hooks. Each plugin runs isolated: output captured,
exceptions caught, time capped. A closed plugin that fails denies PreToolUse and
UserPromptSubmit; an open one only leaves a note. Stop and SessionEnd always
answer {} with exit 0.
"""
from __future__ import annotations

import io
import json
import os
import re
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

AGENTS = ("claude-code", "codex")
DENY_EVENTS = {"PreToolUse", "UserPromptSubmit"}
POST_EVENTS = {"PostToolUse", "PostToolUseFailure"}
QUIET_EVENTS = {"Stop", "SessionEnd"}
# Seconds the installed hook entry allows per event, less a margin for our own exit.
DEADLINES = {"PreToolUse": 45, "PostToolUse": 40, "PostToolUseFailure": 40, "UserPromptSubmit": 20,
             "SessionStart": 30, "Stop": 10, "SessionEnd": 5}
MARGIN = 2.0
DEFAULT_BUDGET = 5.0


class PluginTimeout(BaseException):
    """Raised by the alarm; BaseException so a plugin's `except Exception` cannot swallow it."""


def load_config() -> dict:
    """config.json as harness_config.load() reads it; its defaults (all guards on) when unreadable."""
    try:
        import harness_config
    except Exception:
        return {"hooks": {}}
    try:
        return harness_config.load()
    except Exception:
        import copy
        return copy.deepcopy(harness_config.DEFAULTS)


class Broken:
    """Stands in for a plugin module that exists but failed to import."""

    def __init__(self, name: str, error: BaseException):
        from hook_plugins import IMPORT_FAILURE, import_failure_policy
        switch, events, _ = IMPORT_FAILURE.get(name, (name, None, "open"))
        self.NAME, self.SWITCH, self.EVENTS, self.error = name, switch, events, error
        self.POLICY = lambda ctx: import_failure_policy(name, ctx.config)
        self.BUDGET = 1.0

    def run(self, ctx):
        raise self.error


def load_plugins() -> list:
    import importlib
    from hook_plugins import ORDER
    plugins = []
    for name in ORDER:
        module = "hook_plugins." + name
        try:
            plugins.append(importlib.import_module(module))
        except ModuleNotFoundError as error:
            # Only the plugin's own module missing means "not installed yet".
            if error.name != module:
                plugins.append(Broken(name, error))
        except Exception as error:
            plugins.append(Broken(name, error))
    return plugins


def name_of(plugin) -> str:
    return getattr(plugin, "NAME", None) or getattr(plugin, "__name__", "plugin").rsplit(".", 1)[-1]


def enabled(plugin, config: dict) -> bool:
    switch = getattr(plugin, "SWITCH", None)
    if switch is None:
        return True
    hooks = config.get("hooks") if isinstance(config.get("hooks"), dict) else {}
    # A switch newer than this machine's config.json starts at the plugin's DEFAULT (on unless it says off).
    return hooks.get(switch, getattr(plugin, "DEFAULT", True)) is not False


def selected(plugin, ctx) -> bool:
    events = getattr(plugin, "EVENTS")
    if events is not None and ctx.event not in events:
        return False
    agents = getattr(plugin, "AGENTS", None)
    if agents is not None and ctx.agent not in agents:
        return False
    tools = getattr(plugin, "TOOLS", None)
    if tools and ctx.event in {"PreToolUse"} | POST_EVENTS and not re.fullmatch(tools, ctx.tool_name):
        return False
    sources = getattr(plugin, "SOURCES", None)
    if sources is not None and ctx.event == "SessionStart" and (ctx.payload.get("source") or "startup") not in sources:
        return False
    return enabled(plugin, ctx.config)


def policy_of(plugin, ctx) -> str:
    policy = getattr(plugin, "POLICY", "open")
    if callable(policy):
        try:
            policy = policy(ctx)
        except Exception:
            return "closed"
    return "closed" if policy == "closed" else "open"


class Captured:
    """Sends Python and descriptor-level stdout/stderr to a scratch file for the duration."""

    def __enter__(self):
        import tempfile
        self.saved_streams = sys.stdout, sys.stderr
        for stream in self.saved_streams:
            stream.flush()
        sys.stdout = sys.stderr = io.StringIO()
        self.saved_fds = []
        try:
            self.sink = tempfile.TemporaryFile()
            for fd in (1, 2):
                try:
                    self.saved_fds.append((fd, os.dup(fd)))
                    os.dup2(self.sink.fileno(), fd)
                except OSError:
                    pass
        except OSError:
            self.sink = None
        return self

    def __exit__(self, *exc):
        for fd, saved in self.saved_fds:
            os.dup2(saved, fd)
            os.close(saved)
        if self.sink:
            self.sink.close()
        sys.stdout, sys.stderr = self.saved_streams
        return False


def run_plugin(plugin, ctx, budget: float):
    """plugin.run(ctx) captured and capped at budget seconds; raises PluginTimeout when it overruns."""
    import signal
    timed = hasattr(signal, "setitimer") and _main_thread()
    if timed:
        def alarm(signum, frame):
            raise PluginTimeout()
        previous = signal.signal(signal.SIGALRM, alarm)
        signal.setitimer(signal.ITIMER_REAL, budget)
    try:
        with Captured():
            return plugin.run(ctx)
    finally:
        if timed:
            signal.setitimer(signal.ITIMER_REAL, 0)
            signal.signal(signal.SIGALRM, signal.SIG_DFL if previous is None else previous)


def _main_thread() -> bool:
    import threading
    return threading.current_thread() is threading.main_thread()


def write_env_file(payload: dict) -> None:
    """Binds child harness commands to this session, once per environment file."""
    import shlex
    env_file = os.environ.get("CLAUDE_ENV_FILE")
    sid = payload.get("session_id")
    if not env_file or not isinstance(sid, str) or not sid.strip() or "\n" in sid or "\r" in sid or len(sid.encode()) > 256:
        return
    line = "export HARNESS_SESSION_ID=" + shlex.quote(sid)
    try:
        with open(env_file, "a+") as output:
            output.seek(0)
            if line not in output.read().splitlines():
                output.write("\n" + line + "\n")
    except OSError:
        pass


def context_json(event: str, text: str) -> str:
    return json.dumps({"hookSpecificOutput": {"hookEventName": event, "additionalContext": text}})


def _dispatch(agent: str, payload: dict, raw: str, config, plugins) -> tuple[int, str, str]:
    from hook_plugins.base import Context, Result
    event = payload.get("hook_event_name")
    started = time.monotonic()
    config = load_config() if config is None else config
    ctx = Context(agent=agent, event=event, payload=payload, raw=raw, config=config,
                  deadline=started + DEADLINES.get(event, 10) - MARGIN)
    if event == "SessionStart":
        write_env_file(payload)
    plugins = load_plugins() if plugins is None else plugins
    denies, context, feedback, notes = [], [], [], []
    for plugin in plugins:
        if not selected(plugin, ctx):
            continue
        if ctx.denied and not getattr(plugin, "RUNS_AFTER_DENY", False):
            continue
        name = name_of(plugin)
        budget = ctx.remaining(float(getattr(plugin, "BUDGET", DEFAULT_BUDGET)))
        try:
            if budget <= 0:
                raise PluginTimeout()
            result = run_plugin(plugin, ctx, budget)
            if result is not None and not isinstance(result, Result):
                raise TypeError("plugin returned " + type(result).__name__)
        except (Exception, PluginTimeout) as error:
            kind = "Timeout" if isinstance(error, PluginTimeout) else type(error).__name__
            if event in DENY_EVENTS and policy_of(plugin, ctx) == "closed":
                result = Result(deny=f"HARNESS BLOCK: {name} unavailable ({kind})")
            else:
                notes.append(f"HARNESS HOOK: {name} skipped ({kind})")
                continue
        if result is None:
            continue
        if result.deny and event in DENY_EVENTS:
            ctx.denied = True
            ctx.deny_reasons.append(result.deny)
            denies.append(result.deny)
        context.extend(line for line in result.context if line)
        if result.feedback or (result.deny and event in POST_EVENTS):
            feedback.append(result.feedback or result.deny)
    note = "\n".join(notes)
    if event in QUIET_EVENTS:
        return 0, "{}\n", note
    if event in DENY_EVENTS and denies:
        return 2, "", "\n".join(denies + notes)
    if event in POST_EVENTS and feedback:
        return 2, "", "\n".join(feedback + notes)
    if context and event == "PreToolUse":
        return 0, context_json(event, "\n".join(context)) + "\n", note
    if context and event in ("UserPromptSubmit", "SessionStart"):
        return 0, "\n".join(context) + "\n", note
    return 0, "", note


def closed_enabled(agent: str, event: str, payload: dict, config, plugins) -> bool:
    """Whether a closed plugin would run on this event: decides a crash's exit code."""
    from hook_plugins.base import Context
    try:
        config = load_config() if config is None else config
        plugins = load_plugins() if plugins is None else plugins
        ctx = Context(agent=agent, event=event, payload=payload, raw="", config=config, deadline=time.monotonic())
    except Exception:
        return True
    for plugin in plugins:
        try:
            if selected(plugin, ctx) and policy_of(plugin, ctx) == "closed":
                return True
        except Exception:
            continue  # a plugin that cannot be read has no known policy: open
    return False


def failed(agent: str, event, payload: dict, config, plugins, reason: str) -> tuple[int, str, str]:
    """The answer when the payload or the dispatcher itself fails."""
    if event in QUIET_EVENTS:
        return 0, "{}\n", f"HARNESS HOOK: dispatcher failed ({reason})"
    if event in DENY_EVENTS and closed_enabled(agent, event, payload, config, plugins):
        return 2, "", f"HARNESS BLOCK: hook dispatcher failed ({reason})"
    return 0, "", f"HARNESS HOOK: dispatcher failed ({reason})"


def dispatch(agent: str, payload: dict, config: dict | None = None, plugins: list | None = None,
             raw: str | None = None) -> tuple[int, str, str]:
    """(exit code, stdout, stderr) for one hook event; config and plugins default to the installed ones."""
    event = payload.get("hook_event_name") if isinstance(payload, dict) else None
    try:
        return _dispatch(agent, payload, json.dumps(payload) if raw is None else raw, config, plugins)
    except Exception as error:
        return failed(agent, event, payload if isinstance(payload, dict) else {}, config, plugins, type(error).__name__)


def main(argv: list[str] | None = None) -> int:
    agent = event = None
    try:
        import argparse
        parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
        parser.add_argument("--agent", choices=AGENTS, required=True)
        agent = parser.parse_args(argv).agent
        import hook_input
        raw = sys.stdin.read(hook_input.POST_LIMIT + 2)
        found = re.search(r'"hook_event_name"\s*:\s*"(\w+)"', raw[:4096]) or re.search(r'"hook_event_name"\s*:\s*"(\w+)"', raw)
        event = found.group(1) if found else None
        tool = re.search(r'"tool_name"\s*:\s*"([^"]{1,200})"', raw[:4096])
        try:
            text = hook_input.read(io.StringIO(raw))
            payload = json.loads(text or "{}")
            if not isinstance(payload, dict):
                raise ValueError("payload is not an object")
        except ValueError as error:
            code, out, err = failed(agent, event, {"hook_event_name": event, "tool_name": tool.group(1) if tool else ""}, None, None,
                                    "oversized payload" if "limit" in str(error) else "invalid payload")
        else:
            code, out, err = dispatch(agent, payload, raw=text)
    except SystemExit:
        raise
    except BaseException as error:
        try:
            code, out, err = failed(agent or AGENTS[0], event, {"hook_event_name": event}, None, None, type(error).__name__)
        except BaseException:
            code, out, err = (0, "{}\n", "") if event in QUIET_EVENTS else (2 if event in DENY_EVENTS else 0, "", "HARNESS BLOCK: hook dispatcher failed")
    if out:
        sys.stdout.write(out)
    if err:
        sys.stderr.write(err.rstrip("\n") + "\n")
    return code


if __name__ == "__main__":
    sys.exit(main())
