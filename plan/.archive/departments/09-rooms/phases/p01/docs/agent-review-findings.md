# 09R-P01 reviewer findings (B)

Common context for every entry below unless stated: date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p01
(`09R-P01`), batch B1 (01A + 01B); stage **architecture gate 09R-P01-D1, decision revision r1** (no implementation);
review round note `09R-P01-D1-R1-N1` (`agent-review-notes.md`); reviewer Fable 5.2 (assigned effort medium); worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, base = HEAD `a2884c8d`, artifact digest
`ddad395efbd15dac08aa5ee32f51734bf09803aef19114f2d162386f98bad7f5`. Records: `TASK.md` (section "Gate 09R-P01-D1 r1"),
`REVIEW.md`. Decision text as reviewed is preserved at `logs/09R-P01-D1-r1-decision-text.md` (TASK.md sha256
`11509e51…df110f` at review time). All findings originate in the gated decision, not in an implementation.

---

## 09R-P01-D1-F1 — Room participation is still admitted through the thread-party fallback

- **Classification:** actionable defect; severity **high**; category security / requirements (authorization).
- **Evidence:**
  - `src/application/use_cases/thread/ingest/routing.rs:392-415` (`authorize_channel`): when
    `!access.authorized && !origin.is_internal() && inbox.desk().is_some()` the sender is still accepted if
    `thread_access_for` (`:426-449`) finds an ancestor thread and `ThreadSender::is_party_to` (`:135-139`) is true, i.e.
    `thread.contains_principal(context.principal_id)`. No membership, grant or kind is consulted on that branch.
  - D1.5 changes only `Channel::participant_access` (`authorized = is_owner || (listed && is_team)`) and states that
    this "closes" the observed-identity hole. It does not: the principal D1.5 worries about (an observed email identity
    mapped to a member's principal, context `PrincipalAccessContext::external(principal)`,
    `src/adapters/persistence/participant.rs:670-674`) is by construction a party to every room thread that member has
    posted in, so a reply on such a thread is accepted with `thread_authorized = true`.
  - The same branch admits (a) a person removed from the roster who is still a company member, and (b) a person removed
    from the company (principal demoted to `external`, identity still resolves to it), on any room thread they authored
    or were added to.
  - Required: 01B.1 "For a person, current company membership plus a room grant is required"; 01B.5 "Member removal ends
    future access"; README design 2 "no public ingress or external guests"; 01B.1 "routes, ingress … call it".
  - Verification gap that hides it: the D1 plan row for 01B.1 asserts "observed identity with member principal refused
    participation" on `participant_access` (domain) and use-case reads. That assertion passes while the ingress path
    still admits the sender. No planned case replies to an *existing* room thread through
    `ThreadUseCases` ingest as a removed member / observed identity.
- **Needed in r2:** state the room rule for the thread-party fallback (e.g. the fallback applies to desks only; a room
  admits only through the kind-aware decision), and add ingress-level cases through the real ingest path: removed
  roster member, removed company member, and observed identity each replying to a room thread they are a principal
  of → `Unauthorized`; the same three on a desk stay admitted (desk behavior unchanged). Record a disposition for the
  related outbound surface (do thread principals who are no longer members receive later delivery copies?) or assign
  it to p02/p05 explicitly; I did not trace that path.
- **Instruction lesson:** observation — the policy inventory in TASK "Investigation" lists callers of
  `participant_access` but not code that *overrides* its negative result. Candidate (workflow/verification-contracts,
  scope: authorization changes): "for a changed authorization predicate, list every call site that can admit after
  the predicate says no (fallbacks, `||` branches), not only its callers." Hypothesis only; one instance.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P01-D1-R2-N1` (decision r2, `logs/09R-P01-D1-r2-decision-text.md`): **fixed in the decision**. The fallback is desk-only (`inbox.desk().filter(kind == Desk)`), and r2 F4.4 asserts through `ThreadUseCases` ingest: removed member who is a thread party refused, observed identity refused, desk party still admitted. Outbound copies are assigned to p05 05B.3, whose text does require rechecking recipients against current membership (read). Implementation and the tests remain to be reviewed in the batch review.

