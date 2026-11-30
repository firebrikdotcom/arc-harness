# Architecture

## Current State

This repository currently contains AI-agent configuration and harness files. It is an orchestration harness, not necessarily the application repository being changed. Application source code, runtime entrypoints, package manifests, and deployment configuration may live in separate target project directories.

Known repo items:

- `AGENTS.md` (the map), `CLAUDE.md` (imports it), `docs/`, `tasks/`, `scripts/`, and `schemas/`: AI development harness. Run progress lives in each run's log under `.harness-db/`.
- `.github/workflows/`: CI automation.
- `.gitignore` and `SECURITY.md`: repository hygiene and security guidance.

Known local-only items:

- `.codex/`: local Codex/GSD agent configuration and installed helper agents.
- `.agents/`: local agent runtime files when present.
- `.venv/`: local Python virtual environment.
- `.harness-db/` or `harness-db/`: local harness database for project registries, task notes, run state, indexes, and project-specific documents.

## Orchestration Model

Use two explicit roots for cross-project work:

- Harness root: this template repository. It contains portable guides, scripts, conventions, and template files.
- Project root: the target repository or directory being planned, changed, bootstrapped, verified, or reviewed.

Harness scripts accept a target project directory with `--project PATH` or `HARNESS_TARGET_ROOT=PATH`.

Project-related documents are database records, not template source. Store project registries, per-project task files, run progress, generated indexes, and project notes under `.harness-db/` or another configured local database directory that is ignored by git. Do not add those files to the template repository unless a document is intentionally generalized into reusable template guidance.

Target projects do not need to contain this harness. When a target project has its own `AGENTS.md`, `CLAUDE.md`, setup docs, or verification scripts, those project-local instructions take precedence for work inside that target root.

Unknown placeholders:

- Product/domain architecture: unknown.
- Runtime language/framework: unknown.
- Main application entrypoint: unknown.
- Persistence layer: unknown.
- External services: unknown.
- Deployment target: unknown.

Update this document as soon as source modules or runtime boundaries are introduced.

## Module Boundaries

Until application code exists, use these boundaries:

