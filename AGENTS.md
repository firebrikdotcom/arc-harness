# Agent Operating Guide

This repository is a harness: the environment that makes an AI agent's work bounded, checked, and resumable. This file is the map. Read it, then open only the files a task needs.

## Map

| Path | What it holds |
| --- | --- |
| `scripts/harness` | The CLI: phases, contract, budgets, pauses, brief, retention. `scripts/harness --help` lists every command. |
| `scripts/verify.sh`, `scripts/review.sh` | The sensors: checks with evidence, and the independent review packet. |
| `.githooks/pre-commit`, `scripts/install-commit-hook.sh` | Optional local commit gate: installs a pre-commit hook that runs the deterministic verification suite; no CI configuration. |
| `scripts/hook_dispatch.py`, `scripts/hook_plugins/` | The one hook entry per agent event (`scripts/install-hooks.sh` installs it): runs the plugins whose `hooks.*` switch is on, read on every event; plugin table in docs/setup.md, "Hook dispatcher". |
| `scripts/hooks/require-phase.sh`, `scripts/permit.py` | The guard: phase rules and the denylist, judged on the files a command would write; run by the `phase_guard` plugin for Claude Code and Codex. |
| `patches/hook-dispatch-protection.patch` | Guard-file changes for the dispatcher, applied by a person after installing it. |
| `scripts/failure_budget.py`, `scripts/workflow_gate.py` | The repeated-failure stop and the todo gate (the `failure_tracking` and `todo_gate` plugins). |
| `scripts/hook_input.py`, `scripts/slim_session_logs.py` | Bounded hook payloads; images removed from idle session logs. |
| `schemas/` | Task contract, review findings, action proposals, the default denylist. |
| `tasks/task.example.json` | A filled-in task contract to copy. |
| `docs/setup.md` | Every command and environment variable in detail. |
| `docs/architecture.md`, `docs/conventions.md` | How the pieces fit; coding conventions. |
| `services/harness-signals/`, `scripts/signals-service.sh` | Optional error heat: pulls each tracked project's errors (per-machine `signals.json`) onto its architecture board; docs/observability-heatmap.md. |
| `docs/issue-agents.md` | Read-only error investigations from architecture board cards, with takeover, live diff viewer, and dashboard diagnoses. |
| `scripts/task_managers.py`, `docs/task-managers.md` | Optional task managers (Basecamp first): `harness tasks`, per-machine `task-managers.json`, fenced untrusted item text, delegated runs that end in a draft pull request. |
| `services/harness-audit/src/task_managers/`, `services/harness-audit/src/tasks/` | Task Managers state and pages in the audit service: list associations, open-item presets, and attachable agents (`harness tasks agent\|attach`) as event-sourced aggregates; docs/task-managers.md. |
| `scripts/agent_home.py`, `docs/agent-home.md` | `harness agent-home status\|link`: links the global agent rules and skills from the folders the `agent_home` config section names. |
| `docs/jev-checkpoints.md` | Optional Jev (TypeSafe) advice, and the `harness jev` switch that decides whether it is followed. |
| `tests/` | One script per behaviour; `scripts/verify.sh` runs them all. |

The harness root and the target project may differ. Run the scripts with `--project PATH` for another project; its runs, records, and map live in the ignored `.harness-db/`, never in the project.

## Rules and the gates that enforce them

Each rule is written here so you know the goal, and enforced by a gate so it holds under load.

| Rule | Gate |
| --- | --- |
| Work inside a phase; edit only in build. | The guard blocks Write, Edit, and shell writes outside build (plan and review may write `progress.md`, `tasks/`, `task.json`, `review-findings.json`). |
| Every run has a bounded contract: deliverables, non-goals, acceptance commands. | `plan done` needs `harness contract set` (or a recorded `contract waive`). |
| Done means evidence, not a claim. | `build done` needs a passing `scripts/verify.sh` on the current files (a run with no checks fails) and every acceptance command to pass. |
| The author does not approve their own work. | `review done` needs an independent reviewer's approving findings for the current files, and no non-goal path touched. After showing the findings, ask the user in chat to reply `approved` (or `approve review RUN_ID`); then the agent submits with that run-bound approval. |
| Evidence is about this project. | Gates accept verify and review records only for the run's own project, and the guard refuses calls in a project other than the run's. |
| Stop when the same failure repeats. | Two identical failures in a row pause the run; resuming needs the user and a new approach. |
| Stay inside budgets. | Steps, loops, and continues are counted; a pause waits for the user. `abort` is the user's. |
| Do not touch the guard, its state, secrets, or git internals. | The denylist refuses writes to them (including all of `.harness-db/`), however the command reaches them; reading them is fine. |
| Resume from durable state, not memory. | Session start prints `harness brief`; runs left idle for a day expire. |

If a gate blocks you, read its message: it says what to do next. Do not work around a gate; if it is wrong, say so. The gates stop mistakes and shortcuts; they are not a sandbox (docs/setup.md, "What the guard can and cannot stop").

