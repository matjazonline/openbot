# p01 reviewer notes (B)

## FC-P01-B1-G1 — architecture gate, D1 r1 + D2 r1

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md` (this directory); batch B1, stage architecture gate; reviewer Fable 5.2 / medium;
  phase `p01`; worktree `/Users/mac02/dev/openbot`, branch `main`; phase start = review base = HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; no artifact digest (no implementation; gate reviews
  decision text). Gated decisions D1 r1, D2 r1; sha256 of the TASK.md span from "### D1 (gated" to
  "### Routine decisions" = `2d5959c3ab643a43b5d7d2e279516dd3bc7919d406a1399d884d6125397c020b`
  (87 lines). Coordination `/Users/mac02/dev/openbot/plan/fix-commits/COORDINATION.md` revision 1,
  FC-I1..FC-I5 r1, no cross-phase notices. Freshness re-checked before returning: revision still 1,
  decisions still r1 with the same hash, HEAD unchanged.
- **Coverage and evidence (inspection only; no tests exist or were run for a gate; reviewer DB
  unused):**
  - Requirements: `plan/fix-commits/01-56f108ab-workplace-messaging.md` #2 and #3 (problem, failure
    scenario, fix direction); root `AGENTS.md`, `src/AGENTS.md`, `src/adapters/http/AGENTS.md`,
    `src/adapters/persistence/AGENTS.md`, `src/application/AGENTS.md` (no `src/adapters/AGENTS.md`
    exists).
  - Code read: `persistence/participant.rs:738-837` (current link + re-attribution);
    `protocols/slack/ingress.rs:305-520`; `protocols/teams/ingress.rs:225-345,425-470`;
    `protocols/whatsapp/ingress.rs:400-475`; `http/routes/webhooks/teams.rs` (whole),
    `webhooks/whatsapp.rs:75-430`; `http/routes/teams_oauth.rs` (whole);
    `http/routes/ui_messaging.rs:568-610`; `protocols/teams/oauth.rs:1-380`,
    `teams/client.rs:1-260`, `teams/config.rs:1-200`, `teams/jwt.rs:1-140`;
    `protocols/whatsapp/oauth.rs:60-260`; `persistence/integration/installation.rs` (whole);
    init schema: `integration_installations` table/constraints/FKs, `channel_bindings` unique
    indexes, `participant_identities`, `valid_inbound_event_ignore_reason`;
    `domain/entities/transport/inbound.rs` ignore-reason enum; `application/ports/participant.rs`.
    Caller searches: `find_installation_by_tenant` (5 production call sites),
    `set_installation_status`, `external_tenant_key`, `integration_installations`,
    `link_verified_identity`, writers of `'verified'`.
  - Assumptions challenged: (1) code redemption placement vs binding routing and non-1:1 contexts →
    F1; (2) whether an Entra client-credentials token proves the claimed tenant → sound only with a
    `{tenant_id}` template (F2) and proves "an app principal in T", not control of T (F3);
    (3) WABA `phone_numbers` listing as proof → sound, pagination caveat (F5); (4) partial unique
    index + `ON CONFLICT … WHERE status <> 'revoked'` under competing installs → sound by
    inspection (inserted row is always `active`; a second company's insert updates nothing and
    returns `Conflict`); FKs reference `(company_id, id[, transport])`, not the replaced constraint,
    so revoked history rows keep their dependents; (5) redemption races: challenge `FOR UPDATE` then
    identity-key lock gives a single winner and a consistent lock order — sound by inspection;
    (6) redelivery idempotency → design sound, not in the verification plan (F4); (7) 50-bit code,
    10-minute TTL, digest-only storage → guessing infeasible; no objection.
  - Reviewed lightly / not verified: Microsoft Entra and Meta Graph behaviour is taken from
    provider knowledge, not exercised; routine (non-gated) decisions #5/#8-#12 were not reviewed;
    HTML page code for the new link flow not examined beyond the existing route.
  - No evidence manifest for this round (architecture gate; nothing executed).
- **Outcome:** CHANGES REQUIRED for D1 r1 and D2 r1. Findings in `agent-review-findings.md`:
  FC-P01-B1-G1-F1 (D1, medium-high), F2 (D2, medium), F3 (D2, low-medium), F4 (verification, low),
  F5 (D2, low); optional suggestions FC-P01-B1-G1-S1. Not in dispute: removing all typed-subject
  link paths, inbound-code proof as the mechanism, WABA listing as proof, the partial unique index
  for revoked release.
- **Process and instruction feedback:** two gated decisions in one gate was a reviewable size. The
  decision records were specific enough to check against code (function names, lock order, failure
  modes), which was useful. Missing from the record: the fate of the secret code on non-happy paths,
  and the configuration preconditions of the Teams probe. Candidate instruction (scope: gate
  decision template in the skill; evidence F1, F2; single phase so far — no change proposed yet):
  "for a new proof-of-control mechanism, state what exactly is proven, the configuration it depends
  on, and where any secret can be stored or shown when the proof fails".

## FC-P01-B1-G2 — architecture gate recheck, D1 r2 + D2 r2

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; batch B1, stage architecture gate recheck (correction of `FC-P01-B1-G1`); reviewer
  Fable 5.2 / medium; phase `p01`; worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` (working tree carries unrelated non-gated author
  edits, ignored). Gated decisions D1 r2, D2 r2; sha256 of the TASK.md span "### D1 r2" ..
  "### Routine decisions" = `4d35ed0103db8aedd7d018e3751a01f3a15d730c09a51ce9a86ebe103877e4dd`.
  r1 text preserved in TASK.md marked superseded. Coordination revision 1, FC-I1..FC-I5 r1, no
  notices; freshness re-checked before returning.
