#!/usr/bin/env sh
# harness agent-home: links rules and skills from the folders config.json names.
set -eu
SCRIPT_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd -P)
ROOT=$(CDPATH='' cd "$SCRIPT_DIR/.." && pwd -P)
TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/harness-agent-home.XXXXXX")
trap 'rm -rf "$TMP_ROOT"' EXIT HUP INT TERM
TMP_ROOT=$(CDPATH='' cd "$TMP_ROOT" && pwd -P)
fail() { printf '%s\n' "FAIL: $*"; exit 1; }

H="$TMP_ROOT/home"
mkdir -p "$H/agent-home/rules" "$H/agent-home/skills/alpha" "$H/vault/skills/beta" "$H/vault/skills/alpha" \
  "$H/vault/skills/notes" "$H/vault/one/gamma" "$H/.claude/skills" "$H/.codex/skills" "$H/cfg"
: > "$H/agent-home/rules/CLAUDE.md"; : > "$H/agent-home/rules/AGENTS.md"
: > "$H/agent-home/skills/alpha/SKILL.md"; : > "$H/vault/skills/beta/SKILL.md"; : > "$H/vault/skills/alpha/SKILL.md"; : > "$H/vault/one/gamma/SKILL.md"
ln -s "$H/vault/skills/gone" "$H/.claude/skills/gone"        # broken link into a source: removed
ln -s "$H/elsewhere/x" "$H/.claude/skills/foreign"           # broken link elsewhere: left alone
ln -s "$H/vault/skills/alpha" "$H/.codex/skills/alpha"       # old location: updated
mkdir "$H/.codex/skills/beta"                                # real folder: conflict, kept
printf 'old\n' > "$H/.codex/AGENTS.md"                       # real file: conflict, kept
write_config() {
  H="$H" PYTHONPATH="$ROOT/scripts" python3 -c '
import copy, json, os, sys, harness_config
h = os.environ["H"]; value = copy.deepcopy(harness_config.DEFAULTS); value["agent_home"] = json.loads(sys.argv[1])
open(os.path.join(h, "cfg/config.json"), "w").write(json.dumps(value))' "$1"
}
write_config "{\"path\": \"$H/agent-home\",
 \"rules\": {\"$H/.claude/CLAUDE.md\": \"rules/CLAUDE.md\", \"$H/.codex/AGENTS.md\": \"rules/AGENTS.md\"},
 \"skill_sources\": [\"skills\", \"$H/vault/skills\", \"$H/vault/one/gamma\"],
 \"skill_targets\": [\"$H/.claude/skills\", \"$H/.codex/skills\", \"$H/.claude/skills\"]}"
export HARNESS_CONFIG_HOME="$H/cfg"
run() { "$ROOT/scripts/harness" agent-home "$@"; }

out=$(run status) && fail "status should report pending changes"
printf '%s\n' "$out" | grep -q "^create .*\.claude/CLAUDE.md" || fail "status should plan the rule link: $out"
[ ! -e "$H/.claude/CLAUDE.md" ] || fail "status must not change anything"
printf '%s\n' "$out" | grep -q "^shadowed .*vault/skills/alpha" || fail "second alpha should be shadowed"

out=$(run link) && fail "link should fail while a conflict remains"
[ "$(readlink "$H/.claude/CLAUDE.md")" = "$H/agent-home/rules/CLAUDE.md" ] || fail "rule link"
[ "$(cat "$H/.codex/AGENTS.md")" = old ] || fail "a real file must never be replaced"
[ "$(readlink "$H/.codex/skills/alpha")" = "$H/agent-home/skills/alpha" ] || fail "first source wins and old link is updated"
[ "$(readlink "$H/.claude/skills/beta")" = "$H/vault/skills/beta" ] || fail "second source links its skills"
[ -d "$H/.codex/skills/beta" ] && [ ! -L "$H/.codex/skills/beta" ] || fail "a real folder must be kept"
[ ! -L "$H/.claude/skills/gone" ] || fail "broken link into a source should be removed"
[ -L "$H/.claude/skills/foreign" ] || fail "unrelated broken link must stay"
[ "$(readlink "$H/.codex/skills/gamma")" = "$H/vault/one/gamma" ] || fail "a single skill folder is a source"
[ ! -e "$H/.claude/skills/notes" ] || fail "a folder without SKILL.md is not a skill"

rm "$H/.codex/AGENTS.md"; rmdir "$H/.codex/skills/beta"
run link >/dev/null || fail "link should succeed once conflicts are gone"
out=$(run status) || fail "status should be clean: $out"

write_config '{"path": "", "rules": {}, "skill_sources": [], "skill_targets": []}'
run status >/dev/null 2>&1 && fail "an empty path must be rejected"
printf '%s\n' "PASS: agent-home"
