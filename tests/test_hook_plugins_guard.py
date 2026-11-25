"""Guard plugins: phase_guard runs the checkout's require-phase.sh (Claude and Codex calls), jev_search relays the retrieval reminder."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import hook_dispatch  # noqa: E402
from hook_plugins import jev_search, phase_guard  # noqa: E402

CONFIG = {"hooks": {}, "workflow": {"todo_gate": "enforce"}}
# The files tests/harness-hook.sh copies into its isolated harness.
FILES = ["AGENTS.md", "scripts/harness", "scripts/run-paths.sh", "scripts/run_paths.py", "scripts/workflow_audit.py",
         "scripts/hook_input.py", "scripts/workflow_todos.py", "scripts/audit_transport.py", "scripts/harness_config.py",
         "scripts/verify.sh", "scripts/permit.sh", "scripts/permit.py", "scripts/guard-version",
         "scripts/review_findings.py", "scripts/review_approval.py", "scripts/tree-hash.sh", "scripts/task_contract.py",
         "scripts/knowledge-trust.sh", "scripts/hooks/require-phase.sh", "schemas/denylist.default"]
SESSION_VARS = ("HARNESS_SESSION_ID", "CODEX_THREAD_ID", "CLAUDE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CLAUDECODE",
                "CODEX_SANDBOX", "HERDR_ENV", "HARNESS_HOOK_DISABLE", "HARNESS_ROOT")
PATCH = "*** Begin Patch\n*** Add File: docs/new.md\n+x\n*** End Patch\n"


class PhaseGuardTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="hook-guard-")).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        self.h = self.tmp / "harness"
        for name in FILES:
            (self.h / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, self.h / name)
        (self.h / "docs").mkdir()
        subprocess.run(["git", "init", "-q", str(self.h)], check=True)
        env = {key: value for key, value in os.environ.items() if key not in SESSION_VARS}
        env.update(HARNESS_DB_ROOT=str(self.tmp / "db"), HARNESS_HOME=str(self.h),
                   XDG_CONFIG_HOME=str(self.tmp / "config"), HARNESS_CONFIRM_TTY=str(self.tmp / "confirm"),
                   # The copy runs itself, never the machine's pinned harness-runtime and its database.
                   HARNESS_RUNTIME_ACTIVE="1")
        (self.tmp / "confirm").write_text("yes\n")
        patcher = mock.patch.dict(os.environ, env, clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)

    def cli(self, *args):
        subprocess.run([str(self.h / "scripts/harness"), *args], cwd=self.h, check=True, capture_output=True)

    def build(self):
        self.cli("plan", "start")
        self.cli("contract", "waive", "fixture task")
        self.cli("plan", "done")
        self.cli("build", "start")

    def call(self, tool, tool_input, agent="claude-code"):
        payload = {"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": tool_input, "cwd": str(self.h)}
        return hook_dispatch.dispatch(agent, payload, CONFIG, [phase_guard])

    def write(self, agent="claude-code"):
        return self.call("Write", {"file_path": "docs/setup.md"}, agent)

    def test_write_denied_outside_build_and_allowed_in_build(self):
        code, _, err = self.write()
        self.assertEqual(code, 2)
        self.assertIn("no harness run exists", err)
        self.cli("plan", "start")
        code, _, err = self.write()
        self.assertEqual(code, 2)
        self.assertIn("plan phase does not edit project files", err)
        self.cli("contract", "waive", "fixture task")
        self.cli("plan", "done")
        self.cli("build", "start")
        self.assertEqual(self.write()[0], 0)

    def test_denylist_applies_to_shell_calls(self):
        self.build()
        code, _, err = self.call("Bash", {"command": "echo x > scripts/guard-version"})
        self.assertEqual(code, 2)
        self.assertIn("denied command", err)
        self.assertEqual(self.call("Bash", {"command": "echo ok > docs/notes.md"})[0], 0)

    def test_codex_shell_calls_are_judged_as_bash(self):
        self.cli("plan", "start")
        for tool, tool_input in (("exec_command", {"cmd": "echo x > docs/notes.md"}),
                                 ("shell", {"command": ["bash", "-lc", "echo x > docs/notes.md"]}),
                                 ("Bash", {"command": "echo x > docs/notes.md"})):
            code, _, err = self.call(tool, tool_input, agent="codex")
            self.assertEqual(code, 2, tool)
            self.assertIn("plan phase does not write project files (docs/notes.md)", err)
        self.assertEqual(self.call("exec_command", {"cmd": ["cat", "docs/x"]}, agent="codex")[0], 0)

    def test_codex_apply_patch_denied_outside_build(self):
        # A guard that reads patches judges the call once; an older one judges each file as a Write.
        self.cli("plan", "start")
        code, _, err = self.call("apply_patch", {"input": PATCH}, agent="codex")
        self.assertEqual(code, 2)
        self.assertIn("plan phase does not edit project files (docs/new.md)", err)
        code, _, err = self.call("apply_patch", {"input": PATCH.replace("docs/new.md", "scripts/permit.py")}, agent="codex")
        self.assertEqual(code, 2)
        self.assertIn("denied write", err)
        self.cli("contract", "waive", "fixture task")
        self.cli("plan", "done")
        self.cli("build", "start")
        self.assertEqual(self.call("apply_patch", {"input": PATCH}, agent="codex")[0], 0)

    def test_unpatched_guard_judges_each_patch_file_as_write(self):
        script = self.h / phase_guard.SCRIPT
        script.write_text(script.read_text().replace("apply_patch", "apply-patch"))
        ctx = mock.Mock(agent="codex", tool_name="apply_patch", payload={
            "tool_name": "apply_patch", "cwd": str(self.h),
            "tool_input": {"input": "*** Update File: a.md\n*** Move to: b.md\n*** Delete File: c.md\n"}})
        sent = [json.loads(text) for text in phase_guard.payloads(ctx, script)]
        self.assertEqual([(p["tool_name"], p["tool_input"]["file_path"]) for p in sent],
                         [("Write", "a.md"), ("Write", "b.md"), ("Write", "c.md")])

    def test_skipped_while_project_settings_still_run_the_guard(self):
        (self.h / ".claude").mkdir()
        (self.h / ".claude/settings.json").write_text(json.dumps({"hooks": {"PreToolUse": [{"matcher": "Write", "hooks": [
            {"type": "command", "command": '"$CLAUDE_PROJECT_DIR"/scripts/hooks/require-phase.sh'}]}]}}))
        self.assertEqual(self.write()[0], 0)
        # Codex does not read .claude/settings.json, so the plugin still guards it.
        self.assertEqual(self.call("exec_command", {"cmd": "echo x > docs/a"}, agent="codex")[0], 2)

    def test_skipped_outside_a_harness_checkout(self):
        plain = self.tmp / "plain"
        plain.mkdir()
        subprocess.run(["git", "init", "-q", str(plain)], check=True)
        payload = {"hook_event_name": "PreToolUse", "tool_name": "Write", "tool_input": {"file_path": "a"}, "cwd": str(plain)}
        self.assertEqual(hook_dispatch.dispatch("claude-code", payload, CONFIG, [phase_guard])[0], 0)

    def test_switch_off_skips_the_guard(self):
        payload = {"hook_event_name": "PreToolUse", "tool_name": "Write", "tool_input": {"file_path": "docs/a"}, "cwd": str(self.h)}
        self.assertEqual(hook_dispatch.dispatch("claude-code", payload, {"hooks": {"phase_guard": False}}, [phase_guard])[0], 0)

    def test_closed_on_timeout(self):
        (self.h / phase_guard.SCRIPT).write_text("#!/bin/sh\nsleep 20\n")
        with mock.patch.object(phase_guard, "BUDGET", 0.5):
            code, _, err = self.write()
        self.assertEqual(code, 2)
        self.assertIn("HARNESS BLOCK: phase_guard unavailable", err)

    def test_closed_on_script_crash_and_plugin_error(self):
        (self.h / phase_guard.SCRIPT).write_text("#!/bin/sh\necho broken >&2\nexit 1\n")
        code, _, err = self.write()
        self.assertEqual(code, 2)
        self.assertIn("phase guard failed (exit 1). broken", err)
        with mock.patch.object(phase_guard, "judge", side_effect=RuntimeError("boom")):
            code, _, err = self.write()
        self.assertEqual((code, err), (2, "HARNESS BLOCK: phase_guard unavailable (RuntimeError)"))

    def test_guard_runs_with_project_dir(self):
        (self.h / phase_guard.SCRIPT).write_text('#!/bin/sh\necho "HARNESS BLOCK: dir=$CLAUDE_PROJECT_DIR" >&2\nexit 2\n')
        code, _, err = self.write()
        self.assertEqual((code, err.strip()), (2, f"HARNESS BLOCK: dir={self.h}"))


class JevSearchTest(unittest.TestCase):
    def payload(self, tool="Grep"):
        return {"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {"pattern": "x"}, "cwd": str(ROOT),
                "session_id": "s1"}

    def test_reminder_json_becomes_context(self):
        line = json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": "run jg first"}})
        done = subprocess.CompletedProcess([], 0, stdout=line + "\n", stderr="")
        with mock.patch.object(jev_search.subprocess, "run", return_value=done) as run:
            code, out, _ = hook_dispatch.dispatch("claude-code", self.payload(), CONFIG, [jev_search])
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out)["hookSpecificOutput"]["additionalContext"], "run jg first")
        self.assertEqual(json.loads(run.call_args.kwargs["input"])["tool_name"], "Grep")

    def test_silent_script_and_other_tools_add_nothing(self):
        done = subprocess.CompletedProcess([], 0, stdout="", stderr="")
        with mock.patch.object(jev_search.subprocess, "run", return_value=done) as run:
            self.assertEqual(hook_dispatch.dispatch("claude-code", self.payload(), CONFIG, [jev_search]), (0, "", ""))
            self.assertEqual(hook_dispatch.dispatch("claude-code", self.payload("Read"), CONFIG, [jev_search]), (0, "", ""))
            self.assertEqual(hook_dispatch.dispatch("codex", self.payload(), CONFIG, [jev_search]), (0, "", ""))
            off = {"hooks": {"retrieval_reminder": False}}
            self.assertEqual(hook_dispatch.dispatch("claude-code", self.payload(), off, [jev_search]), (0, "", ""))
        self.assertEqual(run.call_count, 1)

    def test_failure_is_open(self):
        with mock.patch.object(jev_search.subprocess, "run", side_effect=subprocess.TimeoutExpired("sh", 1)):
            code, out, err = hook_dispatch.dispatch("claude-code", self.payload(), CONFIG, [jev_search])
        self.assertEqual((code, out), (0, ""))
        self.assertIn("jev_search skipped", err)

    def test_real_script_is_silent_without_jev_checkpoints(self):
        with mock.patch.dict(os.environ, {"HARNESS_JEV_CHECKPOINTS": "0"}):
            self.assertEqual(hook_dispatch.dispatch("claude-code", self.payload(), CONFIG, [jev_search]), (0, "", ""))


if __name__ == "__main__":
    unittest.main()
