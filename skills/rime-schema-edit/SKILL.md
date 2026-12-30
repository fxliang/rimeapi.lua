---
name: rime-schema-edit
description: Modify, customize, or fix a Rime input schema and verify the result with rimeapi.lua's schema_tester.lua. Use for schema dependencies, dictionaries, reverse lookup, simplified/traditional modes, key bindings, spelling rules, or Lua components. Apply the requested change through custom patches and run regression tests, rather than only suggesting configuration.
---

# Modify and verify a Rime schema

For a Rust workbench, see [rime-assistant](../rime-assistant/SKILL.md): snapshot
explicit user/shared sources, resume tasks, test fresh copies and export reviewed
changes. External coding agents can use it without the built-in AI provider.

Carry a requested schema change through inspection, implementation, deployment,
and executable tests. A request to modify a schema authorizes these steps; do not
stop at a proposal or ask for approval again unless a material decision is missing.

## Load the supporting skills

Read [schema-tester](../schema-tester/SKILL.md) before writing test configs.
Load `rime-workflow/SKILL.md` and `rime-schema/SKILL.md` from the Rime skills root:

- In a release archive: `<package_root>/skills/`.
- In a source checkout: `<repo_root>/agent-skills/skills/`.

Load `rime-gears`, `rime-spelling-algebra`, or `rime-lua` from that same root when
the change involves their components. Read only the references needed for the
task. Check supported behavior against the installed librime and plugin versions;
a skill describing a newer feature does not establish runtime support.

## 1. Inspect and define acceptance checks

Find the package root containing `schema_tester.lua`, the runtime libraries, and
`shared/`. Identify the actual user/shared data directories, schema ID, frontend,
and runtime version. Inspect the schema, its existing custom file, referenced
includes, dictionaries, Lua modules, and relevant deployed configuration.

Turn the request into concrete key sequences and assertions. Cover the requested
behavior, normal input that must still work, and affected switches or auxiliary
modes. Derive expected candidates and commits from requirements, dictionaries, or
a baseline run. Do not guess candidate ranks or change expected results merely to
make a failing test pass. Give a concise implementation and verification plan,
then proceed within the authorized scope.

## 2. Prepare a disposable test environment

Use a dedicated test user-data directory, never the live user-data directory.
Copy the relevant schema, dictionaries, custom files, transitive includes, Lua
modules, and OpenCC resources; use the intended shared resources as fallback.
Enable the target schema and any schemas needed to compile auxiliary dictionaries
in the fixture's `default.custom.yaml`. Check translator and reverse-lookup
dictionary references too; `schema/dependencies` may not list every resource.
Do not reuse stale `build/` outputs as a substitute for deploying current sources.

The runner deletes `<schema_id>.userdb` after test groups. A group's `patch`
cleanup removes the entire `<schema_id>.custom.yaml` file. Keep real user data out
of the fixture. To verify a persistent custom change, copy that custom file into
the fixture and omit group-level `patch`; use fresh fixtures for temporary patch
experiments. Do not silently omit includes or stub integrations and call that a
test of the complete user configuration. Clearly label any isolated component
test and also check the full configuration when its dependencies are available.

Run a baseline before editing when practical. A regression assertion should fail
against the old configuration when the requested behavior is a bug fix.

## 3. Make the smallest persistent change

Prefer `user/<schema_id>.custom.yaml` with a `patch:` map. Preserve existing
patches, `__include` / `__patch` chains, unrelated settings, and user edits.
Modify the original `.schema.yaml` only when explicitly requested or when a
custom patch cannot express the change. Never edit generated `build/*.yaml` or
compiled dictionaries as the persistent fix.

Keep dictionary and Lua source changes separate when they are necessary. Update
dependencies as well as the translator's dictionary reference. When converting
candidate text, verify that reverse-lookup annotations describe the displayed
form. Preserve unrelated switch defaults and both states of an existing mode
switch.

Insert components into the existing pipeline rather than replacing it wholesale.
Use list edit syntax supported by the deployed version, such as `@before 0` or
`@after last`, and verify the resolved order; do not assume a list patch merged
as intended. If an explicit root `__patch` suppresses automatic custom loading,
ensure the custom patch is actually referenced.

## 4. Test the merged configuration and iterate

Write or extend a task-specific Lua config using the schema-tester skill. Verify
default options without forcing them on in the test. Assert candidates, code
comments, preedit, or committed text as relevant, including ordinary input and
switching back from auxiliary modes. Keep groups independent of iteration order.

From the package root, run the config with the bundled interpreter:

```sh
./lua schema_tester.lua path/to/schema_test.lua
```

On Windows, use `./lua.exe schema_tester.lua path/to/schema_test.lua`. If LuaJIT
support is part of the task and available, run the same config with `luajit` too.
The runner deploys before selecting the schema. Inspect the fixture's resolved
`build/<schema_id>.schema.yaml`, dependencies, compiled dictionaries, and relevant
logs to confirm that the custom changes and original components are present.

Require every assertion row to pass and the command to exit zero. On failure,
inspect the candidates, deployed configuration, and logs, correct the change,
refresh the fixture, and rerun affected checks. YAML parsing or a successful
deployment alone does not prove the input behavior. A print-only `run` is for
discovery; it does not replace assertions.

If deployment to the real user directory is requested, do it after isolated
tests pass, using the actual user/shared roots. Do not run destructive test
cleanup there. Report any frontend reload or UI verification still needed.

## Completion

Report the persistent files changed, effective behavior, exact test commands,
assertion results, and any relevant environment errors or unverified behavior.
Leave the reproducible test config available. Do not claim success based only on
test output captured before the final edit, or claim the live frontend was
verified when only a test session ran.
