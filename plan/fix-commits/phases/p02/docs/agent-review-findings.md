# p02 reviewer findings (B)

Common context for the gate entries below: date 2026-12-08; workflow
`implement-opus-reviewed-2_4`; task `TASK.md`, review `REVIEW.md` (this directory); stage
architecture gate; round `FC-P02-G1` (see `agent-review-notes.md`); reviewer Fable 5.2 / medium;
phase `p02`; worktree `/Users/mac02/dev/openbot` (branch `main`, HEAD `8e73f7f0`, starting tree =
uncommitted p01 work); reviewed object = decisions D1–D4 r1 (sha256 of the TASK.md span
"## Gated decisions (r1" .. "## Routine decisions":
`f580126d83c0d3ca8efbe3687ffeac7c06d43dae938128620c9e040ca0756263`). All defects originate in the
gated decision text; no p02 code exists.

## FC-P02-F1 — D1: the dispatch arm names `ActionTarget::Connection { http }`, but connection-less HTTP tools run as `ActionTarget::Local { http }` and would stay unfixed

- **Classification:** actionable defect; severity high; category correctness / architecture. Decision D1 r1.
- **Evidence:**
  - `persistence/workflow/http_runtime.rs:55-72` builds `Connection { resource_kind: "http" }`
    only when `tool.contract.connection.is_some()`, otherwise `Local { resource_kind: "http" }`.
  - Generated operations are stored with `connection: None`
    (`application/workflow/http.rs:216`), as are hand-registered ones
    (`routes/connection_levels/authoring.rs:99`).
  - A workflow `tool.call` step selects exactly those connection-less tools:
    `http_runtime.rs:169-183` (`slot = None`), and the registry `tool()` contract
    (`registry/actions.rs` ≈160-190) matches `t.connection == None`. So HTTP operations *are*
    selected through registry `tool.call` (it is an HTTP runtime step:
    `application/workflow/http_runtime.rs:115`).
  - Agent HTTP tools use `Local { http }` too (`agent_contract.rs:57-60`,
    `http_runtime.rs:226-312`).
  - D1 says the helper is used by "`dispatch.rs::result_schema` for
    `ActionTarget::Connection { resource_kind: "http" }`". Implemented as written, `tool.call`
    steps and agent tools — the paths finding #2 calls out ("`tool.call` uses the body schema") —
    keep comparing the envelope with the body schema, while the registry contract for `tool.call`
    becomes the envelope: runtime and registry would then disagree.
  - D1 also does not say how the registry recognises an HTTP tool in `tool.call`
    (`registry/facts.rs:15-21` `ToolContract` has no kind). From the code every non-MCP `tool.call`
    is HTTP, which should be stated as the fact relied on.
- **Required:** key the envelope on `resource_kind == "http"` for both target variants (as
  `persistence/workflow/http.rs::http_target` already does); state the `tool.call` fact; name the
  further consumers of a tool's output contract (`workflow/sample/dispatch.rs`, which fabricates
  step outputs, and `registry/budget.rs`); and make the verification cover all three entries:
  `http.request` with `operation` (Connection), `tool.call` (Local) and an agent HTTP tool (Local),
  plus the raw `http.request` (no double wrapping of its own contract).
- **Instruction lesson:** a decision that says "for target X" should list how each caller builds
  its target; candidate wording for gate records: "name the constructor sites of the value the
  rule switches on". Single observation.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-G2` against TASK.md section "Gate r2" (sha256 `e91c78a18caf2e8420c413df3fef26278d24be587b342943ef3f1568804f41be`; decision text only): The `Local { http }` gap is closed by D1 r2 (wrap at construction, `dispatch.rs` unchanged, raw `http.request` and MCP untouched), and the three entry paths plus the raw request are in the verification. Not yet resolved: r2 rests on "single production construction site", which does not hold — see FC-P02-F3. Status: superseded by FC-P02-F3 for the remaining part.
  - 2026-12-08 `FC-P02-G3`: FIXED in decision together with FC-P02-F3 (D1 r3).

## FC-P02-F2 — D3: bundle apps of one provider share one account and credential, so "the app is the capability boundary" does not hold for the token

