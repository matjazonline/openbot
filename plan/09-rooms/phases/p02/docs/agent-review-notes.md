# 09R-P02 reviewer notes (B)

## 09R-P02-D1-R1-N1 — architecture gate 09R-P02-D1 r1

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (assigned medium; continued from
  p01). Phase p02 (`09R-P02`), batches B1 (02A + 02B) and B2 (02C); stage: architecture gate (pre-implementation),
  gate `09R-P02-D1`, decision revision **r1** (TASK.md "Investigation" + "Gate 09R-P02-D1 r1", identical to
  `logs/09R-P02-D1-r1-decision-text.md`). Records: `TASK.md`, `REVIEW.md`, `agent-review-findings.md`.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d`; artifact = p01's
  accepted working tree, digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e` with exclusions
  `plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`.
- Coordination revision 7, identical to `logs/09R-P02-coordination-r7.md`; no notice targets p02; 09R-C001 r2 and
  09R-C002 r1 target p03. 09R-C003 is named by the gate but not yet in the coordination file (F5).
- Freshness: digest, HEAD, coordination pin and decision-text pin checked at start and before returning; unchanged.

### Coverage and evidence (inspection only; nothing executed, nothing is implemented)

- Requirements read: `02-mentions-and-addressed-messages.md` in full, README design 3–4 and delivery boundary,
  `03-agent-turns-and-ordering.md` for the split (read during p01).
- Investigation claims checked against code:
  - *Confirmed:* `thread_messages_workflow_history_key` on the 4-tuple; `commit_as_on` order and `InboundAuthor`
    variants; workflow writer `write_destination_on` (three callers); `/ui/reply` falls back to
    `latest_thread_message_id` (`routes/ui.rs:1107-1110`); direct-message event trigger and identity key;
    `withdraw_unauthorized_notifications` keyed on channel view; a principal's `settings_revision` moves on kind,
    user, agent or public changes and through the address trigger (so a demoted or renamed addressee is seen).
  - *Wrong or incomplete:* writers of `thread_messages` (five paths, not two → F1); "HTML bodies arrive as Markdown"
    (text part preferred → F2); notification reuse (membership-column CHECK, level recheck literal → F3);
    "existing unresolved-reply rejection" exists for product writes only (F5.3).
