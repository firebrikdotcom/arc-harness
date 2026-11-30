#!/usr/bin/env sh
# verify.sh --light runs only the harness tests that match the changed files,
# writes verify-light.state and never verify.state, and build done refuses it.
set -eu

SCRIPT_DIR=$(CDPATH='' cd "$(dirname "$0")" && pwd -P)
ROOT=$(CDPATH='' cd "$SCRIPT_DIR/.." && pwd -P)
# The fixture models a person at a terminal, not the agent that may be running this test.
unset HARNESS_SESSION_ID CODEX_THREAD_ID CLAUDE_SESSION_ID CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_SANDBOX \
  HARNESS_REQUIRED_CHECKS HARNESS_ROOT HARNESS_VERIFY_SCOPE || true
HARNESS_JEV_CHECKPOINTS=0 HARNESS_BOARD=0 HARNESS_RUNTIME_ACTIVE=1
export HARNESS_JEV_CHECKPOINTS HARNESS_BOARD HARNESS_RUNTIME_ACTIVE
python3 "$ROOT/tests/test_verify_light.py"

TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/harness-verify-light.XXXXXX")
trap 'rm -rf "$TMP_ROOT"' EXIT HUP INT TERM
TMP_ROOT=$(CDPATH='' cd "$TMP_ROOT" && pwd -P)
HARNESS_DB_ROOT="$TMP_ROOT/db" HARNESS_CONFIG_HOME="$TMP_ROOT/config"
export HARNESS_DB_ROOT HARNESS_CONFIG_HOME
PROJECT="$TMP_ROOT/project"
OUT="$TMP_ROOT/out.txt"
RUNS="$TMP_ROOT/runs.log"
RECORDS="$HARNESS_DB_ROOT/records"
VERIFY="$ROOT/scripts/verify.sh"
CLI="$ROOT/scripts/harness"

fail() {
  printf '%s\n' "FAIL: $*"
  [ -f "$OUT" ] && { printf '%s\n' "--- last output ---"; cat "$OUT"; }
  exit 1
}

# A harness-shaped fixture: an executable scripts/harness and two harness tests
# that log their runs outside the project.
mkdir -p "$PROJECT/scripts" "$PROJECT/tests"
printf '#!/usr/bin/env sh\nexit 0\n' > "$PROJECT/scripts/harness"
chmod +x "$PROJECT/scripts/harness"
printf '#!/usr/bin/env sh\necho one\n' > "$PROJECT/scripts/widget.sh"
for name in widget other; do
  printf '#!/usr/bin/env sh\necho %s >> "%s"\n' "$name" "$RUNS" > "$PROJECT/tests/$name.sh"
done
git -C "$PROJECT" init -q -b main
git -C "$PROJECT" add -A
git -C "$PROJECT" -c user.email=t@example.com -c user.name=t commit -q -m base
git -C "$PROJECT" switch -q -c work
git -C "$PROJECT" branch -q --set-upstream-to=main
printf '#!/usr/bin/env sh\necho two\n' > "$PROJECT/scripts/widget.sh"

(cd "$PROJECT" && "$CLI" plan start && "$CLI" contract waive "fixture task" && "$CLI" plan "done" && "$CLI" build start) > "$OUT" 2>&1 || fail "phases failed"

# The light verify runs only the matching test and writes only its own record.
light="$RECORDS/verify-light.state"
"$VERIFY" --project "$PROJECT" --light > "$OUT" 2>&1 || fail "light verify failed"
grep -q '^Scope: light (1 matching harness test(s); not a gate record)$' "$OUT" || fail "light scope not reported"
[ "$(cat "$RUNS")" = "widget" ] || fail "light verify should run only tests/widget.sh, ran: $(tr '\n' ' ' < "$RUNS")"
grep -q '^SKIP: build: light verify$' "$OUT" || fail "light verify should skip build"
grep -qx 'RECORD_KIND=verify-light' "$light" || fail "light record kind"
grep -qx 'SCOPE=light' "$light" || fail "light record scope"
grep -qx 'MATCHED_TESTS=tests/widget.sh' "$light" || fail "light record should name its tests"
grep -qx 'EXIT=0' "$light" || fail "light record should pass"
[ ! -e "$RECORDS/verify.state" ] || fail "light verify wrote verify.state"

# A light record is not evidence for build done.
status=0
(cd "$PROJECT" && "$CLI" build "done") > "$OUT" 2>&1 || status=$?
[ "$status" -eq 4 ] || fail "build done should refuse with only a light record, exited $status"
grep -q 'no verify record' "$OUT" || fail "build done should ask for a verify record"
# Nor is a record claiming the light scope where the gate reads.
cp "$light" "$RECORDS/verify.state"
status=0
(cd "$PROJECT" && "$CLI" build "done") > "$OUT" 2>&1 || status=$?
[ "$status" -eq 4 ] || fail "build done should refuse a light-scope record, exited $status"
grep -q 'a light verify does not satisfy build done' "$OUT" || fail "the refusal should name the light verify"
rm -f "$RECORDS/verify.state"

# A full verify runs every harness test; a light one afterwards leaves its record alone.
: > "$RUNS"
"$VERIFY" --project "$PROJECT" > "$OUT" 2>&1 || fail "full verify failed"
[ "$(sort "$RUNS" | tr '\n' ' ')" = "other widget " ] || fail "full verify should run every harness test"
cp "$RECORDS/verify.state" "$TMP_ROOT/full.state"
"$VERIFY" --project "$PROJECT" --light > "$OUT" 2>&1 || fail "second light verify failed"
cmp -s "$RECORDS/verify.state" "$TMP_ROOT/full.state" || fail "light verify changed verify.state"
(cd "$PROJECT" && "$CLI" build "done") > "$OUT" 2>&1 || fail "the full record should satisfy build done"

# Outside git there is no change set: --light runs a full verification instead.
EMPTY="$TMP_ROOT/empty"
mkdir -p "$EMPTY"
printf 'allow-empty\n' > "$EMPTY/.harness-required-checks"
"$VERIFY" --project "$EMPTY" --light > "$OUT" 2>&1 || fail "fallback verify failed"
grep -q '^Light: no change set' "$OUT" || fail "fallback not reported"
grep -q '^Scope: full' "$OUT" || fail "fallback should run the full scope"
grep -qx 'RECORD_KIND=verify' "$RECORDS/verify.state" || fail "fallback should write a full record"

printf '%s\n' 'PASS: verify.sh --light runs matching tests only, writes a light record, and never satisfies build done'
