"""End to end: the installed dispatcher command, run as a subprocess with every real plugin.

Each case maps to a constraint of the single-dispatcher contract. Everything the
hooks touch lives in a temporary HOME, config home, database, workflow store and
audit outbox; Jev is the offline fake router (tests/fake_router.py), so nothing
leaves the machine and the caller's session and settings are never read.
"""
import copy
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import harness_config  # noqa: E402

DISPATCH = ROOT / "scripts/hook_dispatch.py"
# Variables that would tie a child to the caller's session, agent, settings or Jev.
DROP = ("HARNESS_SESSION_ID", "CODEX_THREAD_ID", "CLAUDE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CLAUDECODE",
        "CODEX_SANDBOX", "HARNESS_HOOK_DISABLE", "HARNESS_ROOT", "CLAUDE_ENV_FILE", "CLAUDE_PROJECT_DIR",
        "HARNESS_CONFIG", "HARNESS_AUDIT_SETTINGS", "HARNESS_AUDIT_ENABLED", "HARNESS_CONTROL_DB_ROOT",
        "HARNESS_DEVELOPER_ROOT")
DROP_PREFIXES = ("HERDR_", "HARNESS_JEV_", "HARNESS_TYPESAFE_", "TYPESAFE_", "HARNESS_BUDGET_", "FAKE_")
# The files tests/harness-hook.sh copies into its isolated harness (as in test_hook_plugins_guard.py).
FILES = ["AGENTS.md", "scripts/harness", "scripts/run-paths.sh", "scripts/run_paths.py", "scripts/workflow_audit.py",
         "scripts/hook_input.py", "scripts/workflow_todos.py", "scripts/audit_transport.py", "scripts/harness_config.py",
         "scripts/verify.sh", "scripts/permit.sh", "scripts/permit.py", "scripts/guard-version",
         "scripts/review_findings.py", "scripts/review_approval.py", "scripts/tree-hash.sh", "scripts/task_contract.py",
         "scripts/knowledge-trust.sh", "scripts/hooks/require-phase.sh", "schemas/denylist.default"]
PATCH = "*** Begin Patch\n*** Add File: docs/new.md\n+x\n*** End Patch\n"
EFFORT_PREFIX = "Jev effort for this prompt: direct."
LATENCY_LIMIT = 3.0