- `docs/`: project documentation and architectural decisions.
- `tasks/`: task definitions and acceptance criteria.
- `scripts/`: local automation and verification sensors.
- `schemas/`: contracts for proposed agent actions. The model writes JSON; `scripts/action.sh validate` accepts or rejects it. This slice does not permit or execute the action.
- `.github/workflows/`: CI automation.
- `.harness-db/`: ignored local database state; never required for a clean template checkout.
- `scripts/task_route.py`: accepts only bounded, enum-based task metadata. It applies hard rules before optional TypeSafe routing, supports stable percentage-based active cohorts with a shadow holdback, and writes private route records under `.harness-db/routes/`. No prompt, source file, or diff is sent to the API.
- `scripts/agent_launch.py`: selects an exact argv command profile from the route. It runs no shell interpreter and leaves existing agent launches unchanged unless the launcher is used.
- `scripts/audit_emit.py`: emits redacted route, outcome, agent-completion, and token-measurement facts to the local Arc service; telemetry failure never blocks the task.
- `services/harness-audit/`: versioned Arc event-sourced audit sink and projection. It stores compact measurements and hashed evidence. Workflow user-prompt capture is separately configurable through the dashboard and disabled by default; tool inputs and outputs remain excluded.
- `scripts/task_managers.py` with `task_managers_auth.py`, `task_managers_seed.py`, `task_managers_write.py` and `task_managers_runs.py`: task managers, Basecamp first (see [task-managers.md](task-managers.md)). Off until a person creates the per-machine `task-managers.json` under `HARNESS_CONFIG_HOME`; credentials stay in an env file and a 0600 token file outside every checkout. The entry point owns configuration, the token, HTTP limited to the provider's hosts, the response cache under `HARNESS_DB_ROOT/task-managers/`, and the GET-only reader; the other modules load on demand. Item text is untrusted: it leaves only inside a bounded, fenced packet, and `workflow_audit.py` replaces fenced regions with a digest before an audit event is stored. Writes to the provider are one explicit POST each, never repeated. Delegated runs go through `harness dispatch` in their own worktree and `tm/` branch, wait at two owner gates, open a draft pull request, and never merge. `services/harness-audit/src/tasks.rs` serves the owner-only `/tasks` pages by running this CLI with a fixed argv; it holds no task data, credentials or run state.
- `scripts/codex_budget.py`: talks only to a connected Codex App Server, mirrors its persisted goal-token counter into harness state, and interrupts the exact active turn at an explicitly chosen cap. A direct CLI-owned thread cannot be interrupted by this separate connection.
- `scripts/jev_delegation.py`: the persisted `harness jev on|off|status` switch, the `typesafe` section of `config.json` under `HARNESS_CONFIG_HOME` (default `~/.config/harness/`) outside every checkout, with `HARNESS_JEV_DELEGATION` as a per-shell override. `task_route.py`, `context_advice.py`, and the session-start route read it: off means shadow comparison, on means the route, launch profile, session route, and advise action follow Jev. It stores the exact model pin and never touches a deterministic gate.
- `scripts/context_advice.py`: accepts a curated decision context and dynamically supplied options during agent work, supports legacy choices and versioned v2 batches with baseline capture, typed validation, deterministic bypasses, outcome joins and cohort reporting, and saves a private record under `.harness-db/advice/`. It cannot execute the chosen option; with the switch on it returns Jev's choice as the `action` (cohort `delegated-1`), with it off the baseline (cohort `shadow-1`).
- `scripts/phase_checkpoint.py`: builds shadow checkpoints from enum-only git and run-state signals at the phase gates, verification, review, session start, and repeated-command hook; stores pending oracles under `.harness-db/advice-pending/` and labels them mechanically from verification exit codes and loop counts. It never changes a gate result.
- `scripts/jg.sh`: the only sanctioned path to jevgrep (`jg`), which is Jev used for source retrieval rather than for a bounded decision. It resolves the target and its private database, refuses the upload-widening flags and targets marked `.harness-no-upload`, streams `jg`'s output, and stores a compact record (question hash, timing, exit, completeness) under `retrieval/`. It never stores questions, paths, excerpts, or source, never runs from a hook or gate, and cannot authorize or verify anything.
- `scripts/harness-target.sh`: machine-local registry of harness targets under `.harness-db/targets/<id>/`. It resolves a session directory to its project root (git toplevel or the directory), registers it without touching the project, and gives every target a private database so runs, gate records, routes, and checkpoints never collide between parallel worktrees. `scripts/harness`, `scripts/verify.sh`, `scripts/review.sh`, and the hooks consult it.
- `scripts/hooks/auto-init.sh`, `scripts/hooks/session-route.sh`, and `scripts/hooks/jev-observe.sh`: session scripts the hook dispatcher's plugins run for Claude Code and Codex. Auto-init runs at SessionStart (`session_startup` plugin), registers the project, runs `scripts/init.sh --auto`, and chains the session route; the other two are observation-only (SessionStart route, third-repeat progress checkpoint). `scripts/retrieval-reminder.sh` (PreToolUse for Grep and Glob, Claude Code only) adds one context line suggesting `scripts/jg.sh` on a session's first search when the run has no retrieval record. They always exit 0. Auto-init also starts a detached `scripts/board.py check --spawn`, which maps the project's architecture board in the background when it is missing or drifted (see [architecture-board.md](architecture-board.md)).
- `scripts/board.py` and `tools/architecture-board/`: architecture boards. The script checks drift, runs the read-only mapper, validates its answer and serves `list`, `show`, `state` and `overlay` JSON to the dashboard; all state lives in `HARNESS_DB_ROOT/targets/<id>/board/`, never in the project. `board.js` and `board.css` are the renderer the dashboard embeds; `mapper-prompt.md` is the mapper's instructions.
- `scripts/init.sh`: registers the target, discovers project-owned dependency setup, previews it, and executes it only after confirmation or explicit non-interactive opt-in. `--auto` runs it once per bootstrap-input fingerprint, in the background, recording state beside the registration.
- `scripts/required-tools.sh` and `.harness-required-tools`: the one list of tools a project's verification needs. `check` (run by `scripts/init.sh` before any project command) fails on a missing tool; `packages` prints the apt packages CI installs. It uses only shell builtins and never installs anything.
- `scripts/verify.sh` and `scripts/review.sh`: non-mutating verification and review sensors. They write the records used by the build and review gates.
- `.githooks/pre-commit` and `scripts/install-commit-hook.sh`: optional local Git integration that runs `scripts/verify.sh` before commits and refuses to replace a different configured hooks path; CI remains independent.
- `scripts/with-timeout.sh`: runs one bootstrap or verification command in its own process group under a time limit (`python3`, else GNU `timeout`), stopping the whole group and exiting `124` on expiry; with no supervisor it refuses (`125`) without running anything. `scripts/init.sh` and `scripts/verify.sh` run every project command and project-code discovery probe (`make -qp`, the `node` script listing) through it.
- `scripts/install-guides.sh`: idempotently refreshes the marked harness block in a target's agent guides without changing its surrounding instructions.
- `tools/auditability-planning-wizard.html`: dependency-free browser planner for the first Arc/JEV auditability slice. It keeps draft answers in browser-local storage and exports only the answers the operator supplies; it does not route tasks or call an external service.
- `scripts/hook_dispatch.py` and `scripts/hook_plugins/`: the one hook entry point per agent event. `scripts/install-hooks.sh` registers `hook_dispatch.py --agent claude-code|codex` once per event (Claude Code 7, Codex 6), keeping unrelated hooks and backing up the user files. On every event the dispatcher reads the `hooks.*` switches from `config.json` and runs the matching plugins in `hook_plugins.ORDER`, each isolated (output captured, exceptions caught, time capped); a closed plugin that fails denies PreToolUse and UserPromptSubmit, an open one only leaves a note. `hook_plugins/base.py` defines the plugin contract (`Context`, `Result`, and the `NAME`, `SWITCH`, `EVENTS`, `AGENTS`, `TOOLS`, `SOURCES`, `POLICY`, `BUDGET`, `RUNS_AFTER_DENY` attributes). Each plugin wraps an existing script, which keeps its own `main()` for older installations.
- `scripts/hooks/require-phase.sh`: enforcement for the guard version, denylist, knowledge trust, the session's active phase (stale runs refused), build-only project writes, and tool-step accounting. The `phase_guard` plugin runs the copy in the checkout the call works in, for Claude Code's write and Bash calls and Codex's shell and `apply_patch` calls.
- `scripts/permit.py`: the denylist engine behind `scripts/permit.sh`. It parses shell commands into segments and judges the files they would write against the `path` rules; inline interpreter code and unparseable commands meet the `inline` rules.
- `scripts/task_contract.py` and `schemas/task.schema.json`: the run's bounded contract. `plan done` requires it, `build done` runs its acceptance commands through the denylist, `review done` checks non-goal paths.
- `scripts/review_findings.py` and `schemas/review-findings.schema.json`: the independent reviewer's verdict, bound to the tree hash it reviewed; `review done` requires an approval with no open blocker or major finding.
- `scripts/failure_budget.py`: post-tool check (`failure_tracking` plugin) that reports each shell outcome to `harness failure`; the same command failing the same way twice pauses the run.
- `scripts/hook_input.py`: the bounded hook stdin reader; an oversized post-tool result is reduced to its status fields instead of blocking.
- `scripts/slim_session_logs.py`: detached SessionStart/SessionEnd sweep (`session_log_cleanup` plugin) that replaces base64 images in idle Codex and Claude Code session logs with a short note.
- `scripts/tree-hash.sh`: a git tree of the project's files on disk, used to void verify and review records once project files change.
- `scripts/guard-version`: the guard's version stamp; a checkout older than the installed harness refuses work.

