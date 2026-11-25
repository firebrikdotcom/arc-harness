"""Todo gate, audit, and Jev prompt/handoff plugins under scripts/hook_dispatch.py.

State is isolated in a temporary config home, workflow store, and audit outbox; Jev
is stubbed, so nothing leaves the machine.
"""
import copy
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import harness_config
import hook_dispatch
from hook_plugins import audit, jev_effort, jev_handoff, todo_gate
from hook_plugins.base import Result
import jev_moments
import workflow_audit
import workflow_gate

SESSION_VARS = ("HARNESS_SESSION_ID", "CODEX_THREAD_ID", "CLAUDE_SESSION_ID", "CLAUDE_CODE_SESSION_ID",
                "HARNESS_AUDIT_ENABLED", "CLAUDE_ENV_FILE", "HARNESS_CONFIG", "HARNESS_AUDIT_SETTINGS",
                "HARNESS_JEV_CHECKPOINTS")


class FakeDeny:
    """A closed guard that refuses every PreToolUse call, standing in for the phase guard."""
    NAME = "fake_guard"
    SWITCH = None
    EVENTS = {"PreToolUse"}
    POLICY = "closed"

    @staticmethod
    def run(ctx):
        return Result(deny="HARNESS BLOCK: edits need the build phase (token sk-ant-api03-SECRETSECRETSECRET)")


