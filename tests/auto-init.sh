#!/usr/bin/env sh
# Automatic target initialisation: the registry helper, init --auto, the
# SessionStart hook, per-target harness state, and the hook installer.
set -eu
# Run as a plain shell, not inside the agent session that started the suite.
unset HARNESS_SESSION_ID CODEX_THREAD_ID CLAUDE_SESSION_ID CLAUDE_CODE_SESSION_ID CLAUDECODE CODEX_SANDBOX HERDR_ENV

ROOT=$(CDPATH='' cd "$(dirname "$0")/.." && pwd -P)
cd "$ROOT"
TMP_ROOT=$(mktemp -d "${TMPDIR:-/tmp}/harness-auto-init.XXXXXX")
# Physical path: the registry stores resolved roots, and /var is a symlink on macOS.
TMP_ROOT=$(CDPATH='' cd "$TMP_ROOT" && pwd -P)
trap 'rm -rf "${TMP_ROOT:?}"' EXIT HUP INT TERM
OUT="$TMP_ROOT/out.txt"

fail() {
  printf 'FAIL: %s\n' "$*"
  [ -f "$OUT" ] && { printf '%s\n' "--- last output ---"; cat "$OUT"; }
  exit 1
}

for tool in git make python3; do
  command -v "$tool" >/dev/null 2>&1 || { printf 'SKIP: %s is unavailable; auto-init test needs it\n' "$tool"; exit 0; }
done

# payload EVENT CWD TOOL COMMAND  Hook payload as Claude Code and Codex send it.
payload() {
  python3 -c 'import json, sys
event, cwd, tool, command = sys.argv[1:5]
data = {"hook_event_name": event, "session_id": "test", "cwd": cwd}
if tool:
    data["tool_name"] = tool
    data["tool_input"] = {"command": command}
print(json.dumps(data))' "$@"
}

count() {
  [ -d "$1" ] || { printf '0\n'; return 0; }
  find "$1" -maxdepth 1 -type f -name '*.json' | wc -l | tr -d ' '
}

lines() {
  [ -f "$1" ] || { printf '0\n'; return 0; }
  wc -l < "$1" | tr -d ' '
}

export HARNESS_ROOT="$ROOT"
export HARNESS_DB_ROOT="$TMP_ROOT/db"
export HARNESS_AUTO_INIT_SYNC=1
export HARNESS_JEV_CHECKPOINTS=0
export HARNESS_AUDIT_ENABLED=0
unset HARNESS_AUTO_INIT HARNESS_AUTO_INIT_WORKER HARNESS_TARGET_ROOT HARNESS_INIT_YES || true
unset HARNESS_BUDGET_STEPS HARNESS_BUDGET_TIME_MIN HARNESS_BUDGET_LOOPS HARNESS_BUDGET_TOKENS || true

TARGET="$ROOT/scripts/harness-target.sh"
INIT="$ROOT/scripts/init.sh"
HOOK="$ROOT/scripts/hooks/auto-init.sh"
OBSERVE="$ROOT/scripts/hooks/jev-observe.sh"
CLI="$ROOT/scripts/harness"

# A main checkout with a setup target, a linked worktree of it, and a plain directory.
REPO="$TMP_ROOT/repo"
git init -q "$REPO"
printf 'init:\n\t@echo run >> RAN_SETUP\n' > "$REPO/Makefile"
git -C "$REPO" add Makefile
git -C "$REPO" -c user.name=t -c user.email=t@example.invalid commit -q -m init
WT="$TMP_ROOT/wt"
git -C "$REPO" worktree add -q "$WT" -b auto-init-test
mkdir -p "$WT/sub"
PLAIN="$TMP_ROOT/plain"
mkdir -p "$PLAIN"

# 1. Root resolution and the refusal list.
[ "$("$TARGET" root "$WT/sub")" = "$WT" ] || fail "worktree subdirectory should resolve to the worktree root"
[ "$("$TARGET" root "$PLAIN")" = "$PLAIN" ] || fail "plain directory should resolve to itself"
if "$TARGET" register "$HOME" >/dev/null 2>&1; then fail "home directory must not be registrable"; fi
if "$TARGET" register "$ROOT" >/dev/null 2>&1; then fail "harness root must not be registrable"; fi
if "$TARGET" lookup "$WT" >/dev/null 2>&1; then fail "lookup should find nothing before registration"; fi

