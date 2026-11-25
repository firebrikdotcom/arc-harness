"""Hook dispatcher core: selection, isolation, policies, deny short-circuit and per-event output, with fake plugins."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import types
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "scripts"))
import hook_dispatch  # noqa: E402
import hook_plugins  # noqa: E402
from hook_plugins.base import Result  # noqa: E402

CONFIG = {"hooks": {}, "workflow": {"todo_gate": "enforce"}}


def plugin(name, events, run, **attrs):
    module = types.ModuleType("hook_plugins." + name)
    module.NAME, module.EVENTS, module.run = name, set(events), run
    module.SWITCH = attrs.pop("switch", name)
    for key, value in attrs.items():
        setattr(module, key.upper(), value)
    return module


def returns(result):
    return lambda ctx: result


def raises(ctx):
    raise RuntimeError("boom")


def pre(tool="Bash", **extra):
    return {"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {"command": "ls"}, "session_id": "s1", **extra}


class DispatchTest(unittest.TestCase):
    def test_deny_wins_and_messages_join(self):
        plugins = [plugin("a", ["PreToolUse"], returns(Result(deny="HARNESS BLOCK: a"))),
                   plugin("b", ["PreToolUse"], returns(Result(deny="TODO GATE: b")), runs_after_deny=True),
                   plugin("c", ["PreToolUse"], returns(Result(context=["hint"])))]
        code, out, err = hook_dispatch.dispatch("claude-code", pre(), CONFIG, plugins)
        self.assertEqual((code, out), (2, ""))
        self.assertEqual(err, "HARNESS BLOCK: a\nTODO GATE: b")

    def test_pre_tool_context_is_json_additional_context(self):
        plugins = [plugin("a", ["PreToolUse", "UserPromptSubmit"], returns(Result(context=["one"]))),
                   plugin("b", ["PreToolUse", "UserPromptSubmit"], returns(Result(context=["two"])))]
        code, out, _ = hook_dispatch.dispatch("claude-code", pre(), CONFIG, plugins)
        self.assertEqual(code, 0)
        self.assertEqual(json.loads(out), {"hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": "one\ntwo"}})
        code, out, _ = hook_dispatch.dispatch("codex", {"hook_event_name": "UserPromptSubmit", "prompt": "hi"}, CONFIG, plugins)
        self.assertEqual((code, out), (0, "one\ntwo\n"))

    def test_no_output_is_silent(self):
        self.assertEqual(hook_dispatch.dispatch("claude-code", pre(), CONFIG, []), (0, "", ""))

    def test_closed_plugin_error_and_timeout_deny(self):
        for event in ("PreToolUse", "UserPromptSubmit"):
            payload = pre() if event == "PreToolUse" else {"hook_event_name": event, "prompt": "x"}
            code, _, err = hook_dispatch.dispatch("claude-code", payload, CONFIG, [plugin("gate", [event], raises, policy="closed")])
            self.assertEqual((code, err), (2, "HARNESS BLOCK: gate unavailable (RuntimeError)"))
            slow = plugin("slow", [event], lambda ctx: time.sleep(5), policy="closed", budget=0.2)
            started = time.monotonic()
            code, _, err = hook_dispatch.dispatch("claude-code", payload, CONFIG, [slow])
            self.assertLess(time.monotonic() - started, 2)
            self.assertEqual((code, err), (2, "HARNESS BLOCK: slow unavailable (Timeout)"))

    def test_timeout_escapes_broad_except(self):
        def stubborn(ctx):
            try:
                time.sleep(5)
            except Exception:
                return Result(context=["swallowed"])
        code, _, err = hook_dispatch.dispatch("claude-code", pre(), CONFIG, [plugin("s", ["PreToolUse"], stubborn, policy="closed", budget=0.2)])
        self.assertEqual((code, err), (2, "HARNESS BLOCK: s unavailable (Timeout)"))

    def test_callable_policy(self):
        policy = lambda ctx: "closed" if ctx.config["workflow"]["todo_gate"] == "enforce" else "open"
        gate = plugin("gate", ["PreToolUse"], raises, policy=policy)
        self.assertEqual(hook_dispatch.dispatch("claude-code", pre(), CONFIG, [gate])[0], 2)
        audit = {"hooks": {}, "workflow": {"todo_gate": "audit"}}
        self.assertEqual(hook_dispatch.dispatch("claude-code", pre(), audit, [gate]), (0, "", "HARNESS HOOK: gate skipped (RuntimeError)"))

    def test_open_plugin_error_ignored(self):
        plugins = [plugin("noisy", ["PreToolUse"], raises, policy="open"),
                   plugin("ok", ["PreToolUse"], returns(Result(context=["fine"])))]
        code, out, err = hook_dispatch.dispatch("claude-code", pre(), CONFIG, plugins)
        self.assertEqual(code, 0)
        self.assertIn("fine", out)
        self.assertEqual(err, "HARNESS HOOK: noisy skipped (RuntimeError)")

    def test_plugin_output_is_captured(self):
        def chatty(ctx):
            print("stray stdout")
            print("stray stderr", file=sys.stderr)
            os.write(1, b"raw fd write\n")
            subprocess.run(["echo", "child"])
            return Result(context=["kept"])
        code, out, err = hook_dispatch.dispatch("claude-code", pre(), CONFIG, [plugin("chatty", ["PreToolUse"], chatty)])
        self.assertEqual(json.loads(out)["hookSpecificOutput"]["additionalContext"], "kept")
        self.assertEqual(err, "")

    def test_stop_never_blocks(self):
        stop = {"hook_event_name": "Stop", "session_id": "s1"}
        plugins = [plugin("bad", ["Stop"], raises, policy="closed"),
                   plugin("denier", ["Stop"], returns(Result(deny="no", feedback="no", context=["x"])), policy="closed")]
        self.assertEqual(hook_dispatch.dispatch("codex", stop, CONFIG, plugins)[:2], (0, "{}\n"))
        # A dispatcher crash (a plugin without EVENTS) still answers {}.
        self.assertEqual(hook_dispatch.dispatch("codex", stop, CONFIG, [object()])[:2], (0, "{}\n"))
        end = {"hook_event_name": "SessionEnd"}
        self.assertEqual(hook_dispatch.dispatch("claude-code", end, CONFIG, [object()])[:2], (0, "{}\n"))

    def test_dispatcher_crash_on_pre_tool_follows_closed_plugins(self):
        broken = [plugin("gate", ["PreToolUse"], raises, policy="closed"), object()]
        self.assertEqual(hook_dispatch.dispatch("claude-code", pre(), CONFIG, broken)[0], 2)
        open_only = [plugin("hint", ["PreToolUse"], raises, policy="open"), object()]
        self.assertEqual(hook_dispatch.dispatch("claude-code", pre(), CONFIG, open_only)[0], 0)

    def test_switch_flip_between_calls(self):
        ran = []
        plugins = [plugin("guard", ["PreToolUse"], lambda ctx: ran.append("guard"), switch="phase_guard"),
                   plugin("fresh", ["PreToolUse"], lambda ctx: ran.append("fresh"), switch="not_in_config_yet")]
        config = {"hooks": {"phase_guard": True}}
        hook_dispatch.dispatch("claude-code", pre(), config, plugins)
        config["hooks"]["phase_guard"] = False
        hook_dispatch.dispatch("claude-code", pre(), config, plugins)
        self.assertEqual(ran, ["guard", "fresh", "fresh"])

    def test_config_read_each_event(self):
        ran = []
        plugins = [plugin("guard", ["PreToolUse"], lambda ctx: ran.append(1), switch="phase_guard")]
        with tempfile.TemporaryDirectory() as home, mock.patch.dict(os.environ, {"HARNESS_CONFIG_HOME": home}):
            for key in ("HARNESS_CONFIG", "HARNESS_AUDIT_SETTINGS"):
                os.environ.pop(key, None)
            hook_dispatch.dispatch("claude-code", pre(), None, plugins)
            Path(home, "config.json").write_text("{not json")
            hook_dispatch.dispatch("claude-code", pre(), None, plugins)  # unreadable: defaults, guard on
            import copy, harness_config
            stored = copy.deepcopy(harness_config.DEFAULTS)
            stored["hooks"]["phase_guard"] = False
            Path(home, "config.json").write_text(json.dumps(stored))
            hook_dispatch.dispatch("claude-code", pre(), None, plugins)
        self.assertEqual(ran, [1, 1])

    def test_selection_by_agent_tool_and_source(self):
        ran = []
        plugins = [plugin("claude_only", ["PreToolUse"], lambda ctx: ran.append("agent"), agents={"claude-code"}),
                   plugin("search", ["PreToolUse"], lambda ctx: ran.append("tool"), tools="Grep|Glob"),
                   plugin("startup", ["SessionStart"], lambda ctx: ran.append("source"), sources={"startup", "resume"})]
        hook_dispatch.dispatch("codex", pre("Grep"), CONFIG, plugins)
        hook_dispatch.dispatch("claude-code", pre("Bash"), CONFIG, plugins)
        hook_dispatch.dispatch("claude-code", {"hook_event_name": "SessionStart", "source": "compact"}, CONFIG, plugins)
        hook_dispatch.dispatch("claude-code", {"hook_event_name": "SessionStart", "source": "resume"}, CONFIG, plugins)
        self.assertEqual(ran, ["tool", "agent", "source"])

    def test_runs_after_deny_sees_denied(self):
        seen = []
        plugins = [plugin("guard", ["PreToolUse"], returns(Result(deny="HARNESS BLOCK: no"))),
                   plugin("skipped", ["PreToolUse"], lambda ctx: seen.append("skipped")),
                   plugin("audit", ["PreToolUse"], lambda ctx: seen.append((ctx.denied, list(ctx.deny_reasons))), runs_after_deny=True)]
        self.assertEqual(hook_dispatch.dispatch("claude-code", pre(), CONFIG, plugins)[0], 2)
        self.assertEqual(seen, [(True, ["HARNESS BLOCK: no"])])

    def test_shared_state_between_plugins(self):
        def first(ctx):
            ctx.shared["signature"] = "sig"
        plugins = [plugin("a", ["PostToolUse"], first),
                   plugin("b", ["PostToolUse"], lambda ctx: Result(feedback="next: " + ctx.shared["signature"]))]
        self.assertEqual(hook_dispatch.dispatch("claude-code", {"hook_event_name": "PostToolUse", "tool_name": "Bash"}, CONFIG, plugins),
                         (2, "", "next: sig"))

    def test_post_tool_feedback_exits_2_in_order(self):
        plugins = [plugin("failure_tracking", ["PostToolUse", "PostToolUseFailure"], returns(Result(feedback="PAUSED"))),
                   plugin("jev_failure", ["PostToolUse", "PostToolUseFailure"], returns(Result(feedback="Jev next step: retry")))]
        payload = {"hook_event_name": "PostToolUseFailure", "tool_name": "Bash"}
        self.assertEqual(hook_dispatch.dispatch("claude-code", payload, CONFIG, plugins), (2, "", "PAUSED\nJev next step: retry"))
        quiet = [plugin("ok", ["PostToolUse"], returns(None))]
        self.assertEqual(hook_dispatch.dispatch("claude-code", {"hook_event_name": "PostToolUse"}, CONFIG, quiet), (0, "", ""))

    def test_session_start_prints_plain_lines(self):
        plugins = [plugin("banner", ["SessionStart"], returns(Result(context=["Workflow audit on", "brief"])))]
        self.assertEqual(hook_dispatch.dispatch("codex", {"hook_event_name": "SessionStart", "source": "startup"}, CONFIG, plugins),
                         (0, "Workflow audit on\nbrief\n", ""))

    def test_missing_module_skipped_broken_module_fails_under_policy(self):
        with tempfile.TemporaryDirectory() as extra:
            Path(extra, "fake_broken.py").write_text("import module_that_does_not_exist_xyz\n")
            Path(extra, "fake_ok.py").write_text(
                "from hook_plugins.base import Result\nNAME='fake_ok'\nSWITCH=None\nEVENTS={'PreToolUse'}\n"
                "def run(ctx):\n    return Result(context=['loaded'])\n")
            with mock.patch.object(hook_plugins, "__path__", list(hook_plugins.__path__) + [extra]), \
                    mock.patch.object(hook_plugins, "ORDER", ["not_installed_yet", "fake_ok", "fake_broken"]), \
                    mock.patch.dict(hook_plugins.IMPORT_FAILURE, {"fake_broken": ("fake_broken", {"PreToolUse"}, "closed")}):
                loaded = hook_dispatch.load_plugins()
                self.assertEqual([hook_dispatch.name_of(p) for p in loaded], ["fake_ok", "fake_broken"])
                code, _, err = hook_dispatch.dispatch("claude-code", pre(), CONFIG)
                self.assertEqual((code, err), (2, "HARNESS BLOCK: fake_broken unavailable (ModuleNotFoundError)"))
                hook_plugins.IMPORT_FAILURE.pop("fake_broken")
                code, out, err = hook_dispatch.dispatch("claude-code", pre(), CONFIG)
                self.assertEqual(code, 0)
                self.assertIn("loaded", out)
                self.assertEqual(err, "HARNESS HOOK: fake_broken skipped (ModuleNotFoundError)")
            for name in ("fake_ok", "fake_broken"):
                sys.modules.pop("hook_plugins." + name, None)

    def test_env_file_written_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            env_file = Path(tmp, "env")
            env_file.write_text("export OTHER=1\n")
            start = {"hook_event_name": "SessionStart", "source": "startup", "session_id": "abc 1"}
            with mock.patch.dict(os.environ, {"CLAUDE_ENV_FILE": str(env_file)}):
                hook_dispatch.dispatch("claude-code", start, CONFIG, [])
                hook_dispatch.dispatch("claude-code", start, CONFIG, [])
                hook_dispatch.dispatch("claude-code", {"hook_event_name": "PreToolUse", "session_id": "other"}, CONFIG, [])
            self.assertEqual(env_file.read_text(), "export OTHER=1\n\nexport HARNESS_SESSION_ID='abc 1'\n")

    def test_main_answers_stop_on_bad_input(self):
        script = str(ROOT / "scripts" / "hook_dispatch.py")
        done = subprocess.run([sys.executable, script, "--agent", "codex"], input='{"hook_event_name": "Stop", oops',
                              capture_output=True, text=True, timeout=30)
        self.assertEqual((done.returncode, done.stdout), (0, "{}\n"))


if __name__ == "__main__":
    unittest.main()
