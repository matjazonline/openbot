# Fix Gmail search, drafting and workflow selection

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Status · archived 26 December 2026

Commit `e4b89b0c` implemented all four batches on top of the [original Google MCP
integration](../gmail/README.md). Independent review passed. The full run passed 39 of
45 gates. The [full-suite plan](../../fix-full-suite/README.md) and [Doop backlog](../../todo.md#doop-verification-follow-ups)
track the verification follow-ups.

## Implementation order

| Batch | User-visible outcome | Owner |
| --- | --- | --- |
| FG01 · [1. Gmail search contract](01-search-contract.md) | Search and continuation use Google's documented fields. | Google MCP argument policy |
| FG02 · [2. Gemini replies](02-gemini-replies.md) | A signed Gemini text answer can produce the same reviewed draft as an unsigned answer. | Rig response handling |
| FG03 · [3. Mailbox selection](03-mailbox-selection.md) | Search and thread results offer only workflows eligible to use that mailbox evidence. | Workflow read models and picker |
| FG04 · [4. Rerun classification](04-rerun-classification.md) | Run detail can decide which controls to show without recompiling workflows. | Publication and workflow reads |

Each linked batch identifies its production path, regression, edits and exit
criteria. Start FG01 on the reviewed baseline. FG02 follows it
and reuses its worker fixture. FG03 uses both to prove a complete draft. FG04
follows FG03 and groups the new schema, writers and consumers in one change.
The five startup warning entries already exist.

## Boundaries to preserve

- Keep the existing OAuth apps, scopes, endpoints, vault grants and separate discovery
  and use consent. Retain exact live tool schema comparison and screening at each
  boundary. Never normalize a mismatched live schema into the expected one.
- Preserve the manual start, company and actor checks, association, binding revision,
  policy digest, original authorization and committed predecessor. A displayed choice
  is advisory. Admission, approval, worker recovery and dispatch still enforce authority.
- Preserve the tool-free, history-free reply agent and deterministic scheduling reply.
  Keep write approval settings, one native effect path, same-command replay and
  reconciliation after uncertain writes. No Gmail send or new Calendar capabilities.
- Update the relevant [operator guide](../../../docs/gmail-workflows.md) and UI copy in
  the batch that changes visible behavior. Keep the original plan as historical context.

## How to verify each batch

Start by reproducing the stated failure at the named production entry point.
Record the failing assertion, implement the change and rerun the same case.
Each file identifies new test prefixes and existing controls. From the repository
root, run both commands for each listed filter, replacing `FILTER` with its name.

```sh
cargo test --locked --offline --lib FILTER -- --list
scripts/test-network-isolation.sh cargo test --locked --offline --lib FILTER
```

Use a fresh disposable local PostgreSQL cluster with explicit `TEST_DATABASE_URL`,
unset `ALLOW_MISSING_DATABASE_URL`, and check the target before launching tests.
The harness can truncate its database. Use `own_database` for workers, races
and whole-table counts. Keep OAuth, MCP and model traffic on registered loopback
fixtures. Record tool calls separately from applied effects. Require the
intended test names and positive executed count. For new regression tests
capture the expected failure before the fix and a green replay after it. Zero matches,
silent skips, missing permissions or unrelated fixture errors leave a gap.
For each ignored producer add `--ignored` after `--` to both list and execution.

For SQL edits (FG03 and FG04), point `DATABASE_URL` and `TEST_DATABASE_URL`
at a fresh database in that cluster and run these before offline compilation.

```sh
SQLX_OFFLINE=false cargo sqlx migrate run
SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets
SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets
```

Review metadata even if unchanged. Workflow SQL uses runtime strings, so
exercise the actual queries and cross-tenant denials. Repeat the affected
journey with `Journey::with_role` and `FixtureRole::Runtime` as in
`calendar_mcp_booking_non_superuser_tenant_rollback`. This control is ignored.
Keep the ordinary regressions enabled and mark only the separate role cases
under each new batch prefix ignored. On the isolated cluster provide the
`openbot_calendar_runtime` login without superuser, database or role creation,
RLS bypass, schema creation or owner membership. The helper grants privileges within its own database and assumes the
login already exists. Verify effective role and privileges. This local role
cannot establish deployment grants. Run the following separately from the
normal suite, repeating both commands with the affected FG03 or FG04 prefix
and requiring the role case to execute.

```sh
cargo test --locked --offline --lib calendar_mcp_booking_non_superuser_tenant_rollback -- --ignored --list
scripts/test-network-isolation.sh cargo test --locked --offline --lib calendar_mcp_booking_non_superuser_tenant_rollback -- --ignored
```

Run `cargo fmt --all -- --check` and `cargo check --locked --offline --all-targets`
after each batch. Run the file-specific gates too. If Rust files are added or moved,
run `cargo test --locked --offline --test source_modules`. For transport changes,
run `scripts/transport-boundary-check.sh`. For UI changes run `npm run build:css`,
review generated changes and run the [authenticated browser gate](03-mailbox-selection.md#browser-gate)
using the shipped htmx. Keep the tests in the existing CI suites. After a
failure stop at the failing boundary, correct it and rerun that case and its
affected gates. Use a new disposable database if the schema changed.

## Final verification and release

### FG01–04 integrated proof

Add `vault_google_e2e_mcp_fix_gmail_` cases
beside the middle-message journey. Follow the rendered forms with mailbox A
and an ineligible B present. Require ordered calls `search_threads` twice,
`get_thread(T)`, `get_message(B)`, one signed model turn, one review for
`ben@example.test` and only after approval one `create_draft` for message B.
Compare reviewed body, thread and applied effect. Replay the command key
and drive the worker again. Counts stay fixed. Reopen the run, check write
rerun is absent and follow search rerun to a fresh policy confirmation.

In a fresh case use `drop_gmail_draft_reply` after approval. Require one
applied draft, zero draft receipts, `waiting/reconciliation`, recovery copy
and refusal of retry and write rerun. Record and replay a remote
`UnknownNote` as an authorized actor via [reconcile](../../../src/adapters/http/routes/workflows/reconciliations.rs)
for the actual marker, invocation, digest and revision. One evidence record,
no resume or second effect, including after worker recovery and cancellation.
Run the shared procedure for the new prefix and existing `vault_google_e2e_mcp_`,
`gmail_mcp_reply_g02_`, `calendar_mcp_booking_g02_rerun`, `calendar_mcp_combined_`,
`calendar_mcp_booking_` and `workflow_mcp_unknown_note_through_the_production_composition`.
Report the ignored booking role control separately as above.

### Full gate and prerequisites (GMR-06)

After integration run [the complete runner](../../../scripts/check.sh) once,
without `--fail-fast`. Follow [Running Checks](../../../README.md#running-checks)
for the locked npm installs, both Playwright Chromiums, hashed attribution
virtualenv and `ATTRIBUTION_CONTRACT_PYTHON`. Check PostgreSQL 18 with
pgvector and matching client tools, SQLx CLI 0.8.6, repository toolchains
including Rust 1.95.0, Node 24.21.0, npm 11.19.0, Python 3.11+, Git, Docker,
OpenSSL, ripgrep, rsync and sandboxed system Chrome.

Use Bash at the repository root. Start in a clean environment with
`PG_ADMIN` set to the disposable loopback cluster's maintenance superuser
URL ending in `/postgres` without query parameters. Use local authentication
without inline secrets. Set `DOOP_TEST_UI_CHROME` to an executable and
`TMPDIR` to a short private Docker-shared directory. Check each result.

```sh
unset ALLOW_MISSING_DATABASE_URL TEST_DATABASE_URL CARGO_NET_OFFLINE
export DATABASE_URL="${PG_ADMIN:?}" MEMORY_TEST_DATABASE_URL="$PG_ADMIN"
export MEMORY_INTEGRATION_ADMIN_URL="$PG_ADMIN" ATTRIBUTION_TEST_ADMIN_URL="$PG_ADMIN"
export DOOP_TEST_UI_CHROME="${DOOP_TEST_UI_CHROME:?}" TMPDIR="${TMPDIR:?}"
test -d "$TMPDIR" && test -w "$TMPDIR" && test -x "$DOOP_TEST_UI_CHROME"
command -v git rg openssl rsync
"${ATTRIBUTION_CONTRACT_PYTHON:?}" --version
"$DOOP_TEST_UI_CHROME" --version
env -i PATH="$PATH" HOME="$HOME" docker info >/dev/null
rustup toolchain list
cargo sqlx --version
node --version
npm --version
python3 --version
psql --version
pg_dump --version
pg_restore --version
psql "$PG_ADMIN" -X -v ON_ERROR_STOP=1 \
  -c "SELECT current_database(), current_setting('server_version_num'), rolsuper FROM pg_roles WHERE rolname=current_user" \
  -c "SELECT name FROM pg_available_extensions WHERE name IN ('vector','pg_stat_statements')" \
  -c "SHOW shared_preload_libraries" \
  -c "SHOW pg_stat_statements.track" -c "SHOW pg_stat_statements.track_utility" \
  -c "SHOW log_parameter_max_length" -c "SHOW log_parameter_max_length_on_error"
git diff HEAD --check
trail build
trail check
./scripts/check.sh
```

Verify both extensions are available and `pg_stat_statements` is preloaded.
On the isolated server require `pg_stat_statements.track=top`,
`pg_stat_statements.track_utility=off` and both
`log_parameter_max_length` and `log_parameter_max_length_on_error` zero.
The runner creates, migrates and drops its own UUID database and exports
its URL for tests. Never run other suites against it. Check every summary
line including formatting, Clippy, migration, SQLx, browser, budgets,
service suites, images and Doop. Report Linux-only checks separately on
macOS. After fixes rerun affected gates and repeat the suite for broad changes.

The runner fetches locked dependencies, builds images and downloads models.
[Doop](../../../scripts/check-doop.py) fetches pinned source and Bun packages,
uses a clean service environment and explicitly pulls pinned PostgreSQL
and Garage images even with a warm cache. Docker must work without
`DOCKER_HOST`. Allow those normal build prerequisites. Keep Rust tests under
`scripts/test-network-isolation.sh` and provider traffic synthetic on
loopback. No live accounts, external data actions or deployment.

### If a prerequisite is unavailable

Record the failed command, gate and concrete blocker. The runner continues
past failures. Run any remaining independent checks, including these root
checks if needed. They do not constitute a full pass. Use a fresh Bash shell
with the same isolated maintenance settings. Stop dependent steps on setup
failure, especially if database creation fails. Record each command's status.

```sh
unset ALLOW_MISSING_DATABASE_URL
export SQLX_OFFLINE=true CARGO_NET_OFFLINE=true
cargo fmt --all -- --check
cargo check --locked --offline --all-targets
cargo clippy --locked --offline --all-targets -- -D warnings
cargo test --locked --offline --all-targets --no-run
```

```sh
db="openbot_fg_$(python3 -c 'import uuid; print(uuid.uuid4().hex)')" || exit 1
psql "${PG_ADMIN:?}" -X -v ON_ERROR_STOP=1 -c "CREATE DATABASE $db" || exit 1
export DATABASE_URL="${PG_ADMIN%/*}/$db"
export TEST_DATABASE_URL="$DATABASE_URL"
check_work=$(mktemp -d "${TMPDIR:?}/fg.XXXXXX") || exit 1
export CHECK_WORK="$check_work"
source scripts/check-support.sh
SQLX_OFFLINE=false cargo sqlx migrate run
SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets
check_query_statistics
check_conformance_inventory
```

`check_query_statistics` installs the extension, checks all four settings
and requires a recorded probe. Before running the tests, use the same
fixture destinations as the runner. Run serially in the same shell.

```sh
export HTML_INJECTION_BROWSER_FIXTURES="$check_work/html"
export APP_JS_OUT="$HTML_INJECTION_BROWSER_FIXTURES/app.js"
export KNOWLEDGE_BROWSER_FIXTURES="$check_work/knowledge"
export MEMORY_SETTINGS_BROWSER_FIXTURES="$check_work/memory-settings"
export AGENT_AUTHORING_BROWSER_FIXTURES="$check_work/agent-authoring"
export CLOUDROOM_MANAGEMENT_BROWSER_FIXTURES="$check_work/local-agents"
export SKILL_BUNDLE_BROWSER_FIXTURES="$check_work/skill-bundle"
export WORKFLOW_AGENT_BROWSER_FIXTURES="$check_work/workflow-agent"
export SESSION_REVOCATION_BROWSER_FIXTURES="$check_work/session"
export VAULT_AUTHORING_BROWSER_FIXTURES="$check_work/vault"
export WORKFLOW_DECISION_BROWSER_FIXTURES="$check_work/decision"
export WORKFLOW_CALLS_BROWSER_FIXTURES="$check_work/calls"
export AGENT_HISTORY_BROWSER_FIXTURES="$check_work/history"
export ROOM_BROWSER_FIXTURES="$check_work/room"
export DEPARTMENT_BROWSER_FIXTURES="$check_work/departments"
export LEARNING_BROWSER_FIXTURES="$check_work/learning"
scripts/test-network-isolation.sh cargo test --locked --offline --all-targets
check_browser_fixtures
node --test \
  scripts/tests/{team-autocomplete-browser,html-injection-browser,knowledge-browser,memory-settings-browser}.mjs \
  scripts/tests/{agent-authoring-browser,local-agents-browser,skill-bundle-browser,workflow-agent-picker-browser}.mjs \
  scripts/tests/{session-revocation-browser,vault-authoring-browser,workflow-decisions,agent-history-browser}.mjs \
  scripts/tests/{workflow-run-calls,room-composer-browser,departments-browser,learning-browser}.mjs
scripts/test-network-isolation.sh scripts/stack-budget.sh --offline
scripts/test-network-isolation.sh scripts/lease-budget.sh --offline
scripts/test-network-isolation.sh scripts/blueprint-hold-budget.sh --offline
```

Require the ordinary producers in the all-target suite, every listed ignored
producer in `check_browser_fixtures`, and the two Gmail theme completions.
Clean up only invocation-owned resources. Rerun the complete gate when its
prerequisites become available.

### Baseline comparison and release

The commit reports retained archive evidence and Doop editor approval
failures. Compare the same failing gate on a clean isolated `735deef7` copy
and the candidate, with matched tools, inputs and fresh migrated databases.
For each standalone Doop attempt restore the normal build environment, set
`TEST_DATABASE_URL` to that attempt's disposable database, retain the
Chrome and short temp path settings and choose a **nonexistent** private
output directory under that path.

```sh
PYTHONDONTWRITEBYTECODE=1 python3 scripts/check-workflow-evidence.py --available-manifests
python3 scripts/check-doop.py --output "${PRIVATE_DOOP_DIR:?}"
```

Require the same assertion and failure stage for attribution. A failed
pull, unavailable service or missing dependency leaves attribution open.
Report matching failures as unresolved.

Record revision, exact commands and filters, exit codes, selected, passed,
failed, ignored and skipped counts, unavailable checks and rerun results in
stage-specific private evidence. Keep only sanitized assertions and counts.
Never store tokens, credentials, raw mail, model payloads or session data.
Report the full gate separately from
[live acceptance](../gmail/05-replacement-and-verification.md#separate-live-acceptance).
Live acceptance and deployment are unavailable under this assignment.
With separate authorization use isolated synthetic Google accounts and approved writes.
Verify discovery and first/next search requests against the actual self-mode
endpoint. If discovery disagrees with the reference, retain the redacted
difference and keep the affected deployment disabled pending resolution.

Follow the [deployment reset and rollback procedure](../../../docs/deploy.md#google-connected-apps).
For a separately authorized release close ingress, drain workers, reconcile
outstanding writes and use a fresh database with matching web and worker
images. Verify actual deployment grants before reopening traffic. Repeat
consent, discovery, review and publication for both products. Keep traffic
closed on failure. Roll back with the matching binary and a fresh schema. A reset cannot undo provider effects.