---

## 09R-P01-D1-F2 — A room settings edit no longer moves `settings_revision`

- **Classification:** actionable defect; severity **medium**; category correctness / concurrency protocol.
- **Evidence:**
  - The only writers of `channels.settings_revision` at `a2884c8d` are `rederive_on`
    (`src/adapters/persistence/department_desks.rs:281`), unit archive (`department/archive.rs:119`) and the
    `department_principal_demoted` trigger (`migrations/20260817000000_init_schema.sql:16407`). `write_channel_settings_on`
    (`channel.rs:563-620`) does not touch it; the generic edit gets its bump only from
    `update_channel_on → sync_desk_grants_on → rederive_on` (`channel_edit.rs:176`).
  - D1.4 makes `sync_department_grants_on` and `rederive_on` "select `kind = 'desk'` only", and D1.7 keeps room
    settings on the generic `update_channel` path. Together a room rename / disable / description / address or alias
    change commits with the revision unchanged.
  - Required: channel gate contract (`channel_gate.rs:8-10`, "a settings edit takes the gate exclusively … and moves
    `channels.settings_revision` on with the settings"); 01B.3 "Serialize admission and publication against the same
    settings/authority gate". Impact: an inbound message routed against the old settings (room enabled, old address)
    passes `verify_channel_settings` (`thread/inbound.rs:242-275`) after the edit committed, e.g. into a room that was
    just disabled.
  - Not covered by the D1 verification plan: no case asserts that a generic edit of a room bumps the revision or that
    an inbound commit routed before the edit is refused `Superseded`.
- **Needed in r2:** say where the room settings edit bumps the revision (an explicit bump in `update_channel_on` for
  every kind, or keep the bump in `rederive_on` and filter only the grant reconciliation), and add the assertion
  (revision moves on a room edit; in-flight inbound refused) to `room_management_*` / `room_membership_competing_*`.
- **Instruction lesson:** observation — the bump is a side effect of a function named for grant sync, so narrowing that
  function silently drops it. Candidate (src/adapters/persistence guide, "Preserve the existing correctness guards"):
  "the channel settings revision is moved by `rederive_on`; a change that skips it for some channels must move the
  revision another way." Evidence: this finding.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: **fixed in the decision**. `write_channel_settings_on` (only caller `channel_edit.rs:161`) bumps the revision itself; check `room_membership_competing_settings_edit_supersedes_inbound` planned. Observation for the batch review: a desk edit now moves the revision twice; nothing constrains the step for channels, but existing tests that assert a single step would need a justified update, not a weakened assertion.

---

## 09R-P01-D1-F3 — Retirement removes roster rows outside the gate; D1.7's race claim does not hold for that path

- **Classification:** actionable defect (decision incomplete / claim contradicted); severity **medium**; category
  concurrency / requirements.
- **Evidence:**
  - D1.6 removes roster rows from `department_principal_demoted` and from the root-membership FK cascade. Neither
    `retire_member_on` (`src/adapters/persistence/company/member_retirement.rs:12-85`) nor the trigger takes the channel
    gate; the trigger's revision bump is a plain row update.
  - D1.7 claims "a roster change commits before an in-flight admission (which is then refused as `Superseded` and
    retried) or after it." That relies on the writer holding the gate exclusively. For the retirement path an inbound
    commit can take the shared gate, pass `verify_channel_settings` (a plain read, `thread/inbound.rs:242-275`), and
    then commit *after* the retirement committed. For an `Observed` author nothing else in the commit rechecks the
    author: `hold_principal_settings` (`thread/inbound_target.rs:67-127`) locks only direct-target and relay
    principals. Agent relays are safe (author principal `FOR SHARE` + `relay_desk_can_participate`).
  - Required: 01B.3 "Serialize admission and publication against the same settings/authority gate … Account removal
    and principal retirement use this path"; 01B.4 "Trace the actual operation-specific … lock order before adding room
    writes" — D1.7 traces the use-case writers and the principal/channel order of demotion, but not demotion against
    the gate.
  - This window already exists for desk `department_membership` grants on demotion, so it is inherited rather than
    new; the defect is that the decision asserts the opposite and 01B.3 names this path. It also matters to p03
    (09R-C001): a message stored after the removal's cancellation sweep would start a discussion nobody cancels unless
    p03's live membership fence catches it.
  - The D1 race row (`room_membership_competing_*`) exercises use-case removal only.
