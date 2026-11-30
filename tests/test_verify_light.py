#!/usr/bin/env python3
"""verify_light: the change set verify.sh --light reads and the harness tests it maps to."""
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "scripts"))
import verify_light  # noqa: E402

TESTS = ["harness-cli.sh", "harness-hook.sh", "jev-moments.sh", "review.sh", "reviewer-detection.sh",
         "verify-docs-scope.sh", "verify-light.sh", "with-timeout.sh"]


def git(project: Path, *args: str) -> str:
    return subprocess.run(["git", "-C", str(project), "-c", "user.name=t", "-c", "user.email=t@t", *args],
                          check=True, capture_output=True, text=True).stdout


class Matching(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name).resolve()
        (self.project / "tests").mkdir()
        for name in TESTS:
            (self.project / "tests" / name).write_text("true\n")
        (self.project / "tests/jev-moments.sh").write_text('python3 "$ROOT/tests/test_jev_moments.py"\n')

    def tearDown(self):
        self.temp.cleanup()

    def select(self, *paths):
        return verify_light.select(self.project, list(paths))

    def test_a_stem_selects_the_test_of_that_name_and_its_dashed_family(self):
        self.assertEqual(self.select("scripts/verify.sh"), ["tests/verify-docs-scope.sh", "tests/verify-light.sh"])
        self.assertEqual(self.select("scripts/harness"), ["tests/harness-cli.sh", "tests/harness-hook.sh"])
        # A stem must end at a dash: review does not select reviewer-detection.
        self.assertEqual(self.select("scripts/review.sh"), ["tests/review.sh"])
        self.assertEqual(self.select("scripts/with_timeout.py"), ["tests/with-timeout.sh"])

    def test_parent_directory_and_test_prefix_normalise_like_stems(self):
        self.assertEqual(self.select("scripts/jev_moments/helper.py"), ["tests/jev-moments.sh"])
        self.assertEqual(self.select("scripts/test_review.py"), ["tests/review.sh"])

    def test_a_changed_test_selects_itself_and_a_python_test_selects_its_runner(self):
        self.assertEqual(self.select("tests/with-timeout.sh"), ["tests/with-timeout.sh"])
        self.assertEqual(self.select("tests/test_jev_moments.py"), ["tests/jev-moments.sh"])

    def test_unrelated_changes_select_nothing(self):
        self.assertEqual(self.select("README.md", "src/app.js"), [])
        self.assertEqual(self.select(), [])

    def test_documentation_follows_verify_sh_patterns(self):
        patterns = verify_light.docs_patterns(self.project)
        self.assertTrue(verify_light.is_doc("docs/setup.md", patterns))
        self.assertFalse(verify_light.is_doc("AGENTS.md", patterns))
        self.assertFalse(verify_light.is_doc("sub/CLAUDE.md", patterns))
        self.assertFalse(verify_light.is_doc("scripts/verify.sh", patterns))
        (self.project / ".harness-docs-paths").write_text("*.txt  # notes\n")
        self.assertEqual(verify_light.docs_patterns(self.project), ["*.txt"])


class ChangeSet(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.project = Path(self.temp.name).resolve()

    def tearDown(self):
        self.temp.cleanup()

    def test_outside_git_there_is_no_change_set(self):
        self.assertIsNone(verify_light.changed(self.project))
        self.assertEqual(verify_light.main(["select", "--project", str(self.project)]), verify_light.NO_CHANGE_SET)

    def test_diff_since_the_upstream_base_plus_untracked_files(self):
        git(self.project, "init", "-q", "-b", "main")
        (self.project / "a.py").write_text("a\n")
        (self.project / "b.py").write_text("b\n")
        git(self.project, "add", "-A")
        git(self.project, "commit", "-q", "-m", "base")
        git(self.project, "switch", "-q", "-c", "work")
        git(self.project, "branch", "-q", "--set-upstream-to=main")
        (self.project / "a.py").write_text("changed\n")
        git(self.project, "commit", "-q", "-am", "committed change")
        (self.project / "b.py").write_text("uncommitted\n")
        (self.project / "new.md").write_text("untracked\n")
        self.assertEqual(verify_light.changed(self.project), ["a.py", "b.py", "new.md"])

    def test_without_a_base_git_status_is_the_change_set(self):
        git(self.project, "init", "-q")
        (self.project / "dir").mkdir()
        (self.project / "dir/x.py").write_text("x\n")
        self.assertEqual(verify_light.changed(self.project), ["dir/x.py"])


if __name__ == "__main__":
    unittest.main()