- **Classification:** actionable defect; severity medium-high; category security (least privilege). Decision D3 r1.
- **Evidence:**
  - An OAuth account is identified by `sha256(subject, client)`
    (`oauth_engine.rs:523-536`) and is unique per
    `(owner_namespace, owner_subject, provider_id, authorization_key)` (init schema,
    `integration_accounts`). The app is not part of the key. D3's per-bundle apps keep one
    `provider_id`/`config_id`, so `github-read_only` and `github-issue_pr_write` for the same
    GitHub or Linear identity are one account with one stored token.
  - Grants point at `account_id` + `app_id`
    (`persistence/integrations/grants.rs:330`). Execution checks the app's path rules and
    `validate_use` (token scopes ⊇ the app's required scopes, `oauth_engine.rs:508-520`); it
    never checks that the token has *no more* than the app's scopes.
  - Consequence 1: connect read-only, later connect the write bundle with the same identity →
    the read-only app's grants now run with a write-scoped token. D3.3 names the token as "the
    primary least-privilege control"; for Linear the only path rule is `POST /graphql` requiring
    `linear.read` (`definitions/linear.json:43-46`), so a read-only grant can then send mutations
    — the case finding #4 lists and plan 01's "a `read_only` grant cannot invoke write endpoints".
  - Consequence 2: the reverse order replaces a write token with a read token; existing write
    grants then fail `validate_use`.
  - D3's invariant "a grant cannot widen without a new connect to a different app" is true for
    the app policy and false for the credential.
- **Required:** decide and record the account model for bundle apps: either the account (or its
  credential) is per app, or a connect may only ever replace a credential with one whose scopes
  cover every existing grant and a narrower app is protected by rules that do not depend on the
  token (for single-endpoint APIs such as Linear that means the GraphQL document check of #5 or an
  explicit refusal). Add tests for both connect orders asserting what a read-only grant can do
  afterwards.
- **Instruction lesson:** when a decision claims a boundary, the gate text should name every key
  under which the protected thing is stored. Single observation.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-G2` against TASK.md section "Gate r2" (sha256 `e91c78a18caf2e8420c413df3fef26278d24be587b342943ef3f1568804f41be`; decision text only): FIXED in decision. D3 r2 requires a token's capability scopes to equal the app's at connect (`MissingPermissions` / new `ExcessPermissions`) and at use, and adds the sorted capability-scope set to the OAuth `authorization_key`, so bundle apps of one identity are separate accounts with separate tokens; Google `include_granted_scopes` is removed; both connect orders, a union token and a wider token at use are tested. One overstatement remains as FC-P02-F4.

## FC-P02-S1 — optional suggestions from the gate (not blocking)

- **Classification:** optional; severity low.
- D3: `capability_scopes` is what requested scopes will follow once `scope_bundles` is gone; the
  GitHub read-only bundle then asks for `read:user` only (today's bundle text says
  `public_repo`). Confirm per vendor that the capability→scope map is the intended one.
- D3: per-bundle app ids rename every app id; besides tests, check docs, Blueprint/preset
  references and the proposal and grant rows that store `app_id` (reset covers stored rows).
- D3.4: `/repos/*/*/issues/` with POST also admits sub-resources such as comments, labels and
  reviews; say that this is the intended reach of `issue_pr_write`.
- D2: once the mailbox stops decoding, `decode_in_app_card`/`encode_in_app_card` have no
  production caller either; cover them with the same dead-code note or remove them. State the
  scheme rule for the public origin (it is derived from `APP_DOMAIN_NAME`, which may be a bare
  host). The relative-path validator should also refuse backslashes and control characters.
- D4: two source paths can normalise to one slug after the digit prefix
  (`/v1.0/x` and `/v1.v0/x`); make sure the preview's duplicate check runs after normalisation.
- Routine #1 (OAuth "no `scope` in the response means granted as requested") feeds
  `validate_use`, which D3 relies on; worth reviewing together with D3's implementation rather
  than only in B1.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P02-G2` against TASK.md section "Gate r2" (sha256 `e91c78a18caf2e8420c413df3fef26278d24be587b342943ef3f1568804f41be`; decision text only): dispositions in r2 — taken: capability-to-scope map confirmed per vendor; app-id rename traced through docs, Blueprint and preset references; reach of the issues/pulls rules stated; `decode_in_app_card`/`encode_in_app_card` marked like the renderer; origin scheme rule and stricter relative-path validation; duplicate-slug check after normalisation. The routine #1 note is deferred to the B1 batch review by the coordinator.

## Gate recheck FC-P02-G2 — common context

Date 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md` (section "Gate r2 —
answers FC-P02-G1"), review `REVIEW.md`; stage architecture gate recheck; round `FC-P02-G2`;
reviewer Fable 5.2 / medium; phase `p02`; worktree `/Users/mac02/dev/openbot` (HEAD `8e73f7f0`
plus working tree); reviewed object = D1 r2, D2 r1, D3 r2, D4 r1 (r2 section sha256
`e91c78a18caf2e8420c413df3fef26278d24be587b342943ef3f1568804f41be`).

## FC-P02-F3 — D1 r2: `generated_operation_to_http_operation` is not the only production site that builds an HTTP operation's tool contract

- **Classification:** actionable defect; severity medium; category correctness / architecture.
  Decision D1 r2.
- **Evidence:** D1 r2: "The single production site is `generated_operation_to_http_operation`".
  Rows of `workflow_http_operations` are written in two places: `persistence/workflow/http.rs:624`
  (the generated path, reached by spec import and Blueprint) and `:480`
  (`register_http_operation`). The latter has two production callers that build the
  `ToolSnapshot` themselves:
  `routes/connection_levels/authoring.rs:92-112` (the JSON API `register`, taking
  `draft.output_schema` as typed) and `adapters/integrations/gateways/mod.rs:545-565`
  (`output_schema: json!(true)`; unwired per #7, but compiled production code).
  Under r2 those operations are not wrapped, so:
  - `output_schema` would mean "body" for imported/Blueprint operations and "the whole result"
    for hand-registered ones, against D1 r1's invariant that it "keeps meaning body everywhere it
    is authored" and the docs statement D1 cites;
  - a hand-registered operation with a real body schema still fails as finding #2 describes;
  - registry `http.request` with an operation changes from the envelope with `body: true` to
    "the operation's tool contract output": for a hand-registered operation with `true` that
    loosens the step contract from the envelope to `true`.
- **Required:** wrap at one constructor that every producer uses (the two `register` callers as
  well as the generated one), or wrap where the snapshot is persisted for both insert paths, and
  say which; add a test that an operation registered through the JSON API with an array body
  schema commits its receipt and that its `http.request` step contract is the envelope.
- **Instruction lesson:** the coordinator asked me to verify the "single site" claim, which is the
  right use of a gate; the claim came from following one call chain rather than searching for the
  writers of the stored row. Existing guidance (verification contracts: "exhaustive literal
  searches for stored fields") covers it.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-G3` against TASK.md section "Gate r3" (sha256 `bb7273a440063ccfc14b4813f62f31c54a2893d77fda1a689f0a82354ab6473f`; decision text only): FIXED in decision. One constructor `HttpOperation::new(…, body_schema, …)` is used by the generator, the JSON API `register` handler and the gateway bridge, and `HttpOperation::validate` requires the stored `output_schema` to be exactly the envelope of its own `properties.body`. `validate` already runs on both insert paths and on the `policy_on` reload (`persistence/workflow/http.rs:472`, the generated path, `:771`), so a producer that bypasses the constructor is refused. The JSON-API test (array body, receipt, envelope step contract, non-envelope refused) is named.

## FC-P02-F4 — D3 r2: "no grant ever runs with a wider token, whatever the provider does" is not true for providers whose token response carries no scope

- **Classification:** actionable defect; severity low; category security / documentation accuracy.
  Decision D3 r2.
- **Evidence:** the exact-scope check compares the scopes recorded for the token. Routine decision
  #1 (already in the tree) records "granted as requested" when the response has no `scope`
  (HubSpot is the named case). For such a provider the recorded set always equals the app's, so
  neither `ExcessPermissions` nor the per-app key can see a token that is in fact wider (for
  example after the same portal authorised a wider bundle). HubSpot has bundles
  (`definitions/hubspot.json:17-25`). There the path rules, not the token, are the control.
- **Required:** state the limitation in D3 (which vendors, and that their bundle apps rely on
  path rules), and make sure those vendors' rules separate read from write by method and path; or
  verify the granted scopes through the provider's token-information endpoint where one exists.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-G3` against TASK.md section "Gate r3" (sha256 `bb7273a440063ccfc14b4813f62f31c54a2893d77fda1a689f0a82354ab6473f`; decision text only): FIXED in decision. The limit is stated (HubSpot is the manifest whose token response omits `scope`), the claim is reworded, and HubSpot bundle apps are bounded by path rules that split GET (`hubspot.crm.read`) from POST/PATCH (`hubspot.crm.write`) — confirmed in `definitions/hubspot.json:58-65`. A token-information check is explicitly not done in this phase. Test named (read-only app refuses POST and PATCH with a scope-less token).

## FC-P02-F5 — D3: the "excess" check is case-sensitive for withheld scopes, so a read-only Outlook app accepts a token that also carries write scopes

- **Classification:** actionable defect; severity medium; category security (least privilege).
  Round `FC-P02-B1-R1`, digest `8272663dbf3cc693d495923a58bc54473eef5896dd9c9c8aafab107ce8c629fb`.
- **Evidence (inspection):** `OAuthCredentialAdapter::canonical_scope`
  (`src/adapters/integrations/oauth_engine.rs:374-398`) restores the manifest's spelling only for
  scopes found in `default_scopes` and `capability_scopes`. For a bundle app
  `with_capability_subset` (`src/application/integrations/manifests/mod.rs:315-336`) has moved the
  other capabilities' scopes out of `capability_scopes` into `withheld_capability_scopes`, which
  `canonical_scope` does not read. `capability_scopes_in` (`oauth_engine.rs:437-452`) then compares
  exact strings against a vocabulary that holds `Mail.Send`. The batch's own Entra fixture echoes
  lower-case, prefixed scopes (`manifest_pack_tests.rs`, `https://graph.microsoft.com/mail.send`).
  For `microsoft_outlook-read_only`, such an echo canonicalises `mail.read` to `Mail.Read` but
  leaves `mail.send` and `calendars.readwrite` as they are, so they are outside the vocabulary:
  the fit is `Exact`, the connect succeeds, `validate_use` passes and the `authorization_key`
  equals a true read-only token's. Entra returns previously consented scopes for the resource, so
  this is the merge case D3 exists to refuse. The only Outlook test uses the unbundled manifest,
  which production never registers.
- **Required:** canonicalise against the whole vocabulary (include
  `withheld_capability_scopes` in `canonical_scope`, or compare case-insensitively in one place),
  and add a test: `microsoft_outlook-read_only` with a lower-case prefixed echo that includes
  `mail.send` gives `ExcessPermissions`.
- **Instruction lesson:** the withheld list was added after the gate and after the #1
  canonicalisation, and the two were not re-read together; tests for a vendor quirk should run on
  an app production registers (a bundle app), not the unbundled manifest.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-B1-R2` at digest `24771502031f5572540a02c31dcb93f66aaff4cbd053b79aed358389f14abc15`: FIXED. `capability_vocabulary()` (capability plus withheld scopes) feeds both `canonical_scope` and `capability_scopes_in`; the test connects `microsoft_outlook-read_only` with a lower-case prefixed echo including `mail.send` (ExcessPermissions) and with the exact echo (Ok). My run `logs/b1-r2-reviewer-focused.txt`.

## FC-P02-F6 — #5: the GraphQL document lexer panics on a non-ASCII character inside a block string

- **Classification:** actionable defect; severity low; category reliability (panic on untrusted
  input). Round `FC-P02-B1-R1`, same digest.
- **Evidence (inspection):** `lex` in
  `src/application/integrations/spec_import/graphql_document.rs` advances `i` one byte at a time
  inside a string and, for a block string, evaluates `document[i..].starts_with("\"\"\"")` on
  every step. With a multi-byte character in the string (`query q { f(a: """é""") }`) `i` lands
  inside the character and the `str` slice panics. `GeneratedConnectionOperation::validate`
  (`spec_import/mod.rs:267-275`) applies no ASCII precondition, and the document comes from a
  Blueprint, which an agent may draft. No panic-catching layer was found in `src`. The escape
  step `i += 2` can also land mid-character, harmless only outside block mode.
- **Required:** compare bytes (`bytes[i..].starts_with(b"\"\"\"")`) and add a block string with a
  non-ASCII character to the test (accepted or refused, but not a panic).
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-B1-R2` at digest `24771502031f5572540a02c31dcb93f66aaff4cbd053b79aed358389f14abc15`: FIXED. The `"""` and `...` checks compare bytes; non-ASCII inside block and plain strings is accepted, a non-ASCII name and an unterminated block string are refused, none panics. My run `logs/b1-r2-reviewer-focused.txt`.

## FC-P02-S2 — optional suggestions, batch B1 (not acceptance-blocking)

- **Classification:** optional; round `FC-P02-B1-R1`, same digest.
- (a) `validate_safe_action_url` refuses literal `.`/`..` segments but not `%2e%2e`, which
  browsers resolve as dot segments. The link stays on the application origin and no body-derived
  card exists any more, so this is hardening only; refusing `%` in the path part would close it.
- (b) The `NoRenewal` expiry branch (`persistence/integrations/resolve/mod.rs:98-102`) is three
  lines over the tested `write::reconnect`; I do not consider the missing DB test
  acceptance-blocking. A DB test would still be cheap and is worth adding with B2, since the
  branch clears a payload and invalidates grants.
- (c) `google_vault_broader_consent_is_a_separate_account_and_never_widens_one_in_place` ends
  with `assert_ne!(status, Connected)`; naming the status and asserting the read-only account's
  revision and grant are still intact after the refused reconnect would pin the property.
- (d) `scope` as a JSON list has no test.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P02-B1-R2`: (a) taken (`%` in the path refused), (c) taken (IdentityMismatch, revision and token asserted), (d) taken; (b) deferred to B2 by the author, accepted.

## FC-P02-F7 — #8: the slug check makes `spec_import` import workflow types, and the integration custody boundary check (a CI step) fails

- **Classification:** actionable defect; severity medium; category architecture / CI. Round
  `FC-P02-B2-R1`, digest `c255aec3ee02bf1f08eed853d49aca90c247702df7193feb4d2915917ccb3f49`.
- **Evidence (executed):** `python3 scripts/integration-boundary.py .` exits 1 with
  `src/application/integrations/spec_import/mod.rs: public module imports host/database type`.
  The same check runs as `integrations::tests::storage_tests::vault_storage_host_consumers_do_not_read_module_tables`,
  which failed in my run (`logs/b2-r1-reviewer-focused.txt`: 651 passed, 1 failed) and passed
  at B1 (`logs/b1-r1-reviewer-focused.txt`). CI runs the script (`.github/workflows/ci.yml:149`).
  The imports are in `validate_operation_slug`:
  `crate::domain::workflow::TypeName::parse` (`spec_import/mod.rs:711`) and
  `crate::application::workflow::provisioning::is_reserved_tool_name` (`:717`). The author's
  focused filters did not include `integrations::`, and the evidence manifest does not list
  the boundary script.
- **Required:** keep the preview/commit agreement without the integrations module reaching into
  the host: for example pass the name rule in from the caller that already depends on both, or
  move the shared rule to a place the boundary allows. Do not loosen the script's policy to fit.
  Add `integrations::` (or the script) to the B2 focused checks.
- **Instruction lesson:** a repository boundary script that CI runs belongs in the per-batch lint
  set whenever a batch touches the bounded module; TASK's lint set names fmt, clippy,
  `source_modules` and the transport boundary only.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-B2-R2` at digest `1c5a53a4495a2104daaa77a64bf7f076cf4677448d61923c0a95ba83fcea5220`: FIXED. `validate_operation_slug` no longer imports workflow types; the host's reserved names are applied by `workflow::http::parse_spec_for_connection` (`refuse_names`), which both callers of the parser use. `scripts/integration-boundary.py` exits 0 (run directly), the scripts are unchanged, and the storage boundary test passes. My run `logs/b2-r2-reviewer-focused.txt` (367 passed, 0 failed).

## FC-P02-F8 — #11: no test shows a Blueprint apply refused at the connection cap, and the competing test does not exercise this batch's change

- **Classification:** actionable defect; severity low; category test coverage of the stated
  requirement. Round `FC-P02-B2-R1`, same digest.
- **Evidence (inspection):** finding #11 is "Blueprint apply bypasses the 256-connection cap".
  The fix is the `ensure_http_connection_capacity` call in
  `blueprint_apply/http_operations.rs:37`. The acceptance mapping lists
  `the_last_connection_slot_goes_to_one_of_two_competing_creators` and the per-document parse
  cap. The competing test races two `create_http` callers; by the author's own note both were
  already serialised by the company row lock and already counted before this batch, so it
  passes without the change. Nothing applies a Blueprint to a company at or near the cap.
- **Required:** a database test that a Blueprint apply creating a connection for a company at
  the cap is refused and leaves the count at 256; preferably with one Blueprint apply and one
  `create_http` competing for the last slot, since those are the two creators the rule joins.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-B2-R2` at digest `1c5a53a4495a2104daaa77a64bf7f076cf4677448d61923c0a95ba83fcea5220`: FIXED. `a_blueprint_apply_is_held_to_the_connection_cap` races an apply against `create_http` for the last slot and then refuses a further apply at the cap; it passes. My run `logs/b2-r2-reviewer-focused.txt` (367 passed, 0 failed).

## FC-P02-F9 — #9: an entry of the wrong shape still discards the whole directory

- **Classification:** actionable defect; severity low; category reliability. Round
  `FC-P02-B2-R1`, same digest.
- **Evidence (inspection):** `parse_mcp_directory_index`
  (`src/application/integrations/catalog/mcp_directory.rs`) deserialises the index as
  `Vec<RawMcpDirectoryServer>` before the per-entry skip. An entry missing `description`, or
  with an `auth_mode` other than `none`/`bearer` (a public directory listing an OAuth server,
  say), fails `serde_json::from_slice` for the whole index, which is then cached as a failure.
  `invalid_entries_are_skipped` covers only entries that deserialise and then fail validation.
- **Required:** deserialise entries individually (`Vec<serde_json::Value>`, then each entry) so
  a wrong-shaped entry is skipped and counted like an unsafe one; add such an entry to the test.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-12-08 open.
  - 2026-12-08 recheck `FC-P02-B2-R2` at digest `1c5a53a4495a2104daaa77a64bf7f076cf4677448d61923c0a95ba83fcea5220`: FIXED. Entries are decoded one at a time from `Vec<serde_json::Value>`; the test covers a missing field, an unknown `auth_mode` and a non-object entry. My run `logs/b2-r2-reviewer-focused.txt` (367 passed, 0 failed).

## FC-P02-S3 — optional suggestions, batch B2 (not acceptance-blocking)

- **Classification:** optional; round `FC-P02-B2-R1`, same digest.
- (a) In `compile_openapi_root` a path item whose `$ref` fails is recorded as a skip without
  the `MAX_SPEC_PREVIEW_OPERATIONS` check, so skips from such paths are bounded only by the
  2 MiB document.
- (b) Query parameter names are now any printable ASCII and become input-schema property names
  (`filter[status]`, `$top`). Some model providers restrict tool-schema property keys; I did
  not verify how an agent tool with such a key is declared to the model. Worth one check before
  the final gate.
- **Resolution history:** 2026-12-08 recorded.
  - 2026-12-08 recheck `FC-P02-B2-R2`: (a) taken. (b) taken: query arguments get safe property names with the wire name kept in `query_names`, validated and percent-encoded at request build; the provider restriction itself remains unverified (NOT EXERCISED).

## FC-P02-S4 — optional suggestion, batch B3 (not acceptance-blocking)

- **Classification:** optional; round `FC-P02-B3-R1`, digest `1be0cddcdede7c35d3647f50103e7c7c59e3fe51c97ebd794b10e5ecf57d61ba`.
- `ConnectCardSessions::open` (`adapters/persistence/connect_card_sessions.rs`) counts the
  person's live sessions and then inserts without a lock on anything shared, so concurrent opens
  of different contexts by one person can each see room and pass the 64 cap by the number of
  concurrent requests. The cap is a flood bound and expiry prunes the rows, so this is a soft
  overrun, not a defect; a per-user advisory lock (or locking the user row) would make it exact.
- **Resolution history:** 2026-12-08 recorded.