- **Needed in r2:** choose and record one: (a) the retirement use cases (teammate removal, agent delete, account
  delete) take the `ChangeSettings` gates of the principal's rooms, in one ordered call, before the demoting UPDATE
  (order account → company → principal → gates → channel rows is consistent with D1.7); or (b) keep the trigger-only
  path, correct the D1.7 statement, name the residual window as accepted with the reason, and make 09R-C001 require
  p03's admission fence to refuse work initiated by a no-longer-member. Either way add a competing case
  "retirement vs inbound commit" with the allowed outcomes stated, and "roster add vs demotion of the same principal"
  (the add either commits first and the row is then removed, or is refused by name) to back the no-deadlock claim.
- **Instruction lesson:** cause unknown; observation only — a database-side cascade was treated as equivalent to the
  gated use case for ordering purposes.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: **resolved by option (b)**, accepted. Checked the lock argument against code: a gate taken after the principal `FOR UPDATE` would invert ingress (shared gate, then `thread_principals_principal_fk` `KEY SHARE` on the principal, `init_schema.sql:10280`), so gating there can deadlock. The inbound commit takes no channel row lock (no `UPDATE channels`/row lock under `src/adapters/persistence/thread`), so the ungated trigger bump cannot deadlock with it. D1.7's claim is corrected, the window is recorded as inherited from desks, 09R-C001 r2 (coordination r3) requires p03 to recheck the live roster row in its own transaction, and both competing cases are planned. Note: the retirement-vs-inbound case lists outcomes "refused, or committed before"; the accepted third outcome (committed after, under the old authority) is not forced by the test, so its decisive assertions are the invariants (no roster/grant remains; the next message is refused).

---

## 09R-P01-D1-F4 — Verification plan does not distinguish several of the failures it names

- **Classification:** actionable defect; severity **medium**; category verification.
- **Evidence (plan rows in TASK "D1 verification plan" vs originals):**
  1. 01B.1 focused check requires "every read surface". The row lists domain methods, three use-case reads and two SQL
     copies. `workflow_follow_reviewer_eligible` (`init_schema.sql:17297-17313`), which D1.5 itself changes, has no
     assertion. `src/adapters/persistence/AGENTS.md` ("Encode queue state machines…": a decision implemented in both
     Rust and SQL needs one definition or a database-backed equivalence matrix) applies to the principal-bound rule,
     now in `has_capability` plus three SQL copies; the existing matrix
     (`department_desks_tests.rs:107-127, 882-918`) compares only `notification_principal_can_view`. Plan an
     equivalence matrix over provenance {room_membership, department_membership, configured_allowlist} × account
     verified/unverified × membership {owner, admin, member, none} × kind, across Rust and all three SQL readers.
     For the remaining surfaces either enumerate them (attachments, message audit, notes, `inspectable_runs`, SSE
     streams, JSON inbox) with a non-member-manager case each, or state the single-funnel argument
     (`require_readable_inbox`, 7 callers) as an inspection claim and name the surfaces that do not pass through it.
  2. 01A.3 "direct grant delete with roster present … refused": the check is a deferred constraint trigger, so the
     refusal exists only at COMMIT or after `SET CONSTRAINTS … IMMEDIATE`. The row does not say which; a
     rollback-scoped test would assert nothing. (See `.trail/learnings/2026-11-17-deferred-foreign-keys-…`.)
  3. 01B.1 participation is asserted at the domain method, not through ingest (see F1).
  4. 01B.3/01B.4 races cover the use-case writer only (see F2, F3).
  5. 01A.4 "Keep the existing desk policy matrix in the focused run": the families are listed, but the new per-row
     grant guard runs on every desk grant write; name `access_mode_scale` explicitly so its mutation-count and timing
     assertions are part of the gate evidence.