# 2. First session start in the worktree registers it and runs the bootstrap once.
payload SessionStart "$WT/sub" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q "^Harness auto-init: target $WT registered" "$OUT" || fail "hook did not report the registration"
grep -q 'bootstrap completed' "$OUT" || fail "hook did not report the bootstrap"
TDIR=$("$TARGET" lookup "$WT/sub") || fail "worktree is not registered"
grep -q '^TARGET_KIND=worktree$' "$TDIR/target.state" || fail "worktree kind not recorded"
[ "$(lines "$WT/RAN_SETUP")" -eq 1 ] || fail "project setup should have run exactly once"
grep -q '^STATUS=ok$' "$TDIR/bootstrap.state" || fail "bootstrap state is not ok"
[ -f "$TDIR/bootstrap.log" ] || fail "bootstrap log missing"
[ ! -d "$WT/.harness-db" ] || fail "nothing may be written inside the target"

# 3. Unchanged manifests: no second bootstrap.
payload SessionStart "$WT" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q 'bootstrap current' "$OUT" || fail "unchanged fingerprint should skip the bootstrap"
[ "$(lines "$WT/RAN_SETUP")" -eq 1 ] || fail "bootstrap reran with an unchanged fingerprint"

# 4. A manifest change reruns it.
printf '# dependency bump\n' >> "$WT/Makefile"
payload SessionStart "$WT" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q 'bootstrap completed' "$OUT" || fail "changed fingerprint should rerun the bootstrap"
[ "$(lines "$WT/RAN_SETUP")" -eq 2 ] || fail "bootstrap did not rerun after the manifest change"

# 5. A failing bootstrap is recorded once and not retried on the next start (make exits 2 on a recipe error).
printf 'init:\n\t@echo run >> RAN_SETUP; exit 7\n' > "$WT/Makefile"
payload SessionStart "$WT" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q 'bootstrap FAILED (exit 2)' "$OUT" || fail "failure not reported"
grep -q '^STATUS=failed$' "$TDIR/bootstrap.state" || fail "failed state not recorded"
grep -q '^EXIT=2$' "$TDIR/bootstrap.state" || fail "exit code not recorded"
payload SessionStart "$WT" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q 'bootstrap failed earlier (exit 2)' "$OUT" || fail "earlier failure not reported"
[ "$(lines "$WT/RAN_SETUP")" -eq 3 ] || fail "failed bootstrap was retried without a change"

# 6. Disabled: silent and no registration.
out=$(payload SessionStart "$PLAIN" "" "" | HARNESS_AUTO_INIT=0 sh "$HOOK")
[ -z "$out" ] || fail "disabled hook printed: $out"
if "$TARGET" lookup "$PLAIN" >/dev/null 2>&1; then fail "disabled hook registered a target"; fi

# 7. A plain directory without manifests is registered with nothing to run.
payload SessionStart "$PLAIN" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q 'no project-owned setup commands' "$OUT" || fail "plain directory not handled"
PDIR=$("$TARGET" lookup "$PLAIN") || fail "plain directory not registered"
grep -q '^TARGET_KIND=dir$' "$PDIR/target.state" || fail "plain kind not recorded"

# 8. The harness root is not initialised as a target; it prints only its run brief.
out=$(payload SessionStart "$ROOT" "" "" | sh "$HOOK")
if printf '%s\n' "$out" | grep -q '^Harness auto-init'; then fail "harness root should not be initialised: $out"; fi
printf '%s\n' "$out" | grep -q '^Harness' || fail "harness root should print its brief: $out"

# 8b. A target gets a short project map, and the session brief names it.
grep -q '^- Makefile (1)$' "$TDIR/map.md" || fail "the map should list top-level files"
payload SessionStart "$WT" "" "" | sh "$HOOK" > "$OUT" 2>&1
grep -q "^Project map: $TDIR/map.md" "$OUT" || fail "the session brief should name the project map"

# 8c. Bootstrapping the harness root itself (as CI does) succeeds and writes nothing odd.
"$INIT" --project "$ROOT" --yes > "$OUT" 2>&1 < /dev/null || fail "init on the harness root failed"
if grep -q 'Registered harness target: FAIL' "$OUT"; then fail "a refused registration must not be reported as a target"; fi

# 9. Manual init registers too.
"$INIT" --project "$PLAIN" > "$OUT" 2>&1 < /dev/null || fail "manual init failed"
grep -q '^Registered harness target: ' "$OUT" || fail "manual init did not report the registration"