- **Coverage and evidence:** recheck by finding ID of the r2 delta against the code read in G1
  (reused: nothing in HEAD changed for the gated areas). Inspection of decision text only; nothing
  executed; no evidence manifest. New reasoning covered: placement of the 1:1 check before binding
  routing in all three decoders; refusal burn; exposure burn in the inbound commit; interaction of
  "new challenge deletes all other rows" with redelivery (a late retry falls to ordinary handling
  with a dead code — harmless); lock order between redemption and commit; cursor paging without
  following provider-supplied URLs. Not verified: that `persistence/thread/inbound.rs` is the only
  path storing transport-inbound message text (message inserts live in `thread/message.rs`); the
  routine #10/#11 note updates were not reviewed.
- **Outcome:** PASS for D1 r2 and D2 r2. FC-P01-B1-G1-F1..F5 fixed at decision level (resolution
  updates appended to each); S1 dispositions recorded. New optional suggestions only:
  FC-P01-B1-G2-S1. The pass accepts the decisions and the verification plan, not any test execution;
  items flagged for batch review are listed in the F1/F4 updates and in G2-S1.
- **Process and instruction feedback:** one correction round sufficed; the author's "changes from
  r1 (answers …)" header made the recheck by ID direct. No instruction change supported beyond the
  candidate noted in G1.

### Follow-up to FC-P01-B1-G1 / G2 (2026-12-08, from FC-P01-B1-R1)

The gate did not notice that WhatsApp identities are namespaced by installation ID, so D2's "revoked
row stays, reinstall creates a new row" drops WhatsApp member links on reconnect. Recorded as an
optional item in FC-P01-B1-S1; the gate outcome is unchanged.

## FC-P01-B1-R1 — batch review, B1 (inbound trust & ingress)

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; batch B1, stage batch review; reviewer Fable 5.2 / medium; phase `p01`; worktree
  `/Users/mac02/dev/openbot`, branch `main`; phase start = review base = HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
  `dd0b1fabb0e5aecc77f2ea648f58119ad78f9e4d1773b9c2f36f53911f2645e2`, recomputed by me with
  `LC_ALL=C snapshot.sh plan/fix-commits/phases/p01/docs plan/fix-commits/COORDINATION.md` at the
  start and again before returning. Gated decisions D1 r2, D2 r2 (passed in FC-P01-B1-G2).
  Coordination revision 1, FC-I1..FC-I5 r1, no notices (re-checked before returning).