- Points the coordinator asked me to challenge:
  - D1.1 storage shape — sound (association-level header + ≤16 addressees, immutable, member guard without FK so
    history survives removal); the deferred trigger's scope is the defect (F1).
  - D1.3 origin — sound in approach (commit-time facts only); one undefined case (F5.1) and one inconsistency (F5.2).
  - D1.4 resolution + revision check — sound: roster changes are covered by the room revision (p01), principal
    rename/demotion by `settings_revision`; lock order needs one acquisition (F4); text exclusion premise (F2).
  - D1.5 removing the `/ui/reply` fallback for rooms — accepted; it matches 02B.1 ("a plain message has no implicit
    audience"). Its effect on wait correlation belongs in 09R-C003 (F5.5).
  - D1.6 deferring the model-facing recipients field to p03 — accepted: no room publication exists before p03's
    bindings, p02 ships the validated commit side, and the obligation is carried by a notice. Conditional on F5.5.
  - D1.8 notifications — source identity and dedupe are sound; reuse of visibility/withdrawal is incomplete (F3).
- Not examined: the notification projection worker's Rust beyond the literal sweep; `MessageAdmissions` internals
  (D1.7 keeps behavior unchanged); UI form handling for the optional `mentions` field.
- Mappings checked: "Contract impact" and "Verification plan" in the gate; mismatches recorded in F1–F3.

### Outcome

**Changes required** for decision revision r1. Actionable: `09R-P02-D1-F1`, `F2`, `F3` (medium), `F4`, `F5` (low).
Optional: `S1`. D1.5's fallback removal and D1.6's deferral are accepted as decisions.

### Process and instruction feedback

- Gate scope was right (storage, origin, resolution protocol and notification source are costly to unwind).
- The investigation was produced by a search agent and spot-checked; three of its statements were wrong or
  incomplete and each produced a finding. Candidate (workflow, scope: author's investigation): "a claim that a
  decision's correctness rests on (all writers of a table, the shape of a normalized input, a reused constraint)
  is verified by the author with an exhaustive search before the gate, and marked verified or unverified."
  Evidence: F1, F2, F3. Three instances in one gate; worth considering.

## 09R-P02-D1-R2-N1 — correction recheck, gate 09R-P02-D1 r2

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (same agent). Phase p02; stage:
  architecture-gate correction recheck, decision revision **r2** (TASK.md "Gate 09R-P02-D1 r2 — corrections to r1",
  identical to `logs/09R-P02-D1-r2-decision-text.md`; the r1 section differs from its pin by one trailing blank line).
- HEAD `a2884c8d`; digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e` (same exclusions),
  unchanged. Coordination revision 8 (09R-C003 r1 proposed, targets p03 and p05), identical to
  `logs/09R-P02-coordination-r8.md`. Checked at start and before returning.

### Coverage and evidence (inspection only)

- Rechecked by finding ID; results appended to each finding's resolution history.
- Code read for the corrections: callers of the `create_message`/`associate_message` ports (none in production);
  `htmd` 0.1.6 `skip_tags`; `hold_principal_settings`'s statement and the agent rename statement (for F4 → F6).
- r1 decisions not amended reuse the R1 review. Accepted decisions from R1 (D1.5 fallback removal, D1.6 deferral)
  stand; D1.6's condition is met by 09R-C003 r1.
- Not verified: `htmd`'s behavior on real client HTML (Outlook-style quotes without a blockquote) — recorded as a
  known limit under S1 and left to the planned parser tests.

### Outcome

**Changes required**, one item: new `09R-P02-D1-F6` (low) — the single ordered principal statement must stay
`FOR SHARE`. F1, F2, F3, F5 resolved at decision level; F4's ordering defect resolved; S1 adopted.

### Process and instruction feedback

- The r2 corrections were thorough; the one new finding comes from restating a lock mode instead of reading it.
  No instruction change supported.

### Follow-up (2026-11-25, `09R-P02-B1-R2-N1`)

- The unverified item above ("htmd's behavior on real client HTML (Outlook-style quotes without a blockquote)") turned out to be a defect, not an S1 limit: htmd renders Outlook's header block as `**From:**`, which the marker rules do not match, so quoted mentions are read as authored — `09R-P02-B1-R2-F1`. The r2 F2 decision's assumption that the D1.4 marker-line cut applies unchanged to the rendering is the origin. Original conclusion unchanged.

## 09R-P02-D1-R3-N1 — correction recheck, gate 09R-P02-D1 r3 (F6 only)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (same agent). Phase p02; stage:
  architecture-gate correction recheck, decision revision **r3** (TASK.md "Gate 09R-P02-D1 r3 — correction to r2",
  identical to `logs/09R-P02-D1-r3-decision-text.md`; the r2 section differs from its pin by one trailing blank line).
- HEAD `a2884c8d`; digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e` (same exclusions),
  unchanged; coordination revision 8 identical to `logs/09R-P02-coordination-r8.md` (09R-C003 r1 proposed, targets
  p03 and p05). Checked at start and before returning.

### Coverage and evidence (inspection only)

- Scope: `09R-P02-D1-F6` only. The r3 text keeps the one ordered principal statement `FOR SHARE` for the whole id
  list, which conflicts with both the key update of a demotion and the non-key updates that move
  `settings_revision`; ordering is unchanged from r2. Code anchors were read in the R2 round and reused.
- Everything else reuses the R1 and R2 reviews. Nothing executed; nothing is implemented.

### Outcome

**PASS** for decision revision 09R-P02-D1 r3 (r1 as amended by r2 and r3). No open findings. The pass accepts the
decisions and the verification plan, not the execution of its tests. Carried to the batch reviews: the planned
multipart parser cases (F2), the note-on-room check (F1), the above-level notification revocation case (F3), and
the known text-cut limits (S1). 09R-C003 r1 becomes active with this pass.

### Process and instruction feedback

- Three gate rounds; the third was a one-word lock mode. No instruction change supported beyond the candidate
  recorded in R1.

## 09R-P02-B1-R1-N1 — batch review, p02 B1 (02A + 02B)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; reviewer B = Fable 5.2 (same agent). Phase p02; stage:
  batch review of B1 (02A addressing storage and resolution, 02B reply and origin rules), round R1.
- Branch `plan08_ph1`, HEAD `a2884c8d`; digest `c4d95481c17fbd1749cbd97612dafade4162b2c8400d4f94e58f38d48f92d92c`
  (exclusions: `plan/09-rooms/phases/p02/docs`, `plan/09-rooms/phases/p01/docs`, `plan/09-rooms/COORDINATION.md`,
  `.trail/learnings`), checked at start and before returning, unchanged. Delta reviewed = working tree relative to
  p01's accepted artifact `9de20481…ca6e`.
- Coordination revision 9 identical to `logs/09R-P02-coordination-r9.md` at start and before returning (09R-C003 r1
  active). Requirements: `02-mentions-and-addressed-messages.md`, README, gate 09R-P02-D1 r1 as amended by r2, r3.
- Author manifest `logs/09R-P02-B1-R1.evidence.json` validates against the digest (6 PASS, 1 retained FAIL,
  2 NOT EXERCISED).

### Coverage and evidence

- Read (diff and surrounding code): schema delta (both tables, CHECKs, `guard_room_message_addressing`, deferred
  `room_message_addressing_required`); `persistence/room_addressing.rs`; `thread/inbound.rs`
  (`record_room_addressing`, relay author derivation); `thread/inbound_target.rs` (single ordered `FOR SHARE`
  acquisition with revision comparison — F6 held); `workflow/message_writer.rs`; `ingest/routing.rs`
  (`address_room`, `email_mention_body`), `ingest/mod.rs`/`canonical.rs`/`policy.rs`; `http/routes/ui.rs`;
  `domain/entities/room_addressing.rs`; email parser `mention_body()` and `ingress.rs`; both test files.
- Traced: every `thread_messages` writer (`insert_thread_association` callers) — inbound commit, workflow writer,
  notes (exempt by entry kind), ports `create_message`/`associate_message` (no production caller). Matches the gate
  F1 table. `IngressOrigin::Internal` always carries a relay proof, so an internal message never reaches the
  `Observed` branch. The transient `#[serde(skip)] mention_body` is carried in memory from `EmailIngressAdapter`
  through `into_preflight_parts` → preflight → `commit_prepared_inbound` on SMTP and the provider adapters;
  `replace_attachments` touches only attachments. The multipart test drives the same adapter and ingest.
- Executed (reviewer, fixture DBs `openbot_p09p01_mac02[_test]`):
  `cargo test --locked --offline --lib -- room_ rooms:: body_mentions quoted_text email::parser inbound ui_direct
  ingest:: reply_wait direct_message notification` → 328 passed, 0 failed, 5 ignored
  (`logs/b1-r1-reviewer-focused-run1.txt`).
- Gate carry-overs: F2 multipart through the real parser — met (`<p>` resolves; `<pre>`, `<code>`, `<blockquote>`
  do not although the plain part shows them bare; forwarded → `text_unseparable`). F1 note — met (note commits, one
  header). S1 limits — pinned (`room_mention_parse_known_limits_are_read_as_authored`). Rename and addressee
  retirement races — real competing transactions held at the room gate, `Superseded`, nothing stored.
- Not checked: full suite, stack budget rerun, UI rendering; notification behaviour (B2). The pre-existing
  `doop_agent_current_preparation_reaches_ready_before_model_io` failure was not re-run.

### Outcome

Changes required. Production code matches the gated decision by inspection; no behaviour defect found. One
actionable verification finding: `09R-P02-B1-R1-F1` (medium) — the non-human origin paths, the origin refusals and
the commit-time sender recheck that the gate named tests for are implemented but unasserted, and the deferral of
the writer path to p03 is not owned by any coordination item. No optional findings.

### Follow-up (2026-11-25, `09R-P02-B1-R2-N1`)

- Later-discovered misses, in production code unchanged since this round: `09R-P02-B1-R2-F1` (Outlook HTML replies — quoted mentions read as authored) and `09R-P02-B1-R2-F2` (structured spans validated against the sanitized body). This round's "no behaviour defect found" therefore did not cover client-shaped HTML or sanitized input; its `09R-P02-B1-R1-F1` conclusions stand and F1 is now fixed. Recorded by the replacement reviewer; original text unchanged.

## 09R-P02-B1-R2-N1 — F1 recheck and independent batch review, p02 B1 (02A + 02B)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p02 (`09R-P02`); batch B1 (02A addressing storage
  and resolution, 02B replies and origins); stage: correction recheck of `09R-P02-B1-R1-F1` **and** an independent
  review of the whole batch, round R2. Records: `TASK.md`, `REVIEW.md`, `agent-review-findings.md`.
- **Reviewer changed.** Rounds D1-R1…B1-R1 were Fable 5.2 (assigned medium). From this round B is a fresh agent on
  **Opus 5.5 (`claude-opus-5-5`), effort xhigh**, at the user's instruction; the Fable reviewer is retired. Its notes
  and findings were read as context only; the conclusions below are this reviewer's own.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d`; phase start and
  review base = p01's accepted artifact `9de20481…ca6e` (uncommitted on `a2884c8d`); digest
  `2a4313cd11f2074fa213d91f077d6093ec09883572ec657453346b43bb3fc209`, exclusions `plan/09-rooms/phases/p02/docs
  plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`; previous round's artifact
  `c4d95481…d92c`; R1→R2 delta = four test files (mtime check against `logs/09R-P02-B1-R1.evidence.json`).
- Gate: 09R-P02-D1 r3 (r1 as amended by r2, r3; pinned `logs/09R-P02-D1-r{1,2,3}-decision-text.md`).
- Coordination: authoritative `plan/09-rooms/COORDINATION.md` revision 10, identical to `logs/coordination-r10.md`.
  Applicable: 09R-C003 r2 (owned by p02, targets p03/p05; item 5 from R1-F1). 09R-C001 r2 and 09R-C002 r1 target p03;
  p02 does not contradict them (the addressee guard holds the live `room_members` row `FOR KEY SHARE`, matching
  C001 r2's recheck rule; no room run, turn or notice exists yet for C002).
- Freshness: digest, HEAD and coordination checked at start and again before returning — unchanged.

### Coverage and evidence

- Requirements traced from the originals: README design 3–4 and delivery boundary; `02-mentions-and-addressed-messages.md`
  02A.1–4, 02B.1–4 and both focused-check lists; `01-…` (roster, policy, retirement) and `03-…` (where 02 defers:
  recipients, turn admission, reply waits); 05A.3–4 and 06A.1–3 for how p02's storage is consumed later.
- Code read in full (diff and callers): schema (both tables, CHECKs, guard, deferred trigger), `persistence/
  room_addressing.rs`, `thread/inbound.rs` (`commit_as_on` order, `record_room_addressing`, `recognise_redelivery`),
  `thread/inbound_target.rs` (`hold_principal_settings`), `workflow/message_writer.rs` and the author derivation in
  `workflow/message.rs`, `ingest/routing.rs` (`prepare_channel`, `address_room`, `direct_parent`, `email_mention_body`),
  `ingest/canonical.rs` (reply target resolution, header building), `transport/ingress.rs`
  (`CanonicalContent::parse`, directives), domain `room_addressing.rs` and `quoted_text.rs`, email parser
  `mention_body`, `routes/ui.rs` forms, all B1 tests (`room_addressing_tests.rs`, domain tests, writer, relay and UI
  tests).
- Producers/consumers checked against code (not only TASK's inventory): `insert_thread_association` has three call
  sites — inbound commit, `insert_message_on` (writer; internal note, channel-call note and channel-call source write
  note/delegation entries, exempt by `entry_kind`), `associate_message_on` (no production caller); no
  `UPDATE thread_messages` anywhere. `ThreadAssociation`/`PreparedChannel` are built only by routing and the agent
  notice (principal inbox). `ThreadPersistence` has two impls. `IngestRejection::TooManyAddressees` → SMTP 550,
  Resend `NotMessage`, SendGrid `processed:false`, UI reason (S1). `ingest_canonical` has two production callers
  (`/ui/compose`, `/ui/reply`); the latest-message fallback exists only in `send_reply` and is now desk-only. The
  channel simulation enters as `TrustedApplication` and therefore follows product rules (no text parsing), as D1.4
  says for product writes. `#[serde(skip)] mention_body` is carried in memory on SMTP and re-derived by the
  Resend/SendGrid paths (the event worker re-fetches and re-parses); no durable envelope serialization was found.
- Concurrency/recovery examined: one ordered `FOR SHARE` principal statement with revision comparison (F6 holds);
  rename vs commit (address trigger's `FOR UPDATE` waits for the commit); company removal (`retire_member_on` locks the
  principals `FOR UPDATE` before deleting roster rows, so it waits on the commit's `FOR SHARE` — no deadlock with the
  roster guard); roster use-case removal (guard waits, then refuses → `Superseded`); redelivery writes nothing new;
  `Superseded` → SMTP 451 / UI error / event retry.
- Assumptions challenged: (1) gate r2 F2 "the D1.4 marker-line cut applies to the HTML rendering" — **wrong for
  Outlook**: htmd emits `**From:**`, which no marker rule matches → `09R-P02-B1-R2-F1`; (2) the spans contract ("byte
  spans of the submitted body") vs validation on the sanitized canonical body → `F2`; (3) D1.2 "one write operation"
  — the writer uses a second statement → `S2`; (4) F5.1's author-kind branch — unreachable for roster members, a
  backstop (S4); (5) whether the agent-authored writer path is unreachable in p02 — fixture-limited only (F1 history).
- Executed by this reviewer (fixtures `openbot_p09p01_mac02` / `openbot_p09p01_mac02_test`, local Postgres; the author
  was idle):
  - `cargo test --locked --offline --lib -- room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse
    relay_identity message_thread tests::rooms::` — `--list` 74; **74 passed** (`logs/b1-r2-reviewer-focused-run1.txt`).
  - `cargo test --locked --offline --lib -- inbound ingest ui_direct reply_wait body_mentions quoted_text
    protocols::email internal_note channel_reply direct_message address_ smtp message_admission` — `--list` 622;
    **620 passed, 2 ignored, 0 failed** (`logs/b1-r2-reviewer-affected-run1.txt`).
  - `cargo fmt --all -- --check` — pass (`logs/b1-r2-reviewer-fmt-run1.txt`, empty);
    `cargo test --locked --offline --test source_modules` — 8 passed (`logs/b1-r2-reviewer-source-modules-run1.txt`).
  - `check-evidence.py logs/09R-P02-B1-R2.evidence.json --expect-artifact 2a4313cd…` — valid, 5 PASS.
  - Probes in scratchpad crates (no project file edited; copied functions verbatim): Outlook/Gmail HTML through htmd
    0.1.6 and the mention cut (`logs/b1-r2-reviewer-outlook-probe.txt`); spans vs sanitizer
    (`logs/b1-r2-reviewer-span-sanitize-probe.txt`); inline-code-span cost (`logs/b1-r2-reviewer-code-span-cost-probe.txt`).
  - `\d` of both tables on the dev DB (constraints present as in the schema).
- Inspected, not re-executed: clippy, `sqlx prepare --check`, stack budget (author logs; the R1→R2 delta is
  test-only). Not run: full suite (plan gate p06); the known unrelated `doop_agent_current_preparation_reaches_
  ready_before_model_io` is outside these filters.
- Mapping check (TASK "Verification mapping (actual, B1)"): rows for 02A.1 storage, per-association rosters and
  redelivery, structured all-or-nothing, rename/retirement races, overflow, unknown handles, product replies, origin
  writers/relay/spans and the note exemption follow real production paths with discriminating assertions. Gaps:
  Outlook-shaped HTML (F1), spans with sanitized characters (F2), agent non-recursion / prose (vacuous fixtures),
  email `In-Reply-To` addressing and tenant/thread FK (none) (F3); "F5.1 sender recheck" is proved through the room
  revision (S4).
- Reviewed lightly: p01-only changes (only their interplay with B1: room `participant_access`, desk-only thread-party
  fallback, roster triggers, retirement order); UI rendering; B2 (out of scope).

### Outcome

**Changes required** for digest `2a4313cd…c209`.

- `09R-P02-B1-R1-F1`: **fixed** (resolution history updated); the agent-authored writer branch is deferred to p03 under
  09R-C003 r2 item 5(a), accepted as a disposition.
- Actionable: `09R-P02-B1-R2-F1` (medium, Outlook HTML quotes read as authored mentions), `09R-P02-B1-R2-F2` (low,
  structured spans validated against the sanitized body), `09R-P02-B1-R2-F3` (low, agent non-recursion, email reply
  addressing and tenant/thread FK not asserted).
- Optional: `09R-P02-B1-R2-S1` (webhooks drop `TooManyAddressees` silently), `S2` (writer header bypasses `record_on`;
  tell p03 to replace it), `S3` (code-span scan cost, `>` cut doc, code-like tags), `S4` (mapping label, route-level
  span test, `address_room` size).
- A recheck should cover the F1–F3 deltas, rerun the focused families above (plus `protocols::email` for F1 and the
  structured cases for F2), and reuse the rest of this review if production changes stay inside the parser/domain
  cut, span validation and tests.

### Process and instruction feedback

- Batch size was right: storage, resolution, origin and replies form one reviewable contract.
- Defect origin: F1 comes from an assumption carried by gate r2 F2 (HTML rendering + plain-text marker rules) that
  the gate recorded as unverified and left to "the planned parser tests", whose named shapes did not include Outlook.
  Candidate (scope: reviewer gate passes): a behaviour left to planned tests is carried over as a concrete named case.
- F2 is an implementation/contract mismatch (offsets documented against the request, validated against normalised
  content). F3 repeats R1-F1's verification lesson in a new form: negative assertions on fixtures in which the
  forbidden outcome was impossible. Candidate (scope: verification-contracts, stand-ins): name the would-be target in
  the mapping for every "nothing addressed/created" assertion.
- Useful: TASK's gate history, the five-path writer table and the R1 correction notes made the recheck fast; the
  scratch-crate probe (copying the production functions) was an effective way to test client-HTML behaviour without
  editing the artifact.

## 09R-P02-B1-R3-N1 — correction recheck, p02 B1 (R2-F1, F2, F3; S1–S4 dispositions)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p02 (`09R-P02`); batch B1 (02A + 02B); stage:
  correction recheck of `09R-P02-B1-R2-F1`, `-F2`, `-F3` and the S1–S4 dispositions, round R3. Reviewer **Opus 5.5
  (`claude-opus-5-5`), effort xhigh** — the same agent as R2. Records: `TASK.md` ("B1-R2 corrections", its
  mapping-changes table, "B1-R2 correction checks"), `REVIEW.md`, `agent-review-findings.md`.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d` (all uncommitted);
  review base = p01's accepted artifact `9de20481…ca6e`; digest
  `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`, same exclusions; previous artifact
  `2a4313cd…c209`. Gate 09R-P02-D1 r3 (no reopen: the mention source is still the HTML rendering).
- Coordination: `plan/09-rooms/COORDINATION.md` revision 11, identical to `logs/coordination-r11.md`. 09R-C003 r3
  (p02-owned; items 1, 3, 5 amended, item 6 added for p05) — its new text matches the dispositions below. 09R-C001 r2
  and 09R-C002 r1 unchanged and not contradicted.
- Freshness: digest, HEAD and coordination checked at start and before returning.

### Coverage and evidence

- Delta read: every file changed since R2, by mtime against `logs/09R-P02-B1-R2.evidence.json` — the production and
  test files the coordinator listed; `src/lib.rs`/`src/main.rs` have newer mtimes but no content change (`git diff`
  empty). Production: `entities/room_addressing.rs` (`unemphasized_field`/`HEADER_FIELDS`, linear
  `outside_code_spans`, `sanitized_mention_spans`, doc), `email/parser.rs` (`kbd`/`samp`/`tt`),
  `ingest/canonical.rs` (span remap on the untrimmed submitted `text_body`; UI routes pass it untrimmed),
  new `ingest/room_addressing.rs` (moved `address_room`, sync `explicit_mentions`/`refuse_structured`; behaviour
  unchanged — the internal/external structured refusals and the product reply guard are the same rules; the guard
  `Some(_) if product` is equivalent because `explicit` is `None` for a product write without
  `reply_to_message_id`), `routing.rs` (`ThreadSender.origin` `pub(super)`), `ingest/mod.rs`.
- Per finding: see each finding's resolution history (`agent-review-findings.md`). F1 fixed (English Outlook OWA and
  desktop through the real adapter; code-like tags), F2 fixed, F3 fixed with the reply half of agent non-recursion
  owned by 09R-C003 r3 item 5(c); S1 → item 6(ii), S2 → item 1 and TASK, S3 adopted, S4 mostly adopted (route-level
  form test left as a recorded optional gap).
- New observation by A, accepted as dispositioned: a room member who is not yet a party to a room thread has an
  email reply refused as `ThreadInjection` (`authorize_thread_injection`, `routing.rs:719-755`: party, explicit
  target or explicit reply only; product writes carry `target_thread_id`). Who may email into a room thread is
  p05's 05B.2 ("SMTP and authenticated provider webhooks apply the same roster … rules"), owned by 09R-C003 r3
  item 6(i). It touches p01's ingress policy too; root may want p01's record to point at item 6.
- Executed by this reviewer (fixtures `openbot_p09p01_mac02` / `openbot_p09p01_mac02_test`; disk 185 GiB free):
  - `cargo test --locked --offline --lib -- room_origin_ room_addressed_ room_reply_addressing_ room_mention_parse
    relay_identity message_thread tests::rooms::` — `--list` 78; **78 passed** (`logs/b1-r3-reviewer-focused-run1.txt`).
    Discovered p02 names vs R2: +4 (`…structured_spans_follow_the_stored_body`, `…email_outlook_replies_cut_the_quoted_
    original`, `…structured_spans_survive_emoji_before_the_mention`, `room_reply_addressing_email_in_reply_to`), none
    removed; five (not six, as TASK says) moved to `…::addressing::replies::` alongside the new email test.
  - `cargo test --locked --offline --lib -- inbound ingest ui_direct reply_wait body_mentions quoted_text
    protocols::email internal_note channel_reply direct_message address_ smtp message_admission
    escalation_origin_relay` — **620 passed, 2 ignored, 0 failed** (`logs/b1-r3-reviewer-affected-run1.txt`; covers the
    canonical span remap on every product write, the parser change, and the changed relay helper).
  - Scratchpad probes, functions copied verbatim: new vs old `outside_code_spans` on 200,000 random lines, 0
    mismatches; `sanitized_mention_spans` property on 200,000 random spans, 0 wrong
    (`logs/b1-r3-reviewer-domain-differential-probe.txt`); header-normalisation edges on htmd 0.1.6
    (`logs/b1-r3-reviewer-header-edges-probe.txt`).
  - Manifest `logs/09R-P02-B1-R3.evidence.json` validated against the digest: 6 PASS, 1 FAIL. The FAIL is A's
    affected-family run (`logs/b1-r3-affected-run1.txt`): 1615 passed, 6 ignored, one failure,
    `doop_agent_current_preparation_reaches_ready_before_model_io` (`agent_history_freeze_guard_tests.rs:435`,
    `Number(9)` vs `7`) — the known failure that predates this branch, in agent preparation code p02 does not touch.
    Recorded separately; it does not block.
- Inspected, not re-executed: A's clippy (pass), `sqlx prepare --check` (exit 0), stack budget (31 passed at 2 MiB).
  Not run: full suite (plan gate p06).
- Mapping check: the "Mapping changes" rows follow real production paths with discriminating assertions, except the
  email above-level sub-case (author not on the roster; the shared guard is proved by the product test) — optional
  `09R-P02-B1-R3-S5`.

### Outcome

**PASS** for digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`: B1 (02A + 02B) has no open
acceptance-blocking finding. `09R-P02-B1-R2-F1`, `-F2`, `-F3` fixed (F3's reply half deferred to p03 under 09R-C003 r3
item 5(c)); `09R-P02-B1-R1-F1` fixed at R2; S1–S4 dispositioned. Optional: `09R-P02-B1-R3-S5` (localized Outlook
HTML; email above-level fixture). Coverage relied on: the R2 whole-batch review for unchanged code, this round's
delta review, and the reviewer and author runs and probes above. Carried to later phases: 09R-C003 r3 items 1–6
(p03, p05); room-run reply waits (item 4).

### Process and instruction feedback

- One correction round closed three findings and four suggestions without new defects. The fixes came with
  discriminating tests through the real adapter and use case, so this recheck did not need its own reproductions.
  The scratchpad differential/property probes were a cheap way to check two rewritten pure functions.
- A's records were accurate except for a count (five tests moved, not six). The new `ThreadInjection` observation was
  routed to a coordination item instead of a silent fixture workaround, which is the behaviour R1-F1's lesson asked
  for. No new instruction candidate.

## 09R-P02-B2-R1-N1 — batch review, p02 B2 (02C human notifications for room mentions)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p02 (`09R-P02`); batch B2 (02C); stage: batch
  review, round R1. Reviewer **Opus 5.5 (`claude-opus-5-5`), effort xhigh**, the same agent as B1-R2/R3.
- Records read:
  - `TASK.md` sections "B1 acceptance", "B2 implementation", "Verification mapping (B2)" and "B2 checks";
  - gate D1.8 + r2 F3 (`logs/09R-P02-D1-r{1,2,3}-decision-text.md`, TASK D1.8 and I5);
  - plan `02-mentions-and-addressed-messages.md` Batch 02C, README design §2, and `01-room-membership-and-access.md`
    01B.1/01B.3/01B.5 plus its focused checks.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d` (all uncommitted).
  Base: accepted B1 `1da09267…37cd`. Digest `3d9f507b724cb37cb9efbefa804bca3270c10095d033a76aa8f3c5b2a194ca81`, same
  exclusions.
- Coordination: `COORDINATION.md` r12, identical to `logs/coordination-r12.md`. It differs from r11 only in the
  revision line and the r12 log entry.
- Manifest `logs/09R-P02-B2-R1.evidence.json`: valid, 7 PASS and 1 FAIL. The FAIL is the known pre-existing
  `doop_agent_current_preparation_reaches_ready_before_model_io`.
- Freshness: digest, HEAD and coordination checked at start and again before returning.

### Coverage

- Schema:
  - `notification_events_direct_membership_check`;
  - the generated `member_recipient_user_id`;
  - both kind-CHECK pairs (`:18598-18606`, `:18701-18708`);
  - the `room_mention` clause of `notification_recheck_membership` (`:1068-1069`);
  - the second UPDATE in `withdraw_direct_message_notifications`;
  - the new section `:20294-20394`: can-view, event guard, AFTER INSERT trigger, notification guard, AFTER DELETE
    resolve.
- Rust: `notification/room_mention.rs`, `projection.rs` (no-source → Resolved, dispatch, href),
  `projection_lock.rs`, the list filter in `notification.rs`, and the domain enums/target/taxonomy test.
- Tests: `room_notification_tests.rs` (5) and the S5(b) fixture change in `room_addressing_reply_tests.rs`.
- Traced against existing code:
  - `notification_principal_can_view`, `withdraw_unauthorized_notifications`, `notification_recheck_channel_access`
    and `notification_recheck_root_role`;
  - the triggers on `department_members`, `channel_principal_grants` and `principals`;
  - `recipient_for_source`, `apply_projection_on` (the upsert only re-activates on a new projection of the same
    event), `open_notification` (active only; re-resolves under locks) and `list_notifications`;
  - roster `change_room_roster` → `begin_room_write` → `authorize_person_with_locks`, and room grant derivation by
    trigger;
  - `retire_member_on` callers;
  - the inbound per-message advisory lock;
  - `address_room` / `address_human_message` for S5(b).
- Sibling-literal sweep (`'direct_message'`, `DirectMessage*`, `DirectThread` in SQL and Rust): every discriminator is
  either extended or intentionally DM-only (`direct_message_notification_can_view` and its guard; the DM href).

### Requirement check (02C, original text)

- **02C.1 exact recipients and stable key.** Met:
  - the AFTER INSERT trigger fires for person addressees with the current user, `source_id = addressee.id`,
    generation 1;
  - the addressee primary key `(…, message_id, principal_id)` gives one row per association and principal, so a
    repeated mention or reply+mention collapses;
  - agent addressees get no event.

  Decisively asserted (owner, carol, member; none for the agent, dave or the self-mention; member 1 event).
- **02C.1 retry.** Met through inbound message idempotency (B1/existing). The "competing" half of the test is not
  decisive (F3).
- **02C.1 reuse preferences / live view and level rechecks.** Met for level: the room-mention clause in
  `notification_recheck_membership` is the only clause that withdraws in the level test, because the
  channel-grant clause passes, so the test discriminates.
- **02C.1 revocation.** Met as follows:
  - company removal: membership delete → recheck;
  - principal kind/user change: second UPDATE (not discriminated, S1(b));
  - principal delete: existing BEFORE DELETE;
  - source delete → resolved.

  Not met for roster removal of the company owner, nor for a notice pending across roster removal and re-add (F1).
- **02C.2.** Met for each part:
  - the event is written in the commit transaction (trigger);
  - notices are rows only: no `thread_messages`, thread, intent or wake, since the dispatch has no agent branch for
    `room_mention` and the event guard requires a person;
  - `email_preference` is false and the taxonomy test is extended;
  - no new preference.

  The recursion-suppression assertions are thinner than they could be (S1(c)).

### The coordinator's five points

1. **Level withdrawal.** Confirmed. `notification_membership_recheck` is `AFTER DELETE OR UPDATE OF access_level ON
   department_members` (`:20907-20908`). The recheck uses `membership_of` (root level), and only the `room_mention`
   clause withdraws an above-level room mention.
2. **Roster removal.** Confirmed for non-owners. Roster delete → `room_membership` grants deleted by trigger →
   `notification_channel_grant_recheck` → `withdraw_unauthorized_notifications(company, room)` → the notice is
   withdrawn, because its `channel_id` is the room and `notification_principal_can_view` fails. For the owner it does
   not withdraw (point 3).
3. **Owner visibility.** Consistent with p01's *read* exemption (01B.1: "the company owner retains the existing
   exemption"), so nothing leaks. It is not consistent with 01B.3 ("Removing a participant revokes pending
   notices"), and it contradicts D1.8's claim that the grant path "covers roster removal".

   The same root cause has a second half: the gate captured the company root membership, which a room re-add does
   not change. So an event still pending across removal + re-add projects active after the rejoin (I5). The probe
   `logs/b2-r1-reviewer-roster-tenure-probe.txt` shows both. → **F1** (medium).
4. **Lock order and the competing-claimant rule.** I traced both orders and they are safe. The projection and the
   roster write each take `companies FOR NO KEY UPDATE` before any room row. The projection re-resolves after its
   locks and goes `Stale` on any change. There is no cycle: the users rows are taken `FOR SHARE` on both sides, then
   the company row.

   AGENTS.md still applies. B2 adds a source and its lock step to the projection protocol, and it is the first
   product path to a room notice. Plan 01B's `room_membership_competing_` names "notification delivery". p01
   deferred that race to p03 on the premise that no room notice could exist before p03, and B2 falsifies that
   premise. A room sibling of the two direct-message race tests is required. → **F2** (medium).
5. **Two-racer test.** It probably interleaves: the current-thread runtime switches tasks at DB awaits on separate
   pool connections. But nothing forces or proves overlap, both outcomes are discarded, and the final assertion also
   holds when the racers serialize or both fail. The deduplication it exercises is the inbound per-message advisory
   lock, not a B2 mechanism. → **F3** (low).

### Other observations

- `guard_room_mention_notification` admits an active row or an insert only for the addressee with
  `channel_id = room`, `principal_id NULL` and can-view. Withdraw, resolve and read updates pass. The DM guard and the
  room guard each key on their own kind.
- `projection.rs` returns Resolved when the addressee row is gone, which agrees with the AFTER DELETE trigger.
- Associations and addressees are locked `FOR SHARE` in the projection, so a concurrent association delete either
  waits (then resolves the committed notice) or makes the projection stale.
- The list filter hides resolved and invisible room mentions, as it does for DMs.
- Unread counts follow the filter.
- `member_recipient_user_id` NULL means no cascade on company removal. The recheck withdraws instead, and the test
  asserts it (dave).
- `notification_recheck_root_role` passes a NULL channel, so an ownership change withdraws nothing. This is
  pre-existing (HEAD) → S1(d).
- `09R-P02-B1-R3-S5`(b) is resolved (see its resolution history).

### Executed by this reviewer

Fixtures: `openbot_p09p01_mac02` and `openbot_p09p01_mac02_test`; 182 GiB free.

- Focused run: `cargo test --locked --offline --lib -- room_notification_ room_reply_addressing_ room_addressed_
  room_origin_ room_mention_parse_ notification_taxonomy direct_thread_notification_ direct_message room_retirement_
  room_membership_competing_`.
  - `--list`: 57 (5/4/9/5/13/1+1/10/3/6).
  - Result: **57 passed** (`logs/b2-r1-reviewer-focused-run1.txt`).
- Affected run: `… -- notification room_`.
  - `--list`: 262.
  - Result: **257 passed, 5 ignored, 0 failed** (`logs/b2-r1-reviewer-affected-run1.txt`).
- Probe `logs/b2-r1-reviewer-roster-tenure-probe.txt`: a rolled-back psql transaction on the shared scratch test DB,
  using residual pending events from the author's runs. Script and output are in the log.
- Not run by me: fmt, clippy, the sqlx prepare check, the stack budget and the author's 1621-test affected set. I
  rely on the manifest for those. The full suite is not run (plan final gate, p06).

### Outcome

**Changes required** for digest `3d9f507b…ca81`.

- Actionable: `09R-P02-B2-R1-F1` (medium), `F2` (medium), `F3` (low).
- Optional: `09R-P02-B2-R1-S1`.

## 09R-P02-D1-R4-N1 — gate amendment 09R-P02-D1 r4 (room-mention notices bound to the roster tenure)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p02; gate 09R-P02-D1, amendment r4 (answers
  `09R-P02-B2-R1-F1`). Reviewer **Opus 5.5 (`claude-opus-5-5`), effort xhigh**.
- Decision text: `logs/09R-P02-D1-r4-decision-text.md`, identical to TASK "Gate 09R-P02-D1 r4" (`diff` empty).
- Scope: design only. The coordinator says the code delta (F2/F3 tests) is not frozen, so no code is reviewed here.
- Base: schema at digest `3d9f507b…ca81`. The migration is unchanged since B2-R1 (mtime 14:12, no `room_member_id`
  yet). HEAD `a2884c8d`; coordination r12.

### Checks against the code

- **Item 1, roster tenure id.** "Rows are already insert/delete only" holds: `guard_room_member` refuses UPDATE
  (`room_members_immutable`). Every app re-add is a fresh insert, so it gets a fresh id. Gap: the id can be supplied
  explicitly → `09R-P02-D1-F7`(2).
- **Item 2, captured tenure.**
  - "The addressee guard already holds that row `FOR KEY SHARE`" holds: `guard_room_message_addressing` runs
    BEFORE INSERT on the addressee, in the same transaction as the AFTER INSERT event trigger.
  - The CHECK is a sound pair with the source kind.
  - `direct_membership_id` becomes largely redundant: a roster row cascades from its `root_membership_id`, so a live
    tenure implies the same company membership. Keeping it is harmless.
  - Gaps: the new column is missing from `guard_notification_event_identity`, and the FK stance is not stated →
    F7(1), F7(3).
- **Item 3, visibility.** Tenure existence plus `notification_principal_can_view` plus the level rule closes both
  halves of B2-R1-F1:
  - an owner removed from the roster: the tenure is gone, so the notice is not viewable;
  - pending across remove → re-add: the event names the old id, so it projects withdrawn and is never listed.

  The list filter, the notice guard, both recheck functions and the projection all go through the same can-view, so
  one change covers every reader.
- **Item 4, AFTER DELETE withdrawal.** It covers four cases:
  - a direct roster delete;
  - the cascade from a deleted root membership (`room_members_root_membership_fk ON DELETE CASCADE`);
  - principal deletion;
  - room deletion, where the notices also cascade on `notifications_channel_fk`.

  It agrees with `room_member_grants` whatever the trigger order, because both see the deleted row.
  Probe `logs/d1-r4-reviewer-teardown-probe.txt`, rolled back on the shared scratch test DB with a transaction-local
  stand-in of the item-4 trigger:
  - owner roster removal → the owner's notice is withdrawn, the member's is unaffected;
  - company teardown with live room-mention notices and the stand-in → completes, with no notices, roster rows or
    events left and no "tuple already modified" error.
- **Item 5, locks.** The company row still serializes roster writes, company/account retirement and projection
  (B2-R1-N1 trace). Taking the captured roster row `FOR KEY SHARE` after the addressee and message adds protection
  against deleters that skip the company lock: a delete needs `FOR UPDATE`, which conflicts. A missing row locks
  nothing and the re-resolve then goes stale, which is correct. Because the rows are immutable, `FOR KEY SHARE` and
  `FOR SHARE` are equivalent here.

  I found no app path that holds the roster row and then waits on addressees or messages. A raw channel delete that
  skips the company lock could deadlock with a projection; Postgres would abort one side and the projection retries.
- **Failure modes and verification.** The owner-removal and pending-across-re-add tests address B2-R1-F1 directly.
  The F2 race tests are named. "F3 forced to overlap at the room gate" is a code matter: I will check that the test
  shows both sessions waiting, whichever lock it uses. The listed failure modes need tests too → F7 "Needed".

### Outcome

**Changes required (low, decision text only).**
- `09R-P02-D1-F7` (low): three protections against bypassing writers, all small additions to r4:
  - `room_member_id` into `guard_notification_event_identity`;
  - an unforgeable roster id (`NEW.id := gen_random_uuid()` in `guard_room_member`);
  - an explicit "no foreign key; a dangling id means the tenure ended".
- Everything else in r4 is sound and answers `09R-P02-B2-R1-F1`. The schema edits for items 1–5 may proceed together
  with F7's three additions. F1 stays open until the code review.

## 09R-P02-B2-R2-N1 — correction recheck, p02 B2 (R1-F1/F2/F3, S1 dispositions, D1-F7, gate r4 + r5 implementation)

### Identity

- Date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p02; batch B2 (02C); stage: correction recheck,
  round R2. Reviewer **Opus 5.5 (`claude-opus-5-5`), effort xhigh**.
- Records read:
  - TASK sections "Gate 09R-P02-D1 r4", "Gate 09R-P02-D1 r5", "B2-R1 corrections" (with mapping changes) and
    "B2-R1 correction checks";
  - `logs/09R-P02-D1-r5-decision-text.md`, identical to TASK apart from the heading level.
- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d` (uncommitted).
  Digest `a94032b7a3c65d700decb4dc3a8675dac467e49df33d167815fe87a0cb80f275`, same exclusions; previous digest
  `3d9f507b…ca81`.
- Coordination r12, identical to `logs/coordination-r12.md`.
- Manifest `logs/09R-P02-B2-R2.evidence.json`: valid, 7 PASS and 1 FAIL. The FAIL is the affected run's known
  `doop_…` failure.
- Freshness: digest, HEAD and coordination checked at start and again before returning.

### Coverage

- Schema delta read in full:
  - `room_members.id` and `room_members_id_key`;
  - the `guard_room_member` mint;
  - `notification_events.room_member_id`, its CHECK and the no-FK comment;
  - the identity guard tuple;
  - `room_mention_notification_can_view`, `guard_room_mention_event` and `notification_from_room_mention`;
  - `withdraw_room_mention_notifications_on_leave` and `room_members_mention_notifications`.
- Rust: `room_mention::lock_source_on`.
- Tests:
  - `room_notification_tests.rs`: recipients counts, gate-forced delivery, the roster test's owner and dave cases,
    the guards test;
  - new `room_notification_race_tests.rs`.
- Sweep: `room_members` writers and readers in `src` (one insert with an explicit column list, one delete, two
  explicit selects). None depend on the new column.

### Results

- **`09R-P02-B2-R1-F1` fixed.** The implementation matches r4 items 1–5. Both new cases discriminate:
  - Under R1 code the owner's notice survives removal (the grant path passes owners), so only the tenure trigger
    can withdraw it.
  - Under R1 code dave's pending event projects active after the re-add.

  Rolled-back probe `logs/b2-r2-reviewer-teardown-probe.txt` (real trigger):
  - a raw owner roster delete withdraws only the owner's notice;
  - company teardown with live notices completes with nothing left.
- **`09R-P02-D1-F7` fixed** (r5 items 6–9). Each new refusal fails against the R1 schema.
- **`09R-P02-B2-R1-F2` fixed.** Room siblings of the two direct-message race tests:
  - production projection commit or open versus `change_room_roster` Remove, behind a company-row barrier, in both
    orders, with outcome and state assertions;
  - timeouts catch a deadlock or a contender that no longer reaches the company lock.

  Stable over 5 repeats.
- **`09R-P02-B2-R1-F3` fixed.** The deliveries overlap at the room gate, shown by two backends waiting on locks. The
  outcomes are asserted, and exactly one distinct stored message is required.
- **`09R-P02-B2-R1-S1` dispositions accepted:**
  - (a) fixed;
  - (b) recorded gap;
  - (c) adopted;
  - (d) out of scope. After r4 it no longer affects room mentions.
- **No new findings.**

### Executed by this reviewer

Fixtures: recreated `openbot_p09p01_mac02` and `openbot_p09p01_mac02_test`; 178 GiB free.

- Focused run (same command as B2-R1):
  - `--list` 59;
  - **59 passed** (`logs/b2-r2-reviewer-focused-run1.txt`).
- `… -- notification room_`:
  - `--list` 264;
  - **259 passed, 5 ignored, 0 failed** (`logs/b2-r2-reviewer-affected-run1.txt`).
- `room_notification_competing_` + the delivery test, ×5: 3 passed each time
  (`logs/b2-r2-reviewer-race-repeat.txt`).
- `cargo fmt --all -- --check`: exit 0 (`logs/b2-r2-reviewer-fmt-run1.txt`).
- Probe `logs/b2-r2-reviewer-teardown-probe.txt`.
- Not run by me: clippy, the sqlx prepare check, the stack budget and the author's 1623-test affected set. I rely on
  the manifest for those. The full suite is not run (plan final gate, p06).

### Outcome

**PASS** for digest `a94032b7…f275`: no open actionable findings in B2 or in gate r4 + r5. The optional
`09R-P02-B2-R1-S1`(b) and (d) remain as recorded.
