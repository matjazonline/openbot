## Gate 09R-P01-D1 r2 — corrections to r1 (2026-11-25)

r1 got changes required (`09R-P01-D1-R1-N1`; r1 text preserved in `logs/09R-P01-D1-r1-decision-text.md`). r2
amends r1; every r1 decision not named here stands.

### F1 (high) — no thread-party fallback on rooms (amends D1.5)

`ThreadUseCases::authorize_channel` (`src/application/use_cases/thread/ingest/routing.rs:392-415`) admits a sender
that `participant_access` refuses when they are a principal of an existing thread. For a room that would let a
removed roster member, a removed teammate or an observed identity keep replying. r2: the fallback runs for desks
only (`inbox.desk().filter(|channel| channel.kind == ChannelKind::Desk)`); on a room the roster (through
`participant_access`) is the only participation source. Asserted through the ingest path (see F4).

### F2 (medium) — every settings edit moves the revision (amends D1.4/D1.7)

`write_channel_settings_on`'s `UPDATE channels` itself sets `settings_revision = settings_revision + 1`, so an
edit moves the revision whether or not a grant sync follows (a desk edit moves it twice; only "moved" matters).
This keeps `Channel::settings_revision`'s documented contract ("moved on by every settings edit") for rooms, whose
desk sync is now skipped. Check: `room_membership_competing_settings_edit_supersedes_inbound`.

### F3 (medium) — retirement outside the gate: accepted inherited window, tightened notice (amends D1.6/D1.7)

Retirement (`retire_member_on`, agent delete, account delete) already holds the company lock and the principal
`FOR UPDATE` when the demotion trigger reaches the roster. Taking channel gates there would put a gate after the
principal lock, the reverse of ingress, whose thread-principal inserts take `KEY SHARE` on principals after its
shared gate: a deadlock. So r2 does not gate retirement; it records the window, which is inherited from desks
(department grants are removed by the same trigger the same way):

- The trigger bumps the room's revision. An inbound commit whose revision check runs after the retirement commits
  is refused `Superseded`, re-routed, and refused as unauthorized.