- **Coverage and evidence:**
  - Requirements read from `plan/fix-commits/01-56f108ab-workplace-messaging.md` #2, #3, #5,
    #8-#12 and FC-I3; root `AGENTS.md`, `src/AGENTS.md`, persistence/http/application guides.
  - Diff read in full for: `domain/entities/transport/identity_link.rs`,
    `application/transport/chat_kit/identity_link.rs`, `persistence/participant/link_code.rs`,
    `persistence/participant.rs`, `application/ports/participant.rs`,
    `persistence/thread/inbound.rs`, the three decoders, `webhooks/guard.rs`, `webhooks/slack.rs`,
    `webhooks/teams.rs`, `teams/{jwt,config,client,oauth}.rs`, `slack/config.rs`,
    `whatsapp/{client,oauth}.rs` (added lines), `persistence/integration/installation.rs`, the init
    schema diff, `main.rs`, setup wiring, docs diff. Read as added lines only: UI page/route, the
    removed JSON routes. Tests read: the Slack link-code test, the installation tests, the
    commit-burn test (assertions), JWT/config/guard/Teams-key unit tests; Teams and WhatsApp adapter
    tests were checked for the decisive assertions by search, not read end to end.
  - Executed by me (fixture: phase-owned `openbot_fc_p01_review`, dropped, recreated and migrated):
    the author's focused filter set, 190 passed, 0 failed — `logs/b1-r1-reviewer-focused.txt`.
    `check-evidence.py logs/FC-P01-B1-R1.evidence.json --expect-artifact dd0b1fab…` validates
    (6 PASS, 1 FAIL retained, 1 NOT EXERCISED). Not run by me: fmt, clippy, source_modules,
    transport-boundary (author logs inspected only by name).
  - Scrutiny points: (1) inbound paths vs the commit burn — the only `clean_text_body` writer for
    transport inbound is `inbound.rs` (≈1272) inside `commit_on`, whose first statement is the
    burn; non-inbound stores are not covered → F3. (2) Lock order — redemption: challenge row then
    identity key; commit burn is the first statement of its transaction; decoder burn is a single
    statement on its own connection; no opposite-order pair found. (3) Guard semaphore — acquired
    before the body read, but held without a deadline → F1. (4) Partial index — `install`, the test
    fixture upsert and `find_installation_by_tenant` all carry the predicate; no other reader keys
    on the tenant key; un-revoke is refused. (5) Decoders screen after author/installation checks
    and before any binding lookup or preflight in all three transports. (6) Mocks — Slack link test
    drives the real guard → inbox → worker → decoder; Teams probe test records the tenant in the
    token path; stand-in limits are declared in TASK.md.
  - Post-gate refinements: (a) keeping settled challenges for a day is accepted (needed for
    idempotent retries; rows stay small); (b) removing the Slack per-installation secret path is
    accepted — at HEAD the stored value was written only from `SLACK_SIGNING_SECRET`
    (`slack/oauth.rs:352-364`), and startup now requires it with `SLACK_CLIENT_ID`.
  - #5, #8, #10, #12 and FC-I3 meet their findings by inspection plus the passing tests named in
    the mapping.
- **Outcome:** CHANGES REQUIRED for digest dd0b1fab…. Actionable: FC-P01-B1-F1 (medium), F2 (low),
  F3 (low). Optional: FC-P01-B1-S1. Details in `agent-review-findings.md`.
- **Process and instruction feedback:** the batch (51 files, ~2.5k added lines, nine findings) was
  at the upper limit of what one review can cover evenly; the gated parts got the deepest read and
  the UI and the long adapter tests the lightest. The author's "actual" mapping with stand-in
  limits was useful and accurate where checked. Candidate instruction (scope: workflow, routine
  decisions): when a routine decision implements only part of a finding's fix direction, the
  mapping should carry a row or disposition for each part (evidence F2). No change proposed from
  one phase.

## FC-P01-B1-R2 — correction recheck, B1

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md` (section "B1
  corrections after FC-P01-B1-R1 (author)"), review `REVIEW.md`; batch B1, stage correction recheck
  of `FC-P01-B1-R1`; reviewer Fable 5.2 / medium; phase `p01`; worktree `/Users/mac02/dev/openbot`,
  branch `main`; phase start = review base = HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`;
  artifact digest `0795efe312d7594180611dc7794c67898a0cee595b2a699d39a874a978b4eebb`, recomputed by
  me (`LC_ALL=C snapshot.sh`, same two exclusions) at the start and before returning. Gated
  decisions D1 r2 / D2 r2 unchanged. Coordination now revision 2: FC-I6 r2 moves 01 #1 to a plan
  and sets explicit email-mirror recipients for 01 #4 — both B2 findings; B1's requirements (#2,
  #3, #5, #8-#12, FC-I3) are unchanged, confirmed by reading FC-I6.
