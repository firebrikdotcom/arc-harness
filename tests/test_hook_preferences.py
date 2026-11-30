"""The installer writes one dispatcher entry per event; the hook switches only steer plugins."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import harness_config as config

DISPATCH = str(ROOT / "scripts/hook_dispatch.py")
CLAUDE_EVENTS = {"SessionStart": 30, "SessionEnd": 5, "UserPromptSubmit": 20, "PreToolUse": 45,
                 "PostToolUse": 40, "PostToolUseFailure": 40, "Stop": 10}
CODEX_EVENTS = {event: timeout for event, timeout in CLAUDE_EVENTS.items() if event != "PostToolUseFailure"}
SWITCHES = [key for key in config.DEFAULTS["hooks"] if not key.startswith("_doc")]
SESSION_VARS = ("HARNESS_SESSION_ID", "CLAUDE_SESSION_ID", "CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID", "HARNESS_ROOT")
HERDR = {"type": "command", "command": "sh ~/.config/herdr/herdr-agent-state.sh"}


def environment(base: Path) -> dict:
    """Every path the installer or config writer could reach points into the temp tree."""
    env = {key: value for key, value in os.environ.items() if key not in SESSION_VARS}
    env.update({
        "HOME": str(base / "home"), "XDG_CONFIG_HOME": str(base / "xdg"),
        "HARNESS_CONFIG_HOME": str(base / "xdg/harness"), "HARNESS_HOME": str(base / "harness-home"),
        "HARNESS_DB_ROOT": str(base / "db"), "HARNESS_RUNTIME_ACTIVE": "1",
        "HARNESS_CONFIG": "", "HARNESS_AUDIT_SETTINGS": "",
    })
    return env


class HookInstallerTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.base = Path(self.temporary.name)
        self.env = environment(self.base)
        self.claude = self.base / "home/.claude/settings.json"
        self.codex = self.base / "home/.codex/hooks.json"
        self.root_file = self.base / "xdg/harness/root"

    def tearDown(self):
        self.temporary.cleanup()

    def install(self, *extra):
        return subprocess.run(
            ["sh", str(ROOT / "scripts/install-hooks.sh"), "--claude", str(self.claude), "--codex", str(self.codex),
             "--root-file", str(self.root_file), *extra],
            env=self.env, check=True, capture_output=True, text=True,
        )

    def set_switches(self, values: dict):
        subprocess.run(
            [sys.executable, str(ROOT / "scripts/harness_config.py"), "update", "--section", "hooks", "--values", json.dumps(values)],
            env=self.env, check=True, capture_output=True, text=True,
        )

    def hooks(self, path: Path) -> dict:
        return json.loads(path.read_text())["hooks"]

    def test_output_is_identical_whatever_the_switches_say(self):
        self.install()
        expected = (self.claude.read_text(), self.codex.read_text())
        for values in ({key: False for key in SWITCHES}, {"workflow_audit": True, "workflow_gate": False, "jev_effort": False}):
            with self.subTest(values=values):
                self.set_switches(values)
                self.install()
                self.assertEqual((self.claude.read_text(), self.codex.read_text()), expected)

    def test_one_dispatcher_entry_per_event_with_its_timeout(self):
        self.install()
        for path, agent, events in ((self.claude, "claude-code", CLAUDE_EVENTS), (self.codex, "codex", CODEX_EVENTS)):
            hooks = self.hooks(path)
            self.assertEqual(set(hooks), set(events), path)
            for event, timeout in events.items():
                with self.subTest(path=path.name, event=event):
                    self.assertEqual(len(hooks[event]), 1)
                    group = hooks[event][0]
                    self.assertEqual(group["hooks"], [{"type": "command", "command": f'python3 "{DISPATCH}" --agent {agent}', "timeout": timeout}])
                    if event.startswith(("PreToolUse", "PostToolUse")):
                        self.assertEqual(group["matcher"], ".*")
                    else:
                        self.assertNotIn("matcher", group)
        self.assertEqual(self.root_file.read_text().strip(), str(ROOT.resolve()))

    def test_reinstall_is_idempotent(self):
        self.install()
        first = (self.claude.read_text(), self.codex.read_text())
        self.install()
        self.assertEqual((self.claude.read_text(), self.codex.read_text()), first)

    def test_old_harness_entries_are_replaced_and_unrelated_hooks_kept(self):
        old = lambda command: {"hooks": [{"type": "command", "command": command, "timeout": 10}]}
        for path in (self.claude, self.codex):
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps({
                "permissions": {"deny": ["Bash(rm -rf:*)"]},
                "hooks": {
                    "SessionStart": [old(f'python3 "{ROOT}/scripts/session_hook.py" "{ROOT}/scripts/hooks/auto-init.sh"'), {"hooks": [HERDR]}],
                    "PreToolUse": [{"matcher": "Grep|Glob", **old(f'"{ROOT}/scripts/retrieval-reminder.sh"')},
                                   {"matcher": "Bash", **old(f'python3 "{ROOT}/scripts/observe_commands.py"')}],
                    "PostToolUse": [{"matcher": "Bash|shell|exec_command", **old("python3 /elsewhere/scripts/failure_budget.py")}],
                    "Stop": [old(f'python3 "{ROOT}/scripts/workflow_gate.py" claude-code'), {"hooks": [HERDR]}],
                    "Notification": [{"hooks": [HERDR]}],
                    "SubagentStop": [old("python3 /old/scripts/workflow_audit.py hook --agent claude-code")],
                    # An entry from a dispatcher at another path is still ours.
                    "UserPromptSubmit": [old("python3 /other/checkout/scripts/hook_dispatch.py --agent claude-code")],
                },
            }))
        self.install()
        for path, events in ((self.claude, CLAUDE_EVENTS), (self.codex, CODEX_EVENTS)):
            data = json.loads(path.read_text())
            hooks = data["hooks"]
            self.assertEqual(set(hooks), set(events) | {"Notification"}, path)
            self.assertNotIn("SubagentStop", hooks)
            for event in events:
                commands = [hook["command"] for group in hooks[event] for hook in group["hooks"]]
                self.assertEqual(sum("hook_dispatch.py" in command for command in commands), 1, (path, event))
                self.assertEqual([c for c in commands if "hook_dispatch.py" in c], [c for c in commands if "scripts/" in c and "herdr" not in c])
            for event in ("SessionStart", "Stop"):
                self.assertEqual(hooks[event][0], {"hooks": [HERDR]}, (path, event))
            self.assertEqual(hooks["Notification"], [{"hooks": [HERDR]}])
            self.assertIn("Bash(rm -rf:*)", data["permissions"]["deny"])
        claude = json.loads(self.claude.read_text())["permissions"]["deny"]
        self.assertIn("Bash(amp -ox:*)", claude)
        self.assertNotIn("amp", json.dumps(json.loads(self.codex.read_text()).get("permissions", {})))

    def test_uninstall_removes_only_harness_entries_and_root_record(self):
        self.claude.parent.mkdir(parents=True, exist_ok=True)
        self.claude.write_text(json.dumps({"hooks": {"Stop": [{"hooks": [HERDR]}]}}))
        self.install()
        self.assertTrue(self.root_file.is_file())
        self.install("--uninstall")
        self.assertEqual(self.hooks(self.claude), {"Stop": [{"hooks": [HERDR]}]})
        self.assertEqual(self.hooks(self.codex), {})
        self.assertNotIn("amp -ox", self.claude.read_text())
        self.assertFalse(self.root_file.exists())

    def test_dry_run_writes_nothing(self):
        result = self.install("--dry-run")
        self.assertIn("hook_dispatch.py", result.stdout)
        self.assertFalse(self.claude.exists() or self.codex.exists() or self.root_file.exists())


class HookSwitchTests(unittest.TestCase):
    def test_switches_default_on_including_jev_checks_and_reject_invalid_values(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "config.json"
            defaults = config.load(file=path)["hooks"]
            for key in ("jev_effort", "jev_failure", "jev_handoff", "phase_guard"):
                self.assertIs(defaults[key], True, key)
            # jev_depth is the one switch that starts off.
            self.assertIs(defaults["jev_depth"], False)
            self.assertTrue(all(value for key, value in defaults.items() if not key.startswith("_doc") and key != "jev_depth"))
            self.assertIn("next event", defaults["_doc"])
            config.update("hooks", {"jev_effort": False, "workflow_gate": False}, file=path)
            saved = config.load(file=path)["hooks"]
            self.assertFalse(saved["jev_effort"])
            self.assertFalse(saved["workflow_gate"])
            self.assertTrue(saved["jev_handoff"])
            with self.assertRaises(config.ConfigError):
                config.update("hooks", {"jev_failure": "yes"}, file=path)
            config.update("hooks", {"jev_depth": True}, file=path)
            self.assertIs(config.load(file=path)["hooks"]["jev_depth"], True)
            with self.assertRaises(config.ConfigError):
                config.update("hooks", {"jev_depth": "on"}, file=path)

    def test_config_written_before_the_jev_switches_gains_them_and_the_new_doc(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "config.json"
            config.update("hooks", {"workflow_audit": True}, file=path)
            stored = json.loads(path.read_text())
            for key in ("jev_effort", "jev_failure", "jev_handoff"):
                stored["hooks"].pop(key, None)
            stored["hooks"]["_doc"] = "Install these harness hook groups in Claude Code and Codex settings. Unrelated hooks are preserved."
            path.write_text(json.dumps(stored))
            hooks = config.load(file=path)["hooks"]
            self.assertTrue(hooks["jev_effort"] and hooks["jev_failure"] and hooks["jev_handoff"])
            self.assertEqual(hooks["_doc"], config.DEFAULTS["hooks"]["_doc"])

    def test_config_written_before_jev_depth_reads_it_as_off(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "config.json"
            config.update("hooks", {"workflow_audit": True}, file=path)
            stored = json.loads(path.read_text())
            stored["hooks"].pop("jev_depth")
            path.write_text(json.dumps(stored))
            self.assertIs(config.load(file=path)["hooks"]["jev_depth"], False)

    def test_example_config_lists_every_switch(self):
        example = json.loads((ROOT / "config.example.json").read_text())["hooks"]
        self.assertEqual({k for k in example if not k.startswith("_doc")}, set(SWITCHES))
        self.assertIn("jev_depth", SWITCHES)
        self.assertIs(example["jev_depth"], False)


if __name__ == "__main__":
    unittest.main()
