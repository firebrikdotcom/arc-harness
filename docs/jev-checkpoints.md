# Jev decision checkpoints

Use Jev first when a bounded judgment remains after explicit instructions and deterministic evidence. Do not decide an agent baseline before asking. Permissions, user choices, required verification and known failures remain deterministic; Jev cannot override them.

## When Jev is asked

The harness asks Jev automatically at real choices between a few options that a sentence or two of redacted facts can describe. Agreement on labeled samples from earlier question versions of each family is shown where it exists; it is a historical sample, not a guarantee for the current questions.

| Moment | Where | Family / origin | What the agent sees | Labeled sample |
| --- | --- | --- | --- | --- |
| New prompt | `UserPromptSubmit` (`jev_effort` plugin, `workflow_gate.py`) | `reasoning_allocation` / `prompt_routing` (`prompt-routing-3`) | `Jev effort for this prompt: direct or think_deeper` | 62% |
| First broad search in a session (Claude Code) | `PreToolUse` (`jev_search` plugin, `retrieval-reminder.sh`) | `evidence_selection` / `search_selection` | `retrieval` strengthens the semantic-retrieval reminder; `targeted_search` silences it | not yet measured |
| Todo plan recorded | `harness workflow todo plan` | `prioritization` / `plan_prioritization` | `Jev suggests starting with ID: step` (two or more open steps) | not yet measured |
| Failed shell command | `PostToolUse`, `PostToolUseFailure` (`jev_failure` plugin, `failure_budget.py`) | `progress_assessment` / `failure_followup` | `Jev next step: retry, fix, investigate or ask_user` | 87% |
| Failed verification | `scripts/verify.sh` | `progress_assessment` / `verify_followup` | the same next-step line before `Verification failed.` | 87% |
| `scripts/verify.sh` or `harness dispatch` (no subcommand, `create`, `run` or `execute`) about to run | `PreToolUse` (`jev_depth` plugin) | `reasoning_allocation` / `verification_depth` | `Jev depth: light` or `Jev depth: full` for verify, only when Jev's answer differs from what the command does; `Jev depth: light. Cheapest eligible profile: ...` for dispatch | not yet measured |
| Review findings submitted | `harness review submit` | `evidence_assessment` / `review_grading` | `Jev grades finding N as ...` where Jev disagrees with the reviewer | 69% |
| End of each turn | `Stop` (`jev_handoff` plugin, `workflow_gate.py`) | `handoff_assessment` / `handoff_check` (`handoff-check-3`) | nothing: recorded only (shadow), because labeled agreement was 0–22% | 0–22% |
| Worker dispatch and task launch | `role_dispatch.py`, `agent_launch.py` | `worker_selection`, `task_routing` | the selected profile or route | not yet measured |

Every moment runs only when `HARNESS_JEV_CHECKPOINTS=1`, `typesafe.mode` is `active` and `typesafe.checkpoints` is true. The hook moments also need their plugin's switch in `config.json`: `hooks.jev_effort`, `hooks.retrieval_reminder`, `hooks.jev_failure` and `hooks.jev_handoff` (all on by default), and `hooks.jev_depth` (off by default; see [Hook dispatcher](setup.md#hook-dispatcher)). They no longer depend on `hooks.workflow_gate` or `hooks.failure_tracking`: with the todo gate or the repeated-failure stop off, the advice still comes, and a flipped switch applies on the next event. Each asks once with a 5-second timeout and one attempt. A choice below the confidence threshold, or any error, is silent and the agent decides. The answer is advice: it never changes a gate, a stored finding or an exit code. Facts are the curated task purpose and active step (redacted by `jev_context.summary`), plan counts, last verify/review status and fixed action labels. Prompts are reduced locally to their shape: word count, question or instruction, number of separate asks, number of file paths or names, whether the opening refers back to earlier conversation, and whether text or code was pasted. At the end of a turn the handoff check adds the count of uncommitted changed files and whether the final reply ends with a question, read locally from the Stop payload or the transcript tail. The depth check sends the command kind (verify or dispatch), the run phase, counts of changed files, changed non-documentation files and harness tests matching them, the last verify result and the plan step counts; for dispatch it adds the number of workers in the plan and how many have write access. It is silent for `scripts/review.sh` and for dispatch subcommands such as `status` and `next`, reuses an answer for an unchanged state within `typesafe.decision_ttl_seconds`, never blocks, and `build done` still needs a full verify run. Commands, file paths, prompt and reply text, source, tool output and review evidence text are never sent.

Confidence behaves like the margin between Jev's top two choices, so a checkpoint only clears the threshold when its facts tell the choices apart. Prompt effort originally sent a word count alone and split almost evenly between `direct` and `think_deeper`. The handoff check sent plan counts alone. Session start sent a hardcoded `scope_unclear` before any request existed and scored 0.54–0.66 in every session. It now sends `uncertainty_reason: none`, so a deterministic rule routes it to `default` and Jev is not asked; `session_routing` records remain only from earlier sessions.