When application code is added, document each module with:

- Responsibility.
- Public interface.
- Dependencies allowed.
- Dependencies forbidden.
- Test strategy.

## Dependency Rules

- Follow existing project patterns first.
- Keep domain logic independent of UI, transport, and storage details where possible.
- Avoid circular dependencies.
- Keep scripts idempotent and safe to rerun.
- Keep harness scripts explicit about whether they operate on the harness root or a target project root.
- Keep task routing separate from permission and verification gates. Shadow mode preserves the default command; active routing requires observed outcomes and explicit opt-in.
- Dynamic TypeSafe advice may inform contextual judgment, but it cannot authorize work, waive required checks, or become an arbitrary command executor.
- Codex token enforcement is opt-in for App Server-owned threads through an explicit numeric cap; direct CLI launches refuse a cap they cannot enforce, and interruption requires both identifiers returned by App Server.
- Do not introduce new runtime dependencies without a clear reason and setup documentation.
- Do not require secrets for local verification or CI.

## Architectural Decision Log

Add dated decisions here as the system takes shape.

- 2026-05-24: Added an AI development harness with guides, verification scripts, progress tracking, and CI defaults. Application architecture remains unknown.
- 2026-05-25: Classified `.codex/`, `.agents/`, and `.venv/` as local-only artifacts because they can contain machine-specific paths, hooks, generated state, or installed dependencies.
- 2026-05-25: Defined the harness as a cross-project orchestrator. Project-specific documents and run state are local database content under ignored harness database directories, not tracked template files.
- 2026-09-01: Added a proposed-action schema and validator. The model proposes `run_command` or `write_file` JSON. The harness validates the shape. Permission checks and execution are not in this slice.
- 2026-09-19: Added dynamic TypeSafe advice as a separate, non-executing path. It takes a small redacted context and per-situation choices instead of a fixed global template; the existing deterministic gates remain authoritative.
- 2026-10-09: Closed the gaps against harness-engineering practice: every rule in AGENTS.md now has a gate. Runs are bound to a contract, verification must produce evidence and expires on project edits, an independent reviewer approves the exact files, two identical failures stop the run, the denylist judges write targets instead of command text, sessions resume from `harness brief`, and the always-loaded guide shrank to a map.
- 2026-09-21: Added opt-in Codex goal-token metering for App Server-owned threads. Existing active goal usage is preserved, direct CLI launches refuse unenforceable caps, and active-turn interruption uses the App Server protocol's required thread and turn identifiers.
- 2026-09-22: Added an offline auditability-planning wizard for choosing the first Arc/JEV event-sourcing slice without collecting raw prompts or making network requests.