# 10. The CLI, verify, and gates use the target's own database from inside the worktree.
(cd "$WT" && "$CLI" plan start) > "$OUT" 2>&1 || fail "plan start failed from the worktree"
[ -f "$TDIR/db/runs/current" ] || fail "run was not created in the target database"
[ ! -e "$HARNESS_DB_ROOT/runs/current" ] || fail "run leaked into the shared database"
(cd "$WT" && "$CLI" contract waive "fixture task" && "$CLI" plan "done" && "$CLI" build start) > "$OUT" 2>&1 || fail "plan done / build start failed"
# The fixture worktree has no checks; its database accepts an empty verification.
printf '%s\n' allow-empty > "$TDIR/db/required-checks"
"$ROOT/scripts/verify.sh" --project "$WT" > "$OUT" 2>&1 || fail "verify failed on the worktree"
[ -f "$TDIR/db/records/verify.state" ] || fail "verify record not written to the target database"
(cd "$WT/sub" && "$CLI" build "done") > "$OUT" 2>&1 || fail "build done did not accept the target's verify record"
[ ! -e "$PDIR/db/runs/current" ] || fail "the plain target must not share the worktree's run"

# 11. With checkpoints on, the chained route writes to the target database; the observer asks nothing.
export HARNESS_JEV_CHECKPOINTS=1
export HARNESS_TYPESAFE_ROUTER="$ROOT/tests/fake_router.py"
export FAKE_ROUTER_LOG_DIR="$TMP_ROOT/logs"
payload SessionStart "$WT" "" "" | sh "$HOOK" > "$OUT" 2>&1
[ "$(count "$TDIR/db/routes")" -ge 1 ] || fail "chained session route did not record in the target database"
# No request exists at session start, so a deterministic rule routes it and Jev is not asked;
# target history for routed launches is covered by tests/test_task_routing.py.
python3 - "$TDIR/db/routes" <<'PY' || fail "session route was not the deterministic default"
import json, sys
from pathlib import Path
records = [json.loads(path.read_text()) for path in Path(sys.argv[1]).glob("*.json")]
assert records and all((r["source"], r["recommendation"], r["metadata"]["uncertainty_reason"])
                       == ("deterministic", "default", "none") for r in records), records
PY
before=$(count "$TDIR/db/advice")
for _ in 1 2 3; do
  payload PreToolUse "$WT/sub" Bash "make test" | sh "$OBSERVE" >/dev/null
done
# A repeated command is a mechanical gate: the observer counts it but asks Jev nothing.
[ "$(count "$TDIR/db/advice")" -eq "$before" ] || fail "observer asked Jev about a repeated command"
[ "$(count "$HARNESS_DB_ROOT/advice")" -eq 0 ] || fail "observer wrote to the shared database"
[ "$(count "$HARNESS_DB_ROOT/routes")" -eq 0 ] || fail "route wrote to the shared database"
export HARNESS_JEV_CHECKPOINTS=0

# 12. The installer registers the dispatcher on SessionStart (it runs auto-init
# for startup, resume, and clear) and drops the old auto-init entry. Every
# machine path points into the temp tree.
CLAUDE="$TMP_ROOT/claude-settings.json"
CODEX="$TMP_ROOT/codex-hooks.json"
printf '{"hooks":{"SessionStart":[{"matcher":"startup|resume|clear","hooks":[{"type":"command","command":"sh %s/scripts/hooks/auto-init.sh"}]}]}}\n' "$ROOT" > "$CLAUDE"
ISOLATED="env -u HARNESS_ROOT HARNESS_RUNTIME_ACTIVE=1 HOME=$TMP_ROOT/home XDG_CONFIG_HOME=$TMP_ROOT/xdg HARNESS_HOME=$TMP_ROOT/harness-home HARNESS_CONFIG_HOME=$TMP_ROOT/xdg/harness"
$ISOLATED scripts/install-hooks.sh --claude "$CLAUDE" --codex "$CODEX" --root-file "$TMP_ROOT/installed-root" > /dev/null
python3 - "$CLAUDE" "$CODEX" <<'PY' || fail "installer entries are wrong"
import json, sys
for path in sys.argv[1:]:
    data = json.load(open(path))
    groups = data["hooks"]["SessionStart"]
    assert len(groups) == 1 and "hook_dispatch.py" in groups[0]["hooks"][0]["command"], groups
    assert not any(m in h["command"] for m in ("auto-init.sh", "session-route.sh") for g in groups for h in g["hooks"]), groups
PY

$ISOLATED python3 tests/test_hook_preferences.py || fail "hook preference configuration and installation failed"

printf '%s\n' 'PASS: session start registers the project, bootstraps once per fingerprint, and keeps per-target harness state'
