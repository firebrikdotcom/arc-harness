# Agent home: where the global rules and skills come from

Claude Code and Codex read their global rules from `~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md`, and their skills from `~/.claude/skills` and `~/.codex/skills`. The harness keeps those as links to one folder you choose, the agent home, plus any extra skill folders you list. The `agent_home` section of the machine's `config.json` names them, and one command makes the links:

```sh
harness agent-home status   # what would change; exits 1 when something is out of date
harness agent-home link     # create or update the links
```

To add or remove a skill folder, edit `skill_sources` and run `harness agent-home link` again.

## The settings

```json
"agent_home": {
  "path": "~/agents/home",
  "rules": {"~/.claude/CLAUDE.md": "rules/CLAUDE.md", "~/.codex/AGENTS.md": "rules/AGENTS.md"},
  "skill_sources": ["skills", "~/notes/agent-skills"],
  "skill_targets": ["~/.claude/skills", "~/.codex/skills"]
}
```

- `path`: the folder that owns the rules and skills. Relative paths in `rules` and `skill_sources` start here. The default is `~/.config/harness/agent-home`.
- `rules`: each link path and the file it points to.
- `skill_sources`: folders whose child folders holding a `SKILL.md` are skills, or a single skill folder (one that holds `SKILL.md` itself), to link only that skill. When two sources have a skill with the same name, the first one listed wins; the other is reported as `shadowed`.
- `skill_targets`: the folders the agents load skills from. Every skill gets a link in each; a target that is itself a link to another target is handled once.

## What `link` changes, and what it never touches

- It creates missing links and repoints links that lead elsewhere.
- It removes a link in a skill target only when that link is broken and pointed into the agent home or a skill source (a skill that was deleted or moved away).
- It never replaces a regular file or folder: that is reported as `conflict`, and the command exits 1 until you move it.
- A source that does not exist is reported as `missing`.
- Links it does not manage (other skills, plugin skills) are left alone.

`harness agent-home show-config` prints the config file in use and the resolved paths.
