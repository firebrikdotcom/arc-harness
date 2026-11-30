#!/usr/bin/env python3
"""The change set and matching harness tests for scripts/verify.sh --light.

changed() lists what verify.sh's scope detection lists (the diff since the merge
base with the upstream, plus untracked files), falling back to git status; None
when neither works, and verify.sh then runs a full verification instead.
select() maps changed paths to tests/*.sh by name: a test whose name equals a
changed file's stem or its parent directory, or starts with it and a dash; a
changed test itself; and the tests/*.sh that run a changed tests/test_*.py.

  verify_light.py select --project PATH   # one test per line; exit 3 without a change set
"""
from __future__ import annotations

import argparse
from fnmatch import fnmatchcase
from pathlib import Path, PurePosixPath
import subprocess
import sys

# verify.sh's DEFAULT_DOCS_PATHS; a project's .harness-docs-paths replaces them.
DEFAULT_DOCS_PATHS = ["*.md", "*.mdx", "*.markdown", "!AGENTS.md", "!*/AGENTS.md", "!CLAUDE.md", "!*/CLAUDE.md",
                      "!SKILL.md", "!*/SKILL.md"]
NO_CHANGE_SET = 3


def git(project: Path, *args: str) -> str | None:
    try:
        done = subprocess.run(["git", "-C", str(project), *args], capture_output=True, text=True, timeout=5, check=False)
    except (OSError, subprocess.SubprocessError):
        return None
    return done.stdout if done.returncode == 0 else None


def changed(project: Path) -> list[str] | None:
    """Changed paths relative to project, or None when git cannot say."""
    if git(project, "rev-parse", "--is-inside-work-tree") is None:
        return None
    base_ref = (git(project, "rev-parse", "--verify", "-q", "@{upstream}")
                or git(project, "rev-parse", "--verify", "-q", "refs/remotes/origin/HEAD") or "").strip()
    merge_base = (git(project, "merge-base", "HEAD", base_ref) or "").strip() if base_ref else ""
    if merge_base:
        diff = git(project, "diff", "--name-only", "--no-renames", merge_base, "--")
        untracked = git(project, "ls-files", "--others", "--exclude-standard")
        if diff is not None and untracked is not None:
            return sorted({line for line in (diff + untracked).splitlines() if line})
    status = git(project, "status", "--porcelain", "--untracked-files=all")
    if status is None:
        return None
    paths = set()
    for line in status.splitlines():
        for path in line[3:].split(" -> "):
            path = path.strip().strip('"')
            if path:
                paths.add(path)
    return sorted(paths)


def docs_patterns(project: Path) -> list[str]:
    try:
        lines = (project / ".harness-docs-paths").read_text(encoding="utf-8").splitlines()
    except OSError:
        return DEFAULT_DOCS_PATHS
    return [line.split("#", 1)[0].strip() for line in lines if line.split("#", 1)[0].strip()]


def is_doc(path: str, patterns: list[str]) -> bool:
    """verify.sh's is_doc_path: any include matches and no `!` exclude does."""
    matched = False
    for pattern in patterns:
        if pattern.startswith("!"):
            if fnmatchcase(path, pattern[1:]):
                return False
        elif fnmatchcase(path, pattern):
            matched = True
    return matched


def stem(name: str) -> str:
    value = PurePosixPath(name).stem.replace("_", "-")
    return value[len("test-"):] if value.startswith("test-") else value


def stems(path: str) -> set[str]:
    pure = PurePosixPath(path)
    found = {stem(pure.name)}
    if pure.parent.name:
        found.add(stem(pure.parent.name))
    return {value for value in found if value}


def harness_tests(project: Path) -> list[str]:
    return sorted("tests/" + path.name for path in (project / "tests").glob("*.sh") if path.is_file())


def select(project: Path, paths: list[str]) -> list[str]:
    """The tests/*.sh files that match the changed paths, in file order."""
    tests = harness_tests(project)
    wanted = set()
    for path in paths:
        if path in tests:
            wanted.add(path)
        pure = PurePosixPath(path)
        if pure.parent.as_posix() == "tests" and pure.name.startswith("test_") and pure.suffix == ".py":
            for test in tests:
                try:
                    if pure.name in (project / test).read_text(encoding="utf-8", errors="replace"):
                        wanted.add(test)
                except OSError:
                    continue
        for value in stems(path):
            wanted.update(test for test in tests
                          if PurePosixPath(test).stem == value or PurePosixPath(test).stem.startswith(value + "-"))
    return [test for test in tests if test in wanted]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=("select",))
    parser.add_argument("--project", type=Path, required=True)
    args = parser.parse_args(argv)
    project = args.project.resolve()
    paths = changed(project)
    if paths is None:
        return NO_CHANGE_SET
    for test in select(project, paths):
        print(test)
    return 0


if __name__ == "__main__":
    sys.exit(main())