- **Needed in r2:** amend the mapping rows accordingly; each stays a planned check, not evidence.
- **Instruction lesson:** no change supported beyond existing guidance (verification-contracts already requires the
  production path and a discriminating assertion).
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: **fixed in the plan**. All five items addressed: funnel recorded as an inspection claim with the non-funnel surfaces named and tested; four-way equivalence matrix including `workflow_follow_reviewer_eligible`; deferred trigger asserted at COMMIT and under `SET CONSTRAINTS … IMMEDIATE`; ingest-path participation cases; races; `access_mode_scale` named. These are planned checks; execution is for the batch review.

---

## 09R-P01-D1-F5 — Audit `channel_label` cannot hold every room name

- **Classification:** actionable defect; severity **low**; category correctness.
- **Evidence:** D1.8 adds `channel_label text` (≤255) holding "the room name" and a person-write guard requiring a live
  room "with that name". `channels.name` has only `channels_name_not_blank` (`init_schema.sql:928`) and
  `ChannelWrite` has no length bound (`src/application/ports/channel.rs`). A room whose name exceeds 255 bytes makes
  every audit insert fail its CHECK, so create/roster/settings/delete fail with a constraint error. The department
  label avoids this with `department_audit_label(name)` (prefix + `truncated`, `init_schema.sql:17690-17692`). Also
  unstated: `room_deleted` must be written before the DELETE (the guard needs the live row), and which name
  `room_updated` snapshots on a rename.
- **Needed in r2:** reuse the `department_audit_label` shape for the room label (or bound the room name in the command
  and in a CHECK), and state the write order for delete/rename.
- **Instruction lesson:** `src/AGENTS.md` "Bound work at every external boundary" covers it; no new guidance.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: **fixed in the decision** (`channel_label jsonb` via `department_audit_label`, guard compares the same shape, write order stated).

---

## 09R-P01-D1-F6 — Contract impact omits consumers that select channels by owning unit

- **Classification:** actionable defect; severity **low**; category requirements / contract impact.
- **Evidence:** readers that treat every channel of a unit as a desk and are not in the table:
  - `goal_rollup.rs:41-47` (`VISIBLE`): a goal is visible to anyone `notification_principal_can_view` admits on a
    channel with `department_id = goal.id`. A room owned by a goal unit therefore gives every roster member, from any
    department, the goal rollup. README design 2 says membership "does not add them to the owning unit"; p04 04C
    expects rollups "without leaking other desks' content". Needs an explicit disposition (intended, or `kind='desk'`).
  - `department.rs:1022-1035` (`desk_owners`), `department/lifecycle.rs:304-316` ("still owns desks" refusal text),
    `department/archive.rs:87-120` (gate + bump for every channel of the unit — correct for rooms, but should be
    stated since D1.4 narrows its sibling), `department_desks.rs:48-90` (`prelock_ownership_on` on the generic edit).
- **Needed in r2:** add these rows with change / unchanged-because dispositions and the focused check for each.
- **Instruction lesson:** `.trail/learnings/2026-11-24-a-new-stored-code-or-column-…` (sweep the nearest sibling) applies
  to `department_id` readers as well as to the new provenance literal; no new guidance.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: **fixed in the decision**. Goal rollup `VISIBLE` restricted to desks with a check; other consumers given dispositions. Anchors `department.rs:1083` (`desks`) and `archive.rs:99` (`supersede_routing_on`) confirmed.

---

## 09R-P01-D1-S1 — Optional: index and deterministic order for the root-membership cascade

