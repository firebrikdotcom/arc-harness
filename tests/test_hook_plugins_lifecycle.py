#!/usr/bin/env python3
"""Tool lifecycle plugins run through hook_dispatch.dispatch: failure tracking, Jev next step,
command observer, session startup, session log and worktree cleanup. No provider calls; all
harness state lives in a temporary database, never in the session's own run."""
import json
import os
import re
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / 'scripts'))
import failure_budget
import hook_dispatch
import hook_plugins
from hook_plugins import (command_observer, failure_tracking, jev_failure, session_log_cleanup,
                          session_startup, worktree_cleanup as worktree_plugin)
import observe_commands
import session_hook
import slim_session_logs
import worktree_cleanup

SWITCHES = ('failure_tracking', 'jev_failure', 'command_observer', 'session_startup',
            'session_log_cleanup', 'worktree_cleanup')
PLUGINS = [command_observer, session_startup, session_log_cleanup, worktree_plugin, failure_tracking, jev_failure]
# Variables that would bind a harness command to the session running these tests.
SESSION_VARS = ('HARNESS_SESSION_ID', 'CODEX_THREAD_ID', 'CLAUDE_SESSION_ID', 'CLAUDE_CODE_SESSION_ID',
                'CLAUDE_ENV_FILE', 'HARNESS_ROOT', 'HARNESS_BUDGET_REPEAT_FAILURES')


def config(**switches):
    hooks = {name: False for name in SWITCHES}
    hooks.update(switches)
    return {'hooks': hooks}


def isolated_env(root: Path) -> dict:
    env = {key: value for key, value in os.environ.items() if key not in SESSION_VARS}
    # HARNESS_RUNTIME_ACTIVE keeps scripts/harness from re-executing through the managed
    # runtime, which would point it back at the machine database.
    env.update(HARNESS_DB_ROOT=str(root / 'db'), HARNESS_JEV_CHECKPOINTS='0', HARNESS_BOARD='0',
               HARNESS_RUNTIME_ACTIVE='1',
               HARNESS_WORKFLOW_STATE=str(root / 'workflow.sqlite'))
    return env


