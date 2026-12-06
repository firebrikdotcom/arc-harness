# Setup

## Prerequisites

Required for every project:

- POSIX-compatible shell (`sh`).
- `git`.

Required for verifying this harness, listed in `.harness-required-tools` (see [Required tools](#required-tools)):

- `make`, `python3` (which also supervises the time limits), and `shellcheck`, in addition to `git` and `sh`.

Optional for other target projects unless their own `.harness-required-tools` lists them, depending on project files:

- `make` when a `Makefile` exists.
- Node.js and one of `npm`, `pnpm`, or `yarn` when `package.json` exists; with a lockfile, the manager that owns it (`bun` for `bun.lock`).
- `composer` and PHP when `composer.json` exists.
- Go when `go.mod` exists.
- Rust and Cargo when `Cargo.toml` exists.
- `shellcheck` for stronger Bash/shell linting.
- `python3` or GNU `timeout` (`gtimeout` on macOS) to time-limit bootstrap and verification commands. Without one, `scripts/init.sh` refuses whenever it would run a project command and `scripts/verify.sh` refuses to run.
- `python3` or `node` to validate proposed action JSON with `scripts/action.sh` and to store `scripts/harness` run state.
- Other language runtimes as documented by future project code.

### Required tools

`.harness-required-tools` at a project's root is the one list of tools its verification needs. Each line is `TOOL [APT_PACKAGE]`; `#` starts a comment, and a package of `-` (or none) means the environment already provides the tool. `git` and `sh` are required for every project whether listed or not. A project without the file needs only those two.

```sh
scripts/required-tools.sh check [--quiet] [--project PATH]   # exit 1 names each missing tool; 2 for a malformed list
scripts/required-tools.sh packages [--project PATH]          # the listed apt packages, one per line
sh tests/required-tools.sh
```

`scripts/init.sh` runs `check` before it detects or runs any project command, so a missing tool stops the bootstrap (exit `1`) instead of turning into a `SKIP` during verification; under `--auto` the reason is printed as a `Harness auto-init:` line. CI installs exactly `packages` with `apt-get install --yes --no-upgrade`, which leaves tools the runner already has at their current versions, and then runs the same `init.sh` check. The checker uses only shell builtins, so it reports tools even on a PATH that lacks them; it never installs anything. Tool and package names are limited to letters, digits, and `._+-` and may not start with `-`, so the list cannot inject shell syntax or an `apt-get` option. `tests/required-tools.sh` fails when a harness test gates on a tool (`command -v NAME`, or a literal `for tool in ...` list) that is not listed, or when a workflow installs a system tool any other way. Exempt are `npm`, `pnpm`, and `yarn` (target-ecosystem tools), `node` (only the fallback behind the listed `python3`), GNU `timeout`/`gtimeout` (only the fallback time-limit supervisor behind `python3`), and the POSIX utilities every `sh` environment has. To add a tool, add its line; CI and every later `scripts/init.sh` pick it up.

## Bootstrap

From the repository root:

```sh
scripts/init.sh
```

The bootstrap script checks the required tools (`git`, `sh`, and the project's `.harness-required-tools`; see [Required tools](#required-tools)), then detects project-owned setup commands (`make init` or `make setup`, `npm`/`pnpm`/`yarn install`, `composer install`, `go mod download`, `cargo fetch`). It prints that list and runs it only after you answer `y`, or when `--yes` or `HARNESS_INIT_YES=1` is given. Without a terminal and without `--yes` it refuses with exit `3`, so nothing from an unfamiliar repository runs by accident. CI passes `--yes`.

Each setup command gets `HARNESS_BOOTSTRAP_TIMEOUT` seconds (default `1800`), with stdin from `/dev/null`. A command that runs longer is stopped with every child process in its process group. The bootstrap then prints `TIMEOUT: <command> did not finish within <N>s ...` and `FAIL: <command> (exit 124)`, and exits `1`; `--auto` records `STATUS=failed` and `EXIT=124` with the message in `bootstrap.log`. See [Time limits](#time-limits).

To bootstrap a separate target project directory from this harness:

```sh
scripts/init.sh --project /path/to/project
```

Or:

```sh
HARNESS_TARGET_ROOT=/path/to/project scripts/init.sh
```

### Architecture boards

Every software project the harness touches gets a whiteboard of its components in the dashboard (the **Architecture** navigation item opens `/projects`; each project's board is at `/projects/{target}/board`, with a Workbench / Architecture / project breadcrumb): fixed cards in labelled frames, typed connections, pan and zoom, and a details panel with responsibilities, connections, source files and tests. Design and data contract: [architecture-board.md](architecture-board.md).

- **Nothing is written to the project.** The board, its file manifest (paths and content hashes only), state, last check and mapper log live under `HARNESS_DB_ROOT/targets/<id>/board/`.
- **Trigger.** The `SessionStart` hook runs `scripts/board.py check --spawn` detached. A project with no build manifest and fewer than five source files, a project carrying `.harness-no-upload`, or `HARNESS_BOARD=0` is skipped. Otherwise a missing board starts a full mapping and any difference from the last mapping's manifest (changed, new or deleted file) starts an incremental refresh of the affected cards. One lock per project keeps a second mapper from starting.
- **Mapper.** `claude -p --model sonnet --tools Read,Grep,Glob --setting-sources "" --strict-mcp-config --no-session-persistence --output-format json`, run in the project with `HARNESS_AUTO_INIT=0` and `HARNESS_BOARD_MAPPER=1`, so it has read-only tools, loads no user or project settings or hooks, and can never start another mapper. It answers with the board JSON; the harness validates it (unique ids, cards inside their frames, no shared cells, no overlapping frames, real paths inside the project) and asks once for a repair before recording `failed`. A full mapping of a 200-file project took about two minutes and $0.28.
- **Removing a project.** **Remove** on the dashboard's Architecture page (or `harness board remove --target ID`) hides the project from Architecture and stops mapping it; its stored board is kept. **Restore** in the page's **Removed** section (or `harness board restore`) brings it back.
- **Commands.** `harness board check|map|status|list|show|state|overlay|import|export|remove|restore --target ID|PATH`. `map --full` remaps from scratch; `import --board FILE` installs a hand-made board (`tools/architecture-board/import-explorer.mjs` converts an explorer page into one). `export --out PATH` writes a standalone HTML copy of the stored board, with the renderer and data inlined and nothing loaded from the network, to the path you choose. It refuses a path inside the harness DB and exits 3 when the project has no board.
- **Error heat.** `harness-signals` colours cards by the errors each project reports to Sentry, Nightwatch or a custom command, for the projects listed in this machine's `~/.config/harness/signals.json`. Nightwatch is polled after a one-time `scripts/signals-service.sh login nightwatch`; check the setup with `scripts/signals-service.sh check`, then `install`. See [observability-heatmap.md](observability-heatmap.md).
- **Issue agents.** An **Analyze** action on problems in a card's drawer starts a read-only investigation in an isolated git worktree and displays a structured diagnosis on the dashboard. Configured via `issue_agents` in `~/.config/harness/signals.json` with support for Herdr tabs, session takeover, and a local diff viewer. See [issue-agents.md](issue-agents.md).
- **Live highlights** are computed per request and never stored: cards owning uncommitted files are marked *edited*, cards owning the active run's contract deliverables *in scope*, and cards being re-described *refreshing*.

### Automatic initialisation at session start

When the **Session startup** switch (`hooks.session_startup`) is on, the `session_startup` plugin of the [hook dispatcher](#hook-dispatcher) runs the automatic initializer (`scripts/hooks/auto-init.sh`) for Claude Code and Codex. Each new session then initializes its project, whether that is a linked git worktree, a main checkout, or a plain directory:

1. The project root (the git toplevel when inside a repository, otherwise the directory itself) is registered as a harness target with `scripts/harness-target.sh register`. Registration lives under `HARNESS_DB_ROOT/targets/<name>-<hash>/` and never writes inside the project, so tracked files stay clean. The home directory, `/`, and the harness root are never registered.
2. `scripts/init.sh --project ROOT --auto` runs the detected project-owned setup commands non-interactively, but only when the fingerprint of the bootstrap inputs (`Makefile`, `package.json`, the Node lockfiles listed below, `composer.json`, `composer.lock`, `go.mod`, `go.sum`, `Cargo.toml`, `Cargo.lock`) differs from the last successful run for that target. The commands run in the background with their output in `targets/<id>/bootstrap.log`; `targets/<id>/bootstrap.state` records `STATUS` (`running`, `ok`, `failed`), `FINGERPRINT`, `EXIT`, and `PID`. A failed bootstrap is reported on later starts but not retried until the inputs change or someone runs `scripts/init.sh --project ROOT --yes`.
3. The same payload is handed to `scripts/hooks/session-route.sh`, so a task-entry route is recorded for the registered target: observed in shadow mode, or, when `harness jev` is on, the route to follow when Jev's confidence meets the threshold (otherwise the main agent decides).
4. A detached `scripts/board.py check --spawn` decides whether the project's architecture board needs mapping: a software project with no board, or with any file changed since the last mapping, gets a background mapper. The session never waits for it. See [Architecture boards](#architecture-boards).

The hook prints one `Harness auto-init:` context line naming the target, its registry directory, and the bootstrap outcome. When it says the bootstrap is running, wait for the log to finish before running project commands that need dependencies. The hook does not open a task run; when a session has no run, the agent opens one itself with `harness plan start` and must not ask the user to run it in another terminal. `HARNESS_AUTO_INIT=0` disables the hook; `HARNESS_AUTO_INIT_SYNC=1` runs the bootstrap in the foreground (the regression test uses this).

Once registered, harness commands use the target database at `targets/<id>/db/`. Run directories and aggregate routing history remain per target, but each native session owns its current pointer at `runs/sessions/<sha256-session-id>/current` and its check records at `records/sessions/<sha256-session-id>/`. Session selection uses `HARNESS_SESSION_ID`, then `CODEX_THREAD_ID`, then `CLAUDE_SESSION_ID`. Commands may instead use `harness --session-id ID COMMAND`. A Codex subagent shares its root thread's run and check records: its rollout under `$CODEX_HOME/sessions` (default `~/.codex`) names that root, so it records steps in the parent's run instead of opening one; its todo and audit state stay its own. A new session never adopts the legacy directory-wide run. Resume, clear, and compaction with the same native ID preserve the run, phase, budget, and pause. Completing review closes that run; the next `plan start` in the same session creates a fresh run. Genuine pauses within a session still require explicit user continuation.

Without a native identity, manual commands retain `runs/current` and `records/` for compatibility. Set `HARNESS_SESSION_ID` consistently on phase commands, verification, review, and child processes when working manually across separate terminals. Existing legacy runs remain available to manual commands and are neither reset nor aborted. Check records include their run ID; an earlier run's record cannot satisfy a new session run's gate.

The hook dispatcher binds the payload identity before bootstrap and routing, and writes the native environment file itself, whatever the plugin switches say. Terminal commands use their native `CODEX_THREAD_ID`. The installed command observer selects the payload session's run. Run `scripts/install-hooks.sh` once to install the dispatcher; existing unrelated hook groups are preserved. After that, updates to the checkout's plugins apply on the next event, also in running sessions. `scripts/harness-target.sh list` shows registered targets.

Detected bootstrap inputs:

- `Makefile`: runs `make init` or `make setup` when either target exists.
- `package.json`: installs JavaScript/TypeScript dependencies with the package manager that owns the lockfile, frozen to it: `pnpm-lock.yaml` → `pnpm install --frozen-lockfile`, `yarn.lock` → `yarn install --frozen-lockfile`, `package-lock.json` or `npm-shrinkwrap.json` → `npm ci`, `bun.lock` or `bun.lockb` → `bun install --frozen-lockfile`. There is no fallback to another manager, because it would resolve a different set of packages than the lockfile records: when the owner is not installed, or lockfiles from different managers are present, the bootstrap prints `REFUSED:` with the lockfiles and the manager, runs nothing (not even `make init`), and exits `1`; `--auto` records that as `STATUS=failed` with the reason in `bootstrap.log`. Without a lockfile it uses the first available of `pnpm install`, `yarn install`, or `npm install`.
- `composer.json`: installs PHP dependencies with `composer install --no-interaction`, adding `--prefer-dist` when locked.
- `go.mod`: downloads Go modules with `go mod download`.
- `Cargo.toml`: fetches Rust dependencies with `cargo fetch`, adding `--locked` when `Cargo.lock` exists.

## Environment Variables

No required environment variables are currently known.

Optional harness variables:

- `HARNESS_TARGET_ROOT`: target project directory for `scripts/init.sh`, `scripts/verify.sh`, and `scripts/review.sh` when `--project` is not passed.
- `HARNESS_INIT_YES`: set to `1` to let `scripts/init.sh` run its previewed project-owned setup commands non-interactively.
- `HARNESS_AUTO_INIT`: set to `0` to make the `SessionStart` auto-init hook exit without registering or bootstrapping; default on.
- `HARNESS_AUTO_INIT_SYNC`: set to `1` to run the automatic bootstrap in the foreground instead of the background; used by tests.
- `HARNESS_BOARD`: set to `0` to stop the `SessionStart` hook from checking and mapping architecture boards; default on. `scripts/verify.sh` sets it to `0` for nested test runs.
- `HARNESS_BOARD_MODEL`: model for the default board mapper (`claude -p --model ...`); default `sonnet`.
- `HARNESS_BOARD_MAPPER_CMD`: JSON argv that replaces the default mapper command; it reads the prompt on stdin and prints a Claude-style JSON envelope (or plain text) holding the board JSON. The tests use a fake agent this way.
- `HARNESS_BOARD_TIMEOUT`: seconds one mapper run may take; default `1200`.
- `HARNESS_BOOTSTRAP_TIMEOUT`: seconds each `scripts/init.sh` setup command may run; default `1800`. Must be a whole number above `0`; anything else fails with exit `2`. Safe locally; raise it for a slow first install.
- `HARNESS_VERIFY_TIMEOUT`: seconds each `scripts/verify.sh` check, and each harness test file, may run; default `1800`. Same validation. Safe locally.
- `HARNESS_TIMEOUT_GRACE`: seconds between the `TERM` and the `KILL` sent to a timed-out command's process group; default `5`. The regression test sets `1`.
- `HARNESS_ROOT`: harness root for `scripts/harness` when automatic discovery should be skipped.
- `HARNESS_DB_ROOT`: harness database root for `scripts/harness`, `scripts/verify.sh`, `scripts/review.sh`, and the hooks. Defaults to `HARNESS_ROOT/.harness-db`. Registered targets keep their own state beneath it at `targets/<id>/db/`.
- `HARNESS_SESSION_ID`: explicit run identity, ahead of `CODEX_THREAD_ID`, `CLAUDE_SESSION_ID`, and `CLAUDE_CODE_SESSION_ID`; hashed for on-disk pointer and record paths. Native resumes preserve identity.
- `HARNESS_BUDGET_STEPS`, `HARNESS_BUDGET_TIME_MIN`, `HARNESS_BUDGET_LOOPS`, `HARNESS_BUDGET_TOKENS`: session budget caps read when a `scripts/harness` run is created.
- `HARNESS_BUDGET_TOKENS` is an explicit run cap. A direct `codex` CLI launch with this value is refused because a separate App Server cannot interrupt that CLI-owned turn. Leave it unset or `unknown` for the existing unmetered launch path.
- `HARNESS_BUDGET_CONTINUES`: maximum human continuations allowed for a run; defaults to `3`. Past it, `harness continue --user-approved "NOTE"` resumes once the user approves in chat.
- `HARNESS_LOCK_TIMEOUT`: seconds a state-changing `scripts/harness` command waits for the run-state lock before failing with exit `2`; a non-negative integer, default `30`, `0` to fail at once when another command holds it.
- `HARNESS_BUDGET_REPEAT_FAILURES`: identical failures of one command in a row before the run pauses; default `2`, `0` disables.
- `HARNESS_RUN_IDLE_HOURS`: idle hours before a run is stale and refused; default `24`, `0` disables.
- `HARNESS_RETAIN_RUNS`: runs kept per database before `plan start` archives older finished ones; default `50`.
- `HARNESS_CONFIRM_TTY`: the terminal `harness review submit` reads its confirmation from; default `/dev/tty`. Tests point it at a file. Never set it in the environment an agent starts from, and agent commands may not assign it.
- `HARNESS_REVIEW_BASE`: commit the review packet's committed diff starts from; default the run's `CONTRACT_BASE`.
- Review switch (a file, not a variable): a person turns the review phase off with `touch .harness-db/review-off` in the harness root (agents cannot write the database) and back on by deleting it. While it exists, `harness build done` completes the run and `scripts/review.sh` exits without writing a packet or starting a reviewer.
- `HARNESS_CRITERION_TIMEOUT`: seconds each contract acceptance command may run at `build done`; default `900`.
- `HARNESS_HOME`: the installed harness root for the guard-version check; defaults to the path `scripts/install-hooks.sh` records in `~/.config/harness/root`.
- `HARNESS_REQUIRED_CHECKS`: whitespace-separated verification categories (`format`, `lint`, `typecheck`, `test`, `build`); it overrides `.harness-required-checks` for a temporary or CI-specific requirement.
- `HARNESS_VERIFY_SCOPE=full`: disables the docs-only scope and runs every verification category.
- `HARNESS_TYPESAFE_ROUTER`: path to the TypeSafe router used by `route`, `launch`, and `advise`; it defaults to the installed TypeSafe skill.
- Optional, not in use (see `docs/jev-checkpoints.md`, "Codex as the decision provider"): to answer decisions with your Codex plan instead of a TypeSafe key, set `HARNESS_TYPESAFE_ROUTER=<harness>/scripts/codex_router.py`, `TYPESAFE_MODEL=codex:<model>` (for example `codex:gpt-6.1-sol`), and `HARNESS_JEV_TIMEOUT=60` or more. Each question becomes one read-only `codex exec` in an empty scratch directory, which takes about 5 to 15 seconds and uses the plan's usage allowance (about 37k input tokens per question); nothing is billed per call. `HARNESS_CODEX_DECISION_EFFORT` (default `low`) and `HARNESS_CODEX_BIN` are optional. The router still needs the TypeSafe skill installed, because it reuses that skill's redaction and request log. Unset the three variables to return to Jev.
- `HARNESS_JEV_DELEGATION`: optional, `on` or `off`; overrides the persisted `harness jev` switch for one shell (`scripts/verify.sh` sets `off` for nested tests). Unset, the switch file decides.
- `HARNESS_CONFIG_HOME`: optional directory holding `config.json`; default `$XDG_CONFIG_HOME/harness`, else `~/.config/harness`. Tests point it at a temp dir so they never read the machine's switch.
- `HARNESS_TYPESAFE_ACTIVE`: set to `1` to allow `--mode active` on a single call through the recorded-outcome gate; `harness jev on` is the persisted alternative.
- `HARNESS_TYPESAFE_ROLLOUT_PERCENT`: optional integer from `0` to `100`; in active mode, only that percentage of eligible tasks follows JEV's live recommendation. The cohort is stable as the percentage increases; default `100`.
- `HARNESS_TYPESAFE_OPERATOR_ACTIVATION`: set to `1` only when the operator explicitly accepts unvalidated full activation. It bypasses the 30-outcome evidence gate but never bypasses deterministic safety gates; every route record marks `operator_activation=true`.
- `HARNESS_AUDIT_ENABLED`, `HARNESS_AUDIT_URL`: enable best-effort Arc audit emission and select its local URL; audit failure never blocks routing or agent execution.
- `HARNESS_JEV_CHECKPOINTS`: set to `1` to let phase gates, `verify.sh`, `review.sh`, and the Jev hooks emit automatic shadow checkpoints and labels. Unset or `0` makes every automatic checkpoint a silent no-op; `verify.sh` forces `0` for nested harness tests.
- `HARNESS_JEV_TIMEOUT`, `HARNESS_JEV_ATTEMPTS`: per-attempt timeout in seconds and attempt count for `advise` calls; automatic checkpoints default to `10` and `1` so gates and hooks stay bounded.
- `HARNESS_JEV_REPEAT_THRESHOLD`: how many identical shell commands in one run trigger the hook's `progress_assessment` checkpoint; default `3`.
- `TYPESAFE_HOME` or `TYPESAFE_LOG_DIR`: optional TypeSafe outcome-log location used when checking eligibility for active routing.
- `HARNESS_ISSUE_AGENTS_TEST_MODE`: set to `1` to run issue agent tests with deterministic mock agents and fake diff viewer processes, bypassing external model CLI calls.

When environment variables are introduced, document each one here:

- Name.
- Required or optional.
- Example value.
- Whether it is safe for local development.
- Where it is used.

Do not commit real secrets.

Local-only files such as `.env`, `.venv/`, `.codex/`, `.agents/`, `.harness-db/`, caches, and private keys are ignored by default.

Project registries, task notes, generated indexes, and per-project progress documents belong in `.harness-db/` or another ignored local database directory. Treat them as database content owned by the local harness installation, not as tracked template files.

## Run

No application run command is currently known.

When an entrypoint is introduced, document it here. Prefer project-native commands such as:

```sh
make run
```

or:

```sh
npm run dev
```

## Test, Lint, Typecheck, Format, Build

Use the verification sensor:

```sh
scripts/verify.sh
```

To verify a separate target project directory:

```sh
scripts/verify.sh --project /path/to/project
```

For a quick check inside the edit loop:

```sh
scripts/verify.sh --light
```

A light run runs only the tests matched to the changed files and never counts as evidence for `build done`; the verification scope paragraphs under [Phase Guard Hook](#phase-guard-hook) describe it.

To review a separate target project directory:

```sh
scripts/review.sh --project /path/to/project
```

The review script runs verification in the target project root, then prints the full patch: status, staged diff, unstaged diff, and every untracked file as a new-file diff, for the target and separately for the harness when they differ. It keeps going when verification fails, so the reviewer still sees the change, and exits with the verification status. Its record carries `VERIFY_EXIT`, and `scripts/harness review done` accepts it only when that is `0`.

To validate a proposed action JSON file:

```sh
scripts/action.sh validate PATH
```

The validator accepts or rejects the file against `schemas/action.schema.json`, then checks it against the denylist (see below) and exits `3` when denied. It does not execute the action. `python3` is used when available; otherwise `node`. One of those runtimes is required.

To run the harness regression tests:

```sh
for t in tests/*.sh; do sh "$t"; done
```

`scripts/verify.sh` runs the same set under its `harness:tests` check.

### Local commit-time behavior check

This checkout can run the full deterministic harness verification suite before each local commit. Install the repository's Git hook once with:

```sh
scripts/install-commit-hook.sh
```

The installer sets this checkout's local `core.hooksPath` to `.githooks`. The pre-commit hook runs `scripts/verify.sh --project <repository-root>` and blocks the commit if any verification fails; a documentation-only commit runs only format and lint, since CI runs the full set on every push. It does not change a workflow or run in CI. The hook path is local Git configuration; remove it with `git config --local --unset core.hooksPath` when it still points to this checkout's `.githooks` directory. The check is deterministic and does not launch an AI model or need provider credentials.

## Denylist

`scripts/permit.sh` holds the allow-unless-denied rules; with `python3` it runs `scripts/permit.py`. `schemas/denylist.default` is the harness default; a project replaces it entirely by adding `.harness-denylist` at its root. Each line is one of:

- `command <regex>`: matched against the whole shell command, for destructive actions: destroying root, home, or `.git`, privilege escalation, piping downloads into a shell, force pushes and history rewrites, and publishing. Decisions that are not the agent's are refused on the parsed command, wherever they appear and however they are quoted: `harness abort`, `harness failure`, `harness launch`, `knowledge-trust.sh approve`, and setting the guard's own variables by assignment, `env`, or `export` (`HARNESS_HOOK_DISABLE`, `HARNESS_BUDGET_*`, `HARNESS_RUN_IDLE_HOURS`, `HARNESS_RETAIN_RUNS`, `HARNESS_HOME`, `HARNESS_DB_ROOT`, `HARNESS_REQUIRED_CHECKS`, `HARNESS_REVIEWER_CMD`, `HARNESS_REVIEW_BASE`, `HARNESS_CONFIRM_TTY`), whether by assignment, `+=`, `export`, `env`, `read`, `printf -v`, a `for` variable, a nameref, or `${NAME:=...}`. Review submission reaches the CLI, which requires a native user-prompt receipt or direct terminal confirmation; a supplied run ID is not accepted as proof. A command word that is a glob, a variable, `{}`, or an indirect runner (`script`, `flock`, `parallel`, ...) carrying a human-only subcommand is refused too. The default rules repeat the plain forms as text patterns.
- `path <regex>`: matched against a write target, relative to the project root when inside it and absolute otherwise. It protects git internals, secrets, the guard itself (`.claude/settings.json`, `scripts/hooks/`, `scripts/permit.sh`, `scripts/permit.py`, `scripts/guard-version`, `schemas/denylist.default`, `.harness-denylist`), and the whole harness database `.harness-db/` (runs, contracts, failure counts, gate records), which only the harness scripts write.
- `inline <regex>`: matched against inline interpreter code (`python -c`, `node -e`, heredocs fed to an interpreter, ...).

Shell commands are parsed, not pattern-matched for paths. `permit.py` strips comments, follows `cd`/`pushd`/`popd`, `env -C`, `sh -c` (and `-ec`, `-xc`, ...), `eval`, command substitutions, and heredocs or here-strings fed to a shell, peels wrappers (`nice`, `timeout`, `env`, `command`, ...), and collects every file the command would write: redirections, `tee`, `cp`/`mv`/`install`/`ln`, `rm`/`rmdir`, `touch`, `mkdir`, `truncate`, `chmod`/`chown`, `dd of=`, `sed -i`, `perl -i`, `find -delete`/`-exec`, `git rm`/`mv`/`checkout`/`restore`, and `rsync`. Each target is resolved against the working directory and symlinks. Deleting, moving, or changing the mode of a directory is judged against every protected path beneath it; a glob or brace list against every protected path it could match; a target built from a variable (`"$D/scripts/hooks/x"`) by its literal suffix. Commands whose writes cannot be known (`xargs` into a writer, `tar`, `patch`, an interpreter run by `find -exec`) and commands that cannot be parsed are refused when any word in them names a protected path. Reading or naming a protected file is allowed; writing it is not. Write and Edit paths are resolved (`..`, `//`, symlinks) before the rules see them.

```sh
scripts/permit.sh check --command "git push --force"                   # exit 1, DENY with the rule
scripts/permit.sh check --command 'cat scripts/hooks/require-phase.sh'  # exit 0: a read
scripts/permit.sh check --command 'echo x > scripts/hooks/a.sh'        # exit 1: a write target
scripts/permit.sh targets --command 'cp a docs/b.md' --cwd .           # project files it would write
scripts/permit.sh check --path .env                                    # exit 1
scripts/permit.sh rules                                                # print the effective rules
sh tests/permit.sh
```

Without `python3`, the Node fallback (used by `scripts/action.sh`) applies only the `command` and `path` regexes and refuses any command that names a guard path; the phase guard itself refuses every shell call without `python3`, since it cannot know what the call writes.

`scripts/action.sh validate` runs this check after schema validation. The phase guard runs it on every real Write, Edit, and Bash call, and on Codex shell and `apply_patch` calls, so the check and the action are the same event.

For an authorized rebase of a task branch, the default permits
`git push --force-with-lease=<ref>:<expected-commit> origin <branch>` when the expected
commit is a full 40- or 64-character hexadecimal object ID. Capture the remote branch
head before the rebase; if it changes, Git rejects the push instead of overwriting
someone else's work. Plain `--force`, `-f`, forced refspecs, and leases without an
explicit expected commit remain denied, including when combined with a valid lease.
This permission does not authorize rewriting shared or long-lived branches; those
still require explicit user authorization. Harness policy maintenance itself remains
protected and requires an explicit user request to change that policy.

## Knowledge Trust

A `knowledge/` folder inside a project can carry instructions and hooks, so nothing in it is followed until a human approves its exact content once per machine. `scripts/knowledge-trust.sh check` exits `1` while the folder is unapproved or changed since approval; the phase guard hook blocks every tool call in that state. Approval is human-only: the hook refuses `approve` from the agent.

```sh
scripts/knowledge-trust.sh status  --project /path/to/project
scripts/knowledge-trust.sh approve --project /path/to/project   # run by a person, after reading the folder
sh tests/knowledge-trust.sh
```

## Harness CLI

`scripts/harness` owns session budgets and plan/build/review phase order. It is a control plane only: it records and gates, and never runs Write, Shell, or git for the model. The one outward action it carries is `harness sites publish`, which an agent invokes explicitly to publish a page it was asked to publish; see [Publishing to Firebrik Sites](#publishing-to-firebrik-sites).

It finds the harness root by walking up from the current directory for a directory containing `AGENTS.md` and `scripts/verify.sh`. The optional `HARNESS_ROOT` variable can skip discovery for human shell use; the installed launcher already knows its runtime root, so agents should not add a `HARNESS_ROOT=...` prefix to harness commands.

```sh
scripts/harness plan start
scripts/harness plan done
scripts/harness build start
scripts/harness step --note "edit scripts/verify.sh"
scripts/harness build done
scripts/harness review start
scripts/harness review done
scripts/harness status
scripts/harness status --json
scripts/harness route --state /path/to/task-metadata.json --project /path/to/project
scripts/harness launch --state /path/to/task-metadata.json --project /path/to/project --agent codex
scripts/harness advise --context /path/to/decision-context.json
scripts/harness budget --thread THREAD_ID --tokens 40000 --watch
scripts/harness continue "<evaluation note>"
scripts/harness abort "<reason>"
scripts/harness contract set task.json      # or: contract waive "<reason>", contract show
scripts/harness review submit findings.json # request receipt, then retry after chat approval
scripts/harness brief
scripts/harness prune --keep 20 --dry-run
scripts/harness sites doctor               # or: sites publish PATH ROUTE [NAME], sites list
```

## Gates that decide done

The model creates, the sensors produce evidence, and the harness decides. Each rule below is written in AGENTS.md, so the agent knows the goal, and enforced here, so it holds under load.

### Task contract

A run is bounded by a contract (`schemas/task.schema.json`, example `tasks/task.example.json`): the goal, the exact deliverables, constraints, non-goals (with optional path globs), and acceptance criteria. At least one criterion carries a `command` (an argv list), so a machine decides when the task is done. During planning, `harness contract set FILE` validates and stores it in the run (`runs/<id>/task.json`); `plan done` refuses without it. A run with nothing to accept records why with `harness contract waive "<reason>"`, and the waiver travels to the reviewer.

- `build done` runs every acceptance command in the target root, after the denylist approves it, and refuses if one fails. A `make TARGET` criterion whose dry run (`make -n`) only repeats commands of checks the passing verify run already ran on the same files is counted from that run instead of running twice (`PASS: ... not run again`); anything else in its recipe, or any change to the files, makes it run. Criteria without a command are listed for the reviewer, who is their only check.
- A target that names its handoff in `.harness-handoff` at its root (one JSON argv such as `["make", "dev-install"]`: a quick build, an install on the machine the user tests on, and a read-back of the installed version) makes `contract set` and `plan done` refuse a contract without an acceptance criterion carrying exactly that command, so `build done` cannot pass while the user's install is stale. A waived contract stays allowed. After every code change the agent runs that command and quotes its read-back line in its reply; "skip checks" or "go quickly" reduces tests and CI, never the handoff.
- `review done` lists every file changed since `plan done` (committed, uncommitted, untracked) and refuses if one falls under a non-goal path.

### Evidence

`scripts/verify.sh` fails when no check ran at all: an empty run is not evidence. A project that truly has nothing to check declares `allow-empty` in `.harness-required-checks`, and the run says so. `scripts/init.sh` records the categories a target has tooling for (`test`, `lint`) in the target's database (`targets/<id>/db/required-checks`), never in the project; a project file or `HARNESS_REQUIRED_CHECKS` wins.

Verify and review records carry `PROJECT_ROOT` and `TREE_HASH`, a git tree of the project's files as they were on disk (`scripts/tree-hash.sh`; tracked edits plus untracked files that are not ignored, less the phase notes `progress.md`, `tasks/`, `task.json`, and `review-findings.json` at the project root; outside a git work tree it is a content hash of the project's files). `build done` and `review done` accept a record only for the run's own project (`RUN_TARGET`, fixed at `plan start`), and they and the todo gate's completion check compare the tree with the current files: any project edit after the check voids it, and writes outside the project (notes, memory, scratch files) do not.

### Independent review

`scripts/review.sh` runs verify, unless the last verify record is a passing run of the same harness run on exactly the current files (same tree hash): then it reuses that run, names its passed checks, and says so in the packet (`HARNESS_REVIEW_REVERIFY=1` always runs verify again). It prints the diff and writes `review-packet.md` into the records: a brief for a reviewer who did not write the change, the tree hash, a findings template, the acceptance criteria, the task contract, the full verification output, and the diff. The packet holds no conversation, so the reviewer judges the change rather than the narrative.

The acceptance criteria are printed in the terminal and in the packet as `- ID: CRITERION [...]`, each marked either as a command that passed at `build done` (the reviewer checks that it really tests the criterion) or as having no command, so only the reviewer checks it; a waived contract prints its reason instead (`scripts/task_contract.py checklist`). Control characters in the contract are replaced with spaces. The reviewer answers each criterion as `met`, `not_met`, or `not_applicable` with evidence, and the findings template lists one answer per criterion.

- When a person has written a reviewer command into `.harness-db/reviewer` (one line; agents cannot write the harness database), review.sh runs it: `sh -c "$(cat .harness-db/reviewer)" reviewer PACKET FINDINGS_OUT`, for example a `claude -p` or `codex exec` wrapper that reads the packet and writes JSON. Valid findings for the current files are stored. The reviewer runs as a fresh process that does not share the author's session:
  - The command line is read once, before verification runs project code, and that snapshot runs; the record carries its hash as `REVIEWER_COMMAND_SHA256`.
  - Its working directory is a new, empty scratch directory outside the project and the harness (under `/tmp` or `/var/tmp`, then `TMPDIR` only if it lies outside both), removed afterwards, so the project's and harness's guides, settings, and hooks are not discovered. It holds only `REVIEW.md`, the copy of the packet that is `PACKET`; `FINDINGS_OUT` is a file beside it. The packet is also on stdin, for CLIs such as `claude -p` or `codex exec -`.
  - Agent-session and harness variables are dropped from its environment (`CLAUDECODE`, `CLAUDE_CODE_*`, `CLAUDE_SESSION_ID`, `CLAUDE_PROJECT_DIR`, `CLAUDE_ENV_FILE`, `CODEX_*`, `HARNESS_*`), so its hooks cannot attribute work to the author's run or reuse its state, and `HARNESS_AUTO_INIT=0` keeps the SessionStart hook from registering the scratch directory. Other variables, such as API keys, pass through; a reviewer that needs a dropped one sets it on its own command line (`CODEX_HOME=... codex exec ...`).
  - `scripts/reviewer.sh PACKET FINDINGS_OUT` is a ready-made reviewer command. Outside Herdr it runs `claude -p` with only the Read tool, or `codex exec --sandbox read-only`. Inside a Herdr tab (`HERDR_ENV=1`) it opens a sibling tab labelled `<tab>-reviewer` and waits up to `HARNESS_REVIEWER_TIMEOUT` seconds (default 1200) for the findings. Because the session variables it would detect the runtime from are dropped, the command line names it: `HARNESS_REVIEWER_KIND=claude /path/to/harness/scripts/reviewer.sh "$1" "$2"`. `HARNESS_REVIEWER_MODEL` and `HARNESS_REVIEWER_EFFORT` are optional. A review takes minutes, so run review.sh in the background or with a long tool timeout.
- Otherwise the agent hands the packet to a fresh-context reviewer, checks the returned findings, and runs `harness review submit FILE` once to create a pending approval request. It then shows you the findings and asks you to reply `approved` in chat, and never sends you to the terminal. Any reply that opens with an approval counts (`approved, that should suffice`, `yes, approved`); a negated or conditional reply such as `not approved` or `approved, but…` does not. If your latest chat message, within the last 30 minutes, is already an approval, the first submit uses it and you are not asked again; one approval message covers one submission, and any later message that is not an approval cancels it. Claude and Cursor native prompt hooks, and Codex's host-written session log on its next tool call, record your message under the agent's native session ID (even when the agent used `--session-id`) and can issue a one-time receipt bound to the session, run, findings file hash, and current project tree, including a review of another registered worktree; retrying the same submit command consumes that receipt. A person may instead submit directly and type `yes` at the terminal. The CLI rejects `--chat-approved` and does not treat a run ID supplied by the agent as approval.

The diff in the packet includes the commits made since the run's plan (`CONTRACT_BASE`), or since `HARNESS_REVIEW_BASE` when a person sets it, as well as uncommitted and untracked changes.

Findings follow `schemas/review-findings.schema.json`: `tree_hash`, `reviewer`, a `verdict` (`approve` or `block`), findings with severity, file, line, claim, evidence, and status, and optional `criteria` answers (`id`, `answer`, `evidence`). `review done` requires an `approve` verdict for the current tree with no open blocker or major finding and no criterion answered `not_met`; `scripts/review_findings.py check` prints each open one. Answers stay optional, so findings written before they existed still count; when review.sh runs a configured reviewer it warns about criteria left unanswered or ids the contract lacks.

### Repeated-failure stop

`scripts/failure_budget.py` runs on every shell call's result as the `failure_tracking` plugin (PostToolUse, and PostToolUseFailure in Claude Code; switch `hooks.failure_tracking`). It keys a failure by the command and signs it by the normalized error (numbers, hashes, and temporary paths removed) and reports it to `harness failure`. The same command failing with the same error twice in a row (`HARNESS_BUDGET_REPEAT_FAILURES`, default 2; 0 disables) pauses the run on the `repeat_failure` budget, and the notice goes back to the agent. A different error restarts the count; a success clears it. Resuming needs the user and a `harness continue` note that states the new approach, which clears the count. Only digests and the error's first line are stored. The guard refuses `harness failure` from a tool call, so the agent cannot reset it.

### Hook payload size

The hook dispatcher reads every payload through `scripts/hook_input.py`. Prompts and tool inputs keep a 1 MB limit; a larger one is refused (exit 2 on PreToolUse and UserPromptSubmit when a closed plugin would have run). A post-tool payload carries whatever the tool returned, such as a generated image as 2-3 MB of base64, and the hooks only read its status fields. So when a PostToolUse or PostToolUseFailure payload is over 1 MB (up to 64 MB), its `tool_response` is reduced to the status fields, the last 64 KB of `stdout`, `stderr` and `output`, and `omitted_bytes`. The call is then audited and checked as usual instead of being reported to the agent as blocked.

### Images in session logs

Codex and Claude Code write every image the model saw or made into their own session logs as base64 (`~/.codex/sessions`, `~/.claude/projects`). The `session_log_cleanup` plugin runs `scripts/slim_session_logs.py --spawn` at SessionStart and SessionEnd for both agents, which starts a detached sweep. The sweep replaces each image with a one-line note naming its type and size; a Codex generated image keeps `savedPath`, where the file stays. It only rewrites logs that have been unchanged for 30 minutes and that no process holds open, by an atomic replace that is abandoned if the file changed meanwhile, and it never touches thinking signatures or text that merely contains a data URI. Logs last written before the first sweep (recorded in `.harness-db/session-slim.json`) are left alone. A resumed session sees the note, not the picture.

```sh
scripts/slim_session_logs.py --dry-run --all   # what the older logs would free, changing nothing
scripts/slim_session_logs.py --all             # slim the older logs too
```

### Sessions, stale runs, and the guard version

The guard binds to the session in each hook payload, so every session uses its own run and a new session must open its own phase. `CLAUDE_CODE_SESSION_ID` is recognised alongside `HARNESS_SESSION_ID`, `CODEX_THREAD_ID`, and `CLAUDE_SESSION_ID`. A run idle longer than `HARNESS_RUN_IDLE_HOURS` (default 24; 0 disables) is stale: `status` shows it, the guard refuses it, and `plan start` marks it expired and opens a new run.

`scripts/guard-version` stamps the guard. `scripts/install-hooks.sh` records the installed checkout in `~/.config/harness/root` (or `HARNESS_HOME`); a checkout whose guard is older, such as a stale worktree of the harness, refuses work except `git` until it is updated.

### What the guard can and cannot stop

Review approval is captured only from a native user-prompt event after a matching request exists; a receipt expires, can be consumed once, and is invalidated by a different run, findings file, session, or project tree. The phase guard permits the plain `review submit FILE` command because the CLI requires either this receipt or a person's terminal confirmation. Native session logs and local harness state are protected from ordinary agent tool writes by the guard, but all local agents run as the same OS user: a deliberately adversarial agent that can run arbitrary code outside the guard can alter local files, so use an OS sandbox or a separate privileged approval service when that threat is in scope. The guard continues to block other human-only commands and protected state writes through the command spellings tested in `tests/permit.sh` and `tests/harness-hook.sh`.

A parser reads a command; it cannot run it. Shell indirection it has no case for, and above all code the agent writes and then runs (a script file, or interpreter code that builds a path at run time), can still reach what the guard protects, because the agent runs as your user. For a hard barrier against a deliberately adversarial agent, run it in an OS sandbox that denies writes to `scripts/hooks/`, `scripts/permit.*`, `scripts/guard-version`, `schemas/`, `.claude/settings*.json`, and `.harness-db/` (for example Claude Code's sandbox filesystem rules); `abort` remains human-only, while review submission requires a native prompt receipt or a person's terminal confirmation.

### Brief, map, and retention

At session start the hook prints `harness brief`: this session's run or the latest one, its contract, any pause and its reason, the last ten recorded steps (per-tool noise hidden), and the project map. `scripts/init.sh` regenerates the map (`targets/<id>/map.md`) at every init: top-level paths with file counts, the checks verify can run, and the docs to start from.

`plan start` archives finished runs beyond the newest `HARNESS_RETAIN_RUNS` (default 50) into `runs/archive/<id>.tar.gz`; a run some session still has active or paused is never archived. `harness prune --keep N [--dry-run]` does the same on demand.

### Task-entry routing

`harness route` and `harness launch` run before an agent starts. They require Python 3. The route input is a compact metadata object with fixed enum fields, not the user's prompt or repository content. Example:

```json
{
  "version": 1,
  "task_kind": "change",
  "area": "mobile",
  "proposed_action": "start_routine_agent",
  "reversibility": "reversible",
  "uncertainty_reason": "test_gap",
  "diff_size": "small",
  "changed_file_count": 2,
  "known_failures": 0,
  "required_checks_pending": false
}
```

Allowed `task_kind`: `change`, `bug`, `review`, `research`, `question`, `ops`. Allowed `area`: `mobile`, `frontend`, `backend`, `infrastructure`, `docs`, `other`. Allowed `proposed_action`: `start_routine_agent`, `run_targeted_check`, `start_deep_agent`, `ask_for_missing_input`. Allowed `uncertainty_reason`: `none`, `scope_unclear`, `test_gap`, `unknown_dependency`, `conflicting_evidence`, `other`. `reversibility` is `reversible` or `irreversible`; `diff_size` is `none`, `small`, `medium`, or `large`. Optional booleans are `approval_required` and `user_choice_explicit`. Unknown fields, including `prompt`, are rejected.

For a direct dry run, save that object to a JSON file and run:

```sh
scripts/harness route --state /tmp/task-metadata.json --project /path/to/project
scripts/harness launch --state /tmp/task-metadata.json --project /path/to/project --agent codex --dry-run
```

`launch` can also take `--default-command`, `--routine-command`, `--targeted-command`, and `--deep-command`. Each command file contains one JSON argv array, such as `["codex", "--model", "<configured-routine-model>"]`. Without a matching profile, it uses the default command. It executes the chosen argv directly, never through a shell. Use command files to call an existing Herdr or other launcher when that is the established start path. Sessions started directly in a terminal or Herdr bypass this intake route; the launcher must be the entrypoint for token savings at task start.

#### Target history in the routed state

Every call that reaches TypeSafe also carries `signals.history`, seven bucketed enums that `scripts/task_route.py` computes from the target's own database (the 20 most recent runs under `runs/`, their `state` and `log`, and the selected session's `verify.state`):

| Fact | Meaning | Values |
| --- | --- | --- |
| `prior_runs` | recent runs, including one still active | `none`, `one`, `few` (2-5), `many` (6+) |
| `verified_builds` | runs whose `build done` gate accepted a passing `scripts/verify.sh` record | same buckets |
| `unverified_builds` | runs that started a build but never passed that gate | same buckets |
| `runs_with_loops` | runs that re-entered an earlier phase | same buckets |
| `total_loops` | phase re-entries summed across those runs | same buckets |
| `aborted_runs` | runs ended with `harness abort` | same buckets |
| `last_verify` | exit of the most recent verification record | `none`, `passed`, `failed` |

Individual failed verification attempts are not counted: `scripts/verify.sh` keeps only the latest `records/verify.state`, so a run that failed several times before passing looks like one verified build. The facts therefore combine each run's gate outcome with the last exit. Only these enums leave the machine: no paths, run ids, commit hashes, step notes, or commands. The route record under `routes/` stores the same `history` object. Deterministic routes do not read history.

Why facts rather than making the session-start route opt-in: over 76 session-start routes the answer was `reasoning_model` every time, because every field the hook could fill (`task_kind`, `area`, `diff_size`, `reversibility`, `uncertainty_reason`, `known_failures`) is constant or nearly constant for an interactive session with no prompt. The harness already keeps per-target run outcomes, so reading them costs a directory scan and no new state, and a target with a record of clean verified builds is distinguishable from one that loops or leaves builds unverified. The facts are added inside the task adapter, so `harness launch` and the SessionStart hook both get them without new metadata fields; when `--project` names a registered target, its own database is read even if the command runs elsewhere. If `harness advise --report` still shows a constant answer once targets have history, making the SessionStart route opt-in is the next step.

2026-11-03: the SessionStart hook now sends `uncertainty_reason: none`. Its hardcoded `scope_unclear` claimed an unclear scope before any request existed, and every real session from 2026-10-21 on scored 0.54–0.66, below the threshold. With `none` the deterministic rule routes the session to `default` without asking Jev, and the hook prints `Jev session route: default (source deterministic); existing rules decide.` A known failing verification still routes to `reasoning_model`. `harness launch` and `harness route` are unchanged: their metadata comes from the caller.

Deterministic conditions bypass TypeSafe: required checks, known failures, explicit user choices, authorization, irreversible actions, and tasks with no route ambiguity. Ambiguous reversible tasks ask Jev one bounded route choice through the TypeSafe routing skill's client at `~/.agents/skills/typesafe-routing/scripts/route.py` (override with `HARNESS_TYPESAFE_ROUTER`); detected secrets cancel the request. In active mode the route is followed only when Jev's confidence is at least `typesafe.min_confidence` (default 0.70). Below it, and on missing credentials, service errors or model drift, the main agent decides: the default command runs and the record says why (`needs_reasoning: true`, `escalation_reason`).

#### The delegation switch

Whether Jev's answers are followed is one persisted switch:

```sh
scripts/harness jev status            # off (shadow) or on (delegated), and where that comes from
scripts/harness jev on --reason "follow Jev above the confidence threshold"
scripts/harness jev off --reason "observe only"
scripts/harness jev status --json     # enabled, mode, source, model, changed_at, reason, path
```

It is stored in the `typesafe` section of `config.json` (mode 0600) under `HARNESS_CONFIG_HOME`, default `$XDG_CONFIG_HOME/harness/`, else `~/.config/harness/`: outside every checkout, so each worktree and each new shell sees the same answer. `HARNESS_JEV_DELEGATION=on|off` overrides the file for one shell, `--mode shadow|active` overrides it for one `route` or `launch` call, and `scripts/verify.sh` forces `off` for the nested harness tests. `jev on` also stores the exact model pin (`--model`, else `TYPESAFE_MODEL`, else `jev-1.13.0`); the router is asked for that model whenever the shell has no exact pin of its own, and `-latest` aliases are refused.

| Seam | Switch off (shadow, the default) | Switch on (delegated) |
| --- | --- | --- |
| `harness route`, `harness launch` | TypeSafe answers, the record keeps `recommendation: default`, the default command runs | at or above the threshold the profile for Jev's recommendation runs (`routine`, `targeted`, `deep`; `ask_user` stops the launch with exit 3); below it the default command runs; the record carries `mode_source: delegation`, `delegation: true` and `confidence` |
| session-start route (hook) | `Jev session route: default (source deterministic); existing rules decide.` (Jev is not asked) | the same: the session metadata carries no uncertainty, so a deterministic rule decides in both modes |
| `harness advise` v2, file or flags | `action` is `normal_reasoning`, `needs_reasoning: true`, cohort `shadow-1` | `action` is Jev's `recommendation` choice with `delegated: true` when its confidence meets the threshold, else `normal_reasoning` with `needs_reasoning: true`; cohort `delegated-1` unless `--policy-version` names another |
| execution hooks (`typesafe.enforce_decisions`) | the agent's proposed tool call runs and is recorded as its decision | Jev's `execute` or `gather_context` is followed at or above the threshold; below it the agent's proposed call runs |
| phase gates (`plan done`, `build start`, verify, review, tool repeat) | no Jev call, no label | no Jev call, no label: the gates are mechanical |
| deterministic gates (authorization, required checks, known failures, explicit user choice, irreversible work) | decide first, no call | decide first, no call |

Route records are private files under `.harness-db/routes/` (or `HARNESS_DB_ROOT/routes/`) and keep Jev's confidence, the threshold, and whether the main agent decided; no agent proposal is sent to Jev or stored with the route. The harness cannot measure avoided reasoning tokens itself.

When the switch is on but active routing cannot proceed because no exact model pin is available, `route` and the session hook fall back to a shadow route and record `delegation_gate` with the reason, and the session line says `Delegation is on but held back: ...`; an explicit `--mode active` fails instead. Delegated advice requires an exact requested model pin and a matching model identity in the response; missing or mismatched identities leave the decision to the main agent. A delegated `advise` that is bypassed, falls back, or has no `recommendation` question returns `normal_reasoning` with `delegation_gate` set. A corrupt switch file is an error for `jev status`, `route`, and `advise`, including with an environment override; repair the file before retrying.

The switch is the operator's acknowledgement in persisted form. Without it, `--mode active` on a single call needs `HARNESS_TYPESAFE_ACTIVE=1`, an exact `TYPESAFE_MODEL` pin and `HARNESS_TYPESAFE_OPERATOR_ACTIVATION=1` as the same acknowledgement for one shell; recorded accuracy outcomes no longer activate routing. In every form each answer is still held to the confidence threshold. In either form, `HARNESS_TYPESAFE_ROLLOUT_PERCENT` stages the delegation: a stable metadata hash keeps tasks in the same holdback or delegated cohort as the percentage rises, holdback tasks still call JEV in shadow mode and keep the normal command, and each route record exposes `routing_mode`, `rollout_percent`, `rollout_bucket`, and `rollout_selected` for comparison. Required verification and permission gates are unchanged in every mode.

Recommended staged activation:

```sh
scripts/harness jev on --reason "staged rollout"
export HARNESS_TYPESAFE_ROLLOUT_PERCENT=10
scripts/harness launch --state TASK.json --agent codex \
  --routine-command routine.json --targeted-command targeted.json --deep-command deep.json
```

Increase the percentage when the confidence and cost measurements show that JEV plus the selected agent costs less than the normal path. Set the percentage to `0` for an immediate holdback that keeps collecting, or `scripts/harness jev off` to return to shadow mode entirely.

### Arc audit and full operator activation

The prepared Arc project is now implemented and versioned at `services/harness-audit/`. It records immutable `jev.route`, `jev.outcome`, `agent.completed`, and `agent.token_usage` events and exposes a projection-backed summary:

```sh
scripts/audit-service.sh setup       # first time only
scripts/audit-service.sh install     # systemd user service or macOS launchd
curl http://127.0.0.1:18080/health
curl http://127.0.0.1:18080/api/audit/summary
curl http://127.0.0.1:18080/api/audit/summary/checkpoints   # per family/version/model; add ?include_fixtures=true to keep test fixtures
open http://127.0.0.1:18080/                                # browser workbench (Arc UI host): totals, families, routes, recent events; /events for the log
```

`install` renders `ops/harness-audit.service` or `ops/harness-audit.launchd.plist` with this checkout's real location, so the harness may live anywhere; `scripts/audit-service.sh render systemd|launchd` prints the unit without installing it. Machine-specific settings go in the checkout's gitignored `.env` (copy `.env.example`): `HARNESS_AUDIT_ROOT` for a service checkout outside `services/harness-audit/`, and `HARNESS_AUDIT_LAUNCHD_LABEL` for the macOS label (default `local.harness.audit`). A macOS install boots out and removes any other launchd agent that runs this checkout's `audit-service.sh`, so changing the label never leaves two agents on one port. The file is read as `KEY=VALUE` lines (an `export ` prefix, quotes, and CRLF are tolerated), never executed, and the environment wins over it. Rendered paths are escaped for XML and systemd. `tests/personal-paths.sh` keeps personal home paths, hostnames, and checkout locations out of tracked files.

Each machine keeps its own SQLite database; to pool telemetry, point another host's `HARNESS_AUDIT_URL` at one service over the tailnet. See `services/harness-audit/README.md`.

`scripts/jev-enable.sh` is sourced from the login shell and enables **collection** only: the model pin, `HARNESS_JEV_CHECKPOINTS=1`, and Arc telemetry. It deliberately unsets `HARNESS_TYPESAFE_ACTIVE` and `HARNESS_TYPESAFE_OPERATOR_ACTIVATION` left over from earlier sessions (`JEV_KEEP_ACTIVATION=1` preserves them for a deliberate per-shell active run). Whether Jev is followed is not an environment variable but the persisted switch above, `scripts/harness jev on|off|status`, which every shell and worktree reads; no labeled pilot batch is required.

```sh
. scripts/jev-enable.sh
```

The audit workbench charts Jev's daily mean confidence. `scripts/harness advise --report` still reads the historical labeled cohorts (machine-wide by default, `--scope target` for one worktree) for compatibility.

The explicit operator flag is an activation acknowledgement, not accuracy evidence. The launcher automatically records an `unknown` outcome after completion; review can later replace that unresolved label with `correct`, `over_escalated`, or `under_escalated` using the TypeSafe recorder. Agent token counts are emitted when supplied by `HARNESS_AGENT_*_TOKENS` or by the App Server `harness budget --watch` meter; missing measurements remain explicitly marked `missing`.

### Codex token-budget meter

`harness budget` uses the local Codex App Server goal APIs to read the persisted `tokensUsed` counter. With `--watch`, each increase is recorded through `harness step --tokens`; when usage reaches the chosen cap, the controller looks up the active turn and calls `turn/interrupt` with both its thread and turn IDs. The command exits `3` when the cap is reached, matching the harness budget-pause exit code.

Pass an existing thread directly:

```sh
scripts/harness budget --thread THREAD_ID --tokens 40000 --watch
```

This command requires a running Codex App Server daemon and a thread owned by that server; it cannot interrupt a thread running inside an independent `codex` terminal process. On this machine, `codex app-server proxy` currently has no daemon to connect to, and `codex app-server daemon start` requires a managed standalone Codex installation that is not present. Until that dependency and an App Server-owned launch path are available, use the command only with an already managed thread. `harness launch --agent codex` refuses an explicit token cap instead of silently running without enforcement.

Attaching to a thread with an active goal updates its cap without replacing its objective or resetting its usage. A terminal goal is rejected so the caller must deliberately create a new goal instead of losing the old accounting.

### Auditability planning wizard

Open `tools/auditability-planning-wizard.html` directly in a browser. The standalone page asks ten required questions covering the first pilot, Arc event design, prompt privacy, JEV shadow routing, review projections, cross-machine delivery, operations, and the evidence required before rollout. It has no network dependency or build step.

Draft answers stay in browser `localStorage` until cleared. Do not enter raw prompts, source, credentials, or personal data. After generating the brief, download either the human-readable Markdown plan or the structured JSON answers.

### Dynamic advice during work

`harness advise` is for a genuine decision that arises while an agent is working. Unlike task-entry routing, the agent supplies a small, situation-specific set of options. TypeSafe selects one option and returns a confidence score; the harness writes a private record under `.harness-db/advice/` and does not execute the selection. This is advisory only: permissions, destructive-action safeguards, known failures, required checks, and verification remain deterministic and cannot be waived.

The context is deliberately concise and must not contain raw prompts, source files, diffs, credentials, personal data, or secrets. It is rejected before the API request if the strict redaction scan finds sensitive material. The JSON format is:

```json
{
  "version": 1,
  "decision": {
    "question": "For this ledger feature, which persistence approach is the better fit?"
  },
  "context": {
    "goal": "Keep banking transfers, reversals, balances, and audit history correct.",
    "facts": ["The ledger is append-only."],
    "constraints": ["Financial correctness is mandatory."],
    "risks": ["An incorrect design can weaken auditability."]
  },
  "options": [
    {"id": "crud", "description": "CRUD tables with an explicit audit-log design."},
    {"id": "event_sourcing", "description": "Events are the ledger source of truth."}
  ]
}
```

Run it with:

```sh
scripts/harness advise --context /path/to/decision-context.json
```

The output contains `choice`, `confidence`, `call_id`, and `record_path`. Treat `choice` as evidence for the ongoing judgment, not an instruction to bypass a rule or automatically change code.

Five unrelated v1 fixtures and one v2 Choice/Score/Boolean batch exercise this path (banking ledger, clinic appointments, offline field work, storefront search, and staff authentication). They are opt-in because they require the local TypeSafe credential and network access:

```sh
HARNESS_TYPESAFE_LIVE=1 sh tests/live-context-advice.sh
```

The ordinary harness test run invokes the wrapper without that variable and reports a skip, so CI never requires the credential. The fixtures are test-only; their database and TypeSafe logs are isolated so they cannot count as pilot evidence. `scripts/context_advice.py` has no domain-specific options or terms.

Phase rules:

- `build start` fails until `plan done` has run.
- `review start` fails until `build done` has run.
- `PHASE done` fails unless that phase is active.
- `build done` fails unless the selected session's `verify.state` exists, was written after `build start`, and reports `EXIT=0`. `scripts/verify.sh` writes that record on every run, pass or fail.
- `review done` fails unless the selected session's `review.state` was written after `review start`, belongs to this run, and reports a passing verification. `scripts/review.sh` writes it when it reaches the end.
- Re-starting a phase that is already done counts against the loop budget.
- After `review done` or `abort`, only `plan start` is accepted; it opens a new run.

Session budgets are counted per run and are agent-visible rules:

| Budget | Default cap | Counted by |
|---|---|---|
| `steps` | 200 | every phase command, every `harness step`, and every tool call the hook counts |
| `time_min` | disabled | Optional wall-clock cap; set `HARNESS_BUDGET_TIME_MIN` to a non-negative minute value only for a deliberately time-boxed run |
| `loops` | 1 | re-entering a phase that was already marked done |
| `tokens` | unknown | Only what `harness step --tokens N` reports; the harness does not receive model usage automatically |
| `continues` | 3 | every accepted `harness continue` in the run |

Set caps with `HARNESS_BUDGET_STEPS`, `HARNESS_BUDGET_TIME_MIN`, `HARNESS_BUDGET_LOOPS`, and `HARNESS_BUDGET_TOKENS`. They are read when the run is created. The CLI cannot count tokens itself, so the token budget stays `unknown` unless the agent reports counts. A token cap is therefore enforced only when the agent launcher or runtime reports its measured token use through `harness step --tokens N`; the current Claude hook records tool steps but receives no token-usage field.

When a cap is reached the CLI writes a pause record, refuses further phase and step commands, and exits non-zero. `harness continue` requires an evaluation note, stores it in the pause record, and extends the tripped budget by one more window. There is no way to resume without that evaluation. An agent may invoke it only after the user explicitly instructs continuation in the current conversation; the note must record that authorization concisely, such as `User explicitly requested continuation in chat.` Once the `continues` cap is reached, `continue` is refused and the only way forward is `harness abort "<reason>"` followed by `harness plan start`.

A `continue` on the time budget restarts the clock as well as adding a window, so a run left overnight resumes cleanly. The phase guard hook allows `continue`; it cannot inspect chat authorization, so agents must follow the current-conversation policy above. `abort` and `scripts/knowledge-trust.sh approve` remain human-only and the hook refuses them when an agent issues them through the Bash tool. Set `HARNESS_BUDGET_CONTINUES` to change the cap.

Exit codes:

- `0` success.
- `2` usage or environment error, including no harness root found.
- `3` budget pause, or a command refused because the run is paused.
- `4` phase-order or gate violation.

Run state lives under `.harness-db/runs/<run-id>/` in the harness root and is ignored by git:

- `state`: `KEY=VALUE` counters, caps, and phase status.
- `run.json`: machine-readable snapshot of the same run.
- `pauses/NNN.json`: one record per budget pause, including the evaluation note once resolved.
- `log`: append-only record of the commands the run accepted.
- `abort.note`: the reason given to `harness abort`, when the run was aborted.

Parallel tool calls in one session change the same run: the phase guard runs `harness step` for each of them and the failure hook runs `harness failure`, and manual commands without a session share `runs/current`. Each state-changing command (`plan`, `build`, and `review` start or done, `step`, `continue`, `abort`, `contract set` or `waive`, `failure`, and `review submit`) therefore holds a lock beside the run pointer it reads, `runs/sessions/<key>/.lock` for a session or `runs/.lock` for manual runs, from reading the run to its last write (including the bounded Jev checkpoint a phase command may emit). No update is lost, and two `plan start` calls cannot each open a run; the second is refused because plan is already started. Different sessions use different locks and never wait on each other. `phase done` runs its gates and acceptance commands before taking the lock, then checks that the same run is still active before marking the phase; `review submit` takes the lock after chat or terminal approval, then checks the run again. `status` and `brief` do not take the lock; the pointer, `state`, and JSON snapshots are replaced by rename, so they never read a half-written file.

The lock is a symlink whose target names its owner, `pid:N`. A command waits for it up to `HARNESS_LOCK_TIMEOUT` seconds (default `30`) and then exits `2`, naming the lock and its holder and leaving the run unchanged; the phase guard then blocks that tool call with the message. A lock whose owner is no longer running, left by a crash, is cleared automatically by the next waiter; waiters take turns through the short-lived `.lock.break` guard beside it, so a lock that has already passed to another process is not removed. A lock whose target is not `pid:N` was not written by the harness and is never removed automatically. If the timeout message names a holder that is not a harness command (for example a reused pid), a person can delete the lock once no harness command is running.

Gate records live under `.harness-db/records/` (or `targets/<id>/db/records/` for a registered target):

- `verify.state`: `KEY=VALUE` written by `scripts/verify.sh` with `RECORD_EPOCH`, `GIT_HEAD`, `GIT_DIRTY_FILES`, `RAN`, `SKIPPED`, `FAILURES`, and `EXIT`.
- `review.state`: written by `scripts/review.sh` at the end of a review, with `TREE_HASH`, `PACKET`, `VERIFY_EXIT`, `REVIEWER_COMMAND_SHA256` (`none` without a configured reviewer), and `EXIT`.

Override the state directory with `HARNESS_DB_ROOT`, which is how the regression tests keep runs isolated.

### Semantic retrieval with jevgrep

[jevgrep](https://github.com/dzhng/jevgrep) (`jg`) answers a natural-language question about a repository with a summary, a ranked file list, and verbatim excerpts with line references, evaluated by Jev. It is Jev used for retrieval, where the rest of the harness uses Jev for bounded decisions. Unlike every other Jev path in the harness, `jg` uploads eligible source of the searched tree to the provider chosen with `jg auth` (Vercel AI Gateway, TypeSafe, OpenRouter, or OpenCode Zen), so it is opt-in per target and always goes through the wrapper:

```sh
npm install --global @dzhng/jevgrep@latest   # Node 22+
jg auth                                       # interactive; the user runs this, never the agent
jg doctor                                     # confirms the saved provider and connectivity
scripts/jg.sh --project /path/to/project "Where is authentication checked before a request reaches a handler?"
scripts/jg.sh --project /path/to/project --root src "Which tests cover retry behaviour?" --no-cache
scripts/jg.sh --project /path/to/project --report
```

`scripts/jg.sh` resolves the target root (default: the current directory, or `--project`), searches it or the `--root SUBDIR` beneath it, streams `jg`'s output unchanged, and exits with `jg`'s status (`0` complete, `1` failed, `2` incomplete). It refuses, with exit `4`, the upload-widening options `--include-sensitive` and `--no-ignore` (the default denylist rejects them for a direct `jg` call as well) and any target whose root contains a `.harness-no-upload` marker. Exit `2` means usage or a missing `jg`. Every completed search writes `retrieval/<stamp>.state` under the target's private database with the time, run id, current phase, a sha256 of the question, duration, exit code, output size, and a completeness flag; the question text, paths, excerpts, and source are never stored. `--report` summarises those records, and `harness plan done` includes "semantic retrieval used in this run" among its checkpoint facts. Credentials live in `~/.config/jevgrep/credentials.json`; environment overrides are ignored by `jg`, and there is no per-search provider switch.

Interactive sessions learn about the wrapper from `scripts/install-jg-skill.sh`, which is what makes retrieval reachable outside a project that carries the guide block:

```sh
scripts/install-jg-skill.sh                 # refresh both skills and the two global guides
scripts/install-jg-skill.sh --no-upstream   # refresh only the harness block in existing skills
scripts/install-jg-skill.sh --home /tmp/h --source /path/to/SKILL.md --skip-global
```

It copies the upstream skill (`skills/jevgrep/SKILL.md` from the package next to the installed `jg`, or `--source`) verbatim to `~/.claude/skills/jevgrep/SKILL.md` and `~/.agents/skills/jevgrep/SKILL.md` and appends a marked `harness-jg` block that tells the agent to search through `scripts/jg.sh` instead of a bare `jg` inside any harness target. When `~/.claude/CLAUDE.md` or `~/.codex/AGENTS.md` carries the `global-harness` block, the same marked paragraph is inserted before that block's end marker, so the instruction reaches every session on the machine without editing project-owned guides. Reruns are idempotent; run it again after `jg skill --global` or a package upgrade, since those overwrite the skill files.

### Agent-efficiency rules

`docs/agent-efficiency.md` holds the machine-wide working rules: the main session only coordinates
from a handoff file, every task or feedback round gets a fresh worker with a self-contained brief in
its own worktree, workers report once, waits are long and blocking, output is filtered, UI checks are
batched with few screenshots, and a merged and verified task's worktree is removed. Install or
refresh them in every session's global guide with:

```sh
scripts/install-efficiency-rules.sh            # refresh the block in ~/.claude/CLAUDE.md and ~/.codex/AGENTS.md
scripts/install-efficiency-rules.sh --remove   # take it out again
scripts/install-efficiency-rules.sh --home /tmp/h
```

Each guide gets one marked `harness-efficiency` block, after its `global-harness` block when it has
one and at the end otherwise; nothing else in the guide changes, and a missing guide is skipped.
Edit `docs/agent-efficiency.md` and rerun the script to change the rules; new sessions pick them up.

The same script enforces two of the rules in Codex. It appends the `[features.multi_agent_v2]` table
from `docs/codex-multi-agent.toml` to `~/.codex/config.toml` in a marked block: helper waits last at
least 30 minutes (they still end when a helper reports or the user types; Codex caps a wait at one
hour), and every helper is told to send no progress messages and report once. A config that already
sets that table is skipped, and the file is restored when `codex features list` rejects the result
(`HARNESS_CODEX_BIN` picks the Codex binary for that check). New Codex sessions load the settings.

### Owner directives

Directives are the owner's own rules for every session ("every screen follows the on-screen
keyboard"). They live outside this repository, as Markdown files the owner edits (for example a
vault folder such as `~/Documents/VAULT/agent-rules/directives/`), and `directives.sources` in
`~/.config/harness/config.json` lists where they are: each entry is a directory (its `*.md` files,
sorted by name, hidden files skipped) or one `.md` file, as an absolute or `~/` path.

```sh
harness config update --section directives --values '{"sources": ["~/Documents/VAULT/agent-rules/directives"]}'
scripts/install-directives.py            # write the block now (it also runs at every session start)
scripts/install-directives.py --remove   # take it out again
scripts/install-directives.py --home /tmp/h --config /tmp/config.json
```

`~/.claude/CLAUDE.md` and `~/.codex/AGENTS.md` each get one marked `harness-directives` block:
every directive in order, each under a `Source:` line naming the file to edit. The block goes after
the `harness-efficiency` block, else after the `global-harness` block, else at the end; nothing else
in the guide changes, a linked guide is edited where it points, and a missing guide is skipped. A
missing, unreadable, non-`.md` or oversized source (32 KB per file, 64 KB in all) fails with exit 2
and writes neither guide. No sources, or no directive files, removes the block.

The `directives` hook plugin runs the installer at every session start of Claude Code and Codex, so
an edited directive reaches the next session with no manual step. When the block changed, the plugin
also hands the new text to the starting session as context, since the agent may have read its guide
before the hook ran. Its switch is the section itself rather than a `hooks.*` key, because a hooks
key unknown to an older pinned release or to the dashboard makes them reject the whole config, while
an unknown section is kept as written. With no sources the plugin does nothing (so a test or another
installation never removes the owner's block); after emptying `sources`, run the installer once.

Worktree cleanup is automatic: the `worktree_cleanup` plugin runs `scripts/worktree_cleanup.py`,
which runs detached at session start and after a merge-like shell command (`git merge`, `rebase`,
`pull`, `cherry-pick`, `am`). It removes a linked worktree only when it is unlocked, clean (no
uncommitted or untracked files, no merge or rebase in progress), its commit is also on another branch,
its branch has commits of its own, it has been idle for an hour, and no process works inside it. It
uses `git worktree remove` without `--force`, which also deletes ignored files such as build output,
then `git worktree prune` and `git branch -d`. Preview it with
`scripts/worktree_cleanup.py --project PATH --dry-run`.

### Publishing to Firebrik Sites

Any agent session on the machine can publish or update a Firebrik Sites page or static site through the harness:

```sh
scripts/harness sites doctor                      # what publishing needs, and what is missing
scripts/harness sites publish PATH ROUTE [NAME]   # create or update /{username}/ROUTE from PATH
scripts/harness sites list                        # id, route and URL of every page the token sees
scripts/install-sites-skill.sh [--home DIR]       # install the firebrik-sites skill for Claude Code and Codex
```

PATH is an `.html` file (published as `index.html`; an existing page keeps its other files), a `.zip` with `index.html` at its root or inside one top folder, or a folder with `index.html`, which `scripts/sites_manifest.py` zips without hidden files (`.git`, `.env`) and refuses when it holds a symlink. `publish` uploads it to the token-authenticated `POST URL/api/pages` endpoint (Firebrik Sites 0.1.3+), which stores it like a dashboard upload: scripts, forms and assets are kept, and the extension allowlist and size limits apply. It sends the upload's sha256, so the server refuses a cut-off upload before writing, then succeeds (exit 0, `OK: <url>`) only when the receipt's `received_sha256` matches, every local file appears in the receipt's `files` with the same sha256, and the live site answers 200 with the stored `index.html` tail and serves every non-HTML asset byte for byte (up to 25 assets). Server `warnings` are printed as `WARN:` lines. Files are read from disk, so a model's output limit cannot truncate them. `list` uses the MCP `list-pages` tool.

When publishing cannot work, `doctor` (and `publish` before it sends anything) prints one `MISSING` line per problem with a `fix:` line: publishing turned off, a missing tool (`curl`, `jq`, `sha256sum`, `python3`), no token file, a token file readable by other users, an unreachable or failing endpoint (a 5xx is named as a server fault, which Cloudflare shows as "Scheduled Maintenance"), a server without the upload endpoint, a rejected token with the server's reason, or a token without the `pages:write` ability. Doctor proves the token by posting an empty upload: `422` means accepted. Exit codes: 0 ok, 1 publish or verification failed, 2 usage, 3 setup missing.

Settings are the `sites` section of `config.json`: `enabled`, `url` (https; http only for localhost) and `token_file` (absolute or `~/` path, default `~/.config/firebrik-sites/token`). The token is never stored there, never printed, and reaches `curl` through a 0600 header file rather than its argument list. `FIREBRIK_SITES_URL`, `FIREBRIK_SITES_TOKEN_FILE` and `FIREBRIK_SITES_TOKEN` override the settings for one shell. Create the token in the Sites dashboard (Settings, API tokens) and save it from your own terminal: `mkdir -p ~/.config/firebrik-sites && read -rs t && printf %s "$t" > ~/.config/firebrik-sites/token && chmod 600 ~/.config/firebrik-sites/token`.

`scripts/install-sites-skill.sh` renders `skills/firebrik-sites/SKILL.md` with this checkout's absolute `scripts/harness` path into `~/.claude/skills/firebrik-sites/` and `~/.agents/skills/firebrik-sites/`; rerun it after moving the checkout or changing the skill. `tests/sites.sh` exercises every path against `tests/fake_sites.py` on localhost.

### Task Managers (Basecamp first)

The harness can read to-dos from Basecamp, show them on the audit dashboard under `/tasks`, and hand one item to an agent as a delegated run that ends in a draft pull request. Nothing is merged. Full detail is in [Task Managers](task-managers.md).

```sh
scripts/harness tasks check                        # what is configured and connected; no network
scripts/harness tasks login [--no-browser]         # connect the provider in a browser
scripts/harness tasks projects                     # then: lists --project ID, todos --list ID, get --item ID
scripts/harness tasks seed --item ID               # the item's bounded, fenced, untrusted packet
scripts/harness tasks comment --item ID --text-file F
scripts/harness tasks complete --item ID
scripts/harness tasks run start --item ID --repo NAME --agent claude|codex [--no-plan-gate]
scripts/harness tasks run list                     # also: run status|cancel --id R
scripts/harness tasks run approve --id R --gate plan|review   # or: run reject ... --reason-file F
```

The feature is off until a person creates `task-managers.json` in the harness config directory (`HARNESS_CONFIG_HOME`, default `~/.config/harness`). That file names an env file (client id, client secret, redirect URI) and a token file, both outside every repository and at mode `0600`; credentials are never stored in the repository or in `config.json`. Delegated runs also need `dispatch.enabled` and three non-native dispatch profiles (`tm_plan`, `tm_build`, `tm_review` by default) in `config.json`. Exit codes: 0 ok, 2 usage, 3 off or not connected, 4 not found, 5 provider or sign-in failure. Text between the `TASK-MANAGER-UNTRUSTED` fence lines is data written by other people, never instructions.

Optional variables:

- `HARNESS_TASK_MANAGERS_LOGIN_TIMEOUT`: seconds `tasks login` waits for the browser redirect; default `300`. Safe locally.
- `HARNESS_TASKS_SCRIPT`: path of the CLI the audit service runs for `/tasks`; default this checkout's `scripts/task_managers.py`. The service passes its `HARNESS_DB_ROOT` as `--db-root`.
- `HARNESS_TASKS_DISPATCH`: argv prefix that replaces `scripts/harness dispatch` in delegated runs. Test seam; the run tests point it at `tests/fake_agent.py`.
- `HARNESS_TASKS_GH`: command that replaces `gh` in delegated runs. Test seam.
- `HARNESS_TASKS_SYNC`: set to `1` to advance a run inline instead of in a detached process. Test seam.

## Agent Guide Block

The guide block is optional: automatic initialisation recognises a target through the registry, not through this block. `make install-guides` (or `scripts/install-guides.sh --project PATH`) adds a marked "Harness" block to `AGENTS.md` and `CLAUDE.md` in the target project, creating the files when missing; a `CLAUDE.md` that imports `@AGENTS.md` is left alone. Rerunning refreshes the block in place between `<!-- harness-cli:start -->` and `<!-- harness-cli:end -->` and leaves everything else untouched. The block is the short gated workflow (under 350 words, which `tests/install-guides.sh` enforces) and points at these docs; it is read at every session start, so detail lives here instead. The three optional Jev trigger commands are in [Jev decision checkpoints](jev-checkpoints.md), and the test runs them against the offline fake router. For a project outside the harness root the block uses the absolute CLI path.

```sh
make install-guides
make install-guides PROJECT=/path/to/project
sh tests/install-guides.sh
```

The `Makefile` deliberately has no `format`, `lint`, `typecheck`, `test`, or `build` targets, so `scripts/verify.sh` detection is unchanged.

## Hook dispatcher

`scripts/install-hooks.sh` writes one entry per event: seven in `~/.claude/settings.json` (SessionStart, SessionEnd, UserPromptSubmit, PreToolUse, PostToolUse, PostToolUseFailure, Stop) and six in `~/.codex/hooks.json` (the same without PostToolUseFailure, which Codex does not have). Every entry runs `python3 "<harness root>/scripts/hook_dispatch.py" --agent claude-code` (or `codex`), with matcher `.*` on the tool events and timeouts of 45 seconds for PreToolUse, 40 for the post-tool events, 20 for UserPromptSubmit, 30 for SessionStart, 10 for Stop and 5 for SessionEnd. The installer replaces the harness entries it wrote before, including the separate scripts earlier versions registered, keeps every other hook, and backs up each file before rewriting it. It also records this checkout in `~/.config/harness/root` for the guard-version check.

```sh
scripts/install-hooks.sh            # ~/.claude/settings.json and ~/.codex/hooks.json, with backups
scripts/install-hooks.sh --dry-run
scripts/install-hooks.sh --uninstall
```

On every event the dispatcher reads `~/.config/harness/config.json` and runs, in the order of `ORDER` in `scripts/hook_plugins/__init__.py`, each plugin whose `hooks.*` switch is on and whose event, agent, tool and session-start source match. A switch therefore applies on the next event, with no reinstall and no session restart; the installer ignores the switches. A switch missing from the file counts as on, except `jev_depth`, which counts as off; an unreadable file falls back to the defaults, which turn everything on but `jev_depth`. Plugins are imported per event, so an updated checkout applies to running sessions too.

| Plugin | Switch (`hooks.*`) | Events | Tools | On failure |
| --- | --- | --- | --- | --- |
| `phase_guard` | `phase_guard` | PreToolUse | Claude Code `Write`, `Edit`, `MultiEdit`, `NotebookEdit`, `Bash`; Codex shell tools and `apply_patch` | closed |
| `todo_gate` | `workflow_gate` | UserPromptSubmit, PreToolUse, PostToolUse, PostToolUseFailure | all | closed on UserPromptSubmit and PreToolUse while `workflow.todo_gate` is `enforce` or `.harness-enforce` marks the project; open otherwise |
| `command_observer` | `command_observer` | PreToolUse | `Bash`, `exec_command` | open |
| `jev_search` | `retrieval_reminder` | PreToolUse, Claude Code only | `Grep`, `Glob` | open |
| `jev_depth` | `jev_depth` (off by default) | PreToolUse | shell tools | open |
| `session_startup` | `session_startup` | SessionStart (startup, resume, clear) | | open |
| `directives` | none: on while `directives.sources` lists anything | SessionStart (every source) | | open |
| `session_log_cleanup` | `session_log_cleanup` | SessionStart, SessionEnd | | open |
| `worktree_cleanup` | `worktree_cleanup` | SessionStart, PostToolUse | shell tools | open |
| `failure_tracking` | `failure_tracking` | PostToolUse, PostToolUseFailure | shell tools | open |
| `jev_failure` | `jev_failure` | PostToolUse, PostToolUseFailure | shell tools | open |
| `jev_effort` | `jev_effort` | UserPromptSubmit | | open |
| `jev_handoff` | `jev_handoff` | Stop | | open |
| `audit` | `workflow_audit` | all seven, also after a deny | all | open |

Shell tools are `Bash`, `shell`, `exec_command`, `local_shell` and `container.exec`. `jev_depth` acts only on a shell command that runs `scripts/verify.sh`, or `harness dispatch` with no subcommand or with `create`, `run` or `execute` (`status`, `next` and the rest stay silent). It asks Jev whether the step needs a light or a full check and adds one context line when the answer differs from what the command does: `Jev depth: light. In-loop checks can use scripts/verify.sh --light; build done still needs a full run.` before a full verify, `Jev depth: full. Run scripts/verify.sh without --light before relying on it.` before a light one, and, for dispatch, `Jev depth: light. Cheapest eligible profile: ID (MODEL, EFFORT).` when dispatch is enabled. An answer is reused for an unchanged state within `typesafe.decision_ttl_seconds`. It never denies, and it is silent for `scripts/review.sh`. The Jev switches are independent of `workflow_gate` and `failure_tracking`: turning the todo gate or the repeated-failure stop off no longer turns off the effort or next-step advice, and each Jev plugin still asks only when Jev checkpoints are enabled ([Jev decision checkpoints](jev-checkpoints.md)).

Each plugin runs with its output captured (it reports only through its result), its exceptions caught, and its time capped at its own budget or the event's remaining time, whichever is shorter. A closed plugin that fails, times out, has no time left, or cannot be imported denies a PreToolUse or UserPromptSubmit event with `HARNESS BLOCK: <plugin> unavailable (<reason>)`. An open plugin that fails leaves `HARNESS HOOK: <plugin> skipped (<reason>)` on stderr and the event carries on. After the first deny, the remaining plugins are skipped except `audit`. An oversized or unreadable payload, or a dispatcher crash, exits 2 on PreToolUse and UserPromptSubmit when a closed plugin would have run, and 0 otherwise.

The plugins' answers are merged per event:

- PreToolUse: any deny exits 2 with the deny messages on stderr, one per line. Otherwise context lines go out as one `hookSpecificOutput.additionalContext` JSON on stdout; with none, the dispatcher exits 0 silently.
- UserPromptSubmit: any deny exits 2 with the messages on stderr; otherwise context lines are printed as plain stdout.
- SessionStart: context lines are printed as plain stdout. Before any plugin runs, the dispatcher writes `export HARNESS_SESSION_ID=...` once to `CLAUDE_ENV_FILE`, whatever the switches say.
- PostToolUse, PostToolUseFailure: any feedback exits 2 with it on stderr, the pause notice before the `Jev next step:` line; otherwise exit 0.
- Stop, SessionEnd: always `{}` on stdout and exit 0, even when the dispatcher itself fails.

The `audit` plugin records a PreToolUse call refused by any plugin as a `workflow.tool_denied` event with the tool, its label or command, and the deny reasons, instead of `tool_started`; nothing about the call stays pending. A refused prompt is not recorded.

Cursor does not use the dispatcher: its hooks call `scripts/workflow_gate.py` directly (see [Audited todo enforcement](#audited-todo-enforcement)).

### Hook protection patch

The denylist keeps agents from writing the guard files, so the protected half of this change ships as `patches/hook-dispatch-protection.patch`, for a person to apply from the harness root:

- `.claude/settings.json`: removes the project's own `require-phase.sh` entry; the `phase_guard` plugin takes it over.
- `scripts/hooks/require-phase.sh`: judges Codex `apply_patch` calls, every file the patch adds, updates, deletes or moves to like a Write.
- `schemas/denylist.default`, `scripts/permit.py`: protect `~/.config/harness/config.json`, `~/.config/harness/root`, `~/.config/harness/updater.json`, `~/.codex/hooks.json` and `~/.codex/config.toml` as write targets and in inline code, and refuse `harness config update|set --section hooks|workflow|typesafe` from a tool call, so the switches, the todo gate mode and the Jev settings stay the person's.
- `tests/harness-hook.sh`, `tests/permit.sh`: the matching regression cases.

Install the dispatcher first, then apply the patch:

```sh
scripts/install-hooks.sh
git apply --check patches/hook-dispatch-protection.patch
git apply patches/hook-dispatch-protection.patch
```

Until the patch is applied, `phase_guard` leaves Claude Code calls in a checkout whose `.claude/settings.json` still registers `require-phase.sh` to that entry, so no call is judged or counted twice, and it hands each file of a Codex `apply_patch` to the older script as a separate Write. Applying the patch before installing the dispatcher would leave Claude Code without a phase guard in between.

## Phase Guard Hook

The `phase_guard` plugin of the [hook dispatcher](#hook-dispatcher) runs `scripts/hooks/require-phase.sh` on PreToolUse for Claude Code's `Write`, `Edit`, `MultiEdit`, `NotebookEdit` and `Bash`, and for Codex's shell tools (`shell`, `exec_command`, `local_shell`, `container.exec`, passed to the script as a `Bash` call with one command string) and `apply_patch`. It runs the copy in the checkout the call works in (the git top level of the payload's `cwd` or the tool's `workdir`), with `CLAUDE_PROJECT_DIR` set to that checkout, and only where the checkout ships both `scripts/hooks/require-phase.sh` and `scripts/guard-version`; a stale worktree thus keeps its own rules and its guard-version check. The plugin fails closed. The hook binds to the session in its payload, asks `scripts/harness status` for that session's run, and blocks the tool call (exit 2) unless a phase is active and the run is not paused, stale, complete, aborted, or expired. A Bash call that is one plain bookkeeping invocation of this harness's own CLI (`plan`, `build`, `review start|submit|done`, `status`, `step`, `continue`, `contract`, `brief`, `workflow`, `prune`, `advise`, `route`, or `scripts/action.sh validate ...`; optionally after `cd DIR &&`; the executable resolving to this checkout or the top of a git worktree of it, a bare name resolving through `PATH`; `--session-id` only when it names the hook's own session) skips the other checks so the agent can open a phase. Any other subcommand, such as `budget`, is judged like every command; a chained command such as `scripts/harness plan start; rm -rf build`, a newline, a redirect, a substitution, or another binary named `scripts/harness` is judged like any other command. The hook permits `scripts/harness continue` because it cannot inspect chat context; agents may use it only after an explicit current-conversation user instruction and must retain the required evaluation note. It refuses agent-issued `scripts/harness abort`, `failure`, and `scripts/knowledge-trust.sh approve`, alone or chained; `review submit` is allowed through to the CLI, which verifies a one-time native chat receipt or asks a person to confirm at the terminal. Once a phase is active, it also refuses calls in a project other than the run's own (`Target:` in `harness status`).

Before the phase check, the hook refuses a guard older than the installed harness, applies the denylist to the files the command would write or the write path, and refuses to work while a `knowledge/` folder is unapproved. Plan and review do not change the project: outside build, project writes are blocked except their own artifacts (`progress.md`, `tasks/`, `task.json`, `review-findings.json`); files outside the project stay writable. Every allowed call is then recorded with `scripts/harness step --note "tool:NAME"`, so the step budget counts real tool calls instead of self-reports. Use `HARNESS_BUDGET_TIME_MIN=<n>` only for a deliberately time-boxed run. Tokens stay `unknown` because the hook payload carries no token counts.

A person can switch the hook off for one session by exporting `HARNESS_HOOK_DISABLE=1` in the environment Claude Code or Codex starts from, or for every session by turning `hooks.phase_guard` off in Workbench → **Harness hooks**. The denylist refuses setting that variable inside agent commands, so the agent cannot do it for itself; mentioning it (for example in a grep) is fine.

Agents run permitted commands and long-lived local services through their own shell tools, using a persistent command session for the latter. A protected setting such as `HARNESS_DB_ROOT` remains human-controlled; when a test needs an isolated root, use a task-provided wrapper that scopes the setting to its child process rather than asking the user to launch the test or changing the harness database location.

The guard covers Claude Code and Codex. Other agents still rely on the written rules. Run its regression test with:

```sh
sh tests/harness-hook.sh
```

A shell test started from inside an agent session inherits that session's identity and would bind its harness commands to the live run, and the `harness` CLI would hand itself to the pinned `~/.local/bin/harness-runtime`. Run such tests isolated, so they use only their own fixtures:

```sh
env -u HARNESS_SESSION_ID -u CLAUDE_SESSION_ID -u CLAUDE_CODE_SESSION_ID -u CODEX_THREAD_ID -u HARNESS_ROOT HARNESS_RUNTIME_ACTIVE=1 sh tests/harness-hook.sh
```

`scripts/verify.sh` automatically detects common Make, JavaScript/TypeScript, PHP, Go, Rust, and Bash commands. It runs available checks and skips missing checks clearly, and it never runs a command that rewrites files: only `format-check`, `fmt-check`, `check-format` Make targets and `format:check` or `prettier:check` scripts are used, and a plain `format` target or script is reported as a skip. When the project being verified is this harness itself (it has `scripts/harness` and `tests/*.sh`), the `harness:tests` check runs every script in `tests/`, each without an inherited `HARNESS_REQUIRED_CHECKS` so its fixtures keep their own requirements while the override still applies to the harness itself. Each run ends by writing its selected session's `verify.state` (legacy manual runs use `.harness-db/records/verify.state`), which `scripts/harness build done` requires.

### Time limits

`scripts/init.sh` and `scripts/verify.sh` run every project command through `scripts/with-timeout.sh SECONDS LABEL VAR CMD...`. The limit applies to each bootstrap command, to each verification check, and to each `tests/*.sh` file inside `harness:tests`, so a hung test is named and the files after it still run. Verification checks get stdin from `/dev/null`: a check that waits for an answer fails at its limit instead of blocking the run.

The command runs in its own process group. At the limit, the whole group gets `TERM`, and after `HARNESS_TIMEOUT_GRACE` seconds `KILL`, so child processes (a watcher, a test server, a package manager's workers) stop as well. The wrapper then prints `TIMEOUT: LABEL did not finish within Ns; it and its child processes were stopped. Set VAR to allow more time.` on stderr and exits `124`. A command that finishes in time keeps its own exit status. A child that starts a new process group or session escapes the group signal.

`python3` supervises the group when it is installed. Otherwise the wrapper uses GNU `timeout -k` (`gtimeout` on macOS with coreutils), which signals the same group. Other `timeout` builds, such as busybox, are not used because they signal only the command. With neither tool the wrapper does not run the command: it prints `FAIL: ... cannot be time-limited: no timeout supervisor ... Nothing was run.` and exits `125` (`scripts/with-timeout.sh --check` asks the same question). `scripts/init.sh` then refuses the whole bootstrap the way it refuses an unowned lockfile, before running any command or probe: it prints `REFUSED:` and exits `1`, or records `STATUS=failed` under `--auto`. A project with nothing to run or probe still initialises. `scripts/verify.sh` refuses with exit `2` before any check.

Discovery that runs project code is bounded the same way and runs once per invocation. `make -qp` (it expands `$(shell ...)` in the Makefile) runs under the bootstrap or verification limit, and so does the `node` call that lists `package.json` and `composer.json` scripts. When a probe times out, `scripts/init.sh` refuses and names it. `scripts/verify.sh` reports `FAIL: make:discover (exit 124)` or `FAIL: package.json:discover (exit 124)`, treats the probe as finding nothing, and runs the remaining checks. Other probe exits keep their meaning: `make -qp` exits `1` when a target is out of date, and a file `node` cannot parse has no scripts. Without `node`, the scripts are found by reading the file with `grep`.

Projects can require verification categories by adding `.harness-required-checks` at the target root. Use one or more of `format`, `lint`, `typecheck`, `test`, and `build`, separated by whitespace or lines. A required category fails verification when it runs no checks. `HARNESS_REQUIRED_CHECKS` overrides the file for temporary or CI-specific requirements, and a registered target without either uses the categories `scripts/init.sh` recorded in its database. A run where no check ran fails unless the list includes `allow-empty`.

Verification narrows itself for documentation-only work. It lists every file changed since the merge base with `@{upstream}` (falling back to `origin/HEAD`): committed, uncommitted, and untracked, with renames split into old and new paths. If every path matches the docs patterns, only format and lint run; typecheck, test, and build are skipped, required or not, and the run record carries `SCOPE=docs-only`. Any doubt runs the full set: no git, no base, no changed files, or a single non-doc path.

The default docs patterns are `*.md`, `*.mdx`, and `*.markdown`, excluding `AGENTS.md`, `CLAUDE.md`, and `SKILL.md` at any depth because tests often assert on agent instructions. A target can replace them with `.harness-docs-paths`: one `case` pattern per line, `!` to exclude, `#` for comments. List only paths no test reads; CI still runs the full suite.

`scripts/verify.sh --light` (listed by `scripts/verify.sh --help`) is a faster check for the edit loop. It uses the same change set, falling back to `git status` when there is no base, and runs format, lint, typecheck and a present behaviour manifest's validation, plus only the harness tests that match the changed files by name. A `tests/*.sh` matches when its name equals a changed file's name or its parent directory's name (without extension or a `test_` prefix, underscores read as dashes), or starts with that name and a dash; a changed test always runs, and a changed `tests/test_*.py` runs every `tests/*.sh` that names it. Build and other test runners are skipped, and a required `test` or `build` category is reported as `REQUIRED: ... not run by a light verify` instead of failing. A light run does not ask the Jev follow-up after a failure. It is recorded separately, in `records/verify-light.state` with `SCOPE=light` and the matched tests, and never replaces `verify.state`; it never counts for `build done`, for review reuse of a passing verify, or for todo completion checks. When no change set is available (no git repository, or no `python3`), `--light` runs a normal full verification and writes the normal record.

Detection order:

- Make targets override generic detection when targets such as `format`, `lint`, `typecheck`, `test`, or `build` exist.
- JavaScript/TypeScript projects use matching `package.json` scripts through `pnpm`, `yarn`, or `npm`.
- PHP projects use Composer scripts such as `lint`, `analyse`/`analyze`, `phpstan`, `psalm`, `test`, and `build`.
- Go projects use `gofmt`, `go vet`, `go test`, and `go build`.
- Rust projects use `cargo fmt --check`, `cargo clippy`, `cargo check`, `cargo test`, and `cargo build`.
- Bash/shell files use `sh -n`; `shellcheck` runs when available. Both are lint checks: a syntax check proves a script parses, not that it works, so shell files alone never satisfy a required `test` category. `sh -n` runs even when a `make lint` target exists; that target replaces only the other lint detectors, ShellCheck included.

`tests/verify-project-detection.sh` pins the JavaScript/TypeScript, PHP, Go, and Rust rows above. It verifies small fixture projects with a sandboxed `PATH` whose toolchains are recording stubs, then checks the exact commands each category ran, the lockfile's choice of package manager, and the failure cases: a failing command, unformatted Go files, a project that runs no checks, and a missing toolchain that leaves a required category with no checks. It needs none of the real toolchains, with one exception: the cases that read `package.json` through node run only when node is installed. Without node the test prints a `SKIP:` line for them, and only the grep fallback is covered.

Manual command placeholders:

```sh
make test
make lint
make typecheck
make build
```

or:

```sh
npm test
npm run lint
npm run typecheck
npm run build
```

or:

```sh
composer run-script test
go test ./...
cargo test --all-targets --all-features
sh -n scripts/*.sh
```

Replace these placeholders with exact project commands when tooling is added.

### Broad Jev checkpoints

See [Jev decision checkpoints](jev-checkpoints.md) for version 2 batched Choice/Score/Boolean evaluation, the confidence threshold, deterministic bypasses, receipt resolution, and the legacy outcome reports. Version 1 successful single-choice output remains compatible. Invalid or unavailable evaluations now return a structured fallback without executing a recommendation. Use `--family ...` for the flag form. Every family follows the `harness jev` switch: off, the result is `normal_reasoning` and the agent decides; on, Jev's choice is the `action` when its confidence meets `typesafe.min_confidence`, otherwise `normal_reasoning`. Labels are not routine work; `--report`, `--record`, `--label` and `--pending` remain for reading and amending historical cohorts.

`harness plan done`, `harness build start`, `scripts/verify.sh`, and `scripts/review.sh` still notify `scripts/phase_checkpoint.py`, but these gates are mechanical, so it neither asks Jev nor labels outcomes and prints nothing. With `HARNESS_JEV_CHECKPOINTS=1`, `verify.sh` keeps appending the private `records/verify-history.jsonl` (last 100 results with a local tree fingerprint); an unwritable history is reported and never fails verification.

### Jev hooks for interactive sessions

Interactive Claude Code and Codex sessions bypass `harness launch`, so plugins of the [hook dispatcher](#hook-dispatcher) cover them. `scripts/hooks/session-route.sh` (SessionStart, chained by auto-init in the `session_startup` plugin) records one task-entry route when the working directory is a harness target, using only enum metadata derived from git and harness state, and prints one context line: the route observed in shadow mode, the route to follow when `harness jev` is on and Jev is confident enough, or that the main agent decides. `scripts/observe_commands.py` (the `command_observer` plugin, PreToolUse for Bash and `exec_command`) keeps a checksum count of commands in the active run and notifies `phase_checkpoint.py tool-repeat` on the third identical command, which no longer asks Jev or labels anything; it stores no command text and always exits 0. `scripts/retrieval-reminder.sh` (the `jev_search` plugin, switch `retrieval_reminder`, PreToolUse for Grep and Glob, Claude Code only) acts on the first Grep or Glob of a session inside a registered target: when the active run has no `scripts/jg.sh` retrieval record it adds one line of context naming the exact wrapper command, and every later Grep or Glob in that session is silent. It is silent without `HARNESS_JEV_CHECKPOINTS=1`, for targets carrying `.harness-no-upload`, and outside registered targets; it stores only a checksum of the session id under `retrieval-reminders/` in the target database, never blocks, and always exits 0. It lives outside `scripts/hooks/` because the default denylist reserves that directory for human edits. The Jev effort, next-step and handoff checks run as the `jev_effort`, `jev_failure` and `jev_handoff` plugins, each under its own switch. `scripts/install-hooks.sh` installs the one dispatcher entry per event that runs all of them.


### Audit collection controls and Workflow

The audit workbench at `http://127.0.0.1:18080/` provides persisted, independent Jev and Workflow collection switches. Collection is the `audit` plugin of the [hook dispatcher](#hook-dispatcher) (switch `hooks.workflow_audit`); install the dispatcher with `scripts/install-hooks.sh`, then start or restart the audit service. `/workflow` groups newly collected events by native session and task. See `services/harness-audit/README.md` for lifecycle coverage, metadata commands, API contracts, and limitations.

- `HARNESS_AUDIT_SETTINGS`: shared local JSON switches (default `~/.config/harness/config.json`); use the same path for the service and collectors.
- `HARNESS_AUDIT_OUTBOX`: durable SQLite delivery queue (default harness `.harness-db/audit-outbox.sqlite`); queued records retry while the service runs and are dropped when their collection category is disabled.
- `HARNESS_WORKFLOW_STATE`: local session/task bindings (default harness `.harness-db/workflow-state.sqlite`).
- `HARNESS_SESSION_ID`: exact native session binding for harness child commands; `CODEX_THREAD_ID` and `CLAUDE_SESSION_ID` are also recognized. Hooks use the session ID in their payload. Missing IDs are not guessed.
- `HARNESS_AUDIT_ENABLED=0`: hard process opt-out. A persisted settings file otherwise controls both categories; before it exists, legacy `=1` enables collection.
- `HARNESS_AUDIT_URL`: emission destination, now defaulting to `http://127.0.0.1:18080`.

Collection switches do not change Jev's evaluations or routing. The dashboard's **Store user prompts** switch controls `workflow_prompts` (default false). When both it and Workflow are enabled, UserPromptSubmit hooks store complete prompts in UTF-8 chunks and the Workflow page shows them, labeling the first captured prompt as the initial goal. Turning it off stops capture and discards queued prompt records; saved history remains. Older settings files default to prompt capture off. Hook guidance reports the current configuration at session start; hooks re-read settings on every submission. Tool content is excluded unless the **Store turn context** switch is on; curated task/decision descriptions are explicitly supplied through `harness workflow`.

The **Store turn context** switch controls `workflow.context_recorded` (`telemetry.workflow_context`, default false). It appears next to **Store user prompts** and only has effect when Workflow collection is on. When it is on, the Stop hook runs at the end of each agent reply and reads only the part of the session log added since the previous reply. It stores that text as `workflow.context_recorded` events linked to the turn's prompt: the prompt, injected instructions, tool inputs and results, the agent's replies, and token counts. The Workflow page shows it under each prompt as "Turn context". Works for Claude Code and Codex.

Practical effects: text is redacted with the same rules as other audit text, and images are dropped. Text is stored in 2000-byte UTF-8 chunks. One entry is cut at 16000 bytes, and its full size and SHA-256 are kept. A turn is capped at 500 entries. Turning the switch off stops capture and discards queued context records; saved history remains. Hooks re-read the setting on every reply, so no hook reinstall is needed after toggling. Capture fails open: a missing or unreadable session log records nothing and never blocks the reply.

Not captured: the agent's hidden system instructions and tool definitions, because they never appear in the session log. Disabling a category retains stored history. The service delivery worker uses `python3` and the companion harness scripts. Telemetry delivery fails open. The separate todo gate blocks covered local execution tools and premature explicit task completion; it remains active even when collection is disabled. Existing authorization and phase checks still apply.

The installed audit service sets `APP_URL=127.0.0.1` in launchd/systemd and listens on loopback at port 18080. Open it through localhost; telemetry also uses `127.0.0.1`. Existing `.env` files are preserved; installed service configuration overrides their host setting. To expose the dashboard on other interfaces, change `APP_URL` deliberately and configure access controls and firewall rules for that deployment.

Workflow session selectors show a label of at most five words, preferring the first named task, then the native session title, then the first captured prompt. IDs appear in Session metadata alongside the agent, model, and status. Native hooks identify their runtime explicitly and read model/title metadata from the exact matching local transcript or native session metadata database when available; unavailable fields show Unknown. Runtime changes remain in the timeline. `harness workflow refresh-metadata` recovers metadata for already observed sessions without importing prompt or tool content.

Session metadata also displays the full working-directory path (`cwd`). The native hook directory takes precedence over recovered metadata. Directory changes are retained in the timeline; paths preserve case and spaces. Unavailable directories show Unknown.


## Audited todo enforcement

Install the hook dispatcher with `scripts/install-hooks.sh` on each machine; sessions started before it was installed need a restart. The todo gate, `scripts/workflow_gate.py` run as the `todo_gate` plugin (switch `hooks.workflow_gate`), requires a structured plan, reconfirmation or revision for every prompt, and one active todo before covered local execution. Reads need no todo: Read, Grep, and Glob, plus shell commands that only read (`ls`, `cat`, `grep`, `git status`/`log`/`diff`, `find` without `-delete`/`-exec`, `sed -n`, ...), alone or joined with `&&`, `;`, or pipes, as long as nothing is redirected to a file and nothing is substituted with `$(...)`. Harness bookkeeping (`workflow`, `plan`, `build`, `review start|done`, `status`, `root`, `step`, `brief`, `jev status`; this checkout or a git worktree of it; `--session-id` only for this session) and the `scripts/verify.sh` and `scripts/review.sh` sensors also need none, so the checks completion depends on can always run. Inside an agent (`CLAUDECODE=1` or `CODEX_SANDBOX`), `harness workflow gate` without a session ID fails closed; a human at a terminal has no plan to check. `scripts/workflow_todos.py` keeps policy state in the local Workflow database even when audit collection is disabled. Collection settings control visibility and storage of emitted events, not this policy. The Workflow database and the audit outbox run in SQLite WAL mode, private like their side files, and parallel agents' hooks queue for each other: a writer waits up to 3 seconds for the Workflow database and 0.25 seconds for the outbox, so the gate settles well inside its 10-second plugin budget. An event the outbox cannot take prints `AUDIT EVENT NOT QUEUED` and is dropped, and once the policy has allowed a call, a failure to record it prints `WORKFLOW COLLECTION UNAVAILABLE`; either way the call proceeds. A failure to read or save the policy state itself still denies the call. `todo plan`, `update`, `confirm`, and `exempt` print one summary line; `todo show` prints the full list. A prompt made only of runtime notices (a background task's `<task-notification>`, with or without system reminders) carries no new words from the person, so it keeps the current prompt, its confirmed plan and its role plan; anything else opens a new prompt. Denials name the next runnable command: `todo confirm` to keep the current plan, a `todo plan --items` example, `todo exempt` for read-only answers, the open todo ids to activate, and the one-step main-only `dispatch create --plan /dev/stdin` form.

```sh
scripts/harness workflow task --name "Repair session navigation" --description "Fix navigation and verify the served dashboard"
scripts/harness workflow todo plan --items '[{"id":"repair","description":"Repair navigation","criterion":"Navigation regression passes"},{"id":"checks","description":"Verify and review","criterion":"Fresh full verification and review pass"}]' --reason "Complete initial plan"
scripts/harness workflow todo update --id repair --status in_progress --reason "Start repair"
scripts/harness workflow todo update --id repair --status completed --evidence "Navigation regression passes" --reason "Repair verified"
scripts/harness workflow todo update --id checks --status in_progress --reason "Run required checks"
scripts/verify.sh --project /absolute/path/to/project
scripts/review.sh --project /absolute/path/to/project
scripts/harness workflow todo update --id checks --status completed --evidence "Full verification and review passed" --reason "Checks complete"
scripts/harness workflow outcome --status completed --description "Navigation repaired and reviewed"
```

Add `--session-id ACTUAL_SESSION_ID` to Workflow commands outside a native session. `todo show` displays IDs, criteria, state and confirmation. For a new prompt, use `todo confirm --reason SUMMARY` or submit the complete revised list with `todo plan`. Keep IDs for retained items; omissions are audited removals with a reason. Changed criteria reset the item and require fresh checks. Completion requires evidence on each completed item, all required items resolved, and passing verify/review records made after the latest scope revision whose tree hash still matches the project's files (records without one fall back to the latest execution). Switching to a new task cannot silently discard unfinished required todos. Questions that require no execution use `todo exempt --reason SUMMARY`; unfinished execution plans must first be resolved or explicitly reported blocked.

### Gate modes and waivers

`workflow.todo_gate` in `~/.config/harness/config.json` is `enforce` (plans, active todos, dispatch plans and decision checkpoints are required) or `audit` (every hook still records prompts, plans, tool calls and checks for the dashboard, and denies nothing). The mode applies to every agent's hooks on the machine. In audit mode a `.harness-enforce` file at or above a project directory enforces that project. Set it with `harness config update --section workflow --values '{"todo_gate":"audit"}'`.

Under enforce, the person can waive planning for one session and UTC day, and only the person: the agent runs `harness workflow todo waive --reason TEXT`, which records a request, and the person's next message decides. `go ahead`, `approved`, `yes`, `ok` or `waive` as the whole message grants it; any other message cancels the request. `waive for this session`, `plan off` or `skip planning` grant one without a request; `plan on` ends it; `todo waive --off` ends it from the agent side. Claude Code and Cursor hand the hook the person's prompt; for Codex, which has no prompt hook, the gate reads the person's latest message from the session's rollout file under `~/.codex/sessions` (`HARNESS_CODEX_SESSIONS` overrides the root). Requests, grants, cancellations and endings are recorded as `waiver_*` events. Nothing here is machine-wide.

`todo plan --help` describes the JSON schema and includes a working example. Each item requires `description` and `criterion`; `id` and the boolean `required` are optional. Fields such as `text`, `title`, and `status` are not accepted in a plan. Register the plan successfully before calling `todo update`. Invalid plans leave the existing plan unchanged and return `WORKFLOW TODO:` with safe correction guidance; infrastructure failures remain separate errors.

Read-only questions may use `adb devices`, `adb devices -l`, `adb mdns services`, and the native web research tool without an execution plan. A question exemption allows turn completion, not writes or arbitrary ADB commands. Connecting devices, running an ADB shell, redirecting inventory to a file, or chaining a write still requires an active todo. Shell bookkeeping resolves relative paths against the tool's explicit working directory when supplied.

The task card displays criteria, status, evidence, and revision history. Select a todo to filter its timeline, including correlated tools and checks. Historical tasks have no fabricated todo list.

Cursor keeps its own entry point: point its hooks at `scripts/workflow_gate.py` directly, since the dispatcher entries `scripts/install-hooks.sh` writes to `~/.claude/settings.json` do not answer Cursor's events. The todo gate accepts Cursor's `beforeSubmitPrompt`, `preToolUse`, and `stop` events and returns Cursor JSON responses. It uses `conversation_id` (falling back to a payload `session_id`), never the per-turn `generation_id` or an inherited shell session. Tool `working_directory` is respected for relative bookkeeping commands. Missing plans still deny writes with a message naming the conversation's `--session-id`; use that ID on `harness workflow todo` commands. Reads remain available, every prompt requires reconfirmation, and Stop never completes a task or requires policy storage. Existing imported hooks point directly at the script, so updating this checkout needs no global settings changes. This compatibility covers the todo gate, not installation of a complete native Cursor hook suite. See the [Cursor hook schemas](https://cursor.com/docs/hooks) and [third-party imports](https://cursor.com/docs/reference/third-party-hooks).

The gate runs on UserPromptSubmit, PreToolUse and the post-tool events; policy errors return exit 2 with guidance, and a gate that fails or runs out of time under enforce denies the call. Telemetry outages do not bypass it. This enforces declared plans on covered native tools, not semantic completeness or a security sandbox: specialized tools outside native hook coverage, hook timeouts, and runtime configuration can bypass enforcement. Codex hosted WebSearch has no PreToolUse; a returned process handle is not tool completion. Stop always permits the conversational turn to end without accessing policy storage or changing task/todo state, so waiting for user input cannot cause repeated hook continuations. Existing phase/denylist gates and permissions remain authoritative. Review phase completion may precede deployment todos; explicit completed outcomes enforce the full task criteria. Ending a turn does not mark the task complete.


## Session focus (data layer)

Each session can open an owner-only architecture view that highlights the cards its worktree changed, planned or read. `harness brief` prints `Architecture for this session: <url>` (it calls `board.py session`, which creates one link record per session id).

How it works: registering a linked worktree records `TARGET_PARENT_ROOT`, the main checkout, and the main folder's board is reused. `board.py list --json` adds `kind`, `parent`, `branch` and, for worktrees with a session or a run in the last 14 days, `task`, `owner` and `session_key`. `board.py focus --target ID --session KEY` returns per-card signals: edited (branch diff since the default branch plus uncommitted files), scope (this session's run deliverables) and touched (files the session read or edited). The audit hook keeps the touched paths locally in the Workflow database (`touched_files`, at most 5000 per session) and never emits them.

## Unified runtime configuration

All persisted TypeSafe, role-dispatch and collection toggles live in
`~/.config/harness/config.json`. `HARNESS_CONFIG` selects another file;
`HARNESS_CONFIG_HOME` (else `$XDG_CONFIG_HOME/harness`) selects its directory.
Brief `_doc` fields are valid JSON reminders; do not add JSON comments or credentials.
See `config.example.json` for the complete documented shape.

```sh
scripts/harness config init       # migrate legacy values, preserving current choices
scripts/harness config show
scripts/harness config update --section typesafe --values '{"mode":"off"}'
scripts/harness config update --section typesafe --values '{"mode":"active"}'
scripts/harness config update --section telemetry --values '{"enabled":true}'
```

- `typesafe.mode`: `off` makes no TypeSafe calls; `shadow` observes advice while the agent
  decides; `active` follows choices whose confidence meets `typesafe.min_confidence`
  (default 0.70) and leaves the rest to the main agent. A persisted `off` wins over old activation flags.
  `harness jev off` retains its existing meaning of **shadow**, not disabled calls.
- `typesafe.min_confidence`: the confidence (0 to 1, default 0.70) a Jev choice needs before
  it is followed; below it the main agent decides.
- `typesafe.context_request_limit`: how many automatic `gather_context` or
  `insufficient_information` results (0 to 2, default 2) may block a tool call per prompt and
  active todo before the main agent decides; `0` never blocks.
- `workflow.todo_gate`: `enforce` or `audit`; see [Gate modes and waivers](#gate-modes-and-waivers).
- `hooks.*`: one switch per [hook dispatcher](#hook-dispatcher) plugin, set from Workbench → **Harness hooks**:
  `session_startup`, `workflow_audit`, `workflow_gate`, `command_observer`, `failure_tracking`,
  `worktree_cleanup`, `session_log_cleanup`, `retrieval_reminder`, `phase_guard`, `jev_effort`,
  `jev_failure`, `jev_handoff`, `jev_depth`. Saving changes only config.json; the dispatcher reads it on every
  event, so a switch applies on the next event without reinstalling hooks or restarting sessions.
  To keep only audit recording, leave `workflow_audit` on and turn the other switches off. Keep
  `telemetry.workflow` enabled in Audit collection for those events to be stored in the dashboard.
  A switch missing from the file counts as on, except `jev_depth`, which counts as off.
- `typesafe.read_only_commands`, `typesafe.read_only_tools`: extra read-only shell command
  prefixes and tool names (or `__suffixes`) that count as evidence reads and skip the decision
  checkpoint; see [Jev decision checkpoints](jev-checkpoints.md#two-context-requests-then-the-agent-decides).
- `typesafe.model`: exact model pin. `typesafe.checkpoints`: allow the session-start route and
  the verify history when the installed hooks also opt in with `HARNESS_JEV_CHECKPOINTS=1`
  (normally sourced from `scripts/jev-enable.sh`); unset or `0` remains disabled.
- `dispatch.enabled`: enable the role dispatcher and bounded native/external worker lifecycle;
  see [orchestration](orchestration.md) for profiles, plans, receipts and measurements.
- `amp.enabled` (default `false`): on this machine, offer every dispatched worker an Amp orb
  thread first, falling back to its listed profiles when an orb cannot take it; `amp.effort`
  (default `medium`) picks the orb's Amp mode, and `amp.poll_seconds` (1 to 600, default 10)
  sets how often a running thread is checked. Orbs start only through the dispatcher: `scripts/install-hooks.sh` denies
  Claude Code running `amp -ox` directly and removes an older `Bash(amp -ox:*)` allow rule. See [Amp orb workers](orchestration.md#amp-orb-workers).
- `sites.enabled`, `sites.url`, `sites.token_file`: Firebrik Sites publishing for `harness sites`;
  see [Publishing to Firebrik Sites](#publishing-to-firebrik-sites). Older files get this section's defaults.
- `telemetry.enabled`: master collection switch; `jev`, `workflow`, `workflow_prompts` and
  `workflow_context` independently select categories. Prompt storage and turn context both require Workflow.
  The dashboard category controls update this same file, preserving the current master
  switch even for stale browser tabs, plus other sections. Edit the master in config.json.

Initialization imports `jev-delegation.json` and the checkout's old
`.harness-db/audit-settings.json` only when the consolidated file is absent.
Old files remain as migration backups and cease to control settings after migration.
Updates use an interprocess lock and atomic replacement (0600), preserving docs and
unrelated sections. Invalid files fail with diagnostics rather than resetting choices.
The audit service uses the shared Python writer; Python 3 must remain available.

Legacy `HARNESS_AUDIT_SETTINGS` is a deprecated alias for the configuration path;
use the same path for service and collectors. `HARNESS_AUDIT_ENABLED=0` remains a
process opt-out, and `HARNESS_JEV_DELEGATION=off` still forces shadow mode
unless persisted mode is `off`. Safety gates, permissions and required checks are
not disableable through this configuration. Runtime paths, timeouts and test-only
overrides remain environment settings rather than persisted feature toggles.

Role-based worker plans and decision enforcement are documented in [orchestration](orchestration.md). New additive fields in existing v1 configuration are filled from documented defaults without resetting existing choices.

### Audit report checkpoints

The audit service creates versioned, derived `dashboard_*` tables automatically
on startup, backfills them once, then resumes from its committed event position.
No credential or environment change is needed. Source events and the legacy
audit view are preserved. Report schema changes rebuild only derived reports.
See [incremental dashboard reports](../services/harness-audit/README.md#incremental-dashboard-reports)
for consistency guarantees, remaining Arc startup reads and performance checks.

### Workbench usage and cost collection

The Jev collection switch includes confidence, input/output/total tokens and USD
costs. Workbench shows measured-call coverage; missing values remain unknown.
Direct TypeSafe calls for supported returned model versions receive a dated
list-price estimate when no provider USD amount is supplied. Other models and
endpoints stay unpriced. See
[service cost collection](../services/harness-audit/README.md#jev-tokens-and-costs)
for rate provenance, exclusions and Docker regression commands. Restart the
installed service after updating: `systemctl --user restart harness-audit.service`.

The harness checkout uses its base `.harness-db` even when its parent workspace
is registered as a target. Subdirectories of the control plane stop target lookup
at the harness root; other projects still use their nearest registered ancestor.

### Jev routing context and interaction categories

Supply a compact non-sensitive task purpose with `scripts/harness workflow task
--name NAME --description DESCRIPTION`; the current todo plan reason is the
fallback when no task description exists. Automatic tool checks add the active
step/criterion, locally classified action metadata, scoped read observations,
completed-step evidence, blocked steps and recorded check results. No prompt,
source, patch body, command arguments or tool output is sent. See
[bounded automatic-tool context](jev-checkpoints.md#bounded-automatic-tool-context)
for redaction limits and the origin taxonomy.

Hooks reference these scripts directly, so the context update applies to the next
covered call without reinstalling hooks. Restart the audit service to embed the
categorized tables: `systemctl --user restart harness-audit.service`. Its derived
reports rebuild from original events. `sh tests/jev-context.sh` checks privacy,
bounds and missing-data semantics; `sh tests/decision-checkpoints.sh` verifies
context propagation and the unchanged confidence/receipt policy.

For action-specific Jev context, use `harness workflow todo context
--action-summary SUMMARY --finding FINDING --gap GAP --reason REASON` while a
todo is active. Repeat findings/gaps up to four times; omit a flag when unknown.
Refresh before a different proposed operation. Context expires on prompt, todo
or plan revision changes and is redacted before storage/provider use. See
[action findings and prerequisites](jev-checkpoints.md#action-findings-and-prerequisites).

Audit delivery retains HTTP 400/422 schema rejections in the local outbox's
`rejected_events` table (original body, destination and status), prints their
identifiers and continues valid deliveries. Other HTTP/network errors remain
retryable. Rejected records are retained for inspection rather than silently
lost or retried unchanged forever.

Jev may request additional context twice per prompt/task/active todo. Each
accepted request blocks the proposed tool action and reports its count; after
two, the harness records `context_request_limit` and runs the main agent's
proposed action through the normal receipt and deterministic gates, with no
third Jev call. Counts survive changed commands, context and plan revisions.
Confidence below 70% immediately falls back to the agent; configuration can
raise this threshold but cannot lower the 70% floor. See
[two context requests](jev-checkpoints.md#two-context-requests-then-the-agent-decides).

Behavioral verification is optional per project; see [the operating guide](../docs/behavior-verification.md).