- 2026-09-22: Broad Jev consideration uses guidance and explicit shadow checkpoints, not runtime interception. Baselines are persisted before evaluation; outcomes are local exclusive records. Task activation evidence is scoped to exact model and router/adapter fingerprint. No automatic promotion is introduced.
- 2026-09-22: Active task-entry delegation uses operator-controlled stable rollout percentages after the existing evidence gate. Holdback tasks remain shadow comparisons; no automatic percentage promotion is introduced.
- 2026-09-23: Added the Arc audit aggregate/projection and harness telemetry bridge. Full active rollout is available only through the explicit operator acknowledgement `HARNESS_TYPESAFE_OPERATOR_ACTIVATION=1`; deterministic safety gates remain authoritative, and automatic outcome labels remain `unknown` until independently reviewed.
- 2026-09-25: Made target initialisation automatic and per target. A SessionStart hook registers whatever project a session starts in and bootstraps it once per lockfile fingerprint; registration is machine-local state, never a tracked file in the project. Each registered target owns its database beneath `HARNESS_DB_ROOT`, replacing the single shared `runs/current` for cross-project work.
- 2026-09-24: Moved checkpoint generation from agent discipline to harness seams. Phase gates, verification, review, and two observation-only hooks emit shadow checkpoints from enum-only signals and label them from deterministic oracles; `jev-enable.sh` returns to shadow until the pilot batch exists. Automatic labels are mechanical rules recorded in `docs/jev-checkpoints.md`, not judgments; no activation, promotion, or gate behaviour changed.
- 2026-10-10: Made following Jev a persisted, reversible switch rather than a per-shell export. `harness jev on|off|status` writes one file outside the checkouts; the task-entry route, launcher, session-start route, and `advise` read it, so one decision covers every worktree and shell, and `off` returns everything to shadow comparison. The phase-gate checkpoints stay observations in both modes because the gates they predict are mechanical, and the deterministic gates run before any call as before. The switch counts as the operator's acknowledgement after reading the pilot report; it is not accuracy evidence, and shadow and delegated checkpoints report as separate cohorts.
- 2026-11-03: Added the `.harness-handoff` target marker. A run once reported fixes as "pushed" for hours while the user's machine still ran the old build, because its contract had no install step. A target that declares its handoff command now cannot store a contract without it as an acceptance criterion, so `build done` installs and reads back what the user tests.
- 2026-09-28: Adopted jevgrep as the harness's semantic retrieval step. Retrieval is the one Jev path that sends source to the provider, accepted by the operator for now; it is opt-in per target (`.harness-no-upload` refuses), goes only through `scripts/jg.sh`, and leaves only compact private records. The default denylist rejects the two upload-widening `jg` flags, and `plan done` checkpoints report whether retrieval was used so the pilot can compare runs. No gate, permission, or routing behaviour changed.
- 2026-09-30: Local and CI verification read one tool list, `.harness-required-tools`. `scripts/init.sh` refuses to bootstrap while a listed tool (or `git`/`sh`) is missing, and CI installs exactly the listed packages with `apt-get install --no-upgrade`, so neither side can quietly skip checks the other runs. `tests/required-tools.sh` fails when a test gates on an unlisted tool or a workflow installs anything else. Target ecosystem runtimes (Node and its package managers) stay optional and outside the list; `python3` is listed, and Node remains only its fallback for the harness's own scripts.
- 2026-09-30: Bootstrap and verification commands have time limits (`HARNESS_BOOTSTRAP_TIMEOUT`, `HARNESS_VERIFY_TIMEOUT`, 1800 s each by default). Each command runs in its own process group so a timeout stops its children too. `python3` supervises it, with GNU `timeout` as the fallback, which stays outside `.harness-required-tools`. With neither, bootstrap and verification refuse rather than run unbounded. Discovery probes that run project code are bounded too.
- 2026-09-29: Made the Jev pilot counter and cohort report machine-wide: `advise --report` and the `review done` counter sum every registered target's checkpoints (`--scope target|machine`, per-target `by_target` breakdown); cohorts still never pool across question, policy or model versions. Shadow only; no promotion or gate behaviour changed.


