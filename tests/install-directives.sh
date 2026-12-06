#!/usr/bin/env sh
# scripts/install-directives.py and the directives session-start plugin, in a temporary home.
set -eu

SCRIPT_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd -P)
ROOT=$(CDPATH='' cd "$SCRIPT_DIR/.." && pwd -P)
INSTALL="$ROOT/scripts/install-directives.py"
TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/harness-directives.XXXXXX")
trap 'rm -rf "$TMP_ROOT"' EXIT HUP INT TERM
HOME_DIR="$TMP_ROOT/home"
VAULT="$TMP_ROOT/vault/directives"
CONFIG="$TMP_ROOT/config.json"
mkdir -p "$HOME_DIR/.claude" "$HOME_DIR/.codex" "$VAULT"
CLAUDE_GUIDE="$HOME_DIR/.claude/CLAUDE.md"
CODEX_GUIDE="$HOME_DIR/.codex/AGENTS.md"
# The lock file stays in the test's directory.
XDG_RUNTIME_DIR="$TMP_ROOT"
export XDG_RUNTIME_DIR

fail() {
  printf '%s\n' "FAIL: $*"
  exit 1
}

count() {
  grep -c -F "$1" "$2" || true
}

sources() {
  python3 "$ROOT/scripts/harness_config.py" update --file "$CONFIG" --section directives --values "{\"sources\": $1}" >/dev/null
}

install() {
  python3 "$INSTALL" --home "$HOME_DIR" --config "$CONFIG" "$@"
}

printf '%s\n' '# Before' '<!-- global-harness:start -->' 'Use the phases.' '<!-- global-harness:end -->' '' \
  '<!-- harness-efficiency:start -->' '## Efficient agent work' '<!-- harness-efficiency:end -->' '' \
  '## Feedback log' '- Keep me.' > "$CLAUDE_GUIDE"
printf '%s\n' '# Codex guide without harness blocks' 'Keep me too.' > "$CODEX_GUIDE"
cp "$CLAUDE_GUIDE" "$TMP_ROOT/claude.orig"
cp "$CODEX_GUIDE" "$TMP_ROOT/codex.orig"
printf '%s\n' '## Every screen follows the on-screen keyboard' '' '- The field stays visible.' > "$VAULT/ui-keyboard.md"
printf '%s\n' '## A second rule' 'Alpha first.' > "$VAULT/a-second.md"
printf '%s\n' 'hidden' > "$VAULT/.draft.md"
printf '%s\n' 'not markdown' > "$VAULT/notes.txt"

# Config validation: only absolute or ~/ paths in a list.
python3 "$ROOT/scripts/harness_config.py" init --file "$CONFIG" >/dev/null
for bad in '"x"' '["relative/dir"]' '[1]' '["/a\nb"]'; do
  if python3 "$ROOT/scripts/harness_config.py" update --file "$CONFIG" --section directives --values "{\"sources\": $bad}" >/dev/null 2>&1; then
    fail "directives.sources $bad should be rejected"
  fi
done
if python3 "$ROOT/scripts/harness_config.py" update --file "$CONFIG" --section directives --values '{"other": []}' >/dev/null 2>&1; then
  fail "an unknown directives key should be rejected"
fi

# Empty sources: nothing installed, guides untouched.
install >/dev/null
cmp -s "$CLAUDE_GUIDE" "$TMP_ROOT/claude.orig" || fail "empty sources should leave the Claude guide alone"
cmp -s "$CODEX_GUIDE" "$TMP_ROOT/codex.orig" || fail "empty sources should leave the Codex guide alone"

