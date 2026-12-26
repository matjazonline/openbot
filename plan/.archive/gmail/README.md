# Gmail and Google Calendar through Google's MCP servers

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Status · archived 26 December 2026

Commit `735deef7` replaced the HTTP connectors with Google MCP. All 18 synthetic journeys
passed. The full release run had failures, and deployment grants and live Google acceptance
remain unverified. The [Gmail follow-up](../fix-gmail/README.md) covers the subsequent fixes.

## Outcome

A person connects a Gmail mailbox, selects a conversation and asks OpenBot to draft a reply.
OpenBot reads the chosen conversation through Google's hosted MCP server and saves a reply
in **Gmail → Drafts**. The person reviews and sends it in Gmail. A successful run returns a
draft reference. Producing suggested text alone does not count as success.

Calendar works independently. A person can list events, check availability and approve a
new meeting. When both accounts are connected, OpenBot can suggest available times in a
Gmail draft. Drafting a reply never books a meeting or invites anyone.

This is a replacement plan. The [Gmail MCP connector](../../../src/application/integrations/manifests/definitions/gmail_mcp.json)
uses the pinned self-mode endpoint. The [read example](../../../samples/gmail-mcp-read.json)
lists matching conversations and the [reply draft example](../../../samples/gmail-mcp-reply-draft.json)
saves a draft without sending. The former HTTP connector and its send example are retired.
Keep OpenBot's existing OAuth engine, private vault, permissions, workflow runtime and MCP client.
[Calendar read-only](../../../src/application/integrations/manifests/definitions/calendar_mcp-read_only.json)
and [Calendar create event](../../../src/application/integrations/manifests/definitions/calendar_mcp-create_event.json)
replace the Calendar HTTP connector. Leave Google sign-in and unrelated HTTP and MCP integrations unchanged.

## Implementation order

Complete these batches in one change set. Each links to its focused checks. Make the production
registration switch once, with its dependent examples, documentation and tests in place.

| Order | Plan | Exit condition |
| --- | --- | --- |
| 1 | [Connector and OAuth](01-connector-and-oauth.md) | A dedicated agent client can authorise only the pinned Gmail MCP service. |
| 2 | [Connection and tool access](02-connection-and-tool-access.md) | The mailbox owner consents to the exact company connection. Only reviewed tools work. |
| 3 | [Read and draft](03-read-and-draft.md) | A selected message produces a real reply draft through the workflow path. |
| 4 | [Calendar availability and scheduling](04-calendar.md) | Calendar reads work independently. Creating an event requires separate approval. |
| 5 | [Replacement and verification](05-replacement-and-verification.md) | Both REST connectors are removed, the full suite passes and live results are documented. |

## Decisions to preserve

- Target Google's hosted Gmail and Calendar MCP services directly through Streamable HTTP. No intermediary
  REST wrapper, external directory dependency or user-supplied server URL.
- Offer Gmail read-only and read-plus-create-draft access. Sending, forwarding, draft edits, mailbox
  cleanup and automatic inbox polling are outside this first implementation.
- Offer Calendar read-only and read-plus-create-event access. Keep the two products' tokens,
  permissions, destinations and tool approvals separate even for the same Google identity.
- Use the existing separation between connecting a private account, consenting to a company
  connection and approving specific tools. None of these actions grants the others.
- Keep CI independent of Google. Use synthetic mail, local OAuth and MCP fixtures and disposable
  databases. Record each command, result, failure, skip and rerun. Verify that filters ran tests.
  Run `cargo test --locked --offline --test source_modules` after adding or moving Rust files.
  Follow the final gate in batch 5 before declaring completion.

## Google references

