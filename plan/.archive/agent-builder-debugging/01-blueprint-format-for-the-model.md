# 01 — Tell the model the blueprint format

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Part of [agent-builder-debugging](README.md).

## Outcome

The Builder writes a valid desk binding on its first `plan_blueprint` call for an ordinary
request, and when a document is still wrong, one refusal is enough to correct that field.

## Implementation

1. **Descriptions.** Add `READ_UNIT_BLUEPRINT_DESCRIPTION`, `PLAN_BLUEPRINT_DESCRIPTION` and
   `APPLY_BLUEPRINT_DESCRIPTION` beside `LIST_COMPANY_AGENTS_DESCRIPTION`
   (`src/application/workflow/provisioning.rs:68`), and match them in
   `PreparedTool::declaration` (`src/application/workflow/agent_context.rs:91`) the way
   `list_company_agents` is matched. Only the declaration changes: the tool snapshot, its input
   schema and `is_trusted_provisioning_snapshot` stay as they are, so published bundles still
   match.
2. **What `plan_blueprint`'s description carries.** A compact outline, not the field reference:
   - `{"unit": {kind, name, slug, agents[], units[], desks[], …}}`; nested units under `units`.
   - A desk: `{slug, name, access?, bindings[]}`. A desk names no agent itself.
   - A binding states exactly one of:
     `responder: {agent: "<agent slug>", reply: "autonomous" | "reviewed", steps?}`,
     `template: {name: "<id from available.templates>", parameters?, trigger?}`,
     `procedure: {id: "<uuid>", parameters?, trigger?}`.
   - One example: a new child unit with one agent and one desk whose binding is a responder.
   Keep it within a size bound asserted by a test (start at 2 KiB) so it does not crowd the
   request: the request already carries ~23 k mandatory tokens.
3. **One source for the example.** Keep the example as a `const` JSON string in
   `src/application/blueprint/` and format it into the description, so the test below parses the
   exact text the model sees.
4. **Refusals name the expected shape.** In `src/application/blueprint/parse.rs:83`, when the
   failing path ends at a binding, `responder`, `template` or `procedure`, append that part's
   shape from the same outline (for example
   `responder: expected {"agent": "<slug>", "reply": "autonomous" | "reviewed"}`). Add a
   document-level check that a binding naming more than one of the three is refused with that
   rule in the message, if the parser does not already say so; confirm with the existing
   `document_bindings_tests.rs` before adding it.
5. **Builder prompt.** In `src/application/use_cases/builtin_agent_library.rs:25`, add one
   sentence: write the document in the shape `plan_blueprint` describes, and reference templates
   as `{"template": {"name": …}}`. Keep the existing rules unchanged.

## Focused checks and acceptance

New lib tests, prefix `builder_blueprint_format_`:
- the example parses with the blueprint parser and round-trips through `canonical.rs`;
- the example plans with no refusals against a fixture company that has the named model
  (database-backed; reuse the setup in `plan_tests.rs`);
- every field the outline names is one the parser accepts, read from serde's refusal the way
  `docs_fields_tests.rs` does, so renaming a field fails this test;
- the description stays under its size bound;
- each of the five documents from the failed run (kept as fixtures) is refused with a message
  that names the expected shape.

```sh
createdb open_bots_builder_format
SQLX_OFFLINE=true TEST_DATABASE_URL="postgres://$(whoami)@localhost:5432/open_bots_builder_format" \
  cargo test --locked --offline --lib -- builder_blueprint_format_ blueprint_docs_fields_ document_bindings
dropdb open_bots_builder_format
```

Confirm a nonzero test count. Then a manual check on a dev server: ask the Builder the same
request and record how many `plan_blueprint` calls it took (target: one, at most two).

If a change to tool descriptions alters a run checkpoint's `tool_catalogue_fingerprint`, a run
in flight across the deploy fails with "Tool schemas or selection revisions changed during
continuation" (`src/application/services/harness/runs/state.rs:808`). That is accepted: reset or
let those runs fail.