# Install: one block per guide, files sorted, hidden and non-.md skipped, each under its source path.
sources "[\"$VAULT\"]"
install >/dev/null
for f in "$CLAUDE_GUIDE" "$CODEX_GUIDE"; do
  [ "$(count '<!-- harness-directives:start -->' "$f")" -eq 1 ] || fail "$f should hold exactly one block"
  [ "$(count '<!-- harness-directives:end -->' "$f")" -eq 1 ] || fail "$f should hold exactly one end marker"
  grep -qF 'Every screen follows the on-screen keyboard' "$f" || fail "keyboard directive missing in $f"
  grep -qF "Source: \`$VAULT/ui-keyboard.md\`" "$f" || fail "source path missing in $f"
  grep -q 'hidden\|not markdown' "$f" && fail "hidden or non-.md files should be skipped in $f"
done
awk '/A second rule/{a=NR} /Every screen follows/{b=NR} END{exit !(a && b && a < b)}' "$CLAUDE_GUIDE" ||
  fail "directives should follow file-name order"
awk '/harness-efficiency:end/{seen=1} /harness-directives:start/{ if (!seen) exit 1 }' "$CLAUDE_GUIDE" ||
  fail "block should follow the efficiency block"
awk '/harness-directives:end/{seen=1} /## Feedback log/{ if (!seen) exit 1 }' "$CLAUDE_GUIDE" ||
  fail "content after the efficiency block should stay after the directives"
tail -1 "$CODEX_GUIDE" | grep -qF '<!-- harness-directives:end -->' || fail "block should be appended to a guide without anchors"
grep -qF 'Keep me too.' "$CODEX_GUIDE" || fail "Codex guide content was lost"
# Outside the block, the guide is exactly what it was.
awk '/harness-directives:start/{s=1} !s{print} /harness-directives:end/{s=0}' "$CLAUDE_GUIDE" | grep -v '^$' > "$TMP_ROOT/outside"
grep -v '^$' "$TMP_ROOT/claude.orig" > "$TMP_ROOT/orig-nonblank"
cmp -s "$TMP_ROOT/outside" "$TMP_ROOT/orig-nonblank" || fail "text outside the block changed"

# Idempotence: a rerun changes nothing.
cp "$CLAUDE_GUIDE" "$TMP_ROOT/claude.installed"
cp "$CODEX_GUIDE" "$TMP_ROOT/codex.installed"
install | grep -q 'unchanged: .*CLAUDE.md' || fail "a rerun should report unchanged"
cmp -s "$CLAUDE_GUIDE" "$TMP_ROOT/claude.installed" || fail "second run modified the Claude guide"
cmp -s "$CODEX_GUIDE" "$TMP_ROOT/codex.installed" || fail "second run modified the Codex guide"

# The owner edits a directive outside the block; the guide follows on the next run.
printf '%s\n' '- Added later.' >> "$VAULT/ui-keyboard.md"
printf '%s\n' '- Owner note added after install.' >> "$CLAUDE_GUIDE"
install >/dev/null
grep -qF -- '- Added later.' "$CLAUDE_GUIDE" || fail "an edited directive should refresh the block"
[ "$(count '<!-- harness-directives:start -->' "$CLAUDE_GUIDE")" -eq 1 ] || fail "refresh should keep one block"
tail -1 "$CLAUDE_GUIDE" | grep -qF 'Owner note added after install.' || fail "an owner edit outside the block was lost"
# A stale block is replaced, not duplicated.
sed -i 's/Alpha first./stale text/' "$CODEX_GUIDE"
install >/dev/null
grep -q 'stale text' "$CODEX_GUIDE" && fail "a stale block should be replaced"

# A missing source changes nothing and fails clearly.
cp "$CLAUDE_GUIDE" "$TMP_ROOT/claude.before"
cp "$CODEX_GUIDE" "$TMP_ROOT/codex.before"
sources "[\"$VAULT\", \"$TMP_ROOT/nowhere\"]"
if out=$(install); then fail "a missing source should fail"; fi
printf '%s\n' "$out" | grep -qF "directive source is missing: $TMP_ROOT/nowhere" || fail "missing source message unclear: $out"
cmp -s "$CLAUDE_GUIDE" "$TMP_ROOT/claude.before" || fail "a missing source must not write the Claude guide"
cmp -s "$CODEX_GUIDE" "$TMP_ROOT/codex.before" || fail "a missing source must not write the Codex guide"