class Lifecycle(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.root = Path(self.temp.name).resolve()
        self.project = self.root / 'project'
        self.project.mkdir()
        self.env = patch.dict(os.environ, isolated_env(self.root), clear=True)
        self.env.start()

    def tearDown(self):
        self.env.stop()
        self.temp.cleanup()

    def harness(self, *args):
        return subprocess.run([str(ROOT / 'scripts/harness'), *args], cwd=self.project, capture_output=True,
                              text=True, env=dict(os.environ))

    def failure(self, error='FAIL test_parse at line 12 (/tmp/tmp.ab12CD/x.py)'):
        return {'hook_event_name': 'PostToolUseFailure', 'tool_name': 'Bash', 'tool_input': {'command': 'make test'},
                'error': error, 'cwd': str(self.project)}

    def status(self):
        return self.harness('status').stdout

    def test_two_identical_failures_pause_the_run_with_feedback(self):
        self.assertEqual(self.harness('plan', 'start').returncode, 0)
        settings = config(failure_tracking=True)
        self.assertEqual(hook_dispatch.dispatch('claude-code', self.failure(), settings, PLUGINS), (0, '', ''))
        code, out, err = hook_dispatch.dispatch('claude-code', self.failure('FAIL test_parse at line 12 (/tmp/tmp.zz99QQ/x.py)'),
                                                settings, PLUGINS)
        self.assertEqual((code, out), (2, ''))
        self.assertIn('same failure happened 2 times', err)
        self.assertIn('(paused)', self.status())

    def test_codex_exit_code_failures_count_and_success_clears(self):
        self.assertEqual(self.harness('plan', 'start').returncode, 0)
        settings = config(failure_tracking=True)
        payload = {'hook_event_name': 'PostToolUse', 'tool_name': 'exec_command', 'tool_input': {'cmd': 'cargo build'},
                   'tool_response': {'exit_code': 101, 'stderr': 'error[E0308]'}, 'cwd': str(self.project)}
        ok = dict(payload, tool_response={'exit_code': 0})
        for item in (payload, ok, payload):
            self.assertEqual(hook_dispatch.dispatch('codex', item, settings, PLUGINS)[0], 0)
        self.assertEqual(hook_dispatch.dispatch('codex', payload, settings, PLUGINS)[0], 2)

    def test_jev_next_step_works_with_failure_tracking_off(self):
        calls = []

        def advise(payload, project, signature, tracked=True):
            calls.append((signature, tracked))
            return 'fix'
        with patch.object(failure_budget, 'advise_next_step', side_effect=advise), \
             patch.object(failure_budget.subprocess, 'run', side_effect=AssertionError('no failure record')):
            code, out, err = hook_dispatch.dispatch('claude-code', self.failure(), config(jev_failure=True), PLUGINS)
        self.assertEqual((code, out, err), (2, '', 'Jev next step: fix. ' + failure_budget.NEXT_STEPS['fix']))
        expected = failure_budget.inspect(self.failure()).signature
        self.assertEqual(calls, [(expected, False)])

    def test_pause_notice_comes_first_and_a_pause_asks_no_jev(self):
        names = hook_plugins.ORDER
        self.assertLess(names.index('failure_tracking'), names.index('jev_failure'))
        self.assertEqual(self.harness('plan', 'start').returncode, 0)
        calls = []

        def advise(payload, project, signature, tracked=True):
            calls.append(tracked)
            return 'retry'
        settings = config(failure_tracking=True, jev_failure=True)
        with patch.object(failure_budget, 'advise_next_step', side_effect=advise):
            first = hook_dispatch.dispatch('claude-code', self.failure(), settings, PLUGINS)
            second = hook_dispatch.dispatch('claude-code', self.failure(), settings, PLUGINS)
        self.assertEqual(first, (2, '', 'Jev next step: retry. ' + failure_budget.NEXT_STEPS['retry']))
        self.assertEqual(second[0], 2)
        self.assertIn('same failure happened 2 times', second[2])
        self.assertNotIn('Jev next step', second[2])
        self.assertEqual(calls, [True])

    def test_switches_off_run_nothing(self):
        boom = AssertionError('a switched-off plugin ran')
        with patch.object(failure_budget, 'inspect', side_effect=boom), \
             patch.object(observe_commands, 'observe', side_effect=boom), \
             patch.object(session_hook, 'startup_lines', side_effect=boom), \
             patch.object(slim_session_logs, 'spawn', side_effect=boom), \
             patch.object(worktree_cleanup, 'handle', side_effect=boom):
            bash = {'tool_name': 'Bash', 'tool_input': {'command': 'git merge x'}, 'cwd': str(self.project)}
            for payload, expected in (({'hook_event_name': 'SessionStart', 'source': 'startup', 'cwd': str(self.project)}, (0, '', '')),
                                      ({'hook_event_name': 'SessionEnd'}, (0, '{}\n', '')),
                                      (dict(bash, hook_event_name='PreToolUse'), (0, '', '')),
                                      (dict(bash, hook_event_name='PostToolUse'), (0, '', '')),
                                      (self.failure(), (0, '', ''))):
                self.assertEqual(hook_dispatch.dispatch('claude-code', payload, config(), PLUGINS), expected, payload)

    def test_command_observer_sees_shell_calls_only(self):
        seen = []
        with patch.object(observe_commands, 'observe', side_effect=lambda payload, timeout=None: seen.append(payload['tool_name'])):
            for tool in ('Bash', 'exec_command', 'Read'):
                payload = {'hook_event_name': 'PreToolUse', 'tool_name': tool, 'tool_input': {'command': 'ls'}}
                self.assertEqual(hook_dispatch.dispatch('codex', payload, config(command_observer=True), PLUGINS), (0, '', ''))
        self.assertEqual(seen, ['Bash', 'exec_command'])

    def test_cleanups_spawn_detached_on_their_events(self):
        spawned, cleaned = [], []
        with patch.object(slim_session_logs, 'spawn', side_effect=lambda: spawned.append(1)), \
             patch.object(worktree_cleanup, 'spawn', side_effect=cleaned.append):
            settings = config(session_log_cleanup=True, worktree_cleanup=True)
            start = {'hook_event_name': 'SessionStart', 'source': 'compact', 'cwd': str(self.project)}
            self.assertEqual(hook_dispatch.dispatch('claude-code', start, settings, PLUGINS), (0, '', ''))
            self.assertEqual(hook_dispatch.dispatch('claude-code', {'hook_event_name': 'SessionEnd'}, settings, PLUGINS),
                             (0, '{}\n', ''))
            post = {'hook_event_name': 'PostToolUse', 'tool_name': 'Bash', 'cwd': str(self.project)}
            for command in ('git merge feature', 'ls'):
                hook_dispatch.dispatch('claude-code', dict(post, tool_input={'command': command}), settings, PLUGINS)
        self.assertEqual(len(spawned), 2)
        self.assertEqual(cleaned, [str(self.project), str(self.project)])

    def test_session_startup_matches_the_legacy_hook(self):
        def legacy(project):
            payload = json.dumps({'hook_event_name': 'SessionStart', 'source': 'startup', 'cwd': str(project)})
            return subprocess.run([sys.executable, str(ROOT / 'scripts/session_hook.py'), str(ROOT / 'scripts/hooks/auto-init.sh')],
                                  input=payload, capture_output=True, text=True, env=dict(os.environ), cwd=project).stdout

        old_project = self.root / 'old' / 'project'
        new_project = self.root / 'new' / 'project'
        for project in (old_project, new_project):
            project.mkdir(parents=True)
        with patch.dict(os.environ, HARNESS_DB_ROOT=str(self.root / 'old' / 'db')):
            expected = legacy(old_project)
        with patch.dict(os.environ, HARNESS_DB_ROOT=str(self.root / 'new' / 'db')):
            payload = {'hook_event_name': 'SessionStart', 'source': 'startup', 'cwd': str(new_project)}
            code, out, err = hook_dispatch.dispatch('claude-code', payload, config(session_startup=True), PLUGINS)
            skipped = hook_dispatch.dispatch('claude-code', dict(payload, source='compact'), config(session_startup=True), PLUGINS)

        def normal(text):
            text = text.replace(str(self.root / 'old'), 'R').replace(str(self.root / 'new'), 'R')
            text = re.sub(r'project-[0-9a-f]{6,}', 'project-H', text)
            return [re.sub(r'pid \d+', 'pid N', line) for line in text.splitlines()]
        self.maxDiff = None
        self.assertEqual((code, err), (0, ''))
        self.assertTrue(expected.strip(), 'the legacy hook printed nothing to compare')
        self.assertEqual(normal(out), normal(expected))
        self.assertEqual(skipped, (0, '', ''))


if __name__ == '__main__':
    unittest.main()