Adding facts was not enough on its own (`prompt-routing-2` and `handoff-check-2`): the prompt check's mean fell to 0.50 because the facts did not map onto choices described as "routine" versus "ambiguous". Replaying the recorded fact sets showed what does work, and version 3 of both checks uses it:

- Send only known facts. A fact whose value is `unknown`, or an empty plan, reads as ambiguity; the prompt check sends `Task in progress: yes` or `no` instead.
- Describe each choice in terms of the facts that are sent, and say which wins when they conflict. `think_deeper` means two or more separate asks, pasted text or code, or more than 40 words with no task in progress, and it wins over referring back; `direct` means none of those. The handoff choices name open or blocked steps, failing checks and whether the final reply ends with a question.
- Offer only choices that can be picked: `delegate` was dropped, since Jev never chose it in any recorded call.

On the 12 recorded prompts the mean rose from 0.50 to 1.00 with every call above the threshold, and seven constructed prompts (broad, pasted, long, two-sentence, short follow-up, single ask, single ask referring back) were all routed as intended. On the 9 recorded handoffs the mean rose from 0.80 to 0.94. With criteria this explicit, Jev mostly applies the stated rule: its confidence then says the facts matched one description cleanly, not that it found something the rule misses. The agent still sees the plain advice text in `EFFORT`, not the criteria. A failed read-only inspection such as `grep` is not triaged, because it usually means no match. Shared code: `scripts/jev_moments.py`.

Do not ask per tool call: the automatic tool check (`typesafe.enforce_decisions`) mostly fell below the threshold (median confidence 0.38 in the largest measured cohort) and its confident answers were mostly requests for more context, so it delayed work more than it decided. Permissions, destructive actions and required checks never go to Jev.

## Decision flow

1. Supply a compact, redacted goal, relevant facts and allowed choices. Never send credentials, personal data, source files, raw prompts or full diffs.
2. In active mode, accept a valid Jev recommendation only when its reported confidence is at least `typesafe.min_confidence` (default `0.70`). Confidence is self-reported, not measured accuracy.
3. Below the threshold, the main agent decides. Low, missing or malformed confidence, model drift and provider errors return `normal_reasoning` with `needs_reasoning: true`, and only then does the agent reason about the choice. Where the agent has already expressed that decision, the harness records it instead of asking again: a tool hook runs the tool call the agent proposed, dispatch uses the first profile the agent listed for a worker, and the task-entry launcher keeps the agent's default launch command.
4. Reuse the receipt for unchanged state. A changed prompt, plan, evidence, model, threshold or choice set requires a fresh evaluation.
5. Record execution results where the lifecycle requires them. Do not run an accuracy comparison or label correctness as routine work.

```sh
scripts/harness advise --family evidence_selection \
  --goal "Choose the next useful source of evidence" \
  --fact "One candidate symbol is known; its current source is unread" \
  --choice inspect="Read the candidate source" \
  --choice trace="Trace a related caller"
```

Three useful moments to ask, in flag form. Keep goals, facts and choices redacted: no paths, source, question text, credentials or personal data.

- Before the first broad Grep or Glob in an unfamiliar target: `scripts/harness advise --family tool_selection --goal "locate the code for one task" --choice grep="targeted grep" --choice retrieval="one semantic retrieval first" --fact "target unfamiliar"`
- Before settling a review finding's severity: `scripts/harness advise --family evidence_assessment --goal "grade one review finding" --choice blocker="blocks merge" --choice major="fix before handoff" --choice minor="follow-up" --fact "finding reproduced: yes"`
- Before a handoff with unresolved failures or skipped checks: `scripts/harness advise --family handoff_assessment --goal "decide whether to hand off" --choice hand_off="hand off with the gap stated" --choice keep_working="fix first" --choice ask_user="user decision needed" --fact "failing checks: 1"`

The `--fact` values are examples: replace each with the real redacted fact. Take the returned `action` when it is a choice; when it is `normal_reasoning`, you decide.

`advise --context CHECKPOINT.json` supports batched independent typed questions. For a v2 checkpoint, omit `checkpoint.baseline_action`. Legacy baseline fields remain readable for compatibility but are not needed for the active flow. Dependent questions need fresh evidence.

## Explicit execution receipts

`harness decision evaluate --input DECISION.json` records a scoped decision with `family`, `goal`, `facts`, `choices`, `scope` and `state`. Bind scope to the current Workflow prompt and plan revision. Claim an accepted action with `decision consume` using its exact scope, state and action fingerprint; report observed execution with `decision outcome`.

When a receipt requires agent reasoning, resolve it after that reasoning:

```sh
scripts/harness decision resolve --id RECEIPT_ID --session-id SESSION_ID \
  --action CHOSEN_ORIGINAL_OPTION --reason "Concise evidence supporting this choice"
```

Resolution is available only for a fresh escalated receipt and an original option. It cannot override an accepted Jev recommendation. Re-evaluating unchanged context reuses the resolution with `action_source: agent_after_escalation`, preferring it over any unresolved copy. Tool hooks and dispatch resolve their own escalations with the agent's proposed action, so nothing waits on a manual resolution; the receipt still records the confidence, the escalation reason and who decided.

## Modes and deterministic gates

`harness jev on|off|status` controls delegation. Active mode follows eligible confidence-gated recommendations. Shadow mode observes advice while returning normal reasoning; it does not require an agent baseline or accuracy labels. Explicit off mode makes no provider calls. Configured model pins, operator controls and existing permission gates still apply.

Mechanical phase, verification, review and repeat-command seams no longer request predictions or create automatic correctness labels. Their actual checks and gates still run. Session-start routing remains available for eligible judgments.

## Measurement

Workbench plots daily mean Jev confidence from genuine valid recommendation samples, in the selected browser timezone. It leaves out `legacy_advice`: calls sent with no checkpoint, which record that family and choose among unnamed labels. They were about two-thirds of recent calls and set the line on their own; the groups table still lists them. Missing confidence remains unknown; zero is a valid sample. The chart does not join agent choices or correctness labels. It is confidence, not observed accuracy.

Private decision and advice records retain confidence, timings and available usage. Historical events, manual outcome APIs and legacy reports remain readable for compatibility; they are not prerequisites for accepting a new recommendation. No pilot accuracy batch is required for the intended active flow.

## Bounded automatic-tool context

Automatic tool checks now use `tool-decision-4` / `tool-context-2`. The local
`scripts/jev_context.py` builder supplies the curated task description (or plan
reason), current plan purpose, active todo and criterion, action intent, completed
step evidence, blocked steps, recent read-result kinds/statuses, and recorded
verify/review results. Unknown values stay unknown. Agent-recorded evidence is
identified as such; read counts and returned tools do not prove correctness, and
old checks are not asserted fresh. Provide a short non-sensitive purpose through
`harness workflow task --name ... --description ...` and the todo plan's `--reason`.

Shell inputs are parsed locally into fixed action labels; arguments and command
strings are not sent. Patch headers yield only artifact types, operation kinds
and counts. Source, diffs, tool output, captured prompts, transcript contents and
repository paths are excluded. Curated prose is bounded and redacted for common
credential, contact, address and name patterns; multiline/code-like bodies are
withheld. Redaction is pattern-based, so agents must never put personal data or
secrets into task/todo purposes or evidence. The existing provider-input rejection
remains a second check. This context does not authorize actions or waive gates.

Audit events record `interaction_origin` and `context_version`, not the new prose
facts. Origins are `automatic_tool`, `explicit_decision`, `direct_advice`,
`worker_selection`, `session_routing`, and `task_routing`. Workbench and grouped
APIs separate those origins and context versions alongside the existing family,
question, policy and model dimensions, with confidence samples/means and the
existing usage/cost coverage. Historical origins remain unknown; original events
are not rewritten. New measurements must establish any improvement—more context
is not a claim of greater confidence or correctness. The threshold stays at 70%.

### Action findings and prerequisites

Before an action whose purpose or evidence is not apparent from tool metadata,
provide curated context for the active todo:

```sh
scripts/harness workflow todo context \
  --action-summary "Store absent provider costs as unknown" \
  --finding "Inspected provider responses omit the optional cost field" \
  --gap "Dashboard rendering for missing values remains unverified" \
  --reason "Describe the next proposed behavior change"
```

Replace this context before a different proposed operation. It is scoped to the
current prompt, active todo and plan revision; a new prompt, todo transition or
plan revision makes it unavailable. Starting a new task clears it. Findings and
gaps are optional repeated flags, limited to four each and 180 characters after
redaction; the behavior summary is limited to 220 characters. Supply only
non-sensitive prose, never raw source, diffs, commands, output or personal data.
The local context is redacted before storage and again before provider use.
Audit events record only that context was updated, not these new prose fields.

Automatic inputs identify inspection, implementation, verification, publication
or unknown action types using local tool metadata. These are observations, not
authorization. Agent-supplied findings remain explicitly unverified; an omitted
gap means none was reported, not that prerequisites are satisfied. Generic read
success cannot establish what evidence proves.

