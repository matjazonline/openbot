# 4. Classify reruns without restoring entire publications

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**FG04 · Rerun policy and cost.** After FG03 change publication storage,
run detail and admission together on a fresh isolated database. Keep the
[existing selection checks](03-mailbox-selection.md#implementation-order).

## Reproduce the cost

[WorkflowReads::run_detail](../../../src/adapters/persistence/workflow/reads.rs)
calls `version_google_rerun_on` for the original version and possibly a new
binding head. [admission_source.rs](../../../src/adapters/persistence/workflow/admission_source.rs)
does the same for original and candidate before replay. Fresh admission checks
the candidate again after `verify_current`. Each classification calls
`binding_rows::read_version` → `VersionRow::restore` → [restore_bundle](../../../src/application/workflow/publication/storage.rs).
That loads up to 4 MiB of bundle bytes, decodes source and runs `freeze` on
each version in the child closure. Plain workflows incur this cost too.

Add `workflow_rerun_classification_` database tests first. Publish a plain
workflow with a child and a Google read workflow. Read each via the actual
run-detail port with unchanged and replaced heads. Count restorations during
the read, excluding setup. Use a scoped test-only probe at the restore boundary
or isolated SQL statement statistics for the full version fetch. Avoid a
process-global counter shared by unrelated tests. Record baseline and final
counts. Expect one classification restore with unchanged head, two with a
different head and unblocked original. In a fresh rerun trace the original,
candidate and post-verification classification separately from necessary
binding restoration. Wall-clock time alone is too variable for an assertion.

## Store the facts needed for classification once

Use one immutable `workflow_versions.google_tools` JSONB column containing the
root bundle's typed `snapshots().google_tools` list. Reuse `gmail::PublishedTool`
from [publication capture](../../../src/application/workflow/lifecycle/definitions.rs).
For example, `[{"app":"gmail_mcp-read_only","slot":"mail","name":"search_threads"}]`.
An empty list means the publication has no Google tools. The
existing [publication rule](../../../src/application/workflow/publication/mod.rs)
forbids Google children. Include an explicit negative child publication test.

Storing just a write flag loses the distinction between Gmail reads, Calendar
lists and event inspection. Reading only `workflow_version_mcp_selections` loses
the original write identity when evidence goes missing. The small tool list
supports both classification and comparison with independently loaded review
rows. Derive the mode each time from this one list. Avoid a second mode column,
mutable cache, or SQL copy of the tool policy.

1. Edit [the init migration](../../../migrations/20260817000000_init_schema.sql)
   in place. Require `NOT NULL` with no default, JSON array shape, at most
   64 entries matching the operation reader's bound and
   `octet_length(google_tools::text) <= 32768`. The two ASCII names are each
   at most 128 bytes and the four allowed app IDs plus JSON syntax fit the
   remaining 256 bytes per entry. Test this bound. Guard array length with
   `CASE`. Keep strict typed entry validation in Rust.
   The existing `workflow_version_immutable` trigger protects the full row.
   Retain composite company/version keys and existing selection constraints.
2. Serialize the list from the exact published bundle in the same INSERT that
   writes its bytes and hash. Share that projection between
   [definitions::insert_version](../../../src/adapters/persistence/workflow/definitions.rs)
   and [native_mcp::insert_on](../../../src/adapters/persistence/workflow/native_mcp/registry.rs).
   The private broker must have an empty list. Verify this explicitly. Bind the
   projection from trusted publication data, never caller JSON or tool names alone.
   In [rows.rs](../../../src/adapters/persistence/workflow/rows.rs) extend
   `VERSION_COLUMNS` and `VersionRow`, compare raw JSONB with the projection
   rederived in `restore` and fail on disagreement. This covers `read_version`,
   `read_publication` and `selectable_version_on`. Preserve the existing
   bundle format, content hash and ordered snapshots. Let the publishing or
   broker transaction roll back all writes on error, including review inserts.
3. Inventory all direct and cloned inserts, including test SQL and
   [run-list-query-plan.py](../../../scripts/tests/run-list-query-plan.py).
   Beyond the two writers the baseline has six sites. Copy the projection in
   `department_workspace_building_tests.rs` and `workflow/tests.rs` (still require
   a foreign key violation). Bind `[]` in `building_events_tests.rs`,
   `department_workspace_tests.rs`, `learning/tests.rs` and the Python seed.
   Supply `max_context_bytes = 65536` in the Python version seed too.
   Search for qualified names, positional inserts and `SELECT *` as well.
   Create a fresh disposable database for this batch. No follow-up migration.
4. **Query-plan fixture lineage (GMR-07).** The script clones `workflow_runs`
   with `LIKE … INCLUDING ALL`. It copies the NOT NULL constraint without
   the `workflow_lineage_root` trigger. After fixing the version seed, prove
   each omitted root fails with SQLSTATE 23502 on `lineage_root_run_id`
   in isolation, using a valid base seed for the two child cases. Supply
   that column in all three temporary run INSERTs. Leave the production
   trigger and constraints intact.
   - In `SEED` use `md5('run' || t || '-' || CASE WHEN n % 10 = 5 THEN n-1 ELSE n END)::uuid`.
     Top-level runs are their own roots. Each child inherits the root of
     its top-level parent at `n-1` in the same tenant.
   - In `CHILD_HISTORY` use the shared parent's `md5('run1-4')::uuid`.
   - In `BUILDING_ERRAND_SEED` use the matching parent's
     `md5('run1-' || ((k % 8) * 40))::uuid`.

## Share a policy across reads and admission

Factor [google_selection::google_rerun_on](../../../src/adapters/persistence/workflow/google_selection.rs)
into classification over `VersionId` and a borrowed slice of published tools,
plus the existing bounded review-row lookup (`LIMIT 65`, reject more than 64).
Keep bundle callers of `matching_operations_on` in `validate_graph_on`,
`verify_on` and FG03's `google_binding_evidence` on the same comparison. Reuse `GoogleMcpTool::for_app`
and `read_only`. Adapt `matching_operations_on` to compare an exact collection of
`(slot, name, app)` identities, rejecting duplicates, omissions and extras.
Preserve the existing typed evidence errors and company scoping.

| Published facts | Result |
| --- | --- |
| Any Gmail draft, combined draft or Calendar create, even without approval or review rows | `Blocked` before consulting mutable evidence |
| Unknown tool/app, malformed projection or mismatched review rows | `Blocked` |
| Empty list and no Google evidence | `Standard` |
| Valid Gmail read | `GoogleRead(version)` |
| Valid Calendar event inspection | `CalendarEventSelection` |
| Other valid Calendar read | `CalendarRead(version)` |

Read raw JSONB then decode at the application boundary so invalid stored values
can block rerun while a failed database fetch still surfaces as an error.
Validate destination against app when interpreting evidence. A missing version
must fail closed. Keep `google_write` and reconciliation wording tied to the
original run. Distinguish invalid read evidence from an actual historical write
when choosing user-facing recovery text. Compute `is_write` from recognized
published operations before matching evidence. Never infer it from
`mode == Blocked`. Read classification
assumes a correctly inserted immutable version. It cannot detect arbitrary
coordinated tampering with projections and evidence without a full restore.

### Display and admission (GMR-01, GMR-03)

In `reads.rs::run_detail` load the original projection by company and version,
joining the exact run to select only `run.google_selection IS NOT NULL` alongside
it. Block a presence mismatch in the shared classifier on both paths. Keep
`RUN_COLUMNS` and list queries unchanged. Use `binding_summary`'s workflow,
active state and version. Fetch the head projection only for a different
version. Keep the historical mode separate from fresh availability.

```text
if original is Blocked -> Blocked
if no head -> retain original
if same version -> reuse original
if classified head is Standard -> retain original
otherwise -> use classified head (including Blocked)
```

For Google-related controls, suppress fresh actions for an absent, inactive,
archived or different-workflow target, even on a version match. Derive
availability in the run-detail owner using FG03’s selectable-definition rule.
Keep an unavailable target distinct from a write or damaged evidence. Preserve
ordinary plain-to-plain behavior. A visible but unavailable Google target
offers no rerun form or redirect. On a fresh control POST show “This binding
is no longer available for this rerun” in the pane. Guard copied URLs in
`gmail::require_read_rerun`. Use the binding-changed conflict for another
workflow and a missing target for inactive or archived bindings. Inaccessible
resources stay hidden. The GET must still compare the selected version
against the binding and verify the live evidence and revision.

**Read → plain is intentional.** With an active plain version of the same
workflow, a Gmail read retains `GoogleRead(original_version)`. The pane
prompts for confirmation and POST returns `HX-Redirect`. Following it gives
409 “The Google binding changed” with no form. Direct API admission checks
the actual candidate. A valid plain input without Google selection can run
and replay without touching Google. A selection on that plain command is
stale. Never use the presentation fallback as an admission veto.

Update [controls and recovery copy](../../../src/adapters/http/pages/workflow_runs/detail.rs),
the Actions annotation via `reconciliation_recovery`, [rerun POST](../../../src/adapters/http/routes/workflows/ui/runs/controls.rs)
and [selection GET and POST](../../../src/adapters/http/routes/workflows/ui/runs/gmail.rs)
together. Event inspection requires a fresh Calendar list selection.
Preserve restricted views. Never suggest retrying an uncertain write.
Use neutral stale-selection copy for invalid read evidence.

### Admission

- Preserve original run locking, visibility, association, top-level and workflow
  checks in `admission_source::rerun`. Classify the original from its immutable
  version projection. Cross-check the original run's `google_selection` presence
  against whether the version has Google tools. Select that boolean with
  `RerunOriginal` under the same FOR SHARE lock. Do not fetch the raw pin.
- For the candidate use the already selected `command.binding().bundle()` and
  its version ID. [admission_binding](../../../src/adapters/persistence/workflow/admission_binding.rs)
  selects the saved run, saved refusal revision or current binding in that
  order. Check original and candidate before either replay lookup. Preserve
  `admission_replay::replay`'s pin comparison and actual saved bundle restore.
  If a concurrent winner supplied another configuration, apply the same
  candidate guard to that already restored configuration before returning it.
  Keep refusal fingerprints and conflict handling. Never substitute today's
  head for a saved command.
- For fresh work retain predecessor locks, `verify_current`, then repeat the
  candidate check with current review rows before `verify_on`. Preserve
  `manual::start`'s bounded stale retries. Check revision and selection anew.
  Only `Standard` candidates accept ordinary input without Google selection.
  Keep Calendar event predecessor and all other Google selection requirements.
- Remove full version loads made solely for classification. Keep normal
  `bindings::verify_selection` bundle comparison, locked graph and resource
  checks, selection digest checks, reviewer checks and dispatch authority.
  The compact projection cannot authorize execution. No new locks or provider
  calls are needed.

### Recover a committed rerun (GMR-02)

Reproduce before editing. A confirmed read rerun can commit before the
response is lost. After rebind to a draft, `gmail::submit` calls
`require_read_rerun` against today's head before `start_command`. The same
problem affects a committed plain rerun when `controls::rerun` would refuse
or redirect before starting. The JSON route already passes the command
through [start_command](../../../src/adapters/http/routes/workflows/bindings.rs).

1. Separate unconditional checks (session, company, visible original,
   top-level run, binding identity, payload restrictions and all required
   form confirmations) from decisions based on the fresh head. Keep GET
   fresh-only. For POST build the same logical command as today.
2. Where the fresh branch would intercept a possible retry, allow a
   **replay-only** attempt in the existing manual admission path. Share
   [manual key, trigger and request construction](../../../src/application/workflow/manual.rs)
   and [WorkflowService::admit](../../../src/application/workflow/service.rs).
   After authorization use the existing `admission_binding` selection.
   Only `saved` may proceed to validation against its pinned bundle and the
   normal writer. An unsaved or absent selection returns a miss before
   validating input against a replacement. Never treat a database failure,
   authorization error or command collision as a miss.
3. In the admission transaction enforce that a recovery attempt ends at
   refusal or [saved replay resolution](../../../src/adapters/persistence/workflow/admission_replay.rs).
   If neither resolves, never reach fresh creation. Keep saved publication,
   resource readiness, association, actor for Google, history, delivery,
   input, rerun link and selection pin (including revision and digests)
   checks. Do not duplicate equality in HTTP or return an ID from preflight.
   Preserve plain replay semantics and normal API and fresh admission.

```text
if ordinary submission is allowed -> normal start_command (already replay-aware)
otherwise, for a possible submitted rerun key after visibility checks:
    saved replay -> return its original success response
    saved refusal, conflict or authority error -> propagate through existing handler
    no saved command -> original fresh redirect or refusal only
```

A fresh read control redirect does not commit a command. The key on the
subsequent confirmed form identifies the actual read rerun. A plain action
uses its own rendered key and the original association and input.

## Acceptance and focused checks

### Route regressions

Add these tests beside [the existing lifecycle cases](../../../src/adapters/http/routes/ui_integrations_gmail_lifecycle_repair_tests.rs)
and run each by its full name with the shared procedure. For replacements
edit and republish the **same** definition, PUT the original binding at its
expected state revision and assert active, identical workflow ID and distinct
version IDs. Use `rebind_read_to_draft` and the existing plain `data.map`
recipe. For policy refusals prove the intact candidate accepts a normal
non-rerun start with its own valid input, resources, revision and selection
before measuring deltas. Keep an unclaimed write control isolated from workers.
Inject corruption separately.

- `workflow_rerun_classification_read_plain_contract` drives THREAD to success
  with intact evidence, installs the plain head and checks the presentation
  above. POST `{input:{}, association:{kind:"company"}, rerun_of:original,
  command_key:"plain-rerun"}` to the binding runs API. Expect 201 then
  200 with the same ID and `replayed:true`. Drive the plain run, require zero
  added Google calls. Separately test a write on either side with 409 and
  the existing `GOOGLE_RERUN_REFUSAL` even with valid inputs.
- `workflow_rerun_classification_saved_form_after_rebind` follows a real
  thread rerun redirect. Submit the rendered command with `thread_id=T` and
  acceptance, discard the response and verify the committed rerun and
  first job. Rebind to draft, retry that identical form (303 to the saved
  run), then send its equivalent JSON (200 replay). Map the submitted
  selection, input, association, key, revision and original into `StartBody`.
  No extra runs, jobs, decisions, model or MCP calls.
  Check replay separately after deactivation or an unrelated replacement.
- In that same test parameterize the plain action over **both** replacement
  heads, Gmail thread read and Gmail draft. In each independent fixture
  commit a plain rerun with rendered key K, discard the response and rebind.
  Repost the identical form to `controls::rerun`. Require 200, the “Already
  started run” pane for K's committed run and no `HX-Redirect`. Replay via
  JSON with K, original association, input and `rerun_of`, without selection
  or expected revision. Require 200, `replayed:true` and that same run ID.
  Then change **only** the plain form's `command_key` to an unused key.
  Draft must return the 200 `GOOGLE_RERUN_REFUSAL` pane without redirect.
  Read must return 200 with only `HX-Redirect` to fresh confirmation for
  the original. Follow the GET and assert a fresh read form (200) without
  submitting it. Neither fresh control recovers K. Across retries and fresh
  controls require no additional runs, jobs, decisions, model or MCP calls.
  List `workflow_rerun_classification_saved_form_after_rebind` using the
  shared procedure. Execute with the fully qualified name from that list
  as `FILTER` and append `-- --exact --show-output`. Require one executed
  pass and record a distinct completion marker
  after each head's assertions. One passing test alone cannot prove both.
- Change one field at a time. A different schema-valid input, pin or
  authorized Google actor conflicts (409). Also try changing only the
  association to another permitted one. Require a conflict without disclosure.
  Lost visibility hides the run,
  revoked resources deny recovery, and malformed input fails schema checks.
  A **new key** on the stale read form after a write rebind gets 409 with
  the fresh-selection message. The API with obsolete expected revision
  exhausts stale retries (409, “The workflow binding kept changing”).
  A new key with a current valid read or plain
  request is independent and can start once. Never infer recovery from
  `rerun_of` alone.
- `workflow_rerun_classification_head_identity` deliberately uses
  `Api::publish` to obtain another workflow, then puts its valid read
  version on the original binding. Confirm the new workflow starts normally.
  For this pair require no fresh control, control POST refusal banner
  (200, no redirect), copied selection GET 409 and fresh JSON 400
  “A rerun must run the original's workflow”. Deactivate a same-workflow
  binding via `/deactivate` at its state revision and test an absent head
  at the policy boundary. For both, suppress the Google action and assert
  the unavailable-target reason. For the inactive binding require a fresh
  control POST to return the refusal pane (200, no redirect), copied GET
  and fresh API start with explicit association to return 404. Use a
  nonexistent binding for the missing GET and API cases (404). Do not
  violate a foreign key to simulate absence.
  Assert unchanged run, job, decision and call counts for every refusal.

### Storage, cost and integration checks

1. Assert zero full bundle restorations for rerun classification in run detail,
   including a changed head. Assert zero **additional** full restores for
   this purpose during admission. Keep a positive control proving the probe
   detects a deliberate full restore. Confirm fresh admission still rejects
   invalid publication identity. Capture the thin SQL and scoped before/after
   counts including a replay. Check the original and changed-head paths with
   representative `EXPLAIN (ANALYZE, BUFFERS)` on disposable data.
2. Exercise plain → plain, plain → read, plain → write, read → read, read → plain,
   read → write, write → plain, write → read and a changed head between GET
   and POST. Check both the UI and direct `rerun_of` command. Include optional approval, combined drafts,
   Calendar event inspection, missing or corrupt evidence and a lost response.
   A blocked rerun creates no job, run, decision or provider call. Same-key
   replay of the original start still resolves to its original run while
   authorized. Race competing same-key starts with reconfiguration. Require
   one run for the stable control, at most one for the race, no write rerun
   and no stale selection accepted.
3. Verify both production writers, tenant isolation, immutable update rejection,
   and absence of a default. In `information_schema.columns` require one
   `public.workflow_versions.google_tools` row with `is_nullable='NO'`
   and `column_default IS NULL`. In separate savepoints try otherwise-valid
   inserts omitting the column and supplying SQL NULL. Both must fail
   with SQLSTATE 23502 on `google_tools`. Check SQL rejection of JSON null,
   non-array, oversized and 65-entry inserts (23514), typed
   rejection of bad entries, duplicate, missing, foreign, extra and wrong-app
   rows, original pin presence in both directions and projection agreement on
   full restore. Exercise the immutable trigger and invalid data separately
   with rollback-only fixtures. Run the shared SQL and role procedure.
4. Use a local password-free disposable URL and new, separate stage-specific
   private paths for `SHAPES`, `PLANS` and `BOARD`. Require one ignored
   `dump_run_list_query_shapes` test listed and one executed pass with
   populated shape JSON before running the full-sized Python fixture.
   Stop on failure. Reduced seeds only diagnose the constraint violation.

```sh
cargo test --locked --offline --lib dump_run_list_query_shapes -- --ignored --list
RUN_LIST_QUERY_SHAPES="$SHAPES" scripts/test-network-isolation.sh cargo test --locked --offline --lib dump_run_list_query_shapes -- --ignored
python3 scripts/tests/run-list-query-plan.py "$TEST_DATABASE_URL" --shapes "$SHAPES" --out "$PLANS" --board-out "$BOARD" > /dev/null
```

Require Python exit 0 and inspect the files even on success. Match each
shape name from `SHAPES` to a labeled `EXPLAIN (ANALYZE, BUFFERS)` result
with plan nodes and execution time. Require positive counts for `board_cards`
and `board_counts` in `BOARD`, and `list`, `workspace` and `building` in
`PLANS`. Also require both child-only history plans for `agent_top_level`
in `PLANS`, with and without `workflow_runs_version_top_level`. Record counts
by family. Partial output or missing plans fail the gate.

```sh
node --test scripts/tests/workflow-runs.mjs
python3 scripts/integration-boundary.py
python3 scripts/check-integration-docs.py
```

Review generated metadata. Run the [shared test procedure](README.md#how-to-verify-each-batch)
with new `workflow_rerun_classification_` and existing `gmail_mcp_reply_g02_`,
`calendar_mcp_booking_g02_rerun`, `workflow_sql_corrupt_source` and
`native_mcp_workflow_`. Include `workflow_rerun_`, `workflow_admission_binding_`,
`workflow_admit_sql_deactivated_replay_uses_saved_resources_not_current_head`,
`a_redraw_repeats_its_keys_until_the_command_shows_on_the_page`,
`workflow_escalation_refusal_`, `run_list_query_`, `building_stream_`,
`building_projection_`, `learning_authority_and_level_redaction` and the ignored
`department_workspace_export_browser_fixtures` via the final browser runner.
Repeat the [Gmail browser gate](03-mailbox-selection.md#browser-gate).
Preserve the existing
[corrupt-original and changed-head regressions](../../../src/adapters/http/routes/ui_integrations_gmail_lifecycle_repair_tests.rs).
Finish with the [integrated gate](README.md#final-verification-and-release).