- One whose check ran earlier blocks on the principal row (its thread-principal FK `KEY SHARE` conflicts with the
  retirement's `FOR UPDATE`) and commits after it. That is a message accepted under the old authority, as 01B.4
  allows; with F1 the now-external principal cannot post again, and p05 (05B.3) rechecks outbound recipients
  against the live roster.
- D1.7's claim is corrected to: "use-case roster writers commit before or after an in-flight admission; retirement
  may commit between an admission's revision check and its commit, in which case the admission commits under the
  old authority."
- 09R-C001 r2 (tightened): p03's turn admission and publication must recheck the live roster row inside their own
  transaction (lock the `room_members` row `FOR KEY SHARE`, or fail), not rely on the gate/revision alone, because
  retirement deletes roster rows outside the gate.
- Checks: `room_membership_competing_retirement_vs_inbound` (both orders: refused, or committed before; in both,
  no roster/grant remains and the next message is refused) and `room_membership_competing_add_vs_demotion` (the add
  either commits first and is then deleted by the demotion, or sees the external principal and is refused; never a
  surviving roster row for an external principal).

### F4 (medium) — verification plan (amends "D1 verification plan")

1. **Read surfaces.** Inspection claim, recorded: every product read surface funnels through
   `require_readable_inbox` → `readable_channel` → `Channel::viewer_access` (7 use-case callers, listed in
   Investigation). Surfaces that do not: `inspectable_runs` (direct `viewer_access`), `require_note_target`,
   notifications (`notification_principal_can_view`), followed-reviewer eligibility
   (`workflow_follow_reviewer_eligible`), workflow association authorize (`association.rs`), goal rollup visibility
   (`VISIBLE`, see F6). Tests: `room_authorization_reads_*` drives the funnel through `ThreadUseCases`
   (`list_inbox_threads` and `readable_thread`) for member, non-member manager, owner, foreign tenant, plus a
   direct `inspectable_runs`/`viewer_access` case.
2. **Rust/SQL equivalence matrix** (`room_authorization_equivalence_matrix`, database-backed, per
   `src/adapters/persistence/AGENTS.md`): provenance {room_membership, department_membership,
   configured_allowlist} × account {verified, unverified} × membership {owner, admin, member, removed} × kind
   {desk, room} where the schema admits the combination; compares `Channel::viewer_access` (loaded channel +
   `access_context_for_user`) with `notification_principal_can_view`, `workflow_follow_reviewer_eligible` (a run
   on the channel) and the `association.rs` view query, asserting all four agree on every row.
3. **Deferred consistency trigger:** `room_grants_direct_delete_refused_at_commit` asserts the error is returned by
   `COMMIT` (and a second case by `SET CONSTRAINTS room_member_grants_consistent IMMEDIATE`), and that the grant is
   still present afterwards.
4. **Participation through ingest:** `room_authorization_ingest_*` uses `ThreadUseCases` canonical ingest (the
   path the product compose and SMTP use) for: member accepted; non-member refused; owner accepted; a removed member
   who is a party of an existing room thread refused (F1); an observed identity carrying a member's principal
   refused; the desk fallback still admitting a party (regression).
5. **Races:** F2 and F3 cases added to `room_membership_competing_`.
6. **Desk regression set** names `access_mode_scale` explicitly (mutation counts/timing with the new per-row grant
   guard), plus `access_mode_`, `department_desks`, `department_schema_grant`.

### F5 (low) — audit label shape (amends D1.8)

`channel_label jsonb` built with the existing `department_audit_label(name)` (prefix ≤128 chars + truncated flag),
not free text. The person-write guard requires `NEW.channel_label = department_audit_label(room.name)` of a live
room of `department_id`. Write order: `room_created`/`room_member_*`/`room_updated` are written after the row
change (so `room_updated` snapshots the new name); `room_deleted` is written before the `DELETE`, while the room
row still exists. History renders the prefix with "…" when truncated.

### F6 (low) — consumers selecting channels by owning unit (amends "Contract impact")

| Consumer | Disposition |
| --- | --- |
| Goal rollup `VISIBLE` (`department/goal_rollup.rs:41-47`) | restricted to `desk.kind = 'desk'`: a room roster does not confer the goal rollup (it summarizes the goal's runs on other desks). 04C may revisit with its `room_goal_` checks. Check: `room_goal_visibility_not_from_room_roster` |
| `desk_owners`, `desks` (`department.rs:1023,1083`) | unchanged: rooms are listed with their owning unit (p05 splits Rooms in the UI) |
| Unit delete (`channels_department_fk` RESTRICT) | unchanged: a unit that owns a room cannot be deleted until the room is (conservative) — `room_retirement_unit_delete_refused` |
| Archive `supersede_routing_on` (`archive.rs:96`) | unchanged and intended: it gates and bumps every channel of the unit, rooms included |
| `prelock_ownership_on` | room creation uses it for company/unit locks and archived refusal, but locks the initial roster principals instead of the desk audience (D1.7) |
| `department_principal_demoted`, `archive` cancel | D1.6 / unchanged |

### Optional suggestions

- **S1 adopted:** index `room_members (company_id, root_membership_id)`; the demotion trigger deletes roster rows
  ordered by `channel_id`.
- **S2 adopted:** `room_members.member_kind text NOT NULL CHECK (member_kind IN ('person','agent'))`, set by the
  guard from the principal (a supplied different value is refused), with
  `UNIQUE (company_id, channel_id, principal_id, member_kind)` for p03's composite FK; the agent bound counts it.
- **S3 decided:** room participation needs a team membership in the *sender context*. In-product posts resolve the
  author through their email identity (`access_context_for_identity`); an unverified account's identity is
  expected to resolve without membership and so cannot post until verified, while it can still read (principal-
  bound view). `room_authorization_ingest_unverified_member_*` pins whatever the identity status actually is and
  the decision above is rechecked against it during implementation; p02 (authenticated origins) may move product
  posts to the session-derived context.
