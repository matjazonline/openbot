# 2. Connect a mailbox and approve the permitted tools

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Failure to reproduce first

Add `gmail_mcp_consent_disabled_install_to_review`. From `/ui/integrations` with
directory configuration absent, have unit manager M install Gmail for company C,
unit U. Owner O is a different current member. Obtain O's permission to discover
and successfully list tools while an attempted business step remains denied.
[propose and verify_consent_on](../../../src/adapters/persistence/integration_bindings.rs#L160-L410)
require enabled connections, as does [discovery](../../../src/adapters/persistence/mcp/discovery.rs#L65-L96).
`McpUseCases::refresh` also requires management by the caller. Simply hiding the
Enable button or enabling first leaves a broken setup.

## Ordered implementation

1. **Present the product.** In [FirstPartyManifestSource](../../../src/application/integrations/catalog/mod.rs#L90-L227)
   the preview is always HTTP and reads the first allowed origin. The public-host
   helper in `catalog/mcp_directory.rs:66–96` accepts paths but does not pin one.
   Build a first-party MCP preview from the exact manifest destination with
   `connection_kind: Mcp`, tool review required and default disabled. Leave
   directory, HTTP and gateway validation intact. Expand the two choices, show the
   actual requested permissions in the vault, connect cards and catalogue, and obtain
   availability from configured registrations. Include missing config, cancel,
   reconnect, denial and retry states. Reuse `ui_vault_connect` and private status.

   **G07** Show [the local screening policy](01-connector-and-oauth.md#ordered-implementation),
   its coverage, limitations, data recipients and residual risk before connect,
   reconnect and both owner confirmations, including cards. Require an explicit
   unchecked-by-default acceptance. Bind owner and current disclosure digest to
   the signed attempt and confirmed proposal in their existing transactions.
   Verify it on callback, install and use. Absent or stale acceptance, including
   direct requests, cannot authorize use. Policy changes require fresh consent.
2. **Install.** Add a same-origin authenticated, body-limited POST under
   `/ui/integrations` to `ui_integrations::{router,WRITE_ROUTES}`. Resolve the
   first-party choice server-side, validate current company/unit and slug and use
   `McpUseCases::create` and `create_mcp_connection` with the fixed endpoint,
   disabled, no auth, empty catalogue and grants. Recheck creation authority in
   the company transaction. Reject collisions and stale forms. Link to the real
   `/ui/companies/{company}/connection-credentials/mcp/{connection}` picker.
   Reserve these specific Google services for this flow, including canonical URL
   aliases. Reject arbitrary URL, raw bearer, static vault substitution, direct
   enabling or tool grants through manual UI, directory/import, MCP JSON create,
   update, credential and operations routes. Enforce at shared write owners,
   including `mcp.rs::update_on` and `replace_mcp_token`. Unrelated MCP stays generic.
3. **Separate discovery and use.** Extend the existing binding proposal and
   connection state for first-party MCP only. Persist the chosen app and a typed
   setup phase on the connection, and the intended transition on the proposal.
   In the init migration constrain allowed app/endpoint, phase, enabled and auth
   combinations, enforce company/unit and revision invariants. Use the existing
   server-owned proposal ID, expected connection revision, grant reference and
   grant revision. No browser-provided status or reusable bearer link.

   | Transition | Required actor and evidence | Durable result |
   | --- | --- | --- |
   | Install → pending | current unit manager | disabled, zero grants |
   | Pending → discovering | manager's discovery proposal, owner's explicit account confirmation | disabled, integration reference, zero tool grants |
   | Discovering → discovered | same owner, still authorised manager proposal, successful authenticated list | filtered schemas, disabled, new revision |
   | Discovered → reviewed | current manager, exact revision and tool versions | reviewed subset and policies committed together, disabled |
   | Reviewed → active | fresh manager proposal for that revision, same owner/account and authorization, exact tool summary confirmed | refreshed use grant and enabled connection in host install |
   | Active → reset | disable, move, source or policy change, new discovery or rebind | disable, invalidate old approvals and consent, restart setup |

   Show company, unit, connection, revision, destination, selected app, account,
   intended use and audience on each proposal at `/ui/profile/vault/binding-proposals/{id}`.
   Discovery consent grants only configuration access. The final confirmation also
   names the exact reviewed tools and approvals. This second confirmation costs a
   click and prevents catalogue/revision changes from silently expanding consent.
   Use the same controls when M equals O. Render only O's eligible accounts.
   The manager sees permitted binding status and label, never O's vault inventory.

4. **Own transitions.** In `PostgresIntegrationBindings::{propose,confirm,verify_consent_on}`
   allow disabled only at the expected setup phase. Match company, member, app,
   policy digest, destination, purpose, exact revision and proposal expiry. Acquire
   sorted user locks → existing unit/resource and membership authority → connection
   for update → proposal for update. Re-read state after locks. Use the existing
   conditional consume and host install. A consumed Google proposal may only
   return its own unchanged result, never reinstall after revocation or a revision
   change. Unlike the baseline's same-account replay, a stale attempt needs a new
   proposal. Preserve normal replay behavior for unrelated apps.

   Cover `integration.request_connect` as a second entry to **final consent**.
   In `workflow/integration_cards.rs::parse_card_step` and
   `ui_vault_cards::{render_connect_consent,confirm_connect_and_resume}`, compare
   the exact registered path before any trailing slash trimming. Require the
   reviewed proposal and same recipient, company, account, app, session, wait
   and correlation. Show actual registered scopes and the same reviewed summary.
   Reject discovery-only proposals. When parking a Google card, exclusively
   bind its unconsumed proposal to the exact card wait under the proposal lock.
   A direct proposal POST, missing correlation, static secret card or generic
   event ingress cannot confirm or wake that card. Prevent proposal pruning
   from releasing this restriction.

   **G03 — serialize confirmation with closure.** The checks in
   `ui_vault_cards.rs:400–425` are preliminary. Replace the separate confirm
   and `record_and_resume_event_wait` calls (476–506, 976–1011) for these cards
   with one host command in `PostgresIntegrationBindings`, using transaction-taking
   workflow helpers. Keep workflow identifiers outside the portable vault port.

   1. Observe the card for hints. Prelock the sorted union of recipient, manager
      and wait completion users before company authority, preserving
      `wait_account_hints::prelock_on` and the existing lease order. Lock company
      → run → execution → job → exact wait (`waits::{lock,row}`) → card pin →
      resource/membership → connection → proposal. Recheck session, recipient,
      correlation, proposal, reviewed revision, active run and waiting state.
      Reject changed hints. Cancellation, timeout and recipient deletion must
      serialize on the same owners. No late user lock or provider request.
   2. While holding those locks call the separate vault writer below. Recheck
      the returned authorization, account and grant revision. Require database
      `clock_timestamp()` before proposal, run and wait deadlines **at install**
      after all waits. Conditional consume and reference installation must each
      affect one row. Under the existing event advisory lock insert the matching
      `workflow.card_event` keyed by company/run/name/correlation with exact
      payload via `waits::record_event_on`. Refuse foreign or earlier competing
      events. Factor the already-prelocked path of `wait_commit::resume_on` to
      consume that event for this execution and complete the wait in the same
      host transaction. Require committed completion and still-live deadlines
      before commit. Roll back installation, proposal consumption and event on
      any failure. Wake workers only after commit.
   3. On lost acknowledgement read the durable card pin, completed wait and
      consumed keyed event before looking up an expiring proposal. Match current
      caller access and exact original command including account authorization
      and proposal via a fingerprint stored on the card at installation. Equal replay reports
      the historical outcome even after proposal expiry, never reinstalls or
      wakes twice. Mismatch or missing pin fails closed.

   `GrantWriter::create_confirmed` (`integrations/grants.rs:307–337`) commits
   separately under account → grant, validates the decrypted payload and upserts
   per account/host binding. Keep custody there. Host confirmation installs the
   exact returned reference and increments revisions in its own transaction.
   Treat a grant without a matching active host reference as unusable. On host
   rollback after module commit, reload, fail closed on mismatched revisions, revoke
   an orphan by exact revision only after checking no matching committed install.
   Never reuse that revision on recovery. A new confirmation must issue a new
   revision and a late cleanup must lose its CAS to a racing winner. Serialize
   orphan checks under the host connection lock. On lost acknowledgement read
   current state before retrying.
   Test both failures. On revocation, teardown, owner retirement, member loss or
   reconnect the live account/grant checks deny use immediately even if the
   projection still says active. Show reset required. No cross-module table writes.

5. **Discover without borrowing O's account.** Add an owner-only POST from the
   consumed discovery proposal to `PostgresMcpDiscovery` via the configuration
   use case. Carry its ID as host evidence. At setup, each authority check and
   save verify O's session, grant ownership and membership and M's current unit
   authority via that proposal. Bind its original revision to exactly the installed
   successor, owner, account and connection. Preserve manager checks on generic
   refresh. Expired proposal or interrupted list leaves setup disabled and needs
   fresh confirmation. Never impersonate the owner from a manager request.
   Roll back initial host transaction before network work. Reuse
   `AuthenticatedExecution::discover_mcp`, generation checks, bounded pagination,
   redaction and awaited session close. Save under the same ordered authority locks,
   CAS the revision, and recheck module consent and session before commit.
   Replace the hard-coded `connection_enabled: true` in `mcp/discovery.rs::facts`
   with evidence of enabled generic discovery or this specific disabled setup.
   Carry the distinction through `ConfigurationAuthorityFacts`, the configuration
   gate and `domain/integrations/authority.rs::authorize_configuration`. Keep
   `authorize_dispatch` restricted to enabled use. On expiry, reset from any
   incomplete phase to pending and invalidate the prior discovery reference.
   Reject duplicate names, cursor loops, oversized pages and unreviewable schemas.
   Intersect the actual result with the code-owned policy before presenting it.

6. **Review atomically.** Replace the Google path through
   [approve_mcp_tools](../../../src/adapters/http/routes/ui_integrations.rs#L793-L902),
   which assigns every tool Write with approval and mutates grants before separate
   registrations. Render exact names, schemas, effect and approval requirements.
   Submit a bounded unique selection with expected catalogue revision and versions.
   Use one persistence transaction, existing `workflow/mcp.rs::edit_on` authority,
   connection lock, `replace_grants` then sorted operation keys, factoring the
   registration SQL into a transaction-taking helper. Re-read discovery under lock.
   Validate before mutation. Fail the whole set on any invalid tool, conflict or
   partial error. Preserve retained grant keys and revocation triggers
   (init migration lines 12871–12918). Re-review increments policy revision even
   after revoke/regrant and allocates a fresh operation version. Any change to
   the approved set invalidates active use first. Never reuse version 1 to make
   an old snapshot valid again.

   | Names | Eligible bundles | Effect and policy |
   | --- | --- | --- |
   | `search_threads`, `get_thread`, `get_message` | both Gmail apps | read, no write approval |
   | `create_draft` | reply_draft only | write, default approval on, retain reviewed setting |
   | Calendar subset | [Calendar apps](04-calendar.md) | separate read and mandatory create policy |
   | everything else | none | deny even if discovered or marked safe |

7. **Enforce beyond the page.** Own the product rules in the manifest-backed
   integration policy. Map them to workflow effects and `McpOperation::review`
   in the host, including `ActionRecovery::Reconcile`. Reject incompatible review
   via API, persisted rows, or admin forms. Bind every consumption to the exact
   connection and slot. `workflow/mcp.rs::registered_on` can find *some* matching
   company snapshot and `status_on` alone does not establish a current grant.
   Check the specific selection in `mcp_publication::capture_on`, binding,
   admission, step preparation and `McpActionAuthority::lock_current`. Include
   installed revision, policy/operation version, authorization and grant reference
   in frozen selection evidence and compare on re-read. No silent substitution.

   Before resolving credentials in `AuthenticatedExecution::validate`, check app,
   destination, tool and constrained arguments for both in-process and wire calls.
   `execution/mcp.rs::prepare` must match live discovery and exact reviewed schemas
   including output presence. Reject missing required output contract instead of
   accepting the generic object fallback. No business call on drift. Invalidate
   readiness until fresh review. Keep `mcp_tool_request`'s denial of integration
   auth and `HostDispatchAuthority::current`'s explicit workflow `mcp.call` check.
   Exclude these from model, agent, local/native, nested tool and generic HTTP
   choices. Reject forged selections in the runtime as well. Test that generic
   connection-owned MCP still works.

## Exit evidence

Use [common gates](README.md#implementation-and-proof-conventions). **New** filters
`gmail_mcp_consent_` and `gmail_mcp_policy_` cover the table, another unit/company,
non-owner refresh, revoked member, stale or concurrent confirmations, card resume
after a lost acknowledgement, closed card and wrong proposal, two racing
catalogues and reviews (one winner), rollback, unapproved send, read-only draft,
forged read effect, alternate endpoint/transport and changed schema. Count zero
credential refreshes on early policy denial and zero business calls on every denial.
Add `gmail_mcp_consent_g03_card_race`. Pause the authenticated card POST after
precheck and let cancellation or timeout win. Also cross the deadline while the
vault commits, and inject host rollback after that commit. Require no usable grant,
event or successor. Race two confirms and lose the winner's response, then replay
after proposal expiry. Require one installation, one consumed event and one
continuation, unchanged grant revision and stale cleanup unable to revoke it.
Add `gmail_mcp_consent_g07_acceptance` for both products. Missing or stale
acceptance fails through forms, cards and direct POSTs without granting access.
A positive reviewed read must reach a real fixture session through the worker.
**Existing** filters `connect_card_resume`, `vault_workflow_mcp_`, `workflow_mcp_`, `integration_portability_`
and `integration_service_contract_mcp_` protect other paths.

Extend the existing producer and browser script with full Integrations, setup and
review pages, both themes, actual navigation, escaped markup, accessible pending,
error and recovery states, company/unit changes at submit and stale fragment races.
**G08** Repeat this entire recipe after each of batches 3–5. The existing picker
producer (`vault_authoring_route_tests.rs:52–63`) emits only source, consent and
script. The second existing test (`vault_tests/owner_browser.rs:40–85`) supplies
owner and reconnect for `vault-authoring-browser.mjs:89–112`. Require both themes
and retain authenticated route tests for persistence. In a separate fresh directory
omit the second producer and verify the file check fails before Node.

```sh
set -e
npm run build:css
npm run check:css
VAULT_AUTHORING_BROWSER_FIXTURES="$(mktemp -d)"
export VAULT_AUTHORING_BROWSER_FIXTURES
require_fixture_test() {
  printf '%s\n' "$1"
  printf '%s\n' "$1" | grep -Eq 'test result: ok\. [1-9][0-9]* passed'
}
picker="$(cargo test --locked --offline --lib vault_authoring_picker_is_owner_scoped_and_only_exposes_approved_metadata)"
require_fixture_test "$picker"
owner="$(cargo test --locked --offline --lib vault_authoring_owner_forms_and_reconnect_states_emit_real_browser_markup)"
require_fixture_test "$owner"
for fixture in source.html consent.html app.js owner.html reconnect.html
do
  test -s "$VAULT_AUTHORING_BROWSER_FIXTURES/$fixture"
done
node --test scripts/tests/vault-authoring-browser.mjs
```