- 2026-10-02: Split audit collection into independently configurable Jev and Workflow categories. The Arc API gates ingestion using atomic local persisted settings shared with collectors. `scripts/audit_transport.py` queues stable-ID events in SQLite, and a service worker retries them without blocking harness gates. `scripts/workflow_audit.py` maintains exact native session/task bindings, collects selected lifecycle metadata and phase/sensor outcomes, and exposes explicit task/decision/outcome recording. Workflow rejects raw-prompt fields and does not infer final completion. `/workflow` presents source-time session timelines. This local collection layer does not change routing policy or shadow mode.

- `scripts/workflow_todos.py`: deterministic, machine-local plan state and completion criteria independent of collection switches.
- `scripts/workflow_gate.py`: the todo gate (`todo_gate` plugin on prompts and tool calls; the Jev effort and handoff checks are separate plugins); resets prompt confirmation, requires an active todo for covered execution, and permits conversational Stop without changing task state. Its Cursor adapter maps imported policy events and conversation identity and emits JSON decisions before handing normalized prompt/tool payloads to the audit collector. Explicit completion in `workflow_audit.py` still requires resolved required items and fresh passing checks. Workflow events preserve revision reasons and correlate tool/check facts to todo IDs.

- 2026-10-03: Run selection and verification records are scoped by native session identity within each target database. `scripts/run_paths.py` and its shell/Node adapter own hashed pointers and record paths; native hook adapters propagate identity independently of collection settings. Runs retain shared target history, while resumes preserve budgets and new sessions never adopt legacy paused runs. Sensor records carry run ownership, and pending checkpoint resolution does not consume another session's oracles.
- 2026-10-10: Serialized run-state changes per run pointer. Parallel tool calls of one session each run `harness step` through the phase guard and `harness failure` through the failure hook, and manual commands without a session share `runs/current`, so every state-changing `scripts/harness` command holds a lock beside the pointer it reads (`runs/sessions/<key>/.lock`, or `runs/.lock` for manual runs): a symlink naming its owner pid, cleared after a crash by the next waiter through a short guard. Different sessions never wait on each other. `phase done` runs its gates and acceptance commands before taking the lock and re-checks the run afterwards, and `review submit` locks only after the person confirms, so the guard never waits behind a long check or a prompt. The pointer, `state`, and JSON snapshots are replaced by rename, so lock-free readers (`status`, the phase guard) never see a partial file.
- 2026-10-17: Jev is asked first and no agent baseline is recorded or compared. In active mode a choice is followed only when Jev's self-reported confidence is at least `typesafe.min_confidence` (default 0.70); below it, or when Jev is unavailable, the main agent decides. Where the agent's decision already exists it is recorded rather than asked for: the execution hook runs the proposed tool call, dispatch takes the first profile the plan lists, and the launcher keeps the default command. Phase gates no longer ask Jev or create automatic labels, the workbench charts daily mean confidence instead of accuracy, and the accuracy evidence gate for single-call activation is gone. Historical labels and reports stay readable. Permissions, required checks and deterministic rules still decide first.
- 2026-10-17: One passing verify run proves its checks once. `verify.sh` records the checks that passed (`PASSED_CHECKS`); `review.sh` reuses a passing record of the same run on the same tree hash instead of running the suite again, and `build done` counts a `make` acceptance target from it when the target's dry run only repeats those checks. Any change to the files, another run, a failure, or `HARNESS_REVIEW_REVERIFY=1` runs them again. The todo gate also stopped opening a new prompt for background-task notices, which carry no words from the person, and its denials now name the exact next command.
- 2026-11-25: One hook dispatcher per agent event replaced the separately installed hook scripts. Switches are read on every event instead of rewriting the agents' settings, so they apply without a reinstall; the phase guard became a plugin and now covers Codex; the Jev checks got their own switches instead of riding on the todo gate and the failure stop; refused tool calls are audited as `tool_denied`. The protected half (denylist, `permit.py`, `require-phase.sh`, `.claude/settings.json`) ships as `patches/hook-dispatch-protection.patch` for a person to apply after installing the dispatcher.
- 2026-11-29: Added an off-by-default `jev_depth` hook plugin and `scripts/verify.sh --light`. Before `scripts/verify.sh` or `harness dispatch` runs, Jev may advise a light or full check from counts only (changed files, matching tests, last verify, workers with write access); the advice is one context line and never blocks. A light run executes only the harness tests matched to changed files and writes its own record, which no gate accepts, so `build done`, review reuse and todo checks still rest on a full run. It is the one switch that counts as off when missing, and `scripts/review.sh` is unchanged because it already reuses a passing verify.