# A single .md file is a source too; a non-.md file is refused.
sources "[\"$VAULT/ui-keyboard.md\"]"
install >/dev/null
grep -q 'A second rule' "$CLAUDE_GUIDE" && fail "only the named file should be installed"
grep -qF 'Every screen follows' "$CLAUDE_GUIDE" || fail "a file source should be installed"
sources "[\"$VAULT/notes.txt\"]"
install >/dev/null 2>&1 && fail "a non-.md file source should fail"

# The session-start plugin refreshes the block and reports a change once; empty sources do nothing.
sources "[\"$VAULT\"]"
printf '%s\n' '- Edited for the plugin.' >> "$VAULT/a-second.md"
HOME="$HOME_DIR" PYTHONPATH="$ROOT/scripts" python3 - "$CONFIG" <<'PY' || fail "plugin check failed"
import json, sys
import harness_config, hook_dispatch
from hook_plugins import directives
config = harness_config.load(__import__("pathlib").Path(sys.argv[1]))
start = {"hook_event_name": "SessionStart", "source": "startup", "cwd": "/"}
code, out, _ = hook_dispatch.dispatch("codex", start, config, [directives])
assert code == 0 and "Edited for the plugin." in out and "HARNESS DIRECTIVES" in out, out
assert hook_dispatch.dispatch("claude-code", start, config, [directives])[1] == "", "an unchanged block is silent"
config["directives"]["sources"] = []
assert hook_dispatch.dispatch("claude-code", start, config, [directives])[1] == "", "empty sources are silent"
assert hook_dispatch.dispatch("claude-code", start, {"hooks": {}}, [directives])[1] == "", "no section is silent"
config["directives"]["sources"] = ["/nonexistent/directives"]
out = hook_dispatch.dispatch("claude-code", start, config, [directives])[1]
assert "not refreshed" in out and "/nonexistent/directives" in out, out
PY
grep -qF -- '- Edited for the plugin.' "$CLAUDE_GUIDE" || fail "the plugin should refresh the Claude guide"
grep -qF -- '- Edited for the plugin.' "$CODEX_GUIDE" || fail "the plugin should refresh the Codex guide"

# A linked guide keeps its link; the shared copy gets the block.
mkdir -p "$TMP_ROOT/shared"
cp "$TMP_ROOT/codex.orig" "$TMP_ROOT/shared/AGENTS.md"
ln -sfn "$TMP_ROOT/shared/AGENTS.md" "$CODEX_GUIDE"
install >/dev/null
[ -L "$CODEX_GUIDE" ] || fail "a linked guide should stay a link"
grep -q 'harness-directives:start' "$TMP_ROOT/shared/AGENTS.md" || fail "the linked copy should hold the block"

# --remove, and a run with empty sources, restore the guides exactly.
install --remove >/dev/null
cmp -s "$CODEX_GUIDE" "$TMP_ROOT/codex.orig" || fail "--remove should restore the linked Codex guide"
sed '$d' "$CLAUDE_GUIDE" > "$TMP_ROOT/claude.trimmed"
cmp -s "$TMP_ROOT/claude.trimmed" "$TMP_ROOT/claude.orig" || fail "--remove should restore the Claude guide"
install >/dev/null
sources '[]'
install | grep -q 'removed: .*CLAUDE.md' || fail "empty sources should remove the block"
grep -q 'harness-directives' "$CLAUDE_GUIDE" "$CODEX_GUIDE" && fail "empty sources should leave no block"

# A missing guide is skipped, never created; a missing home is a usage error.
sources "[\"$VAULT\"]"
rm -f "$CODEX_GUIDE"
install >/dev/null
[ -e "$CODEX_GUIDE" ] && fail "a missing guide must not be created"
if python3 "$INSTALL" --home "$TMP_ROOT/nowhere" --config "$CONFIG" >/dev/null 2>&1; then
  fail "a missing home should fail"
fi

printf '%s\n' 'install-directives: ok'
