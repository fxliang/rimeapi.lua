---
name: rime-assistant
description: Use the Rust rime-assistant TUI or CLI to copy specified Rime user/shared sources into a reproducible workspace, modify schemas with AI, run isolated acceptance tests, and export changes without touching live data.
---

# Rime schema editing workbench

Use the bundled `rime-assistant` (`rime-assistant.exe` on Windows). An external
coding agent can use this workflow without a built-in AI API account.
Read [the guide](../../docs/rime-assistant.zh-CN.md) for suite format,
limits and security boundaries. Also read
[rime-schema-edit](../rime-schema-edit/SKILL.md) and
[schema-tester](../schema-tester/SKILL.md) for patch/regression practices.

## Inputs and trust

Launch the binary with **no arguments** for a conversation with an always-active
input box. Enter sends; a leading `/` immediately shows a filterable menu.
Left/Right move by grapheme; Up/Down move between wrapped input rows. Home/End
move to the logical line ends; Backspace/Delete edit at the cursor. Alt+Enter
inserts a newline. With an empty composer, Up recalls prior user inputs.
For terminals that inject clipboard text as ordinary keystrokes, Ctrl+P toggles
safe paste mode: Enter only inserts newlines; Ctrl+S explicitly sends. Fast legacy
multiline paste bursts are also coalesced, but timing cannot identify slow pastes
reliably. Use safe paste mode when bracketed paste is unavailable.
While an LLM request is active, Esc cancels that request without clearing the
current draft. Cancelled replies/proposals are discarded; other background
operations (tests, write-back) are not cancelled by this shortcut. Closing the
HTTP connection does not guarantee the provider stops generation or billing.
Use `/provider`, `/model` or `/settings` for API configuration and `/directories`
to import resources only when needed. No scheme selection or initial form is required.
Diffs, replies and reports appear in one conversation; writes and code execution
have separate clickable Confirm/Cancel cards in the conversation, not in the
composer. The composer remains editable; Enter on nonempty input submits a new
message and supersedes the old permission. Empty-input Enter confirms, Esc cancels.
On Unix, Ctrl+Z restores the shell terminal and suspends the TUI; `fg` resumes
with the draft and dialogs preserved. A job-control-capable interactive shell is required.
The built-in AI sends only skill names/descriptions initially. It requests relevant
skill bodies through exact catalog paths such as `skills/schema-tester/SKILL.md`;
`--skill` adds catalog entries, not unconditional prompt text. No recursive loading.
Passing draft tests automatically offer a separate live write-back confirmation.
Click a checkpointed user message heading to rewind copied files and conversation
to before that input; this never reverts live files and always invalidates acceptance.
Older messages without checkpoints cannot be reconstructed. Keys are saved locally.
The CLI below remains the reproducible external-agent interface, not a prerequisite
for interactive use.

Settings (including local API keys) are stored in `~/.rime-assistant/settings.json`;
managed workspaces use `~/.rime-assistant/workspaces/` (`~` is `%USERPROFILE%` on
Windows). Existing workspaces remain in place; `--workspace` overrides the default.
Use `/try` after trusting the Lua/plugins to open the original console in a PTY/
ConPTY popup against disposable copies of `work/user` and `work/shared`.
Tab completion, suggestions and history are preserved. Esc belongs to readline;
Ctrl+] closes the popup, and Shift+PgUp/PgDn or the wheel scrolls terminal output.
Closing removes the trial directory; trial execution does not count as acceptance.

Identify package/runtime root, actual **user source**, **shared source**,
workspace and requested behavior. A workspace does not require a schema ID;
inspect resources first and choose a concrete target only for acceptance tests.
Ask for missing inputs or
material choices only. Never substitute example sources and call that a reproduction.
File isolation is not OS sandboxing: Lua/plugins execute host code. Obtain trust
confirmation before `test --trust-code` if not already given. Do not send sources
to an additional AI service without explicit authorization.

## Reproduce and edit

For a question, answer from inspected resources before proposing edits. For example,
"how many schemes are in use" means inspect the effective `schema_list` in
`default.yaml` plus `default.custom.yaml` and includes; count those entries, not every
schema file in `shared/`. Load `rime-workflow` first and route to narrower skills only
when the request needs them.