- `scripts/harness_config.py`: shared documented runtime configuration, migration, strict validation, cross-process locking and atomic partial updates; Rust dashboard reads telemetry and uses this writer to preserve other switches.

- `scripts/role_dispatch.py`: durable worker plans, bounded scheduling, native runtime handoffs, external launch adapters, isolated editing worktrees and compact lifecycle telemetry.
- `scripts/decision_checkpoint.py`: exact-state decision cache, single-use action receipts, prompt/revision binding, deterministic bypasses and observed outcomes.
- `scripts/orchestration_common.py`: registered target state resolution shared by orchestration components.
- `services/harness-audit/src/orchestration.rs`: pure lifecycle reduction and measured performance/coverage summaries for the existing dashboard.

### Incremental audit page reports

The audit service's `reports.rs` follows immutable source `events.id` positions
and commits its derived event index, affected session/summary reports and cursor
in one SQLite transaction. UI and API handlers use these reports and indexed
event queries instead of loading all audit history. WAL permits concurrent reads;
unchanged catch-up checks do not acquire a write lock. Arc's aggregate runtime
retains a startup stream read but no longer rewrites the historical projector.
See `services/harness-audit/README.md` for restart and rebuild semantics.

- `scripts/jev_usage.py` normalizes compact provider token/cost measurements for
  both dynamic advice and task-entry routing. It snapshots a dated, model-specific
  list-price estimate only for direct TypeSafe requests lacking provider USD cost.
  `audit_emit.py` forwards measurements and pricing provenance; grouped service
  reports aggregate checkpoint/route calls and expose independent coverage for
  each token and cost measurement without adding orchestration mirrors again.
- `scripts/harness-target.sh` stops ancestor lookup at the control-plane root,
  keeping its own run and evidence database separate from registered workspaces.

- `scripts/jev_context.py` converts curated Workflow task/todo/check facts and
  locally parsed action metadata into bounded redacted routing facts. It never
  reads transcripts, source contents or tool output. The policy state keeps only
  bounded read kinds/statuses; decision records carry the context version and
  interaction origin through the existing private receipt/advice and audit paths.
  Grouped reports separate context generations without reclassifying history.

Behavioral verification is optional per project; see [the operating guide](../docs/behavior-verification.md).
