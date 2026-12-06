#!/usr/bin/env python3
"""Install the owner's directives into the global guides every session reads.

    scripts/install-directives.py [--home DIR] [--config FILE] [--remove] [--quiet]

The owner keeps directives as Markdown files outside this repository (for example a
vault folder) and lists them in `directives.sources` of the harness config.json: each
entry is a directory (its *.md files, sorted by name, hidden ones skipped) or one .md
file. `<home>/.claude/CLAUDE.md` and `<home>/.codex/AGENTS.md` each get one marked
`harness-directives` block holding every file in that order, each under the path it
came from. The block goes after the `harness-efficiency` block, else after the
`global-harness` block, else at the end. A rerun refreshes only that block; --remove
deletes it, and so does a run with no sources or no directive files. A missing guide
is skipped. A missing or unreadable source changes nothing and exits 2.
The `directives` hook plugin runs this at every session start (scripts/hook_plugins/directives.py).
"""
from __future__ import annotations

import argparse
import fcntl
import os
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness_config  # noqa: E402

START = "<!-- harness-directives:start -->"
END = "<!-- harness-directives:end -->"
# The block follows the first of these end markers a guide holds.
ANCHORS = ("<!-- harness-efficiency:end -->", "<!-- global-harness:end -->")
GUIDES = (".claude/CLAUDE.md", ".codex/AGENTS.md")
MAX_FILE_BYTES = 32_000
MAX_TOTAL_BYTES = 64_000


class DirectiveError(Exception):
    pass


def configured_sources(config_file: Path | None) -> list[str]:
    """directives.sources from config.json; [] when the section is absent (an older file)."""
    value = harness_config.load(config_file)
    section = value.get("directives")
    if not isinstance(section, dict):
        return []
    return list(section.get("sources") or [])


def directive_files(sources: list[str]) -> list[Path]:
    """Every directive file, in source order and sorted within a directory; raises on a bad source."""
    files: list[Path] = []
    for source in sources:
        path = Path(os.path.expanduser(source))
        if path.is_dir():
            try:
                names = sorted(p for p in path.iterdir() if p.suffix == ".md" and not p.name.startswith(".") and p.is_file())
            except OSError as error:
                raise DirectiveError(f"cannot list directive directory {path}: {type(error).__name__}") from error
            files.extend(names)
        elif path.is_file():
            if path.suffix != ".md":
                raise DirectiveError(f"directive source is not a .md file or a directory: {path}")
            files.append(path)
        else:
            raise DirectiveError(f"directive source is missing: {path}")
    seen: set[Path] = set()
    unique = []
    for file in files:
        real = file.resolve()
        if real not in seen:
            seen.add(real)
            unique.append(file)
    return unique


def render(files: list[Path]) -> list[str]:
    """The block's lines, or [] when there is nothing to install."""
    sections, total = [], 0
    for file in files:
        try:
            data = file.read_bytes()
        except OSError as error:
            raise DirectiveError(f"cannot read directive {file}: {type(error).__name__}") from error
        if len(data) > MAX_FILE_BYTES:
            raise DirectiveError(f"directive exceeds {MAX_FILE_BYTES} bytes: {file}")
        total += len(data)
        if total > MAX_TOTAL_BYTES:
            raise DirectiveError(f"directives exceed {MAX_TOTAL_BYTES} bytes together")
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError as error:
            raise DirectiveError(f"directive is not UTF-8 text: {file}") from error
        if "<!-- harness-directives:" in text:
            raise DirectiveError(f"directive contains a harness-directives marker: {file}")
        body = text.replace("\r\n", "\n").strip("\n").rstrip()
        if body:
            sections.append((file, body.split("\n")))
    if not sections:
        return []
    lines = [START, "## Owner directives", "",
             "The owner keeps these in the files named below; edit them there, not here. The harness",
             "rewrites this block from those files at every session start (scripts/install-directives.py).", ""]
    for file, body in sections:
        lines += [f"Source: `{file}`", "", *body, ""]
    return lines + [END]


def place(text: str, block: list[str]) -> str:
    """text without any old block, plus the new one (if any) at its place."""
    lines = text.split("\n")
    trailing_newline = text.endswith("\n")
    if trailing_newline:
        lines.pop()
    kept: list[str] = []
    skipping = False
    for line in lines:
        if line == START:
            # The blank line written before the block goes with it.
            if kept and kept[-1] == "":
                kept.pop()
            skipping = True
        elif line == END and skipping:
            skipping = False
        elif not skipping:
            kept.append(line)
    if skipping:
        raise DirectiveError("guide has a harness-directives start marker without its end marker")
    if block:
        at = None
        for anchor in ANCHORS:
            matches = [i for i, line in enumerate(kept) if line == anchor]
            if matches:
                at = matches[-1] + 1
                break
        if at is None:
            kept += ["", *block]
        else:
            kept[at:at] = ["", *block]
    return "\n".join(kept) + ("\n" if trailing_newline or block else "")


def planned(target: Path, block: list[str]) -> tuple[Path, str, str] | None:
    """(file to write, current text, new text), or None for a missing guide."""
    if not target.exists():
        return None
    # A guide linked to a shared copy (a synced vault) is edited in place, so the link survives.
    real = target.resolve()
    text = real.read_text(encoding="utf-8")
    return real, text, place(text, block)


def write(real: Path, updated: str) -> None:
    fd, temporary = tempfile.mkstemp(prefix=f".{real.name}.directives-", dir=real.parent)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as stream:
            stream.write(updated)
        os.chmod(temporary, real.stat().st_mode & 0o7777)
        os.replace(temporary, real)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def lock_path() -> Path:
    base = os.environ.get("XDG_RUNTIME_DIR") or tempfile.gettempdir()
    return Path(base) / f"harness-directives-{os.getuid()}.lock"


def install(home: Path, sources: list[str] | None, remove: bool = False) -> tuple[list[str], list[str]]:
    """(report lines, block lines). Every source is read before any guide is written."""
    block = [] if remove or not sources else render(directive_files(sources))
    report = []
    with open(lock_path(), "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        # Both guides are read and checked before either is written.
        plans = [(home / guide, planned(home / guide, block)) for guide in GUIDES]
        for target, plan in plans:
            if plan is None:
                report.append(f"skipped: {target} (missing)")
            elif plan[1] == plan[2]:
                report.append(f"unchanged: {target}")
            else:
                write(plan[0], plan[2])
                report.append(f"{'refreshed' if block else 'removed'}: {target}")
    return report, block


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--home", type=Path, default=Path.home())
    parser.add_argument("--config", type=Path, help="config.json to read (default: the harness config)")
    parser.add_argument("--remove", action="store_true", help="delete the block")
    parser.add_argument("--quiet", action="store_true", help="print only failures")
    args = parser.parse_args(argv)
    if not args.home.is_dir():
        print(f"FAIL: home directory does not exist: {args.home}")
        return 2
    try:
        sources = [] if args.remove else configured_sources(args.config)
        report, block = install(args.home, sources, args.remove)
    except (DirectiveError, harness_config.ConfigError, OSError, UnicodeError) as error:
        print(f"FAIL: {error}; no guide was changed")
        return 2
    if not args.quiet:
        print("Sources: " + (", ".join(sources) if sources else "(none)"))
        if not block and not args.remove:
            print("No directives configured; the block is removed.")
        print("\n".join(report))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
