# p02 — Fix findings for 4db92462 (SaaS integration catalog)

No backward compatibility: schema or payload changes reset the database instead of migrating
(see `AGENTS.md`).

## Identity

- Phase ID: `p02` (plan `fix-commits`, ID prefix `FC-P02`).
- Workflow: `implement-opus-reviewed-2_4`; skill dir
  `/Users/mac02/dev/openbot/.claude/skills/implement-opus-reviewed-2_4`.
- Record root: `/Users/mac02/dev/openbot/plan/fix-commits/phases/p02/docs/`.
- Agents:
  - Root = author A: session 7dcc85ef-2916-486b-9ade-38f927e11b22, Opus 5.5 at xhigh (user
    confirmed 2026-12-08).
  - Reviewer B: Fable / medium, agent a08067a50b4290c41 (the same reviewer as p01, continued
    with SendMessage).
- Compaction: default auto-compaction (user's choice). The 75% target is not in effect.
- Worktree and base:
  - Worktree/branch: `/Users/mac02/dev/openbot`, `main`. Phases run one after another in this
    tree.
  - Starting commit: `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`.
  - Starting tree: p01 accepted in phase, digest 8de23a96c63ba88b98ba2bd54f996b9d05bcd7425b41fbfc3c153aaf37e1a8e0.
- Preserved pre-existing changes: all of p01's uncommitted work, plus untracked
  `plan/fix-commits/`, `plan/fix-connections/` and two `.trail/learnings/` files.
- Snapshot exclusions: `plan/fix-commits/phases` and `plan/fix-commits/COORDINATION.md` (every
  phase's workflow records).
- Coordination: `/Users/mac02/dev/openbot/plan/fix-commits/COORDINATION.md` r4, checked
  2026-12-08. Applicable: FC-I1..FC-I5 r1, FC-I2 (02 #7 becomes a plan, not code), FC-I4/I5;
  FC-I6 and FC-I7 are p01's and not applicable. All acknowledged.
- Test DBs: `openbot_fc_p02_author` (A) and `openbot_fc_p02_review` (B), on local Postgres.
- Commits: none without user confirmation (FC-I4).

## Requirements

Source: `/Users/mac02/dev/openbot/plan/fix-commits/02-4db92462-saas-integration-catalog.md`.

- Findings in scope: #1–#6 and #8–#12.
- #7: a plan under `plan/fix-connections/` to wire up the gateway bridges, the MCP-directory
  install and the card producers. It is registered in `NO_BACKWARD_COMPATIBILITY_NOTES` and its
  documentation claims are corrected (FC-I2).
- Acceptance per finding: the failure scenario no longer occurs; the fix direction, or a
  recorded equivalent, is implemented; and a focused test tells the fixed behavior from the
  demonstrated failure.

## Batches

| Batch | Findings | Gate | Status |
| --- | --- | --- | --- |
| B1 execution, consent and trust | #1, #2, #3, #4, #5 | D1 r3, D2 r1, D3 r3 (PASS FC-P02-G3) | **accepted in phase** 2026-12-08: FC-P02-B1-R2 PASS at digest 24771502031f5572540a02c31dcb93f66aaff4cbd053b79aed358389f14abc15 (root recomputed the digest; evidence logs/FC-P02-B1-R2.evidence.json validated; coordination r4). R1 F5/F6 fixed. Not committed. |
| B2 import, Blueprint and catalog robustness | #6, #8, #9, #10, #11; #7 plan and doc corrections; the NoRenewal DB test carried from FC-P02-S2 | D4 r1 (PASS FC-P02-G3) | **accepted in phase** 2026-12-08: FC-P02-B2-R2 PASS at digest 1c5a53a4495a2104daaa77a64bf7f076cf4677448d61923c0a95ba83fcea5220 (root recomputed; evidence validated; coordination r4). R1 F7/F8/F9 fixed, S3 taken. Not committed. |
| B3 structure (#12) | #12: module splits, vault-card SQL behind persistence, idempotent connect GET, config `Err`, bounded query fields | none (moves and port extraction; no gated decision) | **accepted in phase** 2026-12-08: FC-P02-B3-R1 PASS at 1be0cddcdede7c35d3647f50103e7c7c59e3fe51c97ebd794b10e5ecf57d61ba (root recomputed; evidence validated). S4 (soft overrun of the 64-session cap under concurrent distinct opens) noted, not taken: expiry prunes the rows and the bound stays within the number of concurrent requests. Not committed. |

## Gated decisions (r1, author) — gate FC-P02-G1

### D1 (#2) — An HTTP operation's `output_schema` is its body schema; results are checked as the envelope

- **Facts:**
  - Every HTTP provider result is `{status, headers, body}` (`guarded_http.rs:173`).
  - Every producer writes a body schema:
    - the OpenAPI importer (`extract_success_response_schema`);
    - the GraphQL importer;
    - Blueprint `http_operations` (`docs/blueprints.md`: "JSON Schema for operation outputs");
    - hand-written operations.
  - `dispatch.rs::result_schema` wraps only MCP, so other targets compare the envelope against
    the body schema.
  - The `http.request` registry contract declares the envelope with `body: true`
    (`registry/actions.rs` ≈104-112).
- **Decision:**
  - One helper `http_result_schema(body_schema)` returns
    `{type: object, additionalProperties: false, required: [status, headers, body], properties:
    {status: integer 100..599, headers: <existing headers()>, body: <body_schema>}}`.
  - It is used by:
    - `dispatch.rs::result_schema` for `ActionTarget::Connection { resource_kind: "http" }`,
      alongside the MCP arm;
    - the registry's `http.request` operation contract, where the body becomes the operation's
      `output_schema` instead of `true`;
    - the registry's `tool.call` path, when the selected tool is an HTTP operation (agent tool
      contract, `agent_contract.rs:59`).
  - Callers read `output.body.*`, and docs say so.
  - `output_schema` keeps meaning "body" everywhere it is authored. `policy_revision` is
    unchanged, since it digests the authored body schema.
- **Invariants:** the validated result shape equals the provider result shape for every
  HTTP-operation path, and a write whose body matches its schema always commits its receipt.
- **Failure modes:**
  - A body that does not match fails before the receipt commits, as today but now correctly.
  - Workflows that read `output.id` must read `output.body.id`. No compatibility path: such
    reads were already broken.
- **Affected contracts:** `result_schema`; the registry `http.request` and `tool.call`
  contracts; the agent tool contract for HTTP tools; workflow docs. The consumers to trace are
  `validate_action_result` callers and the receipts in `action_receipts.rs:257,314`.
- **Verification:**
  - A DB-backed runtime test on a generated operation:
    - an array response schema with `required` items, and a write with `required: [id]`;
    - both calls commit receipts;
    - a body violating the schema is refused before the receipt.
  - A registry contract test.

### D2 (#3) — Cards never come from message bodies; card links stay on the application origin

- **Facts:**
  - The only reader that turns a message body into a card is the mailbox
    (`pages/mailbox.rs` ≈2688, `decode_in_app_card(&message.body)` for outbound Agent/System).
  - No production producer emits cards (#7).
  - The producers `connect_app_card` and `request_secret_card` build an absolute `action_url`
    from `public_origin`; the Slack and Teams renderers use it as a button URL.
  - `validate_safe_action_url` accepts any HTTPS host.
- **Decision:**
  - (a) The mailbox never decodes cards from message bodies: agent and system text renders as
    text.
    - `render_chat_integration_card` stays reachable only from tests, under
      `cfg_attr(not(test), expect(dead_code, reason = "wired by plan/fix-connections/02"))`.
    - The trusted card channel is designed in the #7 plan: a server-written prompt-delivery
      row, never a body.
  - (b) `action_url` in the domain is a relative path under `/ui/profile/vault/`, validated
    strictly: no `..`, no `//` and no scheme.
    - External renderers (the Slack blocks and the Teams adaptive card) join it with the
      configured public origin they are built with: `SlackRenderer` and the Teams renderer gain
      a `public_origin`, from `AppConfig` / `APP_DOMAIN_NAME`.
    - The producers stop taking `public_origin`.
  - (c) The card's company, destination and scope text is untouched in this phase. No
    production producer exists; the #7 plan requires server-built metadata.
- **Invariants:** no model output can render as a native card, and no card link can leave the
  application origin.
- **Failure modes:** a renderer without a public origin refuses to render a card with an action
  URL. That refusal is a render error, never a link elsewhere.
- **Affected contracts:**
  - `InteractivePrompt` validation;
  - the Slack `render_interactive_prompt_blocks` and Teams `render_adaptive_card` signatures,
    and renderer construction in `infra/setup/mail.rs`;
  - the mailbox bubble.
- **Verification:**
  - A page test: an outbound agent message whose body is the card envelope renders escaped,
    with no card markup.
  - Validator tests: `https://evil.example/ui/profile/vault/…` and `//evil/…` are refused;
    `/ui/profile/vault/request-secret?…` is accepted.
  - Slack and Teams render tests: the button URL is the configured origin plus the path.

### D3 (#4) — Each capability bundle is its own app; scopes and path rules follow the app

- **Facts:**
  - `begin_connect` (`connect.rs:256-316`) requires the requested capabilities to equal
    `entry.app.capabilities`, so the app is already the capability boundary.
  - Grants bind to `AuthorizationSnapshot.app` and the `app_policy` digest.
  - `with_capability_subset` (`manifests/mod.rs:249-286`) narrows an app, dropping rules that
    need other capabilities, but only tests call it.
  - Production registers one full app per manifest (`infra/integrations.rs:163` →
    `manifest_registration`), so connect asks for every scope (`requested_scopes`).
  - `scope_bundles` maps bundle → provider scopes, and nothing in production reads it.
  - `ApiPathPattern` supports only Prefix and Exact (`destinations.rs:121`).
- **Decision:**
  1. The manifest field `scope_bundles` is replaced by
     `capability_bundles: {name: [capability, …]}` (no backward compatibility). Validation:
     names match `[a-z][a-z0-9_]*`, every capability is declared, no bundle is empty, and the
     bundle count stays within the existing preset bound.
     - The GitHub bundles become `read_only: [github.repo.read]` and
       `issue_pr_write: [github.repo.read, github.issues.write]`; other vendors map the same way.
  2. Registration expands a manifest with bundles into one app per bundle through
     `with_capability_subset`: app id `{manifest.id}-{bundle}`, display name
     `"{display} — {bundle label}"`.
     - A manifest without bundles registers its single full app.
     - The catalog and the connect UI list these apps (`ui_integrations.rs:645`,
       `catalog/mod.rs`).
  3. Requested scopes come from the selected app: `default_scopes` ∪ the scopes of its
     capabilities. This is what `requested_scopes(app)` already computes once the app is
     narrow. The token itself is the primary least-privilege control: a Linear `read` or GitHub
     read-only token cannot write, whatever the path rules say.
  4. Path patterns gain `*` = exactly one non-empty segment, in both prefix and exact rules.
     The GitHub write rules become:
     - POST exact `/repos/*/*/issues` and POST/PATCH prefix `/repos/*/*/issues/`;
     - POST exact `/repos/*/*/pulls` and POST/PATCH prefix `/repos/*/*/pulls/`.
  5. `execute.rs` keeps passing the app's capabilities. With narrow apps those are the grant's
     capabilities: requested equals the app, and grants bind to the app plus its policy digest.
     A comment states this so it is not mistaken for the full list again.
  6. The consent page shows the selected app's real requested scopes (from the engine), not the
     query string's `scopes`. The query field is removed.
- **Invariants:**
  - A connect never asks for scopes beyond its app.
  - An app's path rules never admit a method or path its capabilities do not cover.
  - A grant cannot widen without a new connect to a different app.
- **Failure modes:** an existing account bound to the old full app id disappears after the
  reset, which is accepted.
- **Affected contracts:**
  - the manifest schema and all 8 definitions;
  - registration and catalog listing;
  - connect card, consent and query parsing;
  - `ApiPathPattern` and its parser;
  - tests that use the full app ids.
- **Verification:**
  - Unit tests:
    - registration yields per-bundle apps with the expected capabilities, rules and requested
      scopes (GitHub read_only requests no `repo`);
    - path wildcards (`/repos/o/r/issues` is matched; `/repos/o/r` PATCH is not);
    - a read-only app refuses PATCH `/repos/{o}/{r}`.
  - A DB test: connect to a read-only bundle app, where the authorize URL scope lacks write
    scopes and execution of a write path is denied.
  - A consent page test: it shows the engine's scopes.

### D4 (#8, batch B2) — Connection creation and operation import commit together

- **Facts:** `ui_integrations.rs` ≈586-606 calls `create_http`, then `import_spec_operations`,
  in separate transactions. Slugs are validated by `validate_operation_slug` at preview, but by
  `TypeName::parse` at commit.
- **Decision:**
  - `validate_operation_slug` delegates to `TypeName::parse` plus the existing reserved-prefix
    checks.
  - `normalize_operation_slug` prefixes any dotted part that starts with a digit with `v`
    (`get_v1.0_users` → `get_v1.v0_users`), so every preview-accepted slug commits.
  - A new persistence method `create_http_with_operations` creates the connection and imports
    the operations in one transaction. The route uses it for "new connection".
- **Invariants:** a failed import leaves no connection, and preview acceptance implies commit
  acceptance for slugs.
- **Verification:**
  - A unit test: every normalized slug from a corpus, including `GET /v1.0/users`, passes
    `TypeName::parse`.
  - A DB test: an import that fails at commit leaves no connection row, and a retry with the
    same slug succeeds.

## Gate r2 — answers FC-P02-G1 (F1, F2, S1)

### D1 r2 (#2, answers F1) — the operation's stored tool contract is the envelope

- **Correction:** r1 wrapped at `dispatch.rs::result_schema` and keyed on
  `ActionTarget::Connection { http }`. That misses `ActionTarget::Local { http }`:
  - connection-less HTTP tools run as `Local` (`http_runtime.rs:55-72`);
  - agent HTTP tools run as `Local` (`agent_contract.rs:57-60`);
  - registry `tool.call` selects connection-less tools, and every one of those is an HTTP
    operation, since an MCP tool always has a connection (`http_runtime.rs:169-183`).

  r1 also risked wrapping raw `http.request` twice, because its contract is already the
  envelope.
- **Decision r2:** wrap once, where an HTTP operation's tool contract is built. The single
  production site is `generated_operation_to_http_operation` (`application/workflow/http.rs`
  ≈212). Spec import and Blueprint both reach it through `GeneratedConnectionOperation`, and the
  stored `workflow_http_operations.snapshot` that `policy_on` reloads is that snapshot. There:
  - `ToolSnapshot.contract.output_schema = http_result_schema(op.output_schema)`, the envelope
    with `body` = the authored body schema;
  - `policy_revision` keeps digesting the authored body schema.
- **Every reader then sees the envelope with no further change:**
  - registry `tool.call` (`tool.output_schema`);
  - the agent tool's frozen contract (`agent_action_snapshot` copies `tool.output_schema`);
  - `dispatch.rs::result_schema` (non-MCP → the frozen contract);
  - `sample/dispatch.rs` and `registry/budget.rs`, which read the contract;
  - registry `http.request` with an operation, which changes from `body: true` to the
    operation's tool contract output, i.e. the same envelope.
- **Unchanged:** raw `http.request` (envelope with `body: true`) and MCP (`mcp::tool_result`).
  `dispatch.rs` itself is unchanged, so nothing is wrapped twice.
- **The helper** `http_result_schema(body)` sits next to the `headers()` registry schema. The
  shared `headers()` definition is the single source of the header shape.
- **Verification:**
  - `http.request` with an operation, `tool.call` and an agent HTTP tool each run against a
    generated operation whose response schema is an array with `required` items, and a write
    with `required: [id]`.
  - Each commits its receipt. A body that violates the schema is refused before the receipt.
  - Raw `http.request` still validates against the plain envelope, not a double wrap.
  - A unit test: the snapshot's output is the envelope, while `policy_revision` digests the
    body.

### D3 r2 (#4, answers F2) — a token carries exactly its app's capability scopes, and per-app accounts

- **Correction:** OAuth accounts are keyed by owner, provider and `authorization_key`, a hash
  of subject and client (`oauth_engine.rs` ≈523-536), so bundle apps for one identity share one
  account and token. A write connect then upgrades the read-only grant's token, and a read-only
  connect downgrades the write grant's. `validate_use` checks only "at least".
- **Decision r2**, in addition to D3 r1 points 1–6:
  - (a) Exactly the app's capability scopes. "Capability scopes" means the union of the
    manifest's `capability_scopes` values; default and OIDC scopes outside that vocabulary are
    ignored.
    - At connect (`exchange`), a token whose capability scopes are not exactly the app's is
      refused. Too few gives the existing `MissingPermissions`. Too many gives a new
      `ConnectStatus::ExcessPermissions`, whose message says the provider granted more than
      this app asks for and to revoke the app's access at the provider and reconnect.
    - At use, `validate_use` checks both directions.
    - So no grant ever runs with a wider token, whatever the provider does.
  - (b) Per-app accounts without a schema change. The OAuth `authorization_key` hashes subject,
    client and the token's sorted capability-scope set. By (a) that set equals the app's, so
    the read-only and write bundles of one identity are separate accounts and never replace
    each other's token.
    - A refresh that echoes a different capability set is refused by the same check and the
      account goes `reconnect_required`.
  - (c) Providers that merge scopes across authorizations: Google's `include_granted_scopes` is
    removed from the Gmail and Calendar manifests. It would merge Gmail and Calendar scopes,
    since they share one Google client. A provider that still merges, such as possibly a GitHub
    OAuth App the user authorized for `repo` earlier, gets the clear (a) refusal instead of a
    silently wider grant.
- **S1 (taken):**
  - Each vendor's capability-to-scope map is confirmed. GitHub read-only requests `read:user`
    only, with no `public_repo`, which is enough to read public repos.
  - The app-id rename is traced through docs, Blueprint and preset references.
  - POST under `/repos/*/*/issues/` deliberately covers comments, labels and reviews on issues
    and PRs.
- **Verification (added):**
  - Both connect orders for one identity: read-only then write, and write then read-only. Each
    produces two accounts, and each grant's token scopes equal its app's.
  - A union token for the read-only app is refused with `ExcessPermissions`.
  - `validate_use` refuses a wider token.
  - Linear read-only gets a `read`-only token, and its account is separate from the write
    account.

### D2 and D4 — S1 notes (taken; no change to the decisions)

- **D2:** `decode_in_app_card` and `encode_in_app_card` lose their production caller and get
  the same `expect(dead_code)` pointing at the #7 plan.
  - The public origin is taken from the configured `APP_DOMAIN_NAME` and is HTTPS, or HTTP for
    local hosts, as the OAuth redirect already requires.
  - The relative path refuses backslashes and control characters.
- **D4:** the duplicate-slug check runs after normalization, so `/v1.0/x` and `/v1.v0/x`
  colliding is reported at preview.

## Implemented ahead of the gate (routine, independent of D1–D4)

- **#5:** `spec_import/graphql_document.rs`, a lexer check called from `validate()`, with unit
  test `graphql_document_must_be_one_operation_of_its_declared_kind`. The Blueprint plan
  callout shows the document.
- **#1:**
  - `scope_delimiter` and `granted_scope_prefixes` manifest fields, with validation;
  - `canonical_scope`: strip declared prefixes, apply aliases, and use the manifest's own case;
  - a token response without `scope` means granted as requested (RFC 6749 §5.1);
  - only capability scopes must come back;
  - an expired access token is never injected;
  - Linear is `strict_rotating` with `","`; Microsoft declares the Graph prefix.
  - D3 r2 (a) builds on this: the exact-set check replaces the subset check written here.

## Gate r3 — answers FC-P02-G2 (F3, F4)

### D1 r3 (#2, answers F3) — one constructor for every HTTP operation, enforced on persist

- **Correction:** `workflow_http_operations` has two insert paths:
  - `persistence/workflow/http.rs` ≈624, the generated path;
  - ≈480, `register_http_operation`, whose callers build their own snapshot: the JSON API
    `register` handler (`routes/connection_levels/authoring.rs:92-112`) and the gateway bridge
    (`gateways/mod.rs:545-565`, compiled but unwired, #7).
- **Decision r3:**
  - **One constructor.** `HttpOperation::new(company, name, input_schema, body_schema, effect,
    policy_revision, approval_required)` in `application/workflow/http.rs` builds the
    `ToolSnapshot` with `output_schema = http_result_schema(body_schema)`.
  - **Every producer uses it:**
    - `generated_operation_to_http_operation`;
    - the JSON API `register` handler, whose `output_schema` field now means the body schema;
      the API docs say so;
    - the gateway bridge, with body `true`.
  - **Enforced on persist.** `HttpOperation::validate` requires the contract's
    `output_schema` to be exactly `http_result_schema(<properties.body>)`.
    - Every insert path (`register_http_operation`, the generated upsert) and every reload
      (`policy_on`) already runs `validate`.
    - So a producer that bypasses the constructor is refused before anything is stored, and
      "`output_schema` means body when authored, envelope when stored" holds on every path.
- **Verification (added):** an operation registered through the JSON API with an array body
  schema:
  - commits its receipt;
  - has the envelope as its `http.request` step contract;
  - a snapshot whose output is not the envelope is refused by `register_http_operation`.

### D3 r3 (#4, answers F4) — the limit of the exact-scope check, stated

- **Where the check cannot see:** for a provider whose token response omits `scope`, the
  recorded set is the requested set (RFC 6749 §5.1), so the exact-scope check cannot see a wider
  token. Of the eight manifests:
  - only HubSpot omits `scope` as documented;
  - Notion and Stripe have no capability scopes;
  - GitHub, Google, Linear and Entra echo `scope`.
- **What protects HubSpot instead:** its bundle apps rely on their path rules, which separate
  read from write:
  - GET `/crm/v3/objects/` requires `hubspot.crm.read`;
  - POST/PATCH `/crm/v3/objects/` requires `hubspot.crm.write`;
  - `with_capability_subset` drops the write rule from a read-only bundle app, so that app
    cannot POST or PATCH whatever its token allows;
  - a side effect: HubSpot's POST `…/search` is unavailable to the read-only bundle, which is
    the restrictive direction.
- **Not done:** a token-information check, for example HubSpot `GET
  /oauth/v1/access-tokens/{token}`, is not added in this phase.
- **Wording correction:** the r2 claim is restated as "no grant runs with a token wider than
  its app where the provider reports granted scopes; where it does not (HubSpot), the app's
  pruned path rules bound it."
- **Verification (added):** a HubSpot read-only bundle app refuses POST and PATCH
  `/crm/v3/objects/…` with a token response that carries no `scope`.

## Consolidated B1 rules (as gated, FC-P02-G3 PASS)

- **D1:** one constructor, `HttpOperation::new(…, body_schema, …)`, used by the generator, the
  JSON API `register` handler and the gateway bridge. The stored `output_schema` is
  `http_result_schema(body)`, enforced by `HttpOperation::validate` on every insert and reload.
  `policy_revision` digests the authored body. Registry `http.request` with an operation uses
  the tool's output; raw `http.request`, MCP and `dispatch.rs` are unchanged. Fixtures that
  register with a bare `true` output move to the constructor.
- **D2:**
  - The mailbox never decodes cards from bodies.
  - `action_url` is a relative `/ui/profile/vault/` path, with no `..`, `//`, scheme,
    backslash or control characters.
  - The Slack and Teams renderers join it with the configured public origin, and producers
    stop taking an origin.
  - The in-app card render, decode and encode functions are test-only, pending the #7 plan.
- **D3:**
  - Manifests use `capability_bundles`; registration creates one app per bundle via
    `with_capability_subset`, with id `{manifest}-{bundle}`.
  - Requested scopes follow the app. Capability scopes must equal the app's exactly: fewer
    gives `MissingPermissions`, more gives `ExcessPermissions`, checked at connect and at use.
  - The OAuth `authorization_key` includes the capability-scope set, so bundle apps are
    separate accounts.
  - Google `include_granted_scopes` is removed.
  - Path patterns gain one-segment `*`, and GitHub writes are narrowed to issues and pulls.
  - The consent page shows the engine's scopes.
  - Where a provider omits `scope` (HubSpot), the pruned path rules bound the app.

## B1 implementation notes (author)

- **D1:**
  - `registry::http_result_schema` sits next to `headers()`.
  - `HttpOperation::new` and `HttpOperation::body_schema`; the envelope rule is the first check
    in `validate`.
  - The generator, the JSON API `register` handler (`connection_levels/authoring.rs`) and the
    gateway bridge use `new`.
  - Registry `http.request` with an operation returns `tool.output_schema`.
  - Fixtures: 14 `HttpOperation` literals were wrapped mechanically, and
    `provisioning_tests::http_operations_cannot_take_a_built_in_name` wraps first so its refusal
    is still the reserved-name rule.
- **D2:**
  - `validate_safe_action_url` accepts only relative `/ui/profile/vault/` paths. It refuses
    `//`, `\`, `.` and `..` segments, empty segments, schemes and control characters.
  - Producers drop `public_origin`.
  - `SlackRenderer` and `TeamsRenderer` hold an optional public origin, set through
    `with_public_origin(config.public_base_url())` in `infra/setup/mail.rs`. A linked card with
    no origin is a render error.
  - The mailbox's body-decode branch is removed.
  - The test-only notes on the card codec and render are doc comments: `pub` items never trigger
    `dead_code`, so an `expect` would be unfulfilled.
- **D3:**
  - `capability_bundles` sits on `ConnectorManifest` and is OAuth-only; `apps()` expands it.
  - `with_capability_subset` now records `withheld_capability_scopes`: the removed
    capabilities' scopes that the kept ones do not share. That is the vocabulary for
    "more than the app".
  - Registration (`infra/integrations.rs`) and the first-party catalog iterate `apps()`.
  - `OAuthManifestConfig::requested_scopes` is the single computation, used by the engine and
    by `ConnectApp.requested_scopes`, which the consent page shows. The query `scopes` field is
    removed.
  - In the engine: `ScopeFit`, plus `capability_scopes_in` over capability scopes and withheld
    scopes. Exchange gives `MissingPermissions` or `ExcessPermissions`; `validate_use` requires
    an exact fit; `authorization_key` hashes subject, client and the capability-scope set.
  - `ConnectStatus::ExcessPermissions` was added, with its schema CHECK value and UI message.
  - Manifests: `scope_bundles` replaced by `capability_bundles`. Gmail `draft_only` is dropped,
    being identical to `read_only` since no drafting capability exists. Notion stays one app.
  - Path patterns: a whole-segment `*`. GitHub writes are POST exact and POST/PATCH prefix on
    `/repos/*/*/issues` and `/repos/*/*/pulls`.
- **Tests that model sharing or widening, changed on purpose:**
  - The renewal `google_registry` and `shared_runtime` second apps now carry the account's
    capabilities, since a narrower app may not use a wider token.
  - `connect_tests::lifecycle` is now
    `google_vault_broader_consent_is_a_separate_account_and_never_widens_one_in_place`.
  - The Google incremental-scopes test now asserts the parameter is absent; the combined
    cross-manifest token still validates, because another manifest's scopes are outside the
    vocabulary.
  - The consent test uses `gmail-read_only`.
- **#1:**
  - `scope_delimiter` and `granted_scope_prefixes`, with `canonical_scope` (prefix, alias, then
    the manifest's case).
  - A missing `scope` means the requested scopes.
  - `scope` may be a string or a list.
  - `CredentialAdapter::expired`: the `NoRenewal` branch of resolution goes through
    `write::reconnect` when the token has expired.
  - Linear and Microsoft manifest values.
- **#5:** `graphql_document.rs` and the plan-callout note.
- **p01 escape:** the B2 card's `textarea-bordered` class is replaced (daisyUI 5).

## Acceptance mapping (B1, actual)

| Criterion | Test (decisive assertion) | Notes / unproved by stand-ins |
| --- | --- | --- |
| #2 / D1: a call commits against the envelope of the body schema | `vault_tests::spec_import_tests::spec_import_runtime_executes_generated_rest_and_graphql_operations_through_vault_and_approvals`: `ContactResponse` now `required: [id]`; the GET completes `Ok` with `status = 200` and `body.id = contact-1` | Before D1 this completed `Err` (envelope checked against a schema requiring top-level `id`). Exercised: `http.request` with an operation. `tool.call` and the agent tool read the same stored contract (inspection plus the next row) |
| D1: one constructor; non-envelope refused on persist | `application::workflow::http::operation_contract_tests::http_operation_contract_is_the_envelope_of_its_body_schema` (body schema kept, envelope stored, bare body or `true` refused by `validate`, which `register_http_operation` and `policy_on` call) | JSON API `register` builds through `HttpOperation::new` (inspection; no route test added) |
| #3 / D2: an agent body never renders as a card | `ui_vault_cards::tests::connect_card_resume_enforces_…`: an outbound agent message whose body is the encoded card shows no `data-prompt-kind`, no "Protected Credential", and the envelope text | |
| D2: card links stay on the application | `interactive::tests::card_links_are_application_paths_only` (evil host, the app's own absolute URL, `//`, `..`, `.`, `//` inside, backslash, non-vault path, `javascript:` refused); `slack::egress::card_origin_tests::slack_card_links_join_the_configured_origin_or_are_refused`; the updated vault-card tests assert the joined Slack and Teams URLs | Teams refusal-without-origin shares code shape with Slack (inspection) |
| #4 / D3: bundle apps, scopes and rules | `manifests::bundle_tests::capability_bundles_become_least_privilege_apps`: GitHub read-only requests `read:user` only, cannot POST issues or PATCH a repo; the write app reaches issues and pulls (and comments) but not PATCH repo or POST hooks; HubSpot read-only keeps GET and loses POST/PATCH; no `include_granted_scopes`; every bundle app validates | |
| D3: path wildcards | `manifests::bundle_tests::path_wildcards_match_one_segment` | |
| D3: exact scopes at connect, separate accounts, exact at use | `manifest_pack_tests::bundle_apps_take_exactly_their_scopes_and_are_separate_accounts`: a merged `repo` token for read-only gives `ExcessPermissions`; the read-only and write connects share a subject but differ in `authorization_key`; `validate_use` refuses a wider and a narrower token | Both connect orders through the DB store: `connect_tests::lifecycle::google_vault_broader_consent_is_a_separate_account_and_never_widens_one_in_place` (read then full gives two accounts; the read grant stays enabled; reconnecting read with full scopes is not `Connected`) |
| D3: registration and catalog per app; consent shows real scopes | `infra::integrations::tests::connector_registry_activates_only_configured_oauth_vendors` (HubSpot read-only has only `hubspot.crm.read`; five registered manifests); `catalog_gateway_tests` (14 apps); the consent part of `ui_vault_cards::tests::connect_card_resume_…` (gmail-read_only page shows `gmail.readonly`, not `gmail.send`) | |
| #1: vendor token shapes | `manifest_pack_tests::oauth_engine_pkce_connect_and_identity_extraction_across_provider_modes`: HubSpot without `scope` connects and stores the requested write scope; Linear's authorize URL joins with `,` and its comma echo connects; Entra's lower-case resource-qualified echo connects and is stored as `Mail.Read` and the rest | `scope` as a JSON list: covered by the deserializer only (inspection) |
| #1: expired non-renewing token | `bundle_apps_take_exactly…` tail: `CredentialAdapter::expired` is false without an expiry and true after `expires_at` | The resolve branch calling `write::reconnect` is covered by inspection only (three lines reusing the tested reconnect path) |
| #5: GraphQL document | `spec_import::graphql_document::tests::graphql_document_must_be_one_operation_of_its_declared_kind`, called from `GeneratedConnectionOperation::validate`, which parse, plan, apply, store and reload all call | Plan callout text: inspection |
| p01 escape | `pages::tests::no_page_reaches_for_a_class_daisyui_5_removed` | |

## B1-R1 corrections (author, for FC-P02-B1-R2)

- **FC-P02-F5 (fixed):** one capability vocabulary for spelling and fit.
  - The root cause was two separate lists. `canonical_scope` restored case only from
    default and capability scopes, while `capability_scopes_in` also read the withheld scopes.
    So a lower-case `mail.send` echoed to a read-only Outlook app kept its echo spelling and fell
    outside the vocabulary.
  - Both now read `OAuthConnectorAdapter::capability_vocabulary()` (capability plus withheld
    scopes).
  - Test: `manifest_pack_tests::bundle_apps_take_exactly_their_scopes_and_are_separate_accounts`
    connects `microsoft_outlook-read_only` twice. An Entra lower-case echo including
    `https://graph.microsoft.com/mail.send` gives `ExcessPermissions`; the exact read-only echo
    connects.
- **FC-P02-F6 (fixed):** the GraphQL lexer compares bytes (`bytes[i..].starts_with(b"\"\"\"")`,
  and the same for `...`). Name slices start and end on ASCII bytes. Test cases added: a block
  string and a plain string holding non-ASCII text are accepted; a non-ASCII name and an
  unterminated block string holding `é` are refused without panicking.
- **FC-P02-S2 (taken in part):**
  - `validate_safe_action_url` refuses any `%` in the path part, since vault paths need no
    escapes. `%2e%2e` and `%2f` cases are added to `card_links_are_application_paths_only`.
  - The lifecycle test now asserts `IdentityMismatch`, that the read-only account's revision is
    unchanged, and that it still holds a read-only token.
  - A `scope` JSON list case is added to the bundle test.
  - The DB test for the `NoRenewal` expiry branch is deferred to B2, as B suggested; it stays
    NOT EXERCISED for B1.

## B2 implementation notes (author)

- **#8 / D4:**
  - `normalize_operation_slug` gives a dotted part that starts with a digit the prefix `op_`
    (first part) or `v` (later parts).
  - `validate_operation_slug` also requires `TypeName::parse`, and refuses names through the
    commit's own `provisioning::is_reserved_tool_name`, plus `http.request` and `tool.call`.
  - Found while tracing: the preview's hard-coded reserved list missed `search_knowledge`,
    `goal.status`, `channel.call`, memory, escalation and local-agent names. Those were the same
    preview/commit mismatch, now closed.
  - `create_http` is now `begin` + `create_http_on` + commit.
  - `HttpConnectionOperations::create_http_with_operations` creates the connection and upserts
    the operations in one transaction; the spec-commit route uses it for "new connection".
- **#11:**
  - `ensure_http_connection_capacity` (persistence `workflow/http.rs`) counts under the company
    write lock (`companies FOR NO KEY UPDATE`). Both creators already take that lock first:
    `authorize_person_with_locks` and `begin_department_write`. Taking it again is a no-op that
    keeps the guarantee local. No new lock or lock order is added.
  - An advisory lock was tried first and dropped: the competing-creator test showed the
    company row lock already serialises creators, so it was redundant.
  - It is used by `create_http_on` and by Blueprint `ensure_unbound`.
  - Blueprint parse caps distinct connections per document at `MAX_HTTP_CONNECTIONS` = 32.
- **#10:** `tidy_http_operation` canonicalises `origin` through `HttpOrigin::parse` and `method`
  through `HttpMethodPolicy::parse(..).as_str()` before validation. The plan and the apply
  origin check then compare canonical values.
- **#9:**
  - `McpDirectorySource` caches a failure for `MCP_DIRECTORY_FAILURE_TTL` (60s), bounds each
    fetch by `MCP_DIRECTORY_FETCH_DEADLINE` (5s, giving `Unavailable`), and single-flights
    refreshes behind a `tokio::sync::Mutex<()>`, with the cache rechecked after the lock is
    taken.
  - `parse_mcp_directory_index` skips invalid entries and logs how many. The entry-count and
    byte limits still refuse the whole index.
  - The cache clock is `tokio::time::Instant`, so paused-time tests drive it.
- **#6:**
  - `compile_openapi_root` is split into `pinned_server` (server variables replaced by their
    defaults; the first server on the pinned origin is used, the rest ignored),
    `compile_rest_operation` (its own `RefResolver`, so the budget is per operation),
    `merged_parameters` (operation-level overrides path-level by `in` and `name`; each resolved
    once) and `OperationInput`.
  - Values already resolved are no longer resolved again.
  - Failures are recorded as `ParsedSpecPreview.skipped`
    (`SkippedOperation { operation, reason: SkipReason }`). `Compiled` is shared with the
    GraphQL compiler, which compiles per field with its own expansion count.
  - A spec with no compilable operation is still refused, with the first skip's error.
  - Query names: `validate_query_param_name` accepts printable ASCII (names are
    percent-encoded).
  - `pattern` is dropped when the validator's regex engine cannot compile it.
  - Recursion:
    - Through structure, it becomes `{}` (sanitized to `{"type":"object"}`) at the first
      repetition. GraphQL recursive input types become `{"type":"object"}`.
    - A cycle of bare `$ref` aliases, where every step back is another `$ref`, is still
      refused, so `catalog_e2e_hostile_openapi_and_ssrf_fail_closed_bounded` still holds.
  - Preview bound: compiled plus skipped operations count toward `MAX_SPEC_PREVIEW_OPERATIONS`.
  - The preview fragment lists the skips (`render_skipped_operations`).
  - **Raised limit (AGENTS.md):** `MAX_RESOLVED_NODES` and `MAX_REF_EXPANSIONS` were
    per-document and are now per-operation.
    - What fails early instead:
      `import_tests::bad_operations_are_skipped_with_their_reason` pins an operation of 64,000
      resolved nodes as `TooLarge`. A raised budget would let it through to the schema compiler
      (4,096-node cap), so the skip would become `Unsupported` and the test would fail.
    - The document stays bounded: at most 256 operations, compiled one at a time, at this
      budget each. Kept schemas are bounded by `tool_schema` (64 KiB and 4,096 nodes each).
  - Not taken: "resolve only the selected schema". The preview must show every operation, so
    it resolves them all; per-operation budgets make the cost proportional instead.
- **Tests that asserted the old whole-spec refusals, changed on purpose:**
  - `spec_import_parser_…_adversarial_rejection`: a `Node { next: Node }` spec and a GraphQL
    `LoopInput { next: LoopInput }` now compile, with the repetition as `{"type":"object"}`.
  - `catalog_gateway_tests`: an index holding one unsafe entry now lists nothing, rather than
    erroring.
- **S2 carry-over:** `renewal::cache::integration_renewal_expired_token_without_renewal_requires_reconnect`.
- **#7:**
  - `plan/fix-connections/02-gateway-bridges-mcp-directory-and-connect-cards.md` is written and
    registered in `NO_BACKWARD_COMPATIBILITY_NOTES`.
  - `docs/vault-integrations.md` no longer says production emits cards or installs directory
    servers.
  - The directory entries in `docs/vault-integrations.md` and `docs/deploy.md` say "listing
    only" and give the new bounds.
- **Known residual, outside the findings:** an operation whose stored snapshot exceeds 64 KiB
  passes the preview but is refused at commit. With D4 that is now a clean refusal with no
  orphan connection, and the D4 database test uses exactly this case.

## Acceptance mapping (B2, actual)

| Criterion | Test (decisive assertion) |
| --- | --- |
| #8: preview slugs commit; reserved names agree | `spec_import::slug_tests::preview_slugs_are_names_a_stored_operation_accepts` (corpus passes `TypeName`; normalization is stable; `search_knowledge`, `goal.status` and `channel.call` are Denied) |
| #8 / D4: no orphan connection; the slug stays free | `connection_creation_tests::refused_import_leaves_no_connection_and_dotted_paths_commit` (a commit-refused op leaves no row; a retry with the same slug commits `get_v1.v0_users`) |
| #11: the cap holds under competition | `connection_creation_tests::the_last_connection_slot_goes_to_one_of_two_competing_creators` (two creators queued on the company lock; exactly one succeeds and the count is 256) |
| #11: per-document cap | `blueprint::document_tests::blueprint_document_caps_distinct_http_connections` |
| #10: canonical origin and method | `blueprint::document_tests::blueprint_document_http_operation_origin_and_method_are_canonical` (a loose spelling gives the same digest as the canonical one) |
| #9: single-flight | `mcp_directory::tests::concurrent_cache_misses_share_one_fetch` (8 concurrent misses, 1 fetch) |
| #9: negative cache and deadline | `mcp_directory::tests::failures_and_overdue_fetches_are_cached_briefly` (3 calls, 1 fetch; refetch after the TTL; a blackholed fetch ends at 5s and is cached) |
| #9: bad entry skipped | `mcp_directory::tests::invalid_entries_are_skipped`; `catalog_gateway_tests` (an unsafe entry is never listed) |
| #6: per-operation compile and fallbacks | `spec_import::import_tests::*` (servers and variables; override plus bracketed query names with an encoded request; pattern dropped plus recursion; 40 CRUD ops sharing a schema; skip reasons including `TooLarge`, `Unsupported` and `Refused`; GraphQL recursion) |
| #6: preview shows skips | `ui_integrations::tests::ui_integrations_catalog_…` (`Skipped (1)`, `GET /v1/remote`, the reason) |
| #6: alias cycles still refused | `catalog_e2e_tests::catalog_e2e_hostile_openapi_and_ssrf_fail_closed_bounded` |
| #1 (S2): NoRenewal expiry | `renewal::cache::integration_renewal_expired_token_without_renewal_requires_reconnect` (`ReconnectRequired`; the account is `ReconnectRequired`; 0 endpoint calls) |
| #7: plan registered; docs honest | the plan file, plus `src/main.rs` `NO_BACKWARD_COMPATIBILITY_NOTES` (inspection; `serve` lists it) |

## B2-R1 corrections (author, for FC-P02-B2-R2)

- **FC-P02-F7 (fixed):** the integration module no longer reaches into workflow code.
  - `validate_operation_slug` is self-contained again. Every dotted part must start with a
    lowercase letter, which with its character set and 64-byte cap implies `TypeName`. Its
    always-reserved list is back to `message.*`, `list_company_agents`, `create_agent`,
    `http.request` and `tool.call`.
  - The host applies the full reserved set:
    - `workflow::http::parse_spec_for_connection` is `parse_spec` plus
      `ParsedSpecPreview::refuse_names(provisioning::is_reserved_tool_name)`, which moves
      reserved operations into `skipped` as refused.
    - The spec-commit route's `fetch_and_parse_with_digest` and the adapter `fetch_and_parse`
      both use it.
  - The agreement test is
    `application::workflow::http::operation_contract_tests::preview_slugs_are_names_a_stored_operation_accepts`
    (slugs pass `TypeName`; `search_knowledge`, `goal.status` and `channel.call` are refused
    as reserved).
  - `spec_import::slug_tests` keeps only module-local assertions.
  - `scripts/integration-boundary.py` and its tests are in the B2 lint set, and `integrations::`
    is in the focused filters.
- **FC-P02-F8 (fixed):** `connection_creation_tests::a_blueprint_apply_is_held_to_the_connection_cap`.
  - An apply and a `create_http` queue on the company write lock for the last slot; exactly
    one succeeds and the count is 256.
  - A further apply at the cap is refused with the cap message, and the count stays 256. This
    second step is deterministic, and fails without the check in `ensure_unbound`.
  - An apply's `ApplyRefusal` maps to an error, so a refusal never counts as success.
- **FC-P02-F9 (fixed):** `RawMcpDirectoryIndex.servers` is `Vec<serde_json::Value>`, and each
  entry is decoded on its own. `invalid_entries_are_skipped` adds a missing field, an unknown
  `auth_mode` and a non-object entry.
- **FC-P02-S3 (taken):**
  - **(a)** The 256-operation preview bound is checked before every path item, so path-item
    skips count too.
  - **(b)** Query argument names are now safe tool-schema property names.
    - `query_argument_name` turns `$top` into `top` and `filter[status]` into `filter_status`.
    - The REST protocol records the wire name in `query_names` (argument → wire name; empty
      when the names agree), and `compile_operation_request` sends the wire name.
    - `validate` checks arguments with `validate_param_name` and wire names with
      `validate_query_param_name`.
    - Two spec names mapping to one argument skip the operation.
    - Reason: as I recall Claude's tool API, it restricts property keys to
      `^[a-zA-Z0-9_.-]{1,64}$` (not verified for other providers). A raw `$top` would then
      fail every call for that agent, not just this tool.
    - This changes the stored protocol JSON, which is fine under no backward compatibility.
    - Test: `import_tests::operation_parameters_override_path_parameters_and_query_names_may_be_bracketed`
      (properties `filter_status`, `id`, `top`; the request carries `%24top` and
      `filter%5Bstatus%5D`; a clashing pair skips the operation).

## B3 implementation notes (author)

- **Module splits:**
  - `adapters/integrations/oauth_engine.rs` (1,394 lines) is now the directory module
    `oauth_engine/`:
    - `mod.rs`: `OAuthClientCredentials`, `manifest_registration`, `gmail_registration` and
      the re-exports, 179 lines;
    - `http.rs`: the bounded OAuth HTTP client, 252 lines;
    - `credential.rs`: payloads, scope spelling and fit, and the `CredentialAdapter`, 379 lines;
    - `provider.rs`: the authorize URL, exchange, identity and finalize;
    - `renewal.rs`: `RenewalProvider`, 170 lines.
  - Items are moved, not rewritten. Private items that siblings use became `pub(super)`. The
    external paths (`oauth_engine::{OAuthHttpClient, OAuthClientCredentials,
    manifest_registration, gmail_registration, OAuthCredentialAdapter}`) are unchanged.
  - `exchange` (≈125 lines) is split along its phases:
    - `request_token`: form, post and bearer/opaque checks;
    - `token_expiry`;
    - `granted_scopes`: the RFC default, canonical spelling and exact fit;
    - then identity and the payload. `exchange` itself is now ≈25 lines.
  - `adapters/http/pages/integrations.rs` (1,180 lines) is now `pages/integrations/`, with
    `mod.rs` (shared helpers), `catalog.rs`, `connections.rs`, `spec_import.rs` and `vault.rs`.
    Public renderers are re-exported unchanged.
- **Vault-card SQL behind ports:**
  - New `application::ports::connect_card_sessions::ConnectCardSessions` (`open`, `get`),
    implemented on `PostgresPersistence` (`adapters/persistence/connect_card_sessions.rs`).
  - New `WorkflowWaits::event_wait(company, run, event, correlation)` returns the
    `ActivationRequest` (Postgres implementation in `workflow/waits.rs`; the worker-chain test
    script stubs it).
  - `ui_vault_cards.rs` no longer holds a `PgPool`; `VaultCardsWorkspace.connect_sessions`
    comes from the new `AppState.connect_card_sessions`.
- **Idempotent connect GET:**
  - `connect_card_sessions.session_key`: hex SHA-256 of (company, app, destination, proposal,
    run, correlation), with a unique `(user_id, session_key)` index. `open` deletes the
    person's expired rows, then upserts and renews the expiry. A page view therefore writes at
    most one row per context.
  - Live sessions per person are capped at `MAX_OPEN_CONNECT_CARD_SESSIONS` = 64, refused as
    BadRequest; an already open context still reopens at the cap.
  - The unused `scopes` column is dropped (no backward compatibility; the schema is edited in
    place).
- **Config:** `IntegrationOAuthConfig::from_env` and `from_lookup` return `anyhow::Result`, and
  `infra::integrations::gateway` propagates it with `?`.
  - The two `#[should_panic]` tests are replaced by
    `connector_registry_half_configured_oauth_vendor_fails_closed`, which covers both
    half-pairs and asserts the error text, plus an empty-lookup `Ok`.
  - `docs/vault-integrations.md` says "stops startup with an error".
  - Scope: the other `panic!`s in `infra/config.rs` are outside finding 02 #12 and unchanged.
- **Bounded query fields:** `ConnectConsentQuery::check_bounds` and
  `RequestSecretQuery::check_bounds` run first in their handlers. Limits: app 128 bytes,
  destination 2,048, correlation 256, key and label 256. An oversized value is a BadRequest
  (400), not a database error.

## Acceptance mapping (B3, actual)

| Criterion | Test (decisive assertion) |
| --- | --- |
| The split keeps behaviour | every `oauth_engine` / `manifest_pack` / `vault_` / `connect_tests` / `catalog_e2e` test passes unchanged; `pages::` tests (daisyUI scan over the new directory) pass |
| The vault-card SQL is behind ports; resume still works | `ui_vault_cards::tests::connect_card_resume_renders_ui_slack_teams_and_resumes_parked_workflow` and `protected_secret_card_…` (resume through `event_wait`) |
| The GET is idempotent | `connect_card_resume_enforces_…`: the same consent page shown twice gives the same session id and 1 row for the context |
| Sessions: per context, owned, capped | `ui_vault_cards::tests::connect_card_sessions_are_one_per_context_owned_and_capped` |
| Bounded query fields | `connect_card_resume_enforces_…`: a 257-byte correlation gives BadRequest |
| Config `Err`, not `panic!` | `infra::integrations::tests::connector_registry_half_configured_oauth_vendor_fails_closed` |

## Routine decisions (not gated; reviewed with each batch)

- **#1 OAuth semantics (B1).**
  - Scopes and delimiter:
    - Per RFC 6749 §5.1, a token response without `scope` means "granted as requested".
    - Only capability scopes must come back. Default and OIDC scopes (`openid`, `email`,
      `offline_access`, `User.Read`) are requested but not required back: identity extraction
      and refresh-token presence already prove them.
    - A manifest field `scope_delimiter` defaults to `" "`; Linear uses `","`. Response parsing
      accepts spaces and commas.
  - Refresh:
    - Linear's `refresh_policy` becomes `strict_rotating`.
    - A non-renewing account whose credential has an `expires_at` in the past resolves to
      "reconnect required" instead of handing out an expired token.
  - Fixtures replay each vendor's documented token response: HubSpot without `scope`,
    Microsoft echoing resource scopes only, Linear with commas.
- **#5 GraphQL document (B1).** `validate()` lexes the document and requires:
  - exactly one operation, introduced by `query` or `mutation` to match `operation_kind`;
  - no fragments or subscriptions;
  - the root selection's only field is `field_name`, with no alias;
  - nothing after the operation.

  The Blueprint plan callout shows the document.
- **#6 (B2).** Each operation compiles separately with its own budget. Failures are skipped
  with a recorded reason per operation, shown in the preview. Resolution covers only the
  selected schemas. The server matching the pinned origin is chosen and the rest ignored.
  Recursive or unsupported fragments fall back to a permissive schema. `pattern` is dropped when
  it does not compile.
- **#9 (B2).** The directory fetch gets:
  - a negative cache with a short TTL;
  - single-flight refresh;
  - a tight per-fetch deadline;
  - invalid entries skipped and logged.
- **#10 (B2).** `origin` is canonicalized through `HttpOrigin`, and `method` is upper-cased,
  when the document is parsed and tidied.
- **#11 (B2).** The company connection cap is enforced in Blueprint apply, and distinct
  connections per document are capped at parse.
- **#12 (B2).** Split `oauth_engine.rs` and `pages/integrations.rs`. Move the vault-card SQL
  behind persistence ports. GET `/ui/profile/vault/connect` becomes side-effect free or
  idempotent. Config validation returns `Err` instead of `panic!`. The `scopes` and
  `correlation` query fields are bounded in the handler.
- **#7 (B2).** The plan `plan/fix-connections/02-gateway-bridges-mcp-directory-and-connect-cards.md`
  is written and registered, and the `docs/vault-integrations.md` claims are corrected.

## Focused checks per batch

- **B1:**
  - `cargo test --lib --` with filters: `integrations::`, `oauth_engine`, `manifest_pack`,
    `catalog_e2e`, `vault_`, `workflow::actions`, `registry::`, `spec_import`, `interactive`,
    `slack::`, `teams::`, `mailbox`, `ui_vault`, `blueprint`.
  - Then grep the log for every new or changed test name.
  - Also: fmt, clippy (CI form), `source_modules`, and the boundary check.
- **B2:** `spec_import`, `ui_integrations`, `blueprint`, `mcp_directory`, `catalog` and
  `catalog_gateway`, plus the same lint set.
- **B3:** `oauth_engine`, `manifest_pack`, `ui_integrations`, `ui_vault`, `config`,
  `infra::integrations` and `pages::tests`, plus the same lint set and `source_modules`.

Split note (2026-12-08, author): #12 is moved to its own batch B3. It is mostly code moved
between files, plus a persistence-port extraction. Reviewing it beside B2's behaviour changes
would bury those changes in moved lines. It also touches `oauth_engine.rs`, which B1 changes,
so it starts only after B1 is accepted.
- **Final plan gate (after p03):** the full suite, migrations on a fresh database, fmt, offline
  compilation and clippy.
