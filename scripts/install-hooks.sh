#!/usr/bin/env sh
# Register the harness hook dispatcher in the user's Claude Code settings and
# Codex hooks file: one entry per event (Claude Code 7, Codex 6) running
# scripts/hook_dispatch.py, which reads the hooks.* switches in the shared
# config on every event and runs the enabled plugins. Switches therefore apply
# on the next event and never need a reinstall. Idempotent: earlier harness
# entries are replaced, other hooks are preserved, and each file is backed up
# before it is rewritten. It also denies Claude Code starting Amp orbs
# directly (`amp -ox`): orbs start only through the gated dispatcher.
#
#   scripts/install-hooks.sh [--claude PATH] [--codex PATH] [--root-file PATH] [--uninstall] [--dry-run]
#
# It also records this checkout as the installed harness root (default
# ~/.config/harness/root); the phase guard refuses to run from a checkout whose
# scripts/guard-version is older than the installed one.
set -eu

SCRIPT_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd -P)
HARNESS_ROOT=$(CDPATH='' cd "$SCRIPT_DIR/.." && pwd -P)
CLAUDE_SETTINGS="${HOME}/.claude/settings.json"
CODEX_HOOKS="${HOME}/.codex/hooks.json"
ROOT_FILE="${XDG_CONFIG_HOME:-${HOME}/.config}/harness/root"
MODE=install
DRY_RUN=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --claude) CLAUDE_SETTINGS=$2; shift 2 ;;
    --codex) CODEX_HOOKS=$2; shift 2 ;;
    --root-file) ROOT_FILE=$2; shift 2 ;;
    --uninstall) MODE=uninstall; shift ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help)
      sed -n '2,15p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) printf 'FAIL: unknown argument: %s\n' "$1" >&2; exit 2 ;;
  esac
done

command -v python3 >/dev/null 2>&1 || { printf 'FAIL: python3 is required.\n' >&2; exit 2; }

python3 - "$HARNESS_ROOT" "$MODE" "$DRY_RUN" "$CLAUDE_SETTINGS" "$CODEX_HOOKS" <<'PY'
import json
import sys
import time
from pathlib import Path

root, mode, dry_run, *targets = sys.argv[1:]

dry_run = dry_run == "1"
# One dispatcher entry per event: it reads the hooks.* switches on every event,
# so changing a switch needs no reinstall and the installer ignores them.
DISPATCH = str(Path(root) / "scripts/hook_dispatch.py")
MARKERS = ("scripts/hooks/auto-init.sh", "scripts/hooks/session-route.sh", "scripts/hooks/jev-observe.sh",
           "scripts/retrieval-reminder.sh", "scripts/workflow_audit.py", "scripts/workflow_gate.py",
           "scripts/session_hook.py", "scripts/observe_commands.py", "scripts/failure_budget.py",
           "scripts/slim_session_logs.py", "scripts/worktree_cleanup.py", "scripts/hook_dispatch.py")
TIMEOUTS = {"SessionStart": 30, "SessionEnd": 5, "UserPromptSubmit": 20, "PreToolUse": 45,
            "PostToolUse": 40, "PostToolUseFailure": 40, "Stop": 10}
TOOL_EVENTS = ("PreToolUse", "PostToolUse", "PostToolUseFailure")


def entries_for(index: int) -> dict:
    # Use native lifecycle events; Stop is a turn boundary, not a session end.
    # Claude Code reports failed calls on their own event; Codex does not.
    events = ["SessionStart", "SessionEnd", "UserPromptSubmit", "PreToolUse", "PostToolUse", "Stop"]
    if index == 0:
        events.append("PostToolUseFailure")
    agent = "claude-code" if index == 0 else "codex"
    entries = {}
    for event in events:
        entry = {"hooks": [{"type": "command", "command": f'python3 "{DISPATCH}" --agent {agent}', "timeout": TIMEOUTS[event]}]}
        if event in TOOL_EVENTS:
            entry = {"matcher": ".*", **entry}
        entries[event] = [entry]
    return entries


