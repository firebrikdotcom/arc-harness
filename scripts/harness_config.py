#!/usr/bin/env python3
"""Shared runtime switches; strict JSON with brief _doc fields, never secrets."""
from __future__ import annotations

import argparse
import copy
import fcntl
import json
import math
import os
import re
import tempfile
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parent.parent
DEFAULTS = {
    "version": 1,
    "_doc": "Machine-wide runtime switches. No credentials. CLI and dashboard preserve other sections.",
    "typesafe": {
        "_doc": "mode: off = no calls; shadow = observe advice, the agent decides; active = follow choices at or above min_confidence within existing rules.",
        "mode": "shadow",
        "model": "jev-1.13.0",
        "min_confidence": 0.70,
        "_doc_min_confidence": "Accept Jev choices only at or above this confidence; otherwise ask the agent to reason.",
        "checkpoints": True,
        "enforce_decisions": False,
        "_doc_enforce_decisions": "Require decision records at covered native execution seams; internal judgments use harness decision explicitly.",
        "decision_ttl_seconds": 300,
        "_doc_decision_ttl_seconds": "Reuse only unchanged decision states within this many seconds; consumed action receipts remain single-use.",
        "context_request_limit": 2,
        "_doc_context_request_limit": "How many gather_context/insufficient_information requests (0-2) may block a tool call per prompt and active todo before the main agent decides.",
        "read_only_commands": [],
        "_doc_read_only_commands": "Extra read-only shell commands as word prefixes (e.g. 'career-scheduler phone text'); they count as evidence reads and skip the decision checkpoint. Never list a command that submits, writes or sends.",
        "read_only_tools": [],
        "_doc_read_only_tools": "Extra read-only tool names or '__suffixes' (connector reads such as 'search_threads'); treated like Read. Never list a tool that sends, writes or deletes.",
        "_doc_checkpoints": "Enable automatic phase/session checkpoints; required checks always remain enforced.",
    },
    "dispatch": {
        "_doc": "Enable role-scoped dispatch. False keeps execution with the parent and prevents new worker launches.",
        "enabled": False,
        "max_workers": 3,
        "_doc_max_workers": "Maximum simultaneous native and external workers per run.",
        "max_context_bytes": 12000,
        "_doc_max_context_bytes": "Maximum UTF-8 bytes in each worker's role packet; do not include full conversation history.",
        "timeout_seconds": 900,
        "_doc_timeout_seconds": "Stop timed-out external processes and require native parent cancellation at this deadline.",
        "profiles": {
            "native_scan": {"provider": "native", "model": "gpt-6-luna", "effort": "high", "role": "explorer", "agent_type": "explorer"},
            "native_build": {"provider": "native", "model": "gpt-6.1-sol", "effort": "medium", "role": "implementer", "agent_type": "worker"},
            "native_review": {"provider": "native", "model": "gpt-6.1-sol", "effort": "high", "role": "reviewer", "agent_type": "code-reviewer"},
            "codex_build": {"provider": "codex", "model": "gpt-6.1-sol", "effort": "medium", "role": "implementer"},
            "claude_review": {"provider": "claude", "model": "sonnet", "effort": "medium", "role": "reviewer"}
        },
        "_doc_profiles": "Eligible role/model/backend combinations. Native needs parent tools; command providers use operator-configured argv only; amp providers also need amp.enabled.",
    },
    "telemetry": {
        "_doc": "Dashboard collection only; does not enable TypeSafe or dispatch. Unavailable service queues events locally.",
        "enabled": True,
        "jev": True,
        "workflow": True,
        "workflow_prompts": False,
        "workflow_context": False,
        "_doc_jev": "Collect decision, routing and agent measurements.",
        "_doc_workflow": "Collect session, task, todo and tool lifecycle events.",
        "_doc_workflow_prompts": "Store full future user prompts; requires workflow collection. Saved history is retained.",
        "_doc_workflow_context": "Record the session-log slice each agent turn considered, at the end of the turn; requires workflow collection. Saved history is retained.",
    },
    "hooks": {
        "_doc": "Harness hook plugins the dispatcher runs; each switch applies on the next event. Installing hooks no longer depends on these: the installer always writes one dispatcher entry per event and preserves unrelated hooks.",
        "session_startup": True,
        "workflow_audit": True,
        "workflow_gate": True,
        "command_observer": True,
        "failure_tracking": True,
        "worktree_cleanup": True,
        "session_log_cleanup": True,
        "retrieval_reminder": True,
        "phase_guard": True,
        "jev_effort": True,
        "jev_failure": True,
        "jev_handoff": True,
        "jev_depth": False,
        "_doc_jev_effort": "Jev effort check: advice on reasoning effort for each new prompt.",
        "_doc_jev_failure": "Jev failure check: next-step advice after a failed command.",
        "_doc_jev_handoff": "Jev handoff check at the end of each turn; recorded only.",
        "_doc_jev_depth": "Jev depth check: light or full advice before scripts/verify.sh and harness dispatch. Off by default.",
    },
    "workflow": {
        "_doc": "Todo gate mode for every agent's hooks. audit records prompts, plans, tool calls and checks but denies nothing; enforce requires plans and decision checkpoints. A .harness-enforce file at a project root enforces that project in audit mode.",
        "todo_gate": "enforce",
        "_doc_todo_gate": "audit or enforce.",
    },
    "amp": {
        "_doc": "Run dispatch workers in Amp orb threads (amp -ox). On: every worker is offered an orb first and falls back to its listed profiles when an orb cannot take it. Off: no orb is started.",
        "enabled": False,
        "effort": "medium",
        "_doc_effort": "Effort for orb workers (low, medium, high, xhigh, max or ultra); it picks the Amp mode.",
        "poll_seconds": 10,
        "_doc_poll_seconds": "Seconds between thread export checks while an orb worker runs.",
    },
    "sites": {
        "_doc": "Firebrik Sites publishing for every agent (harness sites). The token stays in token_file (0600), never here.",
        "enabled": True,
        "url": "https://sites.firebrik.com",
        "_doc_url": "Sites host; its MCP endpoint is URL/mcp/sites.",
        "token_file": "~/.config/firebrik-sites/token",
        "_doc_token_file": "File holding a personal API token from Settings > API tokens; FIREBRIK_SITES_TOKEN overrides it.",
    },
    "agent_home": {
        "_doc": "Where the global agent rules and skills live; harness agent-home link creates the links from it (docs/agent-home.md).",
        "path": "~/.config/harness/agent-home",
        "_doc_path": "Folder that owns the rules and skills; relative paths in rules and skill_sources start here.",
        "rules": {"~/.claude/CLAUDE.md": "rules/CLAUDE.md", "~/.codex/AGENTS.md": "rules/AGENTS.md"},
        "_doc_rules": "Link path -> source file.",
        "skill_sources": ["skills"],
        "_doc_skill_sources": "Folders whose child folders holding SKILL.md are skills; the first source wins a name.",
        "skill_targets": ["~/.claude/skills", "~/.codex/skills"],
        "_doc_skill_targets": "Folders the agents load skills from; each skill gets a link in each.",
    },
    "directives": {
        "_doc": "Owner directives every Claude Code and Codex session reads: scripts/install-directives.py copies them into a marked block of ~/.claude/CLAUDE.md and ~/.codex/AGENTS.md at each session start. Empty = off.",
        "sources": [],
        "_doc_sources": "Absolute or ~/ paths: a directory (its *.md files, sorted) or one .md file. Edit the files there, never the block. After emptying this, run scripts/install-directives.py once to remove the block.",
    },
}
SECTIONS = ("typesafe", "dispatch", "telemetry", "hooks", "sites", "workflow", "amp", "agent_home", "directives")