```sh
"<package>/rime-assistant" --workspace "<task>" init \
  --user "<user-source>" --shared "<shared-source>"
```

Resume an existing task instead of reimporting over it. Read `workspace.json`,
`WORKSPACE.md`, suite, reports and necessary files under `work/`. `baseline/`
is immutable. Inspect includes, dictionaries, reverse lookup, Lua, OpenCC and
existing patch chains. Make minimal persistent changes under `work/user`, usually
custom patches. Never edit real source directories, generated build outputs or
`work/shared`. Close the TUI before invoking CLI: the workspace is locked.

## Acceptance

Write `<task>/suite.json` with the concrete schema ID to test and 1–64 independent cases.
Each case needs `name`, nonempty `send` and 1–32 typed assertions:

```json
{"schema_id":"luna_pinyin","cases":[{"name":"normal input","send":"a","assertions":[{"kind":"candidate_contains","text":"啊"},{"kind":"ascii_mode","value":false}]}]}
```

This is a format example, not a universal expected result. Allowed assertions:
`candidate` (`index` 1-based, `text`), `candidate_contains` (exact candidate text
on current page), `candidate_count` (`value`: 0–100 visible candidates, not total
available candidates), `page_size` (`value`: 1–100 runtime menu page size),
`commit` (`text`), `preedit` (`text`), `ascii_mode` (`value`).
Optional case `options` maps names to booleans; omit overrides for default behavior.
No raw Lua, print-only checks or arbitrary commands. Derive expectations from
requirements, actual resources or baseline observations, never invented ranks.
Do not weaken existing criteria to hide failures.
Keep console output compact: the assistant generates short named Lua assertion
functions from the typed suite. For supplemental schema_tester configs, likewise
pass named functions to `assert`/`run`, rather than long inline Lua strings that
widen the terminal result table. Preserve all acceptance checks.
For page-size changes use `page_size` after an inspected input that opens a menu;
add `candidate_count` only when the inspected input has enough candidates. Never
replace a menu-size check with preedit or submit placeholder expectations. When
the user identifies a faulty test, correct it from evidence, explain why, and
preserve unrelated checks; a test-only proposal uses `edits: []`.

```sh
"<package>/rime-assistant" --workspace "<task>" --runtime "<package>" test --baseline --trust-code
"<package>/rime-assistant" --workspace "<task>" --runtime "<package>" test --trust-code
"<package>/rime-assistant" --workspace "<task>" diff
```

A new regression assertion may correctly fail the baseline. Distinguish this
from missing dependencies or deployment errors. Each run creates a fresh fixture;
never point the underlying tester at live sources. Inspect JSON reports, stdout,
stderr, deployed configuration and Rime logs. Require exit zero and every intended
assertion passing on the final draft. If typed assertions cannot express a requested
behavior, report that gap; supplemental direct tests must also use fresh copies.

## Optional built-in AI / TUI

In the workbench, `/` + Enter opens the command menu. `/provider` opens interactive
provider management (name, endpoint, key environment variable, comma-separated
model IDs, masked session key); `/model` selects across all provider/model pairs.
Profiles and selected model persist in user settings outside the workspace;
credentials stay in memory or the user's environment, never in exports. Model
switching must not silently change acceptance expectations or imply tests passed.

With the user's chosen compatible provider configured, `ai --request '...'
--skill path/to/SKILL.md` saves an unapplied proposal. `review` shows diff and
suite; `apply` writes only `work/user` and suite. Test explicitly afterwards.
`tui` offers the same actions with upload/execution confirmations. A new AI request
includes current criteria and latest test output for iterative repair.

## Deliver

```sh
"<package>/rime-assistant" --workspace "<task>" export --output "<new-export-directory>"
```

Export requires a current passing draft report bound to both resources and suite.
Any edit requires retesting. Export contains original and edited resources,
`changes.diff`, suite and reports, and can reopen as a workspace. It does not
install into the live input method. Never fabricate PASS or modify baseline hashes.
Report persistent files changed, exact commands, baseline/draft outcomes, export
path, missing dependencies and unverified UI behavior. Apply to live sources only
if separately requested, after reviewing the final diff.