When the target root has `.harness-handoff`, run its command after every code change and quote its read-back line (installed version and commit) in your reply, with the steps to test; "skip checks" never skips it. A reply that says fixed or ready without that line is not a handoff.

## No-hook launchers

`bin/claude-nohooks` starts Claude Code with `disableAllHooks`, and `bin/codex-nohooks` starts Codex with the `hooks` feature disabled; both pass any other arguments through. When you install or update this harness on a machine, symlink both into `~/.local/bin` so they track this checkout:

```sh
mkdir -p ~/.local/bin
ln -sf "$PWD/bin/claude-nohooks" ~/.local/bin/claude-nohooks
ln -sf "$PWD/bin/codex-nohooks" ~/.local/bin/codex-nohooks
```

## Working style

- Execute permitted harness commands and project commands yourself through the available shell tools; never ask the user to paste a command into another terminal just because a run is missing or a process needs to stay alive. Use a persistent tool session for long-running test services. Keep protected global settings human-controlled, but run a task-owned test wrapper yourself when it scopes a scratch setting to its child process. If a gate blocks a command, report the exact block and use its supported invocation.
- For review submission, show the independent findings and ask for the chat reply `approved` (or `approve review RUN_ID`); only after that reply, run `review submit FILE --chat-approved RUN_ID` yourself. Terminal confirmation remains available for direct human submissions.
- Follow existing patterns; keep the change to the contract's scope.
- Keep a framework's or tool's default behaviour. Any departure (a wrapper, an extra guard, another login or role, different setup) is the user's decision: state the default, the change and why, and ask before building it.
- A brief to a subagent holds only what the user asked for; mark anything you add as a proposal for the user. A review finding whose fix would leave a default or widen the scope goes to the user, not straight into a fix.
- Preserve user changes and unrelated files.
- Report exactly what ran and its result; say what was skipped.

<!-- harness-cli:start -->
## Harness

Work runs in phases, and a guard enforces each rule below. Edits are allowed only in build.

```sh
scripts/harness plan start                  # read; write the task contract (tasks/task.example.json)
scripts/harness contract set task.json      # or: scripts/harness contract waive "<why there is nothing to accept>"
scripts/harness plan done                   # needs the contract
scripts/harness build start                 # make the change
scripts/verify.sh --project .              # evidence: fails when no check ran
scripts/harness build done                  # needs that verify on the current files and every acceptance command
scripts/harness review start
scripts/review.sh --project .              # writes a packet for an independent reviewer (fresh context)
scripts/harness review submit findings.json # request receipt, then retry after chat approval
scripts/harness review done                 # needs an approval of the current files; no non-goal path touched
```

- Session start prints `scripts/harness brief`: this session's run (or the latest), its contract, any pause, recent steps, and the project map. Record steps with `scripts/harness step --note "..."`.
- Run permitted commands yourself; use a persistent shell for test services, and do not ask the user to run commands in another terminal.
- Show the independent findings and ask for an `approved` chat reply, then run the submit command; if the person's latest message already approved, the first submit succeeds, otherwise retry it after their reply. Never ask them to run a terminal command for approval.
- A pause (budget, or the same failure twice) waits for the user. Resume only on their instruction: `scripts/harness continue "<new approach>"`. Abort is theirs.
- Jev: see docs/jev-checkpoints.md; ask first, and follow its recommendation when enabled and above threshold. Otherwise decide. The harness also asks Jev at each prompt, plan, failure and review; follow a `Jev ...` line within the rules. Ask at other real choices yourself, not per tool call.
- Role orchestration and judgment checkpoints: docs/orchestration.md. Read it when `dispatch.enabled` or `typesafe.enforce_decisions` is enabled in the shared `config.json`; use the native bridge for supported models and the external launcher otherwise.
- When dispatch and Amp are enabled, route worker agents through `harness dispatch`; see docs/orchestration.md.
<!-- harness-cli:end -->

<!-- shared-rule:lavish-sequential-review:start -->
# Lavish Review: One Viewport, One Approval

- Apply this approach to every Lavish session from now on unless the user explicitly changes it.
- Present only one small review part at a time. All content and decision controls for that part must fit within the actual available viewport, accounting for Lavish chrome and feedback panels, without vertical or horizontal scrolling or nested scroll areas.
- Split oversized material into smaller review parts. Do not hide overflow, clip content, or shrink text to unreadable sizes to simulate fitting. Check viewport fit before presenting each part and after layout or viewport changes.
- Wait for the user's explicit approval of the current part before presenting or unlocking the next part. Silence, elapsed time, feedback, requested edits, or navigation are not approval. Revise the current part and obtain approval when changes are requested.
- Record which part and revision was approved, preserve decisions, and keep later parts gated across reloads and agent handoffs. Approval of a plan part authorizes only that review progression, not implementation or deployment.
<!-- shared-rule:lavish-sequential-review:end -->

Behavioral verification is optional per project; see [the operating guide](docs/behavior-verification.md).