class GatePlugins(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.base = Path(temp.name).resolve()
        self.project = self.base / "project"
        self.project.mkdir()
        env = {key: value for key, value in os.environ.items() if key not in SESSION_VARS and not key.startswith("HERDR_")}
        env.update(HARNESS_CONFIG_HOME=str(self.base / "config"), HARNESS_DB_ROOT=str(self.base / "db"),
                   HARNESS_AUDIT_OUTBOX=str(self.base / "outbox.sqlite"), HARNESS_AUDIT_URL="http://127.0.0.1:9",
                   HARNESS_WORKFLOW_STATE=str(self.base / "state.sqlite"),
                   HARNESS_CODEX_SESSIONS=str(self.base / "codex"))
        self.env = env
        patcher = patch.dict(os.environ, env, clear=True)
        patcher.start()
        self.addCleanup(patcher.stop)
        self.config = copy.deepcopy(harness_config.DEFAULTS)
        self.save_config()

    def save_config(self):
        path = self.base / "config/config.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        stored = copy.deepcopy(self.config)
        stored["hooks"] = {k: v for k, v in stored["hooks"].items() if k in harness_config.DEFAULTS["hooks"]}
        path.write_text(json.dumps(stored))

    def switches(self, **hooks):
        config = copy.deepcopy(self.config)
        config["hooks"].update(hooks)
        return config

    def dispatch(self, payload, config=None, plugins=None, agent="claude-code"):
        payload = {"session_id": "s1", "cwd": str(self.project), **payload}
        return hook_dispatch.dispatch(agent, payload, config=config or self.switches(),
                                      plugins=plugins or [todo_gate, jev_effort, jev_handoff, audit])

    def events(self):
        if not (self.base / "outbox.sqlite").exists():
            return []
        with sqlite3.connect(self.base / "outbox.sqlite") as db:
            return [(kind, json.loads(body)["payload"]) for kind, body in db.execute("SELECT event_type, body FROM outbox ORDER BY rowid")]

    def kinds(self):
        return [kind for kind, _ in self.events()]

    def test_jev_effort_runs_with_the_todo_gate_off(self):
        with patch.object(jev_moments, "ask", return_value="direct") as ask:
            code, out, err = self.dispatch({"hook_event_name": "UserPromptSubmit", "prompt": "rename a variable"},
                                           config=self.switches(workflow_gate=False))
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(out, "Jev effort for this prompt: direct. " + jev_moments.EFFORT["direct"] + "\n")
        ask.assert_called_once()
        self.assertNotIn("Todo gate", out)
        # Off by its own switch, it stays silent.
        with patch.object(jev_moments, "ask", return_value="direct") as ask:
            code, out, _ = self.dispatch({"hook_event_name": "UserPromptSubmit", "prompt": "x"},
                                         config=self.switches(workflow_gate=False, jev_effort=False))
        self.assertEqual(out, "")
        ask.assert_not_called()

    def test_prompt_context_keeps_the_gate_text(self):
        with patch.object(jev_moments, "ask", return_value=None):
            code, out, err = self.dispatch({"hook_event_name": "UserPromptSubmit", "prompt": "fix it"})
        self.assertEqual(code, 0, err)
        self.assertTrue(out.startswith(f"Todo gate: confirm (todo confirm), revise (todo plan), or exempt (todo exempt, for a question) "
                                       f"the plan for this prompt via {workflow_audit.ROOT}/scripts/harness workflow todo ... "
                                       "--session-id s1 --reason TEXT; reads need no todo.\n"), out)

    def test_enforce_mode_denies_a_prompt_without_a_session(self):
        payload = {"hook_event_name": "UserPromptSubmit", "prompt": "hi", "cwd": str(self.project)}
        code, out, err = hook_dispatch.dispatch("claude-code", payload, config=self.switches(), plugins=[todo_gate, jev_effort, audit])
        self.assertEqual(code, 2)
        self.assertEqual(out, "")
        self.assertTrue(err.startswith("TODO GATE: Native session ID is required"), err)
        self.assertEqual(todo_gate.POLICY(hook_dispatch_ctx(payload, self.switches())), "closed")
        audit_mode = self.switches()
        audit_mode["workflow"]["todo_gate"] = "audit"
        self.assertEqual(todo_gate.POLICY(hook_dispatch_ctx(payload, audit_mode)), "open")
        (self.project / ".harness-enforce").write_text("")
        self.assertEqual(todo_gate.POLICY(hook_dispatch_ctx(payload, audit_mode)), "closed")

    def test_gate_denial_is_recorded_as_tool_denied(self):
        with patch.object(jev_moments, "ask", return_value=None):
            self.dispatch({"hook_event_name": "UserPromptSubmit", "prompt": "fix it"})
        code, out, err = self.dispatch({"hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_use_id": "call-1",
                                        "tool_input": {"file_path": str(self.project / "a.py")}})
        self.assertEqual(code, 2)
        self.assertIn("TODO GATE: Register or confirm a complete todo plan", err)
        denied = [p for kind, p in self.events() if kind == "workflow.tool_denied"]
        self.assertEqual(len(denied), 1)
        self.assertEqual((denied[0]["tool_name"], denied[0]["tool_label"], denied[0]["outcome"], denied[0]["tool_call_id"]),
                         ("Edit", "a.py", "denied", "call-1"))
        self.assertIn("TODO GATE: Register", denied[0]["reason"])
        self.assertNotIn("workflow.tool_started", self.kinds())
        with workflow_audit.context_db() as db:
            self.assertEqual(workflow_audit.load(db, "s1").get("pending_tools"), {})

    def test_a_closed_deny_from_another_plugin_is_recorded_redacted(self):
        code, _, err = self.dispatch({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                                      "tool_input": {"command": "rm -rf build"}},
                                     config=self.switches(workflow_gate=False), plugins=[FakeDeny, todo_gate, audit])
        self.assertEqual(code, 2)
        self.assertIn("HARNESS BLOCK: edits need the build phase", err)
        denied = [p for kind, p in self.events() if kind == "workflow.tool_denied"]
        self.assertEqual(len(denied), 1)
        self.assertEqual(denied[0]["tool_command"], "rm -rf build")
        self.assertIn("HARNESS BLOCK: edits need the build phase", denied[0]["reason"])
        self.assertNotIn("SECRETSECRETSECRET", denied[0]["reason"])
        self.assertLessEqual(len(workflow_audit.denial_reason(["x" * 5000]).encode()), workflow_audit.DENIAL_LIMIT)

    def test_stop_answers_empty_json_and_records_the_handoff(self):
        with patch.object(jev_moments, "record_handoff") as handoff:
            code, out, err = self.dispatch({"hook_event_name": "Stop"})
        self.assertEqual((code, out, err), (0, "{}\n", ""))
        handoff.assert_called_once()
        with patch.object(jev_moments, "record_handoff", side_effect=RuntimeError("down")):
            self.assertEqual(self.dispatch({"hook_event_name": "Stop"}), (0, "{}\n", ""))

    def test_gate_and_audit_together_collect_each_event_once(self):
        with patch.object(jev_moments, "ask", return_value=None):
            self.dispatch({"hook_event_name": "UserPromptSubmit", "prompt": "what is this?"})
        read = {"tool_name": "Read", "tool_use_id": "r1", "tool_input": {"file_path": "README.md"}}
        self.assertEqual(self.dispatch({"hook_event_name": "PreToolUse", **read})[0], 0)
        self.assertEqual(self.dispatch({"hook_event_name": "PostToolUse", **read, "tool_response": {}})[0], 0)
        kinds = self.kinds()
        for kind in ("workflow.session_started", "workflow.plan_required", "workflow.tool_started", "workflow.tool_completed"):
            self.assertEqual(kinds.count(kind), 1, (kind, kinds))

    def test_gate_records_follow_the_audit_switch(self):
        with patch.object(jev_moments, "ask", return_value=None):
            code, out, _ = self.dispatch({"hook_event_name": "UserPromptSubmit", "prompt": "fix it"},
                                         config=self.switches(workflow_audit=False))
        self.assertEqual(code, 0)
        self.assertIn("Todo gate: confirm", out)
        self.assertEqual(self.kinds(), [])
        self.assertNotIn("HARNESS_AUDIT_ENABLED", os.environ)

    def test_session_start_banner_and_one_env_export(self):
        env_file = self.base / "env"
        env_file.write_text("")
        with patch.dict(os.environ, CLAUDE_ENV_FILE=str(env_file)):
            code, out, _ = self.dispatch({"hook_event_name": "SessionStart", "source": "startup"})
        self.assertEqual(code, 0)
        self.assertTrue(out.startswith("Workflow audit on for session s1"), out)
        self.assertEqual(env_file.read_text().count("export HARNESS_SESSION_ID="), 1)

    def test_legacy_gate_entry_point_still_collects(self):
        payload = {"hook_event_name": "UserPromptSubmit", "session_id": "legacy", "cwd": str(self.project), "prompt": "fix it"}
        result = subprocess.run([sys.executable, str(ROOT / "scripts/workflow_gate.py"), "claude-code"], input=json.dumps(payload),
                                text=True, capture_output=True, env=self.env, timeout=60)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("Todo gate: confirm", result.stdout)
        self.assertIn("workflow.plan_required", self.kinds())
        result = subprocess.run([sys.executable, str(ROOT / "scripts/workflow_gate.py"), "claude-code"],
                                input=json.dumps({**payload, "hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_input": {"file_path": "a"}}),
                                text=True, capture_output=True, env=self.env, timeout=60)
        self.assertEqual(result.returncode, 2)
        self.assertIn("TODO GATE: Register or confirm", result.stderr)
        self.assertNotIn("workflow.tool_denied", self.kinds())
        stop = subprocess.run([sys.executable, str(ROOT / "scripts/workflow_gate.py"), "claude-code"],
                              input=json.dumps({**payload, "hook_event_name": "Stop"}), text=True, capture_output=True, env=self.env, timeout=60)
        self.assertEqual((stop.returncode, stop.stdout), (0, "{}\n"))


def hook_dispatch_ctx(payload, config):
    import time
    from hook_plugins.base import Context
    return Context(agent="claude-code", event=payload["hook_event_name"], payload=payload, raw="", config=config,
                   deadline=time.monotonic() + 5)


if __name__ == "__main__":
    unittest.main()
