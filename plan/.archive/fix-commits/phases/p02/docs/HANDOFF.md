# p02 handoff

No backward compatibility: schema or payload changes reset the database (see `AGENTS.md`).

- Phase p02, workflow implement-opus-reviewed-2_4; records are here and TASK.md is authoritative.
- Agents: root = A (session 7dcc85ef); B = a08067a50b4290c41 (Fable/medium, continued from p01).
- Worktree: /Users/mac02/dev/openbot (main), start commit 8e73f7f0. The starting tree is p01
  accepted at 8de23a96…; nothing is committed.
- Coordination r4 is acknowledged; FC-I2 applies (02 #7 becomes a plan).
- Test DBs: openbot_fc_p02_author (A) and openbot_fc_p02_review (B).
- Snapshot exclusions: plan/fix-commits/phases, plan/fix-commits/COORDINATION.md.
- State: gate FC-P02-G3 PASS (D1 r3, D2 r1, D3 r3, D4 r1). B1 code is written and compiles.
  - #5: graphql_document.rs plus a plan-callout note.
  - #1: scope delimiter and prefixes, canonical scope, RFC missing-`scope` rule, `scope` as a
    string or list, expired non-renewing token → `write::reconnect`.
  - D1: `registry::http_result_schema`; `HttpOperation::new` and the envelope rule in `validate`;
    producers moved to the constructor; registry `http.request` uses the tool output; 14 test
    fixtures wrapped.
  - D2: relative `action_url`; Slack and Teams renderers `with_public_origin` (from
    `config.public_base_url()`); the mailbox decode removed; tests added and flipped.
  - D3:
    - `capability_bundles`; `apps()`; registration and catalog per app; the vocabulary is kept
      in subsets;
    - `ScopeFit` exact check (connect → `ExcessPermissions`, use → Denied);
    - `authorization_key` includes the capability scopes;
    - `include_granted_scopes` removed;
    - path `*` wildcards and narrowed GitHub rules;
    - `ConnectApp.requested_scopes` shown on the consent page.
- Next action: none in p02. **p02 is accepted in phase** (B1 24771502…, B2 1c5a53a4…,
  B3 1be0cddc…). It is not committed; the user decides commits (FC-I4). Work continues in p03.