- **Classification:** optional suggestion; category performance / robustness.
- **Evidence:** the FK `(company_id, root_membership_id) → department_members` has no supporting index, so every
  `DELETE FROM department_members` (any unit, any principal) scans the company's roster rows through the PK prefix.
  Bounded per company; `src/adapters/persistence/AGENTS.md` asks for evidence before adding an index, so this is a
  note, not a defect. If the retirement path stays trigger-only (F3 option b), delete roster rows in `channel_id`
  order so two cascades lock channel rows in one order (today all same-company retirements are serialized by the
  company lock, so this is belt-and-braces).
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: adopted in r2 (index; `channel_id`-ordered delete).

## 09R-P01-D1-S2 — Optional: store the member kind on the roster row

- **Classification:** optional suggestion; category architecture (p03 base).
- **Evidence:** p03 03A.1 needs "a live *agent* roster entry in the same room and tenant" for a response binding.
  With only `(company_id, channel_id, principal_id)` as the key, p03 must re-derive the kind in a guard. A
  `member_kind` column set by `guard_room_member` (kind is fixed for the row's life; demotion deletes it) plus
  `UNIQUE (company_id, channel_id, principal_id, member_kind)` lets p03 use a composite FK, and lets the 8-agent
  count avoid joining `principals`.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: adopted in r2 (`member_kind` + unique key for p03's FK).

## 09R-P01-D1-S3 — Optional: state the unverified-account participation rule

- **Classification:** optional suggestion; category requirements clarity.
- **Evidence:** D1.5 lets an unverified-email account keep its room `view` grant (principal-bound), while room
  `participant_access` requires `membership.is_team()` from an identity-derived context
  (`access_context_for_identity`). Whether such a member can post from the product (`IngressOrigin::TrustedApplication`,
  `src/adapters/http/routes/ui.rs:975-980`) depends on the status of their account identity, which I did not trace.
  State the intended outcome and add the case to `room_authorization_*` so p02/p05 inherit a decided rule.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P01-D1-R2-N1`: decided in r2 (sender-context membership required; unverified account expected to read but not post), with a test that pins the actual identity status and a stated recheck during implementation. The expectation is unverified until that test runs.

---

# Batch review 09R-P01-B1-R1 (implementation)

Context for the entries below: date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p01, batch B1 (01A + 01B);
stage **batch review** of the implementation; round note `09R-P01-B1-R1-N1`; reviewer Fable 5.2 (assigned medium);
worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`; review base = HEAD `a2884c8d`, batch =
working tree; digest `86a52bec8747eb514838c8974c5bf3f51be1cbaafcaf5d345ad52ecf4b087868`. Records: `TASK.md` ("B1
implementation" … "B1 checks"), `REVIEW.md`, manifest `logs/09R-P01-B1-R1.evidence.json`.

## 09R-P01-B1-R1-F1 — Implemented checks are narrower than the gated plan, and the mapping does not say so

- **Classification:** actionable defect; severity **low**; category verification (records and coverage). Originates in
  the implementation, not in the gate: gate r2 F4 (passed as `09R-P01-D1-R2-N1`) promised these checks.
- **Evidence** (`src/adapters/persistence/room_tests.rs`, `room_competing_tests.rs` vs TASK "Gate … r2" F4 and 01B's
  focused-check paragraph):
  1. *Equivalence matrix* (`room_authorization_equivalence_matrix`, `room_tests.rs:734-843`): r2 F4.2 named provenance
     {room_membership, department_membership, configured_allowlist} × membership {owner, admin, member, removed} and
     four readers including `workflow_follow_reviewer_eligible` "(a run on the channel)". Built: provenances
     room_membership / configured_allowlist / manager / none; people owner / verified member / unverified member; three
     readers. No `department_membership` row (so the changed `association.rs` clause is not compared for it), no admin
     row, and no call of `workflow_follow_reviewer_eligible` at all in the room family, although its channel branch
     was rewritten in this batch. It is exercised only by the existing `follow` tests on desks.
  2. *Read surfaces*: r2 F4.1 named `ThreadUseCases` `list_inbox_threads` and `readable_thread` plus a direct
     `inspectable_runs`/`viewer_access` case. Built (`room_authorization_reads_…`, `:651-730`): `ChannelUseCases`
     `get_readable_channel` / `list_readable_channels` / `get_company_channel` / `room_members`, and a domain
     `viewer_access` call for the agent. No thread read and no `inspectable_runs` case. 01B asks for "every read
     surface".
  3. *Notification race*: 01B's `room_membership_competing_` is to race add/remove with "notification delivery"; gate
     r1's row said "removal vs notification (notice withdrawn)" on two connections. Built: a sequential withdrawal
     assertion in `room_retirement_removal_revokes_grants_and_notices` (`:1217-1272`); none of the six competing tests
     involves a notification.
  4. TASK "Verification mapping (actual)" lists 01B.1 and 01B.3/4 as covered and names only the 09R-C001 deferrals as
     not exercised; it does not record items 1–3 as reduced or NOT EXERCISED.
- **Impact:** small in code terms — the read paths share one funnel that the built tests do drive, and the notification
  recheck is existing trigger machinery — but a later reader would take the mapping as the gated coverage.
- **Needed:** either add the cases (a `department_membership` and an admin row, one room-run assertion on
  `workflow_follow_reviewer_eligible`, one `ThreadUseCases` read and one `inspectable_runs` case for a non-member
  manager, a removal-vs-notification competing case), or record each as NOT EXERCISED with its reason and the owning
  later phase in the mapping and in a new round manifest. The second option changes records only.
- **Instruction lesson:** verification-contracts already says to keep a gap until evidence or an agreed disposition
  exists; no new guidance. Observation: the author recorded the *deviations it chose* (F2, follow consolidation, S3)
  but not the *checks it dropped*.
- **Resolution history:** 2026-11-25 open (batch review R1).
  - 2026-11-25 recheck `09R-P01-B1-R2-N1` (digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e`): **fixed / dispositioned**. Matrix now 5 provenance rows × 4 people = 20 cases with a `department_membership` desk written through `DepartmentUseCases::add_member` and the company admin; the read test drives `ThreadUseCases::readable_thread` on a posted room thread (member/owner found, admin and foreign `None`). Room family rerun by me: 30 passed incl. the three revision-step tests (`logs/b1-r2-reviewer-room-run1.txt`). Room-run reviewer eligibility, `inspectable_runs` and the removal-vs-notice race are recorded NOT EXERCISED in TASK and in `logs/09R-P01-B1-R2.evidence.json`, owned by p03 under new notice 09R-C002 r1 (coordination r5); accepted as an agreed disposition, not as coverage. Desk-run coverage of the rewritten eligibility branch is cited from the author's follow run (115 passed), which I did not rerun on this digest; my R1 run of the `follow_` filter passed on the previous digest and the delta touches no production code. Remark: a notice row naming a room can be built in p01 (the sequential test does), so "no room notice can exist" overstates slightly; no product path creates one before p02/p03, and p02's `room_notification_` also covers revocation.

## 09R-P01-B1-R1-S1 — Optional: the demotion trigger's ordering comment overstates what it does

- **Classification:** optional suggestion; category robustness / comments.
- **Evidence:** `init_schema.sql` `department_principal_demoted` adds `PERFORM … ORDER BY member.channel_id FOR UPDATE`
  on the roster rows and says "so the rooms are reached in it". Locking roster rows in order does not make the
  following `DELETE` visit them, or lock the channel rows through `room_member_grants`, in that order; and a person's
  rows leave earlier through the unordered root-membership cascade. Same-company retirements are serialized by the
  company lock, so nothing depends on it today. Either delete in an ordered loop or drop the claim.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P01-B1-R2-N1`: adopted — the comment now states only the roster-row locks are ordered and why nothing depends on the delete's order. Comment-only schema edit confirmed by reading the diff.