class DispatcherEndToEnd(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.latency = {}

    @classmethod
    def tearDownClass(cls):
        if cls.latency:
            sys.stderr.write("\nhook dispatcher latency (seconds): " + json.dumps(cls.latency, sort_keys=True) + "\n")

    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="hook-e2e-")).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, ignore_errors=True)
        # Runs before the removal: SessionEnd starts a detached log sweep that writes its state here.
        self.addCleanup(self.wait_for_sweep)
        self.session_ended = False
        self.home = self.tmp / "home"
        self.config_home = self.tmp / "xdg/harness"
        for path in (self.home, self.config_home, self.tmp / "db", self.tmp / "codex"):
            path.mkdir(parents=True)
        # A plain project for Jev and audit cases: not a harness checkout, so no guard applies.
        self.project = self.tmp / "project"
        self.project.mkdir()
        env = {key: value for key, value in os.environ.items()
               if key not in DROP and not key.startswith(DROP_PREFIXES)}
        env.update(HOME=str(self.home), XDG_CONFIG_HOME=str(self.tmp / "xdg"), HARNESS_CONFIG_HOME=str(self.config_home),
                   HARNESS_DB_ROOT=str(self.tmp / "db"), HARNESS_RUNTIME_ACTIVE="1",
                   HARNESS_WORKFLOW_STATE=str(self.tmp / "workflow.sqlite"),
                   HARNESS_AUDIT_OUTBOX=str(self.tmp / "outbox.sqlite"), HARNESS_AUDIT_URL="http://127.0.0.1:9",
                   HARNESS_SESSION_SLIM_STATE=str(self.tmp / "slim.json"),
                   HARNESS_NATIVE_SESSION_STATE=str(self.tmp / "native.json"),
                   HARNESS_CODEX_SESSIONS=str(self.tmp / "codex"), HARNESS_CONFIRM_TTY=str(self.tmp / "confirm"),
                   # Jev: on, and answered offline by the fake router.
                   HARNESS_JEV_CHECKPOINTS="1", HARNESS_TYPESAFE_ROUTER=str(ROOT / "tests/fake_router.py"),
                   FAKE_ROUTER_CHOICE="direct", FAKE_ROUTER_CONFIDENCE="0.95",
                   FAKE_MODEL=harness_config.DEFAULTS["typesafe"]["model"],
                   FAKE_ROUTER_LOG_DIR=str(self.tmp / "router-logs"))
        (self.tmp / "confirm").write_text("yes\n")
        self.env = env
        self.config = copy.deepcopy(harness_config.DEFAULTS)
        self.config["typesafe"].update(mode="active", checkpoints=True)
        self.save_config()

    # --- helpers ---------------------------------------------------------------------------

    def wait_for_sweep(self):
        if not self.session_ended:
            return
        deadline = time.monotonic() + 5
        while time.monotonic() < deadline and not (self.tmp / "slim.json").exists():
            time.sleep(0.05)
        time.sleep(0.2)

    def save_config(self, **hooks):
        self.config["hooks"].update(hooks)
        (self.config_home / "config.json").write_text(json.dumps(self.config))

    def install(self):
        """Run the real installer into the temp HOME; returns (claude settings, codex hooks) paths."""
        claude = self.home / ".claude/settings.json"
        codex = self.home / ".codex/hooks.json"
        done = subprocess.run(["sh", str(ROOT / "scripts/install-hooks.sh")], env=self.env, cwd=self.tmp,
                              capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode, 0, done.stderr)
        return claude, codex

    def run_hook(self, payload, agent="claude-code", command=None, stdin=None):
        """(exit, stdout, stderr, seconds) for one event through the dispatcher, as the agent would run it."""
        argv = ["sh", "-c", command] if command else [sys.executable, str(DISPATCH), "--agent", agent]
        text = stdin if stdin is not None else json.dumps(payload)
        started = time.monotonic()
        done = subprocess.run(argv, input=text, env=self.env, cwd=self.tmp, capture_output=True, text=True, timeout=90)
        return done.returncode, done.stdout, done.stderr, time.monotonic() - started

    def prompt(self, agent="claude-code", command=None, session="s1", text="rename a variable in the parser"):
        return self.run_hook({"hook_event_name": "UserPromptSubmit", "session_id": session, "cwd": str(self.project),
                              "prompt": text, "transcript_path": str(self.tmp / "none.jsonl")}, agent, command)

    def outbox(self):
        path = self.tmp / "outbox.sqlite"
        if not path.exists():
            return []
        with sqlite3.connect(path) as db:
            return [(kind, json.loads(body)) for kind, body in db.execute("SELECT event_type, body FROM outbox ORDER BY rowid")]

    def harness_checkout(self):
        """A git checkout that ships the phase guard, with no run (so no phase permits an edit)."""
        checkout = self.tmp / "harness"
        for name in FILES:
            (checkout / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, checkout / name)
        (checkout / "docs").mkdir()
        subprocess.run(["git", "init", "-q", str(checkout)], check=True)
        self.env["HARNESS_HOME"] = str(checkout)
        return checkout

    def tool(self, checkout, tool, tool_input, agent="claude-code", session="s1"):
        return self.run_hook({"hook_event_name": "PreToolUse", "session_id": session, "cwd": str(checkout),
                              "tool_name": tool, "tool_input": tool_input, "tool_use_id": "t1"}, agent)

    # --- constraint: one dispatcher entry per event; settings not rewritten on a switch flip -----

    def test_installer_writes_one_dispatcher_entry_per_event_and_preserves_unrelated_hooks(self):
        claude = self.home / ".claude/settings.json"
        claude.parent.mkdir(parents=True)
        herdr = {"hooks": [{"type": "command", "command": "sh ~/.config/herdr/herdr-agent-state.sh"}]}
        old = {"hooks": [{"type": "command", "command": f"python3 {ROOT}/scripts/workflow_gate.py hook"}]}
        claude.write_text(json.dumps({"hooks": {"Stop": [herdr], "UserPromptSubmit": [old]}}))
        claude_path, codex_path = self.install()
        settings = json.loads(claude_path.read_text())
        codex = json.loads(codex_path.read_text())
        for data, agent, events in ((settings, "claude-code", 7), (codex, "codex", 6)):
            ours = {}
            for event, groups in data["hooks"].items():
                for group in groups:
                    for hook in group["hooks"]:
                        if "harness" in hook["command"] or str(ROOT) in hook["command"]:
                            ours.setdefault(event, []).append(hook["command"])
            self.assertEqual(len(ours), events, data)
            for event, commands in ours.items():
                self.assertEqual(commands, [f'python3 "{DISPATCH}" --agent {agent}'], event)
        self.assertIn(herdr, settings["hooks"]["Stop"])
        self.assertNotIn(old, settings["hooks"]["UserPromptSubmit"])
        # Reinstalling with every switch flipped writes the same hooks.
        before = settings["hooks"]
        self.save_config(**{key: False for key in self.config["hooks"] if not key.startswith("_")})
        self.install()
        self.assertEqual(json.loads(claude_path.read_text())["hooks"], before)

    def test_switch_flip_applies_on_next_event_without_reinstall(self):
        claude, codex = self.install()
        digests = [hashlib.sha256(path.read_bytes()).hexdigest() for path in (claude, codex)]
        commands = {
            "claude-code": json.loads(claude.read_text())["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
            "codex": json.loads(codex.read_text())["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"],
        }
        self.save_config(workflow_gate=False)
        for agent, command in commands.items():
            code, out, err, _ = self.prompt(agent, command, session=f"{agent}-1")
            self.assertEqual(code, 0, err)
            self.assertTrue(out.startswith(EFFORT_PREFIX), (agent, out, err))
        self.save_config(jev_effort=False)
        for agent, command in commands.items():
            code, out, err, _ = self.prompt(agent, command, session=f"{agent}-2")
            self.assertEqual((code, out), (0, ""), (agent, err))
        self.save_config(jev_effort=True)
        for agent, command in commands.items():
            code, out, _, _ = self.prompt(agent, command, session=f"{agent}-3")
            self.assertTrue(out.startswith(EFFORT_PREFIX), (agent, out))
        self.assertEqual([hashlib.sha256(path.read_bytes()).hexdigest() for path in (claude, codex)], digests)

    # --- constraint: Jev effort independent of workflow_gate (the original bug) ----------------

    def test_jev_effort_on_prompt_with_workflow_gate_off(self):
        self.save_config(workflow_gate=False, failure_tracking=False, jev_effort=True)
        for agent in ("claude-code", "codex"):
            code, out, err, _ = self.prompt(agent, session=f"gate-off-{agent}")
            self.assertEqual(code, 0, err)
            # UserPromptSubmit context is plain text, not JSON.
            self.assertTrue(out.startswith(EFFORT_PREFIX), (agent, out, err))
            self.assertEqual(len(out.splitlines()), 1, out)
            with self.assertRaises(ValueError):
                json.loads(out)

    def test_jev_effort_silent_when_jev_is_off(self):
        self.save_config(workflow_gate=False)
        self.env["HARNESS_JEV_CHECKPOINTS"] = "0"
        code, out, err, _ = self.prompt()
        self.assertEqual((code, out), (0, ""), err)

    # --- constraint: Stop and SessionEnd always {} and exit 0 ---------------------------------

    def test_stop_and_session_end_answer_empty_object_even_when_broken(self):
        self.session_ended = True

        def check(label):
            for agent in ("claude-code", "codex"):
                for event in ("Stop", "SessionEnd"):
                    code, out, err, _ = self.run_hook({"hook_event_name": event, "session_id": "s1",
                                                       "cwd": str(self.project), "stop_hook_active": False}, agent)
                    self.assertEqual((code, out), (0, "{}\n"), (label, agent, event, err))
        check("valid config")
        (self.config_home / "config.json").write_text("{not json")
        check("unreadable config")
        (self.config_home / "config.json").write_text(json.dumps({"version": 1, "hooks": "garbage", "typesafe": 7}))
        check("malformed config")
        # Plugins whose stores fail: the workflow store and outbox are directories, not databases.
        self.save_config()
        for name in ("workflow.sqlite", "outbox.sqlite"):
            (self.tmp / name).unlink(missing_ok=True)
            (self.tmp / name).mkdir()
        check("failing plugins")
        for agent in ("claude-code", "codex"):
            for stdin in ('{"hook_event_name": "Stop", "session_id": ', '{"hook_event_name": "SessionEnd"} trailing'):
                code, out, err, _ = self.run_hook(None, agent, stdin=stdin)
                self.assertEqual((code, out), (0, "{}\n"), (agent, stdin, err))

    # --- constraints: phase guard covers Claude Code and Codex; denies recorded as tool_denied ---

    def test_phase_guard_denies_edits_outside_build_for_both_agents_and_audit_records_them(self):
        checkout = self.harness_checkout()
        self.save_config(workflow_gate=False)
        cases = [("claude-code", "Write", {"file_path": "docs/setup.md", "content": "x"}),
                 ("claude-code", "Bash", {"command": "echo x > docs/notes.md"}),
                 ("codex", "apply_patch", {"input": PATCH}),
                 ("codex", "shell", {"command": ["bash", "-lc", "echo x > docs/notes.md"]}),
                 ("codex", "exec_command", {"cmd": "echo x > docs/notes.md"})]
        for agent, tool, tool_input in cases:
            code, out, err, _ = self.tool(checkout, tool, tool_input, agent, session=f"guard-{agent}-{tool}")
            self.assertEqual((code, out), (2, ""), (agent, tool, err))
            self.assertIn("no harness run exists", err, (agent, tool))
        denied = [body for kind, body in self.outbox() if kind == "workflow.tool_denied"]
        self.assertEqual(len(denied), len(cases), [kind for kind, _ in self.outbox()])
        sessions = {body["payload"].get("session_id") or body.get("session_id") for body in denied}
        self.assertEqual(len(sessions), len(cases), denied)
        # A read is not judged by the guard, and the denied writes left the tree untouched.
        code, _, err, _ = self.tool(checkout, "Read", {"file_path": "docs/setup.md"})
        self.assertEqual(code, 0, err)
        self.assertFalse((checkout / "docs/new.md").exists())
        self.assertFalse((checkout / "docs/notes.md").exists())

    def test_phase_guard_switch_flip_applies_without_reinstall(self):
        checkout = self.harness_checkout()
        self.save_config(workflow_gate=False, phase_guard=False)
        self.assertEqual(self.tool(checkout, "Write", {"file_path": "docs/a.md"})[0], 0)
        self.save_config(phase_guard=True)
        self.assertEqual(self.tool(checkout, "Write", {"file_path": "docs/a.md"})[0], 2)

    # --- constraint: output shapes ---------------------------------------------------------------

    def test_pretooluse_context_is_hook_specific_output_json(self):
        # The retrieval reminder is the PreToolUse plugin that adds context: Grep in a project without a jg run.
        self.save_config(workflow_gate=False)
        code, out, err, _ = self.run_hook({"hook_event_name": "PreToolUse", "session_id": "s1", "cwd": str(ROOT),
                                           "tool_name": "Grep", "tool_input": {"pattern": "x"}})
        self.assertEqual(code, 0, err)
        if not out:
            self.skipTest("retrieval reminder printed nothing in this environment")
        self.assertTrue(out.endswith("\n"))
        data = json.loads(out)
        self.assertEqual(set(data), {"hookSpecificOutput"})
        self.assertEqual(data["hookSpecificOutput"]["hookEventName"], "PreToolUse")
        self.assertIsInstance(data["hookSpecificOutput"]["additionalContext"], str)

    def test_quiet_pretooluse_prints_nothing(self):
        self.save_config(workflow_gate=False)
        code, out, err, _ = self.run_hook({"hook_event_name": "PreToolUse", "session_id": "s1", "cwd": str(self.project),
                                           "tool_name": "Read", "tool_input": {"file_path": "x"}})
        self.assertEqual((code, out), (0, ""), err)

    # --- constraint: jev_depth is off by default, adds one context line when on, never denies -----

    def depth(self, command, agent="claude-code", tool="Bash", session="depth"):
        key = "cmd" if tool == "exec_command" else "command"
        code, out, err, _ = self.run_hook({"hook_event_name": "PreToolUse", "session_id": session, "cwd": str(self.project),
                                           "tool_name": tool, "tool_input": {key: command}, "tool_use_id": "t1"}, agent)
        self.assertEqual(code, 0, (command, err))
        return json.loads(out)["hookSpecificOutput"]["additionalContext"] if out else ""

    def test_jev_depth_is_silent_while_its_switch_is_off_or_absent(self):
        self.env["FAKE_ROUTER_CHOICE"] = "light"
        self.save_config(workflow_gate=False)
        self.assertIs(self.config["hooks"]["jev_depth"], False)
        self.assertEqual(self.depth("scripts/verify.sh"), "")
        del self.config["hooks"]["jev_depth"]
        self.save_config()
        self.assertEqual(self.depth("scripts/verify.sh"), "")

    def test_jev_depth_adds_one_line_for_verify_and_dispatch_and_never_denies(self):
        subprocess.run(["git", "init", "-q", str(self.project)], check=True)
        (self.project / "plan.json").write_text(json.dumps({"workers": [{"access": "read"}, {"access": "edit"}]}))
        self.config["dispatch"]["enabled"] = True
        self.save_config(workflow_gate=False, jev_depth=True)
        self.env["FAKE_ROUTER_CHOICE"] = "light"
        self.env["FAKE_STATE_PATH"] = str(self.tmp / "request.json")
        light = "Jev depth: light. In-loop checks can use scripts/verify.sh --light; build done still needs a full run."
        cases = [("claude-code", "Bash", "scripts/verify.sh --project " + str(self.project)),
                 ("claude-code", "Bash", "cd x && ~/.local/bin/harness-runtime exec scripts/verify.sh"),
                 ("codex", "shell", ["bash", "-lc", "sh ./scripts/verify.sh"]),
                 ("codex", "exec_command", "HARNESS_VERIFY_JOBS=2 scripts/verify.sh")]
        for agent, tool, command in cases:
            with self.subTest(command=command):
                self.assertEqual(self.depth(command, agent, tool), light)
        request = (self.tmp / "request.json").read_text()
        for private in (str(self.project), "verify.sh", "cd x", "plan.json"):
            self.assertNotIn(private, request)
        self.assertIn("Command: verify", request)
        dispatched = self.depth("~/.local/bin/harness dispatch create --plan plan.json")
        self.assertEqual(dispatched, "Jev depth: light. Cheapest eligible profile: native_build (gpt-6.1-sol, medium).")
        request = (self.tmp / "request.json").read_text()
        self.assertIn("Workers with write access: 1", request)
        self.assertNotIn("plan.json", request)
        # Already the depth Jev chose: nothing to say.
        self.assertEqual(self.depth("scripts/verify.sh --light"), "")
        # A new session, so the unchanged decision state is asked afresh rather than reused.
        self.env["FAKE_ROUTER_CHOICE"] = "full"
        self.assertEqual(self.depth("scripts/verify.sh --light", session="depth-full"),
                         "Jev depth: full. Run scripts/verify.sh without --light before relying on it.")
        self.assertEqual(self.depth("scripts/verify.sh", session="depth-full"), "")
        self.assertEqual(self.depth("harness dispatch create --plan plan.json", session="depth-full"), "")

    def test_jev_depth_is_silent_for_other_commands_and_when_jev_is_off(self):
        self.save_config(workflow_gate=False, jev_depth=True)
        self.env["FAKE_ROUTER_CHOICE"] = "light"
        for command in ("ls -la", "scripts/review.sh --project .", "echo scripts/verify.sh", "harness dispatch status --run r",
                        "cat 'unbalanced"):
            with self.subTest(command=command):
                self.assertEqual(self.depth(command), "")
        self.env["HARNESS_JEV_CHECKPOINTS"] = "0"
        self.assertEqual(self.depth("scripts/verify.sh"), "")

    # --- latency ---------------------------------------------------------------------------------

    def test_latency_of_pretooluse_read_and_prompt(self):
        """All plugins at their defaults (todo gate included), Jev answered by the fake router."""
        checkout = self.harness_checkout()
        read = {"hook_event_name": "PreToolUse", "session_id": "lat", "cwd": str(checkout),
                "tool_name": "Read", "tool_input": {"file_path": "AGENTS.md"}}
        # A shell read is also judged by the phase guard (require-phase.sh runs harness status).
        shell = {**read, "tool_name": "Bash", "tool_input": {"command": "cat AGENTS.md"}}
        samples = {"PreToolUse Read": [], "PreToolUse Bash (guarded)": [], "UserPromptSubmit": []}
        for index in range(5):
            samples["PreToolUse Read"].append(self.run_hook(read)[3])
            samples["PreToolUse Bash (guarded)"].append(self.run_hook(shell)[3])
            samples["UserPromptSubmit"].append(self.prompt(session=f"lat-{index}")[3])
        for name, times in samples.items():
            type(self).latency[name] = {"median": round(statistics.median(times), 3), "max": round(max(times), 3)}
            # The median, not the max: verify runs tests in parallel, and one slow call under that load is not a regression.
            self.assertLess(statistics.median(times), LATENCY_LIMIT, (name, times))


if __name__ == "__main__":
    unittest.main()
