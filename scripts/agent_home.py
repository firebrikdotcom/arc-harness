#!/usr/bin/env python3
"""Link the global agent rules and skills from the folders the harness config names.

The `agent_home` section of config.json says where they live:

  path           the folder that owns them (relative paths below start here)
  rules          link -> source file, e.g. "~/.claude/CLAUDE.md": "rules/CLAUDE.md"
  skill_sources  skill folders, or folders whose child folders holding SKILL.md are skills;
                 the first one listed wins a name
  skill_targets  folders the agents read skills from; each skill gets a link there

`status` lists what `link` would change; `link` creates and updates symlinks and removes
links that point into a source but no longer resolve. A regular file or folder is never
replaced: it is reported as a conflict.
"""
from __future__ import annotations

import argparse
import os
import sys
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness_config  # noqa: E402


@dataclass
class Row:
    state: str  # ok, create, update, stale, conflict, missing, shadowed
    link: Path
    source: Path | None


def expand(value: str, base: Path | None = None) -> Path:
    path = Path(os.path.expandvars(os.path.expanduser(value)))
    if not path.is_absolute() and base is not None:
        path = base / path
    return Path(os.path.abspath(path))


def judge(link: Path, source: Path) -> str:
    if not source.exists():
        return "missing"
    if link.is_symlink():
        current = Path(os.path.abspath(link.parent / os.readlink(link)))
        return "ok" if current == source or os.path.realpath(link) == os.path.realpath(source) else "update"
    return "conflict" if link.exists() else "create"


def plan(section: dict) -> list[Row]:
    home = expand(section["path"])
    rows = [Row(judge(link, src), link, src)
            for link, src in ((expand(k), expand(v, home)) for k, v in section["rules"].items())]
    sources = [expand(s, home) for s in section["skill_sources"]]
    skills: dict[str, Path] = {}
    for source in sources:
        if not source.is_dir():
            rows.append(Row("missing", source, source))
            continue
        # A source holding SKILL.md itself is one skill; otherwise its child folders are.
        children = [source] if (source / "SKILL.md").is_file() else sorted(source.iterdir())
        for child in children:
            if not (child / "SKILL.md").is_file():
                continue
            if child.name in skills:
                rows.append(Row("shadowed", child, skills[child.name]))
            else:
                skills[child.name] = Path(os.path.abspath(child))
    roots = [home, *sources]
    seen: set[str] = set()
    for target in section["skill_targets"]:
        folder = expand(target)
        real = os.path.realpath(folder)
        if real in seen:
            continue
        seen.add(real)
        for name, src in skills.items():
            rows.append(Row(judge(folder / name, src), folder / name, src))
        if not folder.is_dir():
            continue
        for entry in sorted(folder.iterdir()):
            if entry.name in skills or not entry.is_symlink() or entry.exists():
                continue
            pointed = Path(os.path.abspath(entry.parent / os.readlink(entry)))
            if any(pointed == r or r in pointed.parents for r in roots):
                rows.append(Row("stale", entry, None))
    return rows


def apply(rows: list[Row]) -> None:
    for row in rows:
        if row.state in ("create", "update"):
            row.link.parent.mkdir(parents=True, exist_ok=True)
            if row.link.is_symlink():
                row.link.unlink()
            row.link.symlink_to(row.source)
            row.state += "d"
        elif row.state == "stale":
            row.link.unlink()
            row.state = "removed"


def show(rows: list[Row]) -> None:
    notes = {"missing": "source not found", "conflict": "a real file or folder is here; not replaced",
             "shadowed": "same name as an earlier source; not linked", "stale": "points into a source but is broken"}
    for row in rows:
        if row.state == "ok":
            continue
        tail = f" -> {row.source}" if row.source and row.state != "missing" else ""
        note = f"  ({notes[row.state]})" if row.state in notes else ""
        print(f"{row.state:9} {row.link}{tail}{note}")
    ok = sum(r.state == "ok" for r in rows)
    print(f"{ok} of {len([r for r in rows if r.state != 'shadowed'])} links already correct.")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=("status", "link", "show-config"))
    args = parser.parse_args()
    try:
        section = harness_config.load()["agent_home"]
    except (harness_config.ConfigError, OSError, ValueError) as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 2
    if args.action == "show-config":
        print(f"config: {harness_config.path()}")
        print(f"path: {expand(section['path'])}")
        for key in ("skill_sources", "skill_targets"):
            print(f"{key}: " + ", ".join(str(expand(v, expand(section['path']))) for v in section[key]))
        return 0
    rows = plan(section)
    if args.action == "link":
        apply(rows)
    show(rows)
    pending = {"create", "update", "stale"} if args.action == "status" else set()
    return 1 if any(r.state in pending | {"conflict", "missing"} for r in rows) else 0


if __name__ == "__main__":
    raise SystemExit(main())