`tool-context-2` / `tool-decision-4` evaluates sufficient immediate support,
a specific missing prerequisite resolvable by a read, or
`insufficient_information` when the action/findings are underspecified. In active
mode a confident insufficient-information result requests the command above;
a confident gather-context result requests relevant reads. The existing 70%
threshold, below-threshold main-agent decision and deterministic gates remain.
Checks that can only follow the action remain later obligations. Versioned
Workbench cohorts distinguish these calls without rewriting historical events.

### Two context requests, then the agent decides

Automatic tool checkpoints may enforce at most **two** Jev requests for more
context per native session, prompt, task and active todo. Both `gather_context`
and `insufficient_information` consume the same budget. The first two accepted
requests block the proposed call and show `context request 1/2` or `2/2` with
instructions to supply findings or perform relevant reads. If Jev accepts the
revised action earlier, it proceeds without asking unnecessary questions.

The next execution attempt after two requests uses the main agent without a
third Jev call. Its receipt records `context_request_limit` and the normal
agent-resolution/claim/outcome lifecycle. It is not permission to skip a todo,
phase, authorization, failure-handling rule or required verification.

The counter persists privately under `decisions/context-rounds/`, protected by
an interprocess lock. Cached retries count too, so identical repeated calls
cannot form an endless denial loop. Changed commands, reads, supplied findings,
plan revisions and hook-process restarts do not refill the budget. A different
prompt, task or active todo gets its own budget; returning to an earlier todo
within the same prompt retains that todo's count.

`typesafe.context_request_limit` (0 to 2, default 2) lowers that budget. At `0`
no automatic `gather_context` or `insufficient_information` result blocks a
call: the main agent decides on the first attempt and the receipt still records
`context_request_limit`. Use it when the checkpoint has been blocking the very
reads that would supply its context, such as a connector search whose result is
the missing evidence.

Reads never reach the checkpoint. Besides the built-in read tools and read-only
shell commands, `typesafe.read_only_commands` lists extra read-only shell
commands as word prefixes (for example `career-scheduler phone text` or
`gog gmail search`) and `typesafe.read_only_tools` lists extra read-only tool
names or `__suffixes` (for example `search_threads`). Both count as evidence
reads and skip the decision seam. Never list a command or tool that submits,
writes, sends or deletes: the lists are trusted as declared.

Below **70%**, with missing/invalid confidence, or when Jev is unavailable, the
agent decides immediately without consuming a context request. A configured
confidence threshold may be stricter than 70%, but cannot lower that floor.
This floor applies to explicit advice, decision receipts and task-entry routing.
Policy cohorts now use `decision-3`; context/question versions remain unchanged
because the provider question did not change.

## Codex as the decision provider (available, not in use)

Decisions go to Jev. A second provider, `scripts/codex_router.py`, can answer the
same questions with the signed-in Codex plan instead, but it is switched off.
On 2026-10-30 we decided to keep Jev, because each Codex answer uses about
37,000 tokens of the plan's usage allowance. A Jev call uses far fewer tokens
and costs a fraction of a cent.

Reconsider the Codex provider if the TypeSafe key is unavailable, if Jev pricing
rises, or if the Codex allowance has room to spare.

### What was measured

- Three test questions on 2026-10-30, with `gpt-6.1-sol` at low reasoning effort,
  each took 5 to 11 seconds and used 37,000 to 38,000 input tokens and about 25
  output tokens.
- Almost all of those input tokens are Codex's own fixed instructions and tool
  descriptions. Skipping the user configuration and rules
  (`--ignore-user-config --ignore-rules`) saved only about 1,000 of them, so
  they cannot be trimmed from the harness side.
- A real `harness advise` call through Codex was evaluated and delegated with
  confidence 0.99. `harness decision` loads the router through the same code
  path.

### How to switch to Codex

Setup steps are in `docs/setup.md`, under `HARNESS_TYPESAFE_ROUTER`. In short,
set `HARNESS_TYPESAFE_ROUTER` to `scripts/codex_router.py`,
`TYPESAFE_MODEL=codex:<model>` and `HARNESS_JEV_TIMEOUT=60`. Unset all three to
return to Jev. The pin must start with `codex:`, so a stray Jev pin fails
clearly instead of sending a Jev model name to Codex.

### Design notes

- The router keeps the TypeSafe router interface (`post_json`, `api_url`,
  `pinned_model`, `resolve_api_key`, `redact`, request logs), so no harness
  caller changed. It reuses the TypeSafe skill's redaction and log helpers, so
  that skill must stay installed.
- Each question runs one `codex exec` in an empty scratch directory with a
  read-only sandbox, `--ephemeral` and an output schema built from the
  questions. The harness and agent-session variables are removed from its
  environment, except `CODEX_HOME`, which keeps the login.
  `HARNESS_AUTO_INIT=0` stops the child from registering a target, and a marker
  variable refuses nested decision calls.
- The response records the requested `codex:` model and the token counts, and
  no dollar cost: usage counts against the plan, not a bill.