def is_ours(group: dict) -> bool:
    for hook in group.get("hooks", []) if isinstance(group, dict) else []:
        command = str(hook.get("command", "")) if isinstance(hook, dict) else ""
        if any(marker in command for marker in MARKERS):
            return True
    return False


# Orbs start only through the dispatcher, which checks that the person asked for one,
# so Claude Code may never start one directly; an earlier allow rule is removed.
AMP_RULES = ["Bash(amp -ox:*)", "Bash(amp --orb-execute:*)"]


def sync_amp_rules(data: dict) -> None:
    permissions = data.get("permissions", {})
    lists = ("allow", "deny")
    if not isinstance(permissions, dict) or any(not isinstance(permissions.get(key, []), list) for key in lists):
        print("WARN: unexpected permissions shape; leaving the amp orb permissions as they are.", file=sys.stderr)
        return
    for key in lists:
        rules = [rule for rule in permissions.get(key, []) if rule not in AMP_RULES]
        if key == "deny" and mode == "install":
            rules.extend(AMP_RULES)
        if rules or key in permissions:
            data.setdefault("permissions", {})[key] = rules


for index, target in enumerate(targets):
    path = Path(target)
    data = {}
    if path.is_file():
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except json.JSONDecodeError as error:
            print(f"FAIL: {path} is not valid JSON ({error}); not touching it.", file=sys.stderr)
            sys.exit(1)
    if not isinstance(data, dict):
        print(f"FAIL: {path} must contain a JSON object; not touching it.", file=sys.stderr)
        sys.exit(1)
    hooks = data.setdefault("hooks", {})
    if not isinstance(hooks, dict):
        print(f"FAIL: {path} has a non-object 'hooks' key; not touching it.", file=sys.stderr)
        sys.exit(1)
    wanted = entries_for(index) if mode == "install" else {}
    # Every event is swept, so entries an older installer wrote on an event the
    # dispatcher does not use are removed too.
    for event in sorted(set(hooks) | set(wanted)):
        existing = hooks.get(event, [])
        if not isinstance(existing, list):
            continue
        groups = [group for group in existing if not is_ours(group)]
        entries = wanted.get(event, [])
        if mode == "install":
            groups.extend(entries)
        if groups:
            hooks[event] = groups
        else:
            hooks.pop(event, None)
    if index == 0:
        # Claude Code only: Codex has no matching command permission list.
        sync_amp_rules(data)
    rendered = json.dumps(data, indent=2) + "\n"
    if dry_run:
        print(f"--- {path} ({mode}, dry run)")
        print(rendered, end="")
        continue
    path.parent.mkdir(parents=True, exist_ok=True)
    if path.is_file():
        backup = path.with_name(path.name + ".bak-jev-" + time.strftime("%Y%m%d%H%M%S"))
        backup.write_bytes(path.read_bytes())
        print(f"backup: {backup}")
    path.write_text(rendered, encoding="utf-8")
    print(f"{mode}ed configured harness hooks in {path}")
PY

if [ "$DRY_RUN" = "1" ]; then
  printf -- '--- %s (%s, dry run)\n%s\n' "$ROOT_FILE" "$MODE" "$HARNESS_ROOT"
elif [ "$MODE" = "install" ]; then
  mkdir -p "$(dirname "$ROOT_FILE")"
  printf '%s\n' "$HARNESS_ROOT" > "$ROOT_FILE"
  printf 'installed harness root %s in %s\n' "$HARNESS_ROOT" "$ROOT_FILE"
elif [ -f "$ROOT_FILE" ] && [ "$(head -n 1 "$ROOT_FILE")" = "$HARNESS_ROOT" ]; then
  rm -f "$ROOT_FILE"
  printf 'removed harness root record %s\n' "$ROOT_FILE"
fi