- **Coverage and evidence:** recheck by finding ID of the correction delta: `webhooks/guard.rs`
  (deadline and test), `teams/ingress.rs` (full diff), `thread/message.rs` and
  `workflow/decisions.rs` (burn call sites), `participant/link_code.rs` (`start_on` upsert,
  `ChallengeState`), `identity_link.rs` domain `scan` and application `burn_seen_link_codes`,
  Slack edit handling and test steps 3b/3c, UI copy, docs note, the open-challenge index. Reused
  from R1 without re-reading: everything else in the batch (#3, #5, #8, #10, #12, FC-I3, the
  decoders' main paths) — the changed-file list does not touch them except as noted.
  Executed by me on a dropped, recreated and migrated `openbot_fc_p01_review`: the author's R2
  filter set, 289 passed, 0 failed — `logs/b1-r2-reviewer-focused.txt`.
  `check-evidence.py logs/FC-P01-B1-R2.evidence.json --expect-artifact 0795efe3…` validates
  (5 PASS, 2 NOT EXERCISED). Not run by me: fmt, clippy, source_modules, transport-boundary.
  Inspection-only conclusions: lock order of the insert-level burn; upsert behaviour under racing
  starts and against a concurrent redeem (one open row; the older code stops matching); permit
  release on timeout (also covered by the test). Not exercised by anyone: Teams `messageUpdate`
  burn, Graph paging beyond one page.
- **Outcome:** PASS for digest 0795efe3…. FC-P01-B1-F1, F2, F3 fixed; S1 dispositions recorded;
  new optional notes only: FC-P01-B1-R2-S1.
- **Process and instruction feedback:** the author's per-finding correction record with test names
  made the recheck direct. Without a committed base, the delta between two working-tree digests
  could not be diffed mechanically; I relied on the author's changed-file list plus the full
  diff against HEAD for those files. Candidate (scope: workflow): retain a patch or file-hash list
  per frozen snapshot so a recheck can diff digests. Evidence: this round; no change proposed yet.

## FC-P01-B2-G1 — architecture gate, D3–D5 r1 (batch B2)

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; batch B2, stage architecture gate; reviewer Fable 5.2 / medium; phase `p01`;
  worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, working tree = accepted B1 (digest 0795efe3…); no
  B2 artifact. Decision revision D3–D5 r1, TASK.md span sha256
  `7d461c83faa69e61a71b215a1ee8f8bd0ae069e6691d1d7f46bbfabb96e9a067`. Coordination revision 2,
  FC-I1..FC-I6; freshness re-checked before returning.
- **Coverage and evidence (inspection only; nothing executed; no manifest):** requirements #4, #6,
  #7 and FC-I6 read from the originals. Code read: `thread/ingest/mod.rs::plan_binding_mirrors`
  and its caller; `delivery/queue.rs::complete_part`, the stranded-lease sweep and
  `expire_reopened_part_on`; `delivery/reconcile.rs` (whole); inbound thread resolution
  (`ingest/routing.rs` ≈655-730, `thread/inbound.rs::plan_thread_resolution`,
  `thread/external.rs::thread_for_message_keys`); Slack and Teams `reconcile_part`,
  `teams/client.rs::list_recent_activities`; `slack/blocks.rs` conversion; `chat_kit/http.rs`
  error variants (by search); `mcp/policy.rs` resolver; `message_delivery_parts` and
  `external_messages` DDL. Not read: WhatsApp egress, Slack client internals, the `channels` DDL
  and desk settings form, `chat_kit/delivery.rs` beyond constants.
  Answers to the coordinator's questions: D3.4 correlates replies for Slack and Teams channels
  (parent key = provider id; later replies follow the thread key recorded at commit) but not for
  Teams personal destinations or email (F3); deferring "later mirrors as thread replies" to the #1
  plan is acceptable because each mirror is mapped on its own. D4 is race-free against
  `complete_part` (it only touches `sending` parts) and its claim locks only part rows, but the
  lease fence conflicts with status receipts (F1). Probe windows: Slack rule sound; Teams rule
  sound if the listing is the contiguous newest N (S1). D5 classes sound except Slack
  `internal_error`/`fatal_error` (F4). Coverage of #4/#6/#7 otherwise complete.
- **Outcome:** CHANGES REQUIRED for D3–D5 r1. Actionable: FC-P01-B2-F1 (medium), F2 (low-medium),
  F3 (low-medium), F4, F5, F6 (low). Optional: FC-P01-B2-S1.
- **Process and instruction feedback:** three decisions in one gate was reviewable. The decision
  text named affected contracts but not the existing callers of the functions it re-fences
  (F1, F2); a "current callers/writers" line per changed function would have surfaced both.
  Candidate noted under F1; no change proposed from one phase.

## FC-P01-B2-G2 — architecture gate recheck, D3–D5 r2 (batch B2)

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; batch B2, stage architecture gate recheck (correction of `FC-P01-B2-G1`); reviewer
  Fable 5.2 / medium; phase `p01`; worktree `/Users/mac02/dev/openbot`, branch `main`, HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision revision D3–D5 r2 = r1 section (sha256
  `5610c166733698c1a636e2dec132af4f23c2d312bcabbbf0a484fb5ad71d23ef` for "### D3" up to the r2
  heading) as amended by the r2 section (sha256
  `4b1c10d79f90f05710a50f273dae7ef7a9613e088bc205deb5b712d17a9f8c20`). Coordination revision 2,
  unchanged; re-checked before returning.
- **Coverage and evidence:** recheck by finding ID of the r2 text against the code read in G1;
  inspection only, nothing executed, no manifest. Confirmed in code the three facts the author
  relied on (Teams direct-message bindings; bare `ts` keys in Slack bound conversations; the
  destination binding's `external_conversation_kind`). Looked up the other writers of
  `message_delivery_parts` by file search only. Not reviewed: the three non-gated working-tree
  additions (the #1 plan, its registration, the deploy.md paragraph) — left for the B2 batch
  review as instructed.
- **Outcome:** PASS for D3–D5 r2. FC-P01-B2-F1..F6 fixed at decision level; S1 dispositions
  recorded; optional watch items FC-P01-B2-G2-S1. The pass accepts the decisions and the tests
  they name, not any execution.
- **Process and instruction feedback:** one correction round sufficed. r2 is an amendment layered
  on r1 rather than a consolidated text, so the governing decision has to be read from two
  sections; a consolidated revision would be easier to pin and to review at batch time. No
  instruction change proposed.

### Follow-up to FC-P01-B2-G1 / G2 (2026-12-08, from FC-P01-B2-R1)

Both gate rounds checked that the delivered-key mapping makes a reply *resolve* to the mirrored
thread, but not what the existing thread-party rule then does with a reply from someone who is not
a party. That gap is FC-P01-B2-F7. The gate outcomes stand as recorded; the missed assumption was
"a resolved reply is an accepted reply".

## FC-P01-B2-R1 — batch review, B2 (findings 01 #4, #6, #7)

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md`, review
  `REVIEW.md`; batch B2, stage batch review; reviewer Fable 5.2 / medium; phase `p01`; worktree
  `/Users/mac02/dev/openbot`, branch `main`; phase start = review base = HEAD
  `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
  `2de250dcc8afbb4497301d06a908f7af751ff96bc96c204da6e93be00ea5768a`, recomputed by me at the start
  and before returning. Gated decisions D3–D5 r2 (FC-P01-B2-G2). Coordination revision 2
  (FC-I1..FC-I6), re-checked before returning.
- **Coverage and evidence:**
  - Requirements read from the originals (#4, #6, #7, FC-I6) at the gate; re-used.
  - B2 delta identified by comparing the file list of this snapshot with B1's
    (`logs/b1-r2-snapshot.txt`) plus the author's notes; there is no mechanical diff between two
    uncommitted digests, so changes inside files that B1 also touched were found by reading the
    diff against HEAD.
  - Read in full (diff against HEAD): schema changes for parts and channels (columns, CHECKs,
    trigger, owned-part guard); `delivery/reconcile.rs`; `delivery/queue.rs` (mapping);
    `chat_kit/reconcile_worker.rs`; `chat_kit/delivery.rs`; `thread/ingest/mod.rs` (labels,
    mirror planning); `slack/blocks.rs`, `slack/egress.rs`, `slack/client.rs` (history, error
    classes); `teams/egress.rs`; `chat_kit/http.rs`, `guarded_http.rs`, `mcp/policy.rs`; the
    chat-mirror route, use case and persistence; worker wiring; docs additions.
    Read partly or by search: `teams/client.rs` token mapping, `whatsapp/egress.rs`, the #1 plan
    (prefix note and no-backward-compat note only), the large DB tests (decisive assertions and
    the mirror reply step, not end to end), `pages/channel_settings.rs`, README.
  - The five implementation choices: (1) own column/path for recipients — accepted;
    (2) trigger instead of editing writers — accepted: it covers every writer, the guard allowlist
    matches, and for owned parts the columns only appear and clear; (3) substituted D3.4 test —
    not accepted, see F7; (4) roomy rate limiter in the Slack egress test — accepted (pacing has
    its own test); (5) DNS failure → `ServiceUnavailable` — accepted: the only two callers of
    `EndpointPolicy::client` are `mcp/connection.rs` and `guarded_http.rs`.
  - G2 watch items: other part-status writers are covered by the trigger; quote stripping is
    implemented and tested; the email key spelling claim was not independently verified.
  - Executed by me on a dropped, recreated and migrated `openbot_fc_p01_review`: the author's
    main filter set, 846 passed, 0 failed (`logs/b2-r1-reviewer-focused.txt`); the four adapter
    test modules, 20 passed, 0 failed (`logs/b2-r1-reviewer-adapters.txt`).
    `check-evidence.py --expect-artifact 2de250dc… logs/FC-P01-B2-R1.evidence.json` validates
    (7 PASS, 2 NOT EXERCISED). Not run by me: fmt, clippy, source_modules, transport-boundary.
- **Outcome:** CHANGES REQUIRED for digest 2de250dc…. Actionable: FC-P01-B2-F7 (medium).
  Optional: FC-P01-B2-R1-S1. #6 and #7 meet their findings by inspection and the passing tests;
  #4 meets attribution, escaping and recipients, and is open on reply threading (F7).
- **Process and instruction feedback:** the batch was reviewable, but identifying the B2 delta
  without a committed B1 took effort and leaves some risk of missed edits in shared files; the
  candidate from FC-P01-B1-R2 (retain per-file hashes or a patch per frozen snapshot) applies
  again. The author's mapping was candid about the substituted test, which is what exposed F7.

## FC-P01-B2-R2 — correction recheck, B2

- **Identity:** 2026-12-08; workflow `implement-opus-reviewed-2_4`; task `TASK.md` ("B2 corrections
  after FC-P01-B2-R1 (author)"), review `REVIEW.md`; batch B2, stage correction recheck of
  `FC-P01-B2-R1`; reviewer Fable 5.2 / medium; phase `p01`; worktree `/Users/mac02/dev/openbot`,
  branch `main`; phase start = review base = HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`;
  artifact digest `8de23a96c63ba88b98ba2bd54f996b9d05bcd7425b41fbfc3c153aaf37e1a8e0`, recomputed by
  me at the start and before returning. Coordination revision 3: FC-I7 r3 (user decision on
  FC-P01-B2-F7) read and applied as the requirement for the F7 correction; FC-I1..FC-I6 unchanged.
- **Coverage and evidence:** recheck of the stated delta only: `authorize_thread_injection`
  (whole function), the producers of `IngressPolicyFacts::InstalledConversation` (five decoder
  sites), how `candidate.access.authorized` is derived for a binding, the revised
  `claim_unknown_parts`, the worker's no-probe branch and settlement logging, and the gated-scenario
  step of the mirror test (comment and thread assertions). Everything else is reused from
  FC-P01-B2-R1. The delta was taken from the coordinator's list; two uncommitted digests cannot be
  diffed mechanically.
  Executed by me on a dropped, recreated and migrated `openbot_fc_p01_review`: the author's R2
  filter set with `--skip cloudroom`, 491 passed, 0 failed, 1 ignored
  (`logs/b2-r2-reviewer-focused.txt`). `check-evidence.py --expect-artifact 8de23a96…
  logs/FC-P01-B2-R2.evidence.json` validates (5 PASS, 1 NOT EXERCISED). Not run by me: fmt,
  clippy, boundary, source_modules.
  The 8 failures in the author's unskipped run (`logs/b2-r2-focused-with-cloudroom.txt`) all panic
  at `local_agent_e2e_tests.rs:127` with "build the counted Node e2e peer before Rust tests" or
  are the two `local_agents::wire_tests` Rust/Node comparisons; they were pulled in because the
  filter `room` matches `cloudroom`. I judge them unrelated to B2 (local-agent code is not in the
  change set; the failure is a missing build prerequisite) and they remain NOT EXERCISED, not
  passed.
- **Outcome:** PASS for digest 8de23a96…. FC-P01-B2-F7 fixed; R1-S1 dispositions recorded; no new
  findings.
- **Process and instruction feedback:** the F7 loop worked as intended — the contradiction went to
  the user, the decision was recorded in coordination with its revision, and the gated scenario
  became the test. No instruction change proposed beyond the candidates already noted.