- [Workspace MCP screening requirements](https://developers.google.com/workspace/guides/configure-mcp-security)
- [Google OpenID Connect identity claims](https://developers.google.com/identity/openid-connect/openid-connect)
- [Gmail MCP setup and authentication](https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server)
- [Toolsets and endpoints](https://developers.google.com/workspace/gmail/api/reference/mcp)
- [Read a thread](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/get_thread)
- [Create a reply draft](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/create_draft)
- [Calendar MCP setup](https://developers.google.com/workspace/calendar/api/guides/configure-mcp-server)
- [Calendar tools and endpoints](https://developers.google.com/workspace/calendar/api/v3/reference/mcp)

## Baseline and boundaries

Planning baseline `e0b31ce467fab55f156475d7c5a2ed9638728ffc` had a clean worktree.
Paths and line numbers below refer to that revision. These are future implementation checks.
The six existing notices are already in [the startup inventory](../../../src/main.rs).
Keep this file set. Edit only the single init migration for incompatible schema changes.

- [Vault](../vault-google/README.md) and [catalogue](../05-saas-integration-catalog/README.md)
  still describe Gmail HTTP. Supersede those product choices, retain custody and service
  boundaries. The synthetic registration in `workflow/mcp_gateway_support.rs:331–379`
  manually changes a test entry's transport. It proves nothing about shipped registration.
- [Meeting bots](../../08-meeting-bots/README.md) assumes future Calendar polling. No such
  authority follows from manual Calendar consent. No sync, schedule, bot join or trigger
  from mail. Workflow and company templates can supply source only. Revalidate each
  copy as untrusted author input, with fresh selections. Do not rely on a filename.
- [MCP idempotency](../mcp-idempotency-key/README.md) does not give these calls
  replay protection. Integration dispatch uses `session.call` and no provider replay
  contract. Preserve evidence and the existing uncertain-action workflow.
- Scope is the built-in products, their reserved MCP endpoints and use of their grants.
  Do not disable arbitrary HTTP, SMTP, other MCP, static credentials on unrelated
  destinations or a user's own Gmail send button. Do not present this as company-wide
  egress prevention. Keep credentials and mail out of tool descriptions, notices,
  support logs, analytics, browser history caches and sample exports.

## Acceptance map

Paths under `src/` are shortened to the owning module. Tests are **new** except the G08 producers.

| Requirement | Owner | Production entry | Consumer | Change | Test filter | Expected result |
| --- | --- | --- | --- | --- | --- | --- |
| Agent OAuth | infra/integrations, oauth_engine | vault connect and Google callback | vault resolver | exact apps, scopes and URL | `gmail_mcp_oauth_` | distinct ready accounts, no login fallback |
| Company consent | integration_bindings, mcp/discovery | Integrations install and proposal | configuration gateway | disabled setup and owner confirmation | `gmail_mcp_consent_` | list only until enabled |
| Tool review | workflow/mcp, integrations/execute | approve-tools and operations API | publication, binding, action dispatch | one policy and current revisions | `gmail_mcp_policy_` | drift and alternate callers denied |
| Choose mail | workflows/bindings, mcp_runtime | manual run and run step | person, tool-free agent | validated message and limited projection | `gmail_mcp_selection_` | second of three, no implicit choice |
| Save reply | actions, workflow_dispatch | worker and decision submit | Gmail Drafts, run view | freeze reply and verify receipt | `gmail_mcp_reply_` | one matching draft, zero sends |
| Availability | Calendar contract, mcp_runtime | independent manual run | person or scheduling reply | primary calendar, validated slots | `calendar_mcp_availability_` | free, unknown and failure distinct |
| Scheduling | decisions, action_dispatch | separate approved manual run | Calendar, run view | guarded create | `calendar_mcp_booking_` | one event only on approved success |
| Combined | workflow publication and binding | two-slot manual run | Gmail Drafts | read-only Calendar | `calendar_mcp_combined_` | times only, no booking or invitations |
| G01 Selection pin | manual, admission, admission_replay | selection form and JSON start | worker | freeze displayed revision and authorization | `gmail_mcp_selection_g01_` | stale start conflicts, replay requires saved resources ready |
| G02 Rerun | admission_source, run controls | page and API rerun | admission | forbid Google write reruns | `gmail_mcp_reply_g02_`, `calendar_mcp_booking_g02_` | no sibling write |
| G03 Card settlement | integration_bindings, wait_commit | connect card confirmation | waiting workflow | atomic host install and wake | `gmail_mcp_consent_g03_` | closure wins or one completion |
| G04 Guest coverage | mcp_runtime, integrations/execute | booking and wire input | conditional create | derive both checks from confirmed event | `calendar_mcp_booking_g04_` | omitted guest blocks creation |
| G05 Live approval | approval_accounts, action_dispatch | decision and resume | last provider gate | recheck actual decider | `gmail_mcp_reply_g05_`, `calendar_mcp_booking_g05_` | demotion stops write |
| G06 Current owner | oauth_engine, execution/mcp | Calendar reads, guard and create | suggestions, combined and booking | verify session subject and email at use | `calendar_mcp_availability_g06_identity`, `calendar_mcp_booking_g06_identity` | drift blocks verified slots and writes |
| G07 Screening | vault consent, MCP and Rig adapters | connect, card, worker and resume | model, decisions and provider | require accepted local filter on requests and responses | `gmail_mcp_reply_g07_screen`, `calendar_mcp_booking_g07_screen`, `vault_google_e2e_mcp_g07_screen` | blocked or unavailable stops downstream work |
| G08 Browser proof | vault_authoring_route_tests, owner_browser | picker and owner routes | vault-authoring-browser.mjs | run both [existing producers](02-connection-and-tool-access.md#exit-evidence) | `vault_authoring_picker_is_owner_scoped`, `vault_authoring_owner_forms_and_reconnect_states` | five files before Node, both themes |
| Replacement | infra, UI, samples | composed application | operator | replace both products once | `vault_google_e2e_mcp_` | fresh setup works, old IDs absent |

## Implementation and proof conventions

Batches 1–4 use the same manifest parser, registry builder, catalogue, services, routes
and worker composition as production. Parameterize the input manifest list **internally**
for tests, replacing the two entries with the candidates there. Compile the candidates
into the production list only in batch 5. No second runtime registry, feature toggle,
test provider in production or interval with both products offered twice. Add test seams
only at outbound DNS/TLS/HTTP or provider boundaries. Keep the requested Google URL,
authorization, protocol, schema and destination checks observable at the seam.
Use local Streamable HTTP and OAuth servers plus a scripted model. Disable server
deduplication and count received calls and applied effects separately.

For **each** batch first add the stated red case, run its selector and capture the
specific mismatch. Then implement in order. With exported disposable PostgreSQL
`TEST_DATABASE_URL` use `own_database` for unscoped workers, races and totals.
For every named Rust filter F run `cargo test --locked --offline --lib F -- --list`
then `cargo test --locked --offline --lib F` with F replaced. Require matching test
names, positive executed counts, no silent skips and assertions on durable state.
Record commands, selected/passed/failed/ignored counts, exit codes, reruns and sanitised
evidence in the implementation report. A filtered zero or a permission error in place
of the intended denial fails the gate.

Apply these focused gates in addition to the batch lists wherever the path is touched.

```sh
cargo fmt --all -- --check
cargo check --locked --offline --all-targets
cargo test --locked --offline --test source_modules  # added or moved Rust files
scripts/transport-boundary-check.sh                  # transport
python3 scripts/integration-boundary.py              # integrations
python3 scripts/check-integration-docs.py            # integrations and docs
python3 scripts/workflow-sample-boundary.py          # sample paths
```

For SQL changes use a fresh disposable `DATABASE_URL`, run
`SQLX_OFFLINE=false cargo sqlx migrate run`, `SQLX_OFFLINE=false cargo sqlx prepare -- --all-targets`
and check the generated metadata. Exercise the actual service role and reject cross-company
rows in rollback tests. No new privileged worker. Keep the dependency direction enforced by
the boundary scripts. Keep workflow facts and SQL out of the portable integration module.
Run the [full release gate](05-replacement-and-verification.md) once after integration.

## Assumptions and open evidence

Public Google setup, endpoint and individual tool references linked here and in the
batches describe the target. They do not prove authenticated discovery, schema dialect,
structured results, consent policy, token separation or account eligibility. Check both
products independently with permission before claiming live acceptance. If a Google
project combines grants, a tool needs elicitation, or a required result cannot be verified,
fail closed for the affected action. Report the observed gap for a product decision
before switching clients, endpoints, scopes or result contracts. Do not enable a broader
fallback. Local tests can still establish the implementation's behavior.