class ConfigError(ValueError):
    pass


def config_home() -> Path:
    if os.environ.get("HARNESS_CONFIG_HOME", "").strip():
        return Path(os.environ["HARNESS_CONFIG_HOME"])
    return Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config") / "harness"


def path() -> Path:
    # Legacy path override remains useful to isolated installations and old tests.
    return Path(os.environ.get("HARNESS_CONFIG") or os.environ.get("HARNESS_AUDIT_SETTINGS") or config_home() / "config.json")


def read_json(file: Path) -> dict[str, Any]:
    try:
        if file.stat().st_size > 32_000:
            raise ConfigError(f"configuration exceeds 32000 bytes: {file}")
        value = json.loads(file.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ConfigError(f"cannot read configuration {file}: {type(error).__name__}") from error
    if not isinstance(value, dict):
        raise ConfigError(f"configuration must be an object: {file}")
    return value


def validate(value: dict[str, Any]) -> dict[str, Any]:
    if type(value.get("version")) is not int or value["version"] != 1:
        raise ConfigError("configuration version must be 1")
    # One config.json serves every checkout on the machine, so a section added by
    # a newer version is kept as written (that version validates it) instead of
    # making every harness command here fail.
    if any(k != "version" and k not in SECTIONS and not k.startswith("_doc") and not isinstance(v, dict) for k, v in value.items()):
        raise ConfigError("unknown configuration section")
    fields = {"typesafe": {"mode", "model", "checkpoints", "changed_at", "reason", "enforce_decisions", "decision_ttl_seconds", "min_confidence",
                           "context_request_limit", "read_only_commands", "read_only_tools"},
              "dispatch": {"enabled", "max_workers", "max_context_bytes", "timeout_seconds", "profiles"}, "telemetry": {"enabled", "jev", "workflow", "workflow_prompts", "workflow_context"},
              "hooks": {"session_startup", "workflow_audit", "workflow_gate", "command_observer", "failure_tracking", "worktree_cleanup", "session_log_cleanup", "retrieval_reminder", "phase_guard", "jev_effort", "jev_failure", "jev_handoff", "jev_depth"},
              "sites": {"enabled", "url", "token_file"}, "workflow": {"todo_gate"}, "amp": {"enabled", "effort", "poll_seconds"},
              "agent_home": {"path", "rules", "skill_sources", "skill_targets"},
              "directives": {"sources"}}
    for section, keys in fields.items():
        part = value.get(section)
        if not isinstance(part, dict) or any(k not in keys and not k.startswith("_doc") for k in part):
            raise ConfigError(f"invalid configuration section: {section}")
    home = value["agent_home"]
    if not isinstance(home.get("path"), str) or not home["path"].strip():
        raise ConfigError("agent_home.path must be a nonempty string")
    if not isinstance(home.get("rules"), dict) or not all(isinstance(k, str) and k.strip() and isinstance(v, str) and v.strip() for k, v in home["rules"].items()):
        raise ConfigError("agent_home.rules must map link paths to source paths")
    for key in ("skill_sources", "skill_targets"):
        if not isinstance(home.get(key), list) or not all(isinstance(v, str) and v.strip() for v in home[key]):
            raise ConfigError(f"agent_home.{key} must be a list of paths")
    if value["workflow"].get("todo_gate") not in ("audit", "enforce"):
        raise ConfigError("workflow.todo_gate must be audit or enforce")
    if value["amp"].get("effort") not in ("low", "medium", "high", "xhigh", "max", "ultra"):
        raise ConfigError("amp.effort must be low, medium, high, xhigh, max or ultra")
    typesafe = value["typesafe"]
    if typesafe.get("mode") not in ("off", "shadow", "active"):
        raise ConfigError("typesafe.mode must be off, shadow or active")
    confidence = typesafe.get("min_confidence")
    if type(confidence) not in (int, float) or not math.isfinite(confidence) or not 0 <= confidence <= 1:
        raise ConfigError("typesafe.min_confidence must be a finite number from 0 to 1")
    model = typesafe.get("model")
    if not isinstance(model, str) or not model.strip() or model.endswith("-latest"):
        raise ConfigError("typesafe.model must be an exact model pin")
    for section, keys in {"typesafe": ["checkpoints", "enforce_decisions"], "dispatch": ["enabled"],
                          "telemetry": ["enabled", "jev", "workflow", "workflow_prompts", "workflow_context"], "sites": ["enabled"], "amp": ["enabled"]}.items():
        for key in keys:
            if type(value[section].get(key)) is not bool:
                raise ConfigError(f"{section}.{key} must be boolean")
    if any(type(value["hooks"].get(key)) is not bool for key in fields["hooks"]):
        raise ConfigError("hooks selections must be boolean")
    for key, pattern in (("read_only_commands", r"^[A-Za-z0-9_./-]+( [A-Za-z0-9_.-]+){0,3}$"), ("read_only_tools", r"^[A-Za-z0-9_.-]+$")):
        items = typesafe.get(key, [])
        if not isinstance(items, list) or len(items) > 64 or any(
                not isinstance(item, str) or len(item) > 80 or not re.match(pattern, item) for item in items):
            raise ConfigError(f"typesafe.{key} must be a list of at most 64 plain words (no shell syntax)")
    for section, limits in {"typesafe": {"decision_ttl_seconds": (1, 3600), "context_request_limit": (0, 2)},
                            "dispatch": {"max_workers": (1, 16), "max_context_bytes": (1000, 32000), "timeout_seconds": (1, 86400)},
                            "amp": {"poll_seconds": (1, 600)}}.items():
        for key, (low, high) in limits.items():
            number = value[section].get(key)
            if type(number) is not int or not low <= number <= high:
                raise ConfigError(f"{section}.{key} must be an integer from {low} to {high}")
    sites = value["sites"]
    url = sites.get("url")
    if not isinstance(url, str) or len(url) > 200 or not (url.startswith("https://") or url.startswith(("http://localhost", "http://127.0.0.1"))) \
            or "@" in url or "?" in url or any(c.isspace() for c in url):
        raise ConfigError("sites.url must be an https URL (http only for localhost) without credentials or query")
    token_file = sites.get("token_file")
    if not isinstance(token_file, str) or not token_file.strip() or len(token_file) > 500 or not token_file.startswith(("/", "~/")):
        raise ConfigError("sites.token_file must be an absolute or ~/ path to the token file, not the token")
    sources = value["directives"].get("sources")
    if not isinstance(sources, list) or len(sources) > 32 or any(
            not isinstance(item, str) or not item.startswith(("/", "~/")) or len(item) > 500
            or any(c in item for c in "\n\r\0") for item in sources):
        raise ConfigError("directives.sources must be a list of at most 32 absolute or ~/ paths to directories or .md files")
    profiles = value["dispatch"].get("profiles")
    if not isinstance(profiles, dict) or not 1 <= len(profiles) <= 16:
        raise ConfigError("dispatch.profiles must contain 1 to 16 profiles")
    for name, profile in profiles.items():
        if not isinstance(name, str) or not name.replace("_", "").replace("-", "").isalnum() or len(name) > 64:
            raise ConfigError("invalid dispatch profile name")
        if not isinstance(profile, dict) or set(profile) - {"provider", "model", "effort", "role", "agent_type", "command", "_doc"}:
            raise ConfigError(f"invalid dispatch profile: {name}")
        if profile.get("provider") not in ("native", "codex", "claude", "command", "amp"):
            raise ConfigError(f"invalid dispatch provider: {name}")
        for key in ("model", "role", "effort"):
            if not isinstance(profile.get(key), str) or not profile[key].strip() or len(profile[key]) > 200:
                raise ConfigError(f"profile {name}.{key} must be a bounded non-empty string")
        if profile["effort"] not in ("low", "medium", "high", "xhigh", "max", "ultra"):
            raise ConfigError(f"invalid dispatch effort: {name}")
        if profile["provider"] == "command":
            command = profile.get("command")
            if not isinstance(command, list) or not command or any(not isinstance(v, str) or not v or len(v) > 2000 for v in command):
                raise ConfigError(f"profile {name}.command must be an argv array")
            if any("dangerously" in item or item.startswith("--ignore-") for item in command):
                raise ConfigError("dispatch command cannot bypass runtime permissions or rules")
        elif profile["provider"] == "amp" and "command" in profile:
            raise ConfigError(f"profile {name}: amp providers run the fixed amp argv, not a command")
    return value


def legacy_collection(value: dict[str, Any]) -> dict[str, bool]:
    if any(type(value.get(k)) is not bool for k in ("jev", "workflow")) or any(type(value.get(k, False)) is not bool for k in ("workflow_prompts", "workflow_context")):
        raise ConfigError("invalid audit collection settings")
    return {k: value.get(k, False) for k in ("jev", "workflow", "workflow_prompts", "workflow_context")}


def load(file: Path | None = None) -> dict[str, Any]:
    file = file or path()
    value = copy.deepcopy(DEFAULTS)
    if file.exists():
        stored = read_json(file)
        if "version" not in stored and "jev" in stored:
            value["telemetry"].update(legacy_collection(stored))
            return validate(value)
        # Sections added after a file was written start from their defaults.
        for section in ("sites", "workflow", "amp", "hooks", "agent_home", "directives"):
            if section not in stored:
                stored[section] = copy.deepcopy(DEFAULTS[section])
        for section in SECTIONS:
            if isinstance(stored.get(section), dict):
                if section == "dispatch" and stored[section].get("_doc") == "Reserved for automatic role dispatch; false keeps work with the main agent. Dispatcher not implemented yet.":
                    stored[section]["_doc"] = DEFAULTS[section]["_doc"]
                if section == "hooks" and stored[section].get("_doc") == "Install these harness hook groups in Claude Code and Codex settings. Unrelated hooks are preserved.":
                    stored[section]["_doc"] = DEFAULTS[section]["_doc"]
                for key, default in DEFAULTS[section].items():
                    if key not in stored[section]:
                        stored[section][key] = copy.deepcopy(default)
        return validate(stored)
    # Read-only migration fallback; explicit init persists one authoritative file.
    legacy = config_home() / "jev-delegation.json"
    if legacy.exists():
        stored = read_json(legacy)
        if type(stored.get("enabled")) is not bool:
            raise ConfigError("legacy delegation switch must contain boolean enabled")
        value["typesafe"].update({k: stored[k] for k in ("model", "reason", "changed_at") if k in stored})
        value["typesafe"]["mode"] = "active" if stored["enabled"] else "shadow"
    legacy_audit = ROOT / ".harness-db/audit-settings.json"
    # Custom homes isolate tests and other installations from this machine's settings.
    if "HARNESS_CONFIG_HOME" not in os.environ and "HARNESS_CONFIG" not in os.environ and legacy_audit.exists():
        value["telemetry"].update(legacy_collection(read_json(legacy_audit)))
    # Legacy unpinned state stays readable so routing can report its existing
    # activation holdback; persistence still requires validation in update().
    return value


def update(section: str | None = None, changes: dict[str, Any] | None = None, file: Path | None = None) -> dict[str, Any]:
    file = file or path()
    file.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    with (file.parent / (file.name + ".lock")).open("a") as lock:
        os.chmod(lock.name, 0o600)
        fcntl.flock(lock, fcntl.LOCK_EX)
        value = load(file)
        if section:
            if section not in SECTIONS:
                raise ConfigError("unknown settings section")
            value[section].update(changes or {})
        validate(value)
        fd, temporary = tempfile.mkstemp(prefix=".config-", dir=file.parent)
        try:
            with os.fdopen(fd, "w", encoding="utf-8") as stream:
                json.dump(value, stream, indent=2)
                stream.write("\n")
                stream.flush()
                os.fsync(stream.fileno())
            os.replace(temporary, file)
        finally:
            if os.path.exists(temporary):
                os.unlink(temporary)
    return value


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("show", "init", "update"))
    parser.add_argument("--file", type=Path)
    parser.add_argument("--section", choices=SECTIONS)
    parser.add_argument("--values", help="JSON object containing only changed fields")
    args = parser.parse_args()
    try:
        if args.action == "update":
            changes = json.loads(args.values or "null")
            if not args.section or not isinstance(changes, dict):
                raise ConfigError("update requires --section and --values JSON object")
            value = update(args.section, changes, args.file)
        else:
            value = load(args.file) if args.action == "show" else update(file=args.file)
        print(json.dumps(value, indent=2))
    except (ConfigError, OSError, json.JSONDecodeError) as error:
        parser.error(str(error))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
