# 09R-P01 — Room ownership, membership and access

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Current state (2026-11-25): **p01 accepted in phase** at digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e` (base `a2884c8d`, uncommitted working tree; B PASS `09R-P01-B1-R2-N1`). Not committed, not integrated.

## Request and identity

- **Original request** (user, 2026-11-25): "use /implement-opus-reviewed-2_4 and start @plan/09-rooms/". Answers
  the same day: root authors at its current effort ("No, but root authors anyway"); scope "p01 then continue in
  order".
- **Requirements:** `plan/09-rooms/01-room-membership-and-access.md`; `plan/09-rooms/README.md` (design 1–9,
  delivery boundary, focused-check protocol); later phase docs 02–06 only as consumers of p01's contracts.
- **Phase:** p01, ID prefix `09R-P01`. Workflow implement-opus-reviewed-2_4. Installed skill:
  `/Users/mac02/orca/workspaces/openbot/plan08_ph1/.claude/skills/implement-opus-reviewed-2_4`.
- **Record root:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/phases/p01/docs`.
- **Root/A:** this Claude Code session, Opus 5.5. Effort was not confirmed as `xhigh`; the user authorized root
  authorship at its current effort (recorded deviation from the workflow's A setting).
- **B:** fresh Fable / `medium` reviewer (`general-purpose`, no fork). Agent ID in HANDOFF.
- **Worktree:** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`.
- **Phase starting commit:** `a2884c8d` (Plan08 p04 `5e363a06` + Agent Builder doc). No pre-existing uncommitted
  changes.
- **Snapshot exclusions (fixed for this phase):** `plan/09-rooms/phases/p01/docs`, `plan/09-rooms/COORDINATION.md`,
  `.trail/learnings`. Starting digest (only the first exclusion existed then):
  `ddad395efbd15dac08aa5ee32f51734bf09803aef19114f2d162386f98bad7f5`.
- **Resources:** scratch databases `openbot_p09p01_mac02` (SQLx/dev) and `openbot_p09p01_mac02_test` (tests),
  UTF-8, on localhost:5432 as `mac02`. Commands set `DATABASE_URL`/`TEST_DATABASE_URL` explicitly;
  `ALLOW_MISSING_DATABASE_URL` is never used.

## Coordination

- Authority `/Users/mac02/orca/workspaces/openbot/plan08_ph1/plan/09-rooms/COORDINATION.md`, writer this session,
  established at r1 (2026-11-25). Plan-wide instruction r1 (sequential phases, user-authorized order). No notices.
- Pending publication (gate D1 dependency): **09R-C001** to p03 — see "Deferred to later phases" below.

## Batches

One batch, **B1 = 01A + 01B**. The schema, grant materialization and policy are one contract and are reviewed
together. Gate 09R-P01-D1 covers the schema, ownership, authorization, lock order and audit decisions.

## Investigation (2026-11-25)

Current locations (line anchors at `a2884c8d`):

- `channels` table `migrations/20260817000000_init_schema.sql:915`; one Rust insert site
  `insert_channel_row_on` (`src/adapters/persistence/channel.rs:294`), used by `create` and workflow
  provisioning (department/native/autonomous desks).
- `channel_principal_grants` `:899`, PK includes provenance; provenances enumerated by
  `GrantProvenance` (`src/domain/entities/participant.rs:261`) and `channel_principal_grants_provenance_check`.
- Policy owner: `Channel::participant_access` / `viewer_access` / `has_capability`
  (`src/domain/entities/channel.rs:148-194`). Unverified-email accounts keep only `department_membership` grants.
  The same rule is repeated in SQL: `notification_principal_can_view` (`:997`), `workflow_follow_reviewer_eligible`
  (`:17297`), `association.rs:132` (workflow history/association authorize).
- Every product read surface (mailbox, thread pages, SSE thread/column streams, attachments, message audit,
  diagnostics, notes, simulation, JSON inbox) goes through `require_readable_inbox` → `readable_channel` →
  `Channel::viewer_access` (`src/application/use_cases/thread/reads.rs:62`, `use_cases/channel.rs:138`).
  `inspectable_runs` (`thread_activity.rs:36`) and `require_note_target` call `viewer_access` directly.
  Notifications recheck through `notification_target_can_view` → `notification_principal_can_view`, fired by the
  `notification_channel_grant_recheck` trigger on every grant change.
- Ingress: `participant_access` over `access_context_for_identity`; an *observed* (unverified) email identity
  yields `PrincipalAccessContext::external(principal)`, i.e. membership `None` but the principal's grants still
  count (`participant.rs:644-682`). Internal relays give an agent principal `Member`.
- Derived desk grants: `department_desks.rs` (`sync_department_grants_on`, `rederive_on`); every channel of a
  department is resynced, and `insert_channel_row_on`/`channel_edit` call `sync_desk_grants_on`.
- Settings protocol: channel gate (`channel_gate.rs`) — settings writers take it exclusively before the channel
  row and bump `settings_revision`; inbound commit takes it shared and refuses a moved revision as `Superseded`.
- Management: `management::begin` (actor account `FOR SHARE`) → `authorize_target_on` /
  `administration::management_role_on` (owner/admin/lead/deciding sponsor of the unit or an ancestor) →
  `prelock_ownership_on` (company row `FOR NO KEY UPDATE`, unit `FOR SHARE` + archived refusal, audience principals
  `FOR KEY SHARE` sorted) → gate → channel row `FOR UPDATE`. `channel_edit::update_channel_on` follows this order.
- Administration audit: `department_administration_events` (`:17693`) written by `department/audit.rs::record_on`,
  read by `administration_history` (`department.rs:1037`) and rendered by `DepartmentAdministrationAction`.
- Retirement: removing a teammate / deleting an agent / deleting an account demotes the principal to `external`;
  `department_principal_demoted` (`:16393`) deletes its department rows and `department_membership` grants and
  bumps the desks' revisions. Root membership incarnation = `department_members.id` of the root row; rejoin keeps
  the principal and creates a new incarnation.
- Teardown: channels → `departments` FK is `ON DELETE RESTRICT`; grants/addresses cascade from channels;
  everything cascades from `companies`. Channel delete (`channel.rs:492`) refuses retained threads, bindings,
  schedules and runs.

## Gate 09R-P01-D1 r1 (B1 decisions, for independent review)

### D1.1 Channel kind (01A.1)

- `channels.kind text NOT NULL DEFAULT 'desk' CHECK (kind IN ('desk','room'))`; domain `ChannelKind { Desk, Room }`
  with `as_str`/`FromStr`, a `kind` field on `Channel`, loaded in `CHANNEL_SELECT`. The default keeps every
  existing desk insert (provisioning, tests) a desk; only the room command writes `room`.
- `CHECK (kind = 'desk' OR (access_mode = 'members' AND NOT add_3rd_party))` (`channels_room_access`).
- Trigger `guard_channel_kind` BEFORE UPDATE: `kind` is immutable for every channel (`channels_kind_fixed`); for a
  room `department_id` is immutable (`channels_room_owner_fixed`).
- Addresses stay in the company namespace with `target_kind 'desk'` (the registry points to the channel; README
  design 1). No new thread-target column or message store.

### D1.2 Roster table and guards (01A.2)

```
room_members (company_id, channel_id, principal_id,
              root_membership_id uuid NULL,     -- person only: the root membership incarnation
              created_by jsonb NOT NULL CHECK (valid_creation_provenance(created_by)),
              created_at timestamptz NOT NULL DEFAULT clock_timestamp(),
  PRIMARY KEY (company_id, channel_id, principal_id),
  FK (company_id, channel_id)          -> channels(company_id, id)            ON DELETE CASCADE,
  FK (company_id, principal_id)        -> principals(company_id, id)          ON DELETE CASCADE,
  FK (company_id, root_membership_id)  -> department_members(company_id, id)  ON DELETE CASCADE)
index (company_id, principal_id)
```

`guard_room_member` BEFORE INSERT OR UPDATE:
- UPDATE is refused (`room_members_immutable`): membership is insert/delete only.
- Locks the channel row `FOR UPDATE` (serializes roster writers on one room, including bypassing writers) and
  requires `kind = 'room'` (`room_members_room`).
- Locks the principal `FOR KEY SHARE` (waits for an in-flight demotion, as `guard_department_principal_kind`).
  Person: `membership_of(user, company)` must return a row; `root_membership_id` is set to its id, and a supplied
  different value is refused. Agent: `root_membership_id` must be NULL. External/system: refused
  (`room_members_principal`).
- Counts after the lock: at most `MAX_ROOM_MEMBERS = 64` rows and at most
  `MAX_MESSAGE_BINDINGS_PER_CHANNEL = 8` agents (`room_members_limit`). The Rust constants are the source; SQL
  literals are pinned by a test that fills a room to each bound.

The root-membership FK makes the liveness structural: removing or re-incarnating a person's root membership
deletes their room rows (and, through D1.3, their grants). Rejoin creates a new incarnation with no room rows, so
nothing revives. Agents leave through D1.6.

### D1.3 Roster-derived grants (01A.3)

- New provenance `room_membership` (`GrantProvenance::RoomMembership`, added to `ALL` and to the CHECK).
- `room_member_grants` AFTER INSERT/DELETE on `room_members`: insert `view` + `participate` rows with provenance
  `room_membership` / delete that principal's `room_membership` rows on the room, and bump
  `channels.settings_revision` (skipped when the channel is already gone in a cascade). Materialization is in the
  database so every writer, including demotion and cascades, keeps grants equal to the roster; the existing
  `notification_channel_grant_recheck` trigger then withdraws notices on removal.
- `guard_channel_grant_kind` BEFORE INSERT OR UPDATE on `channel_principal_grants`:
  - on a room, only `room_membership` is accepted (`channel_grants_room_provenance`), and it requires the roster row;
  - `room_membership` on a desk is refused;
  - UPDATE of a `room_membership` row (or to one) is refused.
- `room_member_grants_consistent` DEFERRABLE INITIALLY DEFERRED constraint trigger AFTER DELETE on grants with
  `OLD.provenance = 'room_membership'`: at commit, if the roster row still exists while either capability row is
  missing, raise (`room_member_grants_consistent`). Cascades that remove the roster too pass.
- Never inferred from email allowlists: the room command takes principal ids only; allowlist grants on rooms are
  refused by the guard (D1.5).

### D1.4 Desk-only department sync (01A.4)

`sync_department_grants_on` and `rederive_on` select `kind = 'desk'` only, so department members, role holders and
adjacent leads never receive grants on a room; `insert_channel_row_on` skips the desk sync and the desk audience
prelock for a room and instead prelocks the initial roster principals (D1.7).

### D1.5 Kind-aware policy (01B.1)

In `Channel` (the single policy owner every read surface reaches):
- `has_capability`: grants whose provenance is principal-bound (`GrantProvenance::is_principal_bound()` =
  `DepartmentMembership | RoomMembership`) count for an account whose email is unverified; other provenances stay
  withheld. Room membership is chosen by principal id by a manager, like department membership, so it is not an
  email claim. The SQL copies (`notification_principal_can_view`, `workflow_follow_reviewer_eligible`,
  `association.rs`) use `provenance IN ('department_membership','room_membership')`.
- `participant_access` on a room: `authorized = is_owner || (listed && membership.is_team())`, `trusted =
  authorized`. This closes a room-specific hole: an observed (unverified) email identity mapped to a member's
  principal arrives with membership `None` but the member's grants, which a desk allowlist accepts by design.
  Agents arriving internally carry `Member`. Desk behavior is unchanged.
- `viewer_access` is unchanged in shape (team membership, owner exemption, view grant); rooms never take the
  `Public` branch because of D1.1's CHECK.
- A unit manager reads configuration through the existing management reads (`get_company_channel`,
  `list_managed_channels`) and messages only through `viewer_access`; management confers nothing there.

### D1.6 Retirement (01B.3)

- `department_principal_demoted` additionally deletes the principal's `room_members` rows (agents; persons are
  already removed by the root-membership cascade). Grants and revisions follow D1.3; no system audit row (as
  department membership removal records none).
- Rejoin creates a new root incarnation; nothing revives (D1.2).
- Deferred to p03 (no room bindings, turns or discussions exist yet): disabling an agent's room binding,
  cancelling its queued/active turns, stopping discussions initiated under a removed human's membership, and the
  turn-admission race. Published as notice **09R-C001** (target p03): p03 must drive these from the same roster
  deletion (both the use case and the demotion/cascade paths) and extend `room_membership_competing_` with turn
  admission.

### D1.7 Management commands and lock order (01B.2, 01B.4)

Ports: `ChannelPersistence` gains `create_room`, `add_room_member`, `remove_room_member`, `room_members`;
`ChannelUseCases` gains the same with input validation. No HTTP routes in p01 (p05 owns them).

- **Create** (`RoomCreate { name, description, slug, alias_slugs, enabled, department_id (required), members }`,
  members ≤ 64 distinct principal ids): `management::begin` (actor account `FOR SHARE`) → `authorize_target_on(
  Unit(owner))` → `insert_channel_row_on` with kind room: company row `FOR NO KEY UPDATE`, unit `FOR SHARE` and
  archived refusal, roster principals `FOR KEY SHARE` sorted → insert channel row (members access, no third
  parties) → addresses → email binding → gate `ChangeSettings` on the new channel → roster inserts (guard D1.2,
  grants D1.3) → audit → commit. A creator is a member only if listed.
- **Add / remove member:** `begin` → `authorize_target_on(Unit(room.department_id))` (room's owner read under
  the company lock; a desk id is reported as not found) → unit `FOR SHARE` + archived refusal → principal
  `FOR KEY SHARE` → gate `ChangeSettings` → channel row `FOR UPDATE` → insert/delete roster → audit → commit.
  Adding an existing member or removing a non-member is a bad request / not found, no audit row.
- **Settings and delete** stay on the generic `update_channel` / `delete_channel` paths (01B.2 "ordinary
  channel use cases"). For a room, `update_channel` refuses participant emails (`@public` or allowlist),
  `add_3rd_party = true` and an owner change with `BadRequest` before persistence; the DB (D1.1, D1.3) backs this
  for bypassing callers. Delete keeps the conservative retained-history refusal; roster and grants cascade.
- Only people administer (`WorkflowActor::authenticated`); management uses 06's `manages_unit`
  (`management_role_on`), which already includes 08's deciding sponsor.
- Order matches `channel_edit::update_channel_on`: account → company authority → company/unit → principals
  (sorted) → gate → channel row. Demotion holds the principal `FOR UPDATE` and then reaches the channel row through
  the cascade; a roster writer holding the same principal `FOR KEY SHARE` blocks it first, and a writer for a
  different principal never waits on the demoted one, so no cycle. No model/provider work runs in these
  transactions. Ingress keeps its gate/revision protocol: a roster change commits before an in-flight admission
  (which is then refused as `Superseded` and retried) or after it.

### D1.8 Audit (01B.2)

`department_administration_events` gains `channel_id uuid` and `channel_label text` (≤255, the room name then;
no FK so history survives deletion) and transitions `room_created`, `room_updated`, `room_deleted`,
`room_member_added`, `room_member_removed`. Shape: `room_*` require `channel_id`/`channel_label`, member events
require the subject principal; all other transitions require them NULL. The person-write guard additionally
requires a live room of `department_id` with that name when `channel_id` is set. `department_id` is the room's
owning unit, so the unit's administration history shows room events; `DepartmentAdministrationAction` and its
page labels gain the variants. Room create/roster/settings/delete write one row each (create: `room_created` plus
one `room_member_added` per initial member), with the operation id shared per transaction.

### D1.9 History visibility (01B.5)

No new read rule: membership grants `view`, so a new member reads retained room history subject to the existing
per-message content-level checks; removal deletes the grants (live revocation). Already delivered content is not
recalled.

### Deferred to later phases

- p03 (notice 09R-C001): binding disable, turn/discussion cancellation on roster removal, the turn-admission race.
- p04: archived-unit refusal for *messages* and agent work (roster/settings edits are already refused by the
  archived check here).
- p05: room routes/UI, `channel.call` refusing room destinations, address directory labels. Until then existing
  channel lists include rooms with their `kind`.

### Contract impact

| Changed contract/value | Producers, consumers, wrappers, equivalent surfaces | Disposition | Focused checks |
| --- | --- | --- | --- |
| `channels.kind`, `Channel.kind` | `CHANNEL_SELECT`, `insert_channel_row_on`, ~60 `Channel { .. }` literals (tests, previews, samples) | literals get `kind: Desk`; only room create writes `room` | compile; `room_schema_` |
| `GrantProvenance::RoomMembership`, CHECK | `ALL`, `FromStr`, `has_capability`, SQL readers (3), `department_schema_grant_provenance_check_accepts_every_variant` | principal-bound rule in all 4 readers | `room_authorization_`, `department_schema_grant` |
| grant guard + consistency trigger | every grant writer: allowlist (`channel.rs`), desk sync, outsider adoption (`account_identity.rs`), test helpers | desks unaffected; allowlist on rooms refused | `room_grants_`, existing `access_mode_`/`desk` grant tests |
| department sync desk-only | `sync_department_grants_on`, `rederive_on`, `prelock_ownership_on` | rooms skipped | `room_grants_` department edits |
| `department_principal_demoted` | removal, agent delete, account delete | also deletes roster rows | `room_retirement_` |
| audit table/actions | `record_on`, `administration_history`, `DepartmentAdministrationAction` + page | new variants rendered | `room_audit` within `room_management_`; existing `department_` history tests |
| catalog-pinned trigger lists | `capture_catalog`-style tests listing triggers on touched tables | update if they pin `channels`/grant triggers | `schema`, `legacy_runtime_schema` |

### D1 verification plan (acceptance mapping)

| Criterion | Production path and case | Decisive assertion | Planned check |
| --- | --- | --- | --- |
| 01A.1 kind fixed, room access | raw SQL insert/update on `channels` | room with public/add_3rd_party refused by named CHECK; kind and room owner updates refused by name | `room_schema_kind_*` |
| 01A.2 roster guards | raw inserts into `room_members` | desk channel, external, system, person without root membership, foreign tenant, 65th member, 9th agent, UPDATE each refused by name; person row pins the root incarnation | `room_schema_member_*`, `room_schema_limits_*` |
| 01A.3 grants = roster | raw roster insert/delete; bypass grant writes | exactly {view, participate}×`room_membership` per member; delete removes both and bumps revision; other provenance on room, room grant on desk, orphan room grant, direct grant delete with roster present each refused | `room_grants_*` |
| 01A.4 desk-only sync | `DepartmentPersistence::add_member`, lead assign on owning unit and parent | room grants unchanged; desk grants still derived | `room_grants_department_edits_*` + existing desk matrix |
| 01B.1 policy | domain `participant_access`/`viewer_access`; use cases `get_readable_channel`/`list_readable_channels`/thread reads; SQL `notification_principal_can_view`, association authorize | member reads/participates; non-member manager configures but reads nothing; owner exempt; foreign tenant none; unverified account keeps room grant; observed identity with member principal refused participation; agent member with grant | `room_authorization_*` |
| 01B.2 management | `ChannelUseCases::create_room`/`add_room_member`/`remove_room_member`/`update_channel` | sibling-unit manager, plain member refused; owner/admin/unit lead allowed; generic update refuses allowlist/public/3rd party/owner move on a room; audit rows written with role | `room_management_*` |
| 01B.3/01B.4 races | two real connections | add vs remove; two adds at the 64 bound (exactly one wins); roster removal vs inbound commit (old revision refused `Superseded` or committed first); removal vs notification (notice withdrawn) | `room_membership_competing_*` |
| 01B.3/01B.5 retirement | company member removal, agent deletion, rejoin, room delete, unit delete, company delete | roster+grants gone; rejoin has no membership/notices; room delete refused with history, cascades roster otherwise; unit delete refused while room exists; company teardown leaves no rows | `room_retirement_*` |

Focused gate commands (each family listed first with `-- --list`, nonzero asserted):
`cargo test --locked --offline --lib <filter>` with `TEST_DATABASE_URL=postgres://mac02@localhost:5432/openbot_p09p01_mac02_test`
for `room_`, then affected families `access_mode_`, `department_`, `desk`, `channel`, `notification`,
`thread`, `schema`, `legacy_runtime_schema`, `channel_call_`, `association`; SQLx prepare check on a fresh
`openbot_p09p01_mac02`; `cargo fmt --check`; clippy as in Plan08.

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

## B1 implementation (2026-11-25)

### What changed

- **Schema** (`migrations/20260817000000_init_schema.sql`): `channels.kind` + `channels_kind_check` +
  `channels_room_access`; `guard_channel_kind`; `room_members` (with `member_kind`, root-incarnation FK, indexes)
  and `guard_room_member` / `room_member_grants`; `guard_channel_grant_kind` and the deferred
  `room_member_grants_consistent`; `room_membership` in the provenance CHECK; principal-bound provenance in
  `notification_principal_can_view`; `department_principal_demoted` deletes roster rows in room order; audit
  table `channel_id`/`channel_label`, five room transitions, shape and source guard.
- **Consolidation (deviation from r2 F4.2, recorded for B):** `workflow_follow_reviewer_eligible` now calls
  `notification_principal_can_view` for its channel branch instead of repeating the grant rule, so the SQL read
  rule has one definition there; the matrix compares Rust, that function and the `association.rs` query (which
  keeps its own `FOR SHARE` locks).
- **Domain:** `ChannelKind`, `Channel.kind`, `Channel::is_room`, `MAX_ROOM_MEMBERS`, `RoomMember`;
  `GrantProvenance::RoomMembership` + `is_principal_bound`; room branch of `participant_access`;
  `DepartmentAdministrationAction` room variants and `DepartmentAdministrationEntry.room`.
- **Persistence:** `room.rs` (create, roster change, roster read, room audit helpers); `CHANNEL_SELECT` loads
  `kind`; `write_channel_settings_on` moves a room's revision (F2, narrowed — see below); `department_desks` desk-only sync and
  `prelock_room_owner_on`; channel delete and edit write room audit rows; `association.rs` principal-bound rule;
  goal rollup `VISIBLE` desks only (F6).
- **Use cases/ports:** `ChannelPersistence::{create_room, change_room_roster, room_members}` (`RoomCreate`,
  `RoomRosterChange`); `ChannelUseCases::{create_room, change_room_roster, room_members}`;
  `update_channel` refuses allowlist/public/third parties/owner move on a room (`check_room_settings`).
- **Ingest:** thread-party fallback desk-only (F1).
- **Pages:** administration history shows the room name.
- **Fixtures:** `kind: Default::default()` on 47 `Channel` literals, `room: None` on 2 history entries; the five
  `ChannelPersistence` test doubles implement the three new methods (refusing room writes).

### F2 as built (narrowed after the regression run)

Gate r2 F2 put an unconditional bump in `write_channel_settings_on` and accepted that a desk edit then moves twice.
The affected-family run (`logs/b1-dev-affected-run1.txt`) showed three existing tests pin *one step per edit*:
`access_mode_ownership_blocks_deletion_until_reassigned`, `a_commit_queued_behind_a_settings_edit_is_refused_with_nothing_stored`,
`a_settings_edit_queued_behind_a_commit_applies_after_it`. Those assertions were kept; the bump is now
`+ CASE WHEN kind = 'room' THEN 1 ELSE 0 END`: a desk's revision moves once through `sync_desk_grants_on` (which
every desk edit runs), a room's once through its write. `room_management_generic_edits_cannot_open_a_room` now
asserts exactly `before + 1` for a room edit.

### S3 as built

The fixture member's account email is unverified, yet their account identity row is `verified`, so they post in a
room (and read through the principal-bound grant). What a room refuses is an *observed* identity mapped to a
member's principal. `room_authorization_ingest_observed_identity_refused_unverified_account_posts` pins both.

### Test inventory changes

- Renamed `access_mode_unverified_account_can_use_only_its_department_grants` →
  `access_mode_unverified_account_can_use_only_its_principal_bound_grants` (same assertion, now over
  `is_principal_bound`).
- `department_schema_grant_provenance_check_accepts_every_variant`: iterates every provenance except
  `room_membership` on its desk (a room grant on a desk is refused by design, asserted in
  `room_grants_refuse_other_provenances_and_orphans`).
- No test removed.

### Verification mapping (actual)

| Criterion | Test | Decisive assertion |
| --- | --- | --- |
| 01A.1 | `room_schema_kind_is_fixed_and_rooms_admit_members_only` | named refusals `channels_room_access` ×2, `channels_kind_check`, `channels_kind_fixed` ×2, `channels_room_owner_fixed`; a desk still moves |
| 01A.2 | `room_schema_member_guards_refuse_desks_outsiders_and_rewrites`, `room_schema_member_pins_the_root_membership_incarnation`, `room_schema_limits_bound_members_and_agents` | `room_members_room`, `room_members_principal` (external, system, foreign, forged kind), `room_members_immutable`; stored kind/incarnation; bare retirement empties roster+grants and refuses re-add; 9th agent and 65th member `room_members_limit`, use-case wording |
| 01A.3 | `room_grants_follow_the_roster_exactly`, `room_grants_refuse_other_provenances_and_orphans`, `room_grants_direct_delete_refused_at_commit` | exact grant set and revision moves; every other provenance on a room, room grant on a desk, orphan, relabel refused; generic edit with allowlist leaves grants unchanged; refusal at `COMMIT` and at `SET CONSTRAINTS … IMMEDIATE` |
| 01A.4 | `room_grants_department_edits_leave_rooms_alone` | unit member + parent lead reach the unit desk, not the room |
| 01B.1 | `room_authorization_policy_admits_members_from_team_contexts_only` (domain), `room_authorization_reads_members_managers_owner_and_strangers`, `room_authorization_equivalence_matrix`, `room_authorization_ingest_admits_the_roster_only`, `room_authorization_ingest_observed_identity_refused_unverified_account_posts` | member/owner read, admin manager configures but does not read, foreign none; agent member via own grant; Rust = SQL function = association for 12 cases (the matrix found and fixed the `association.rs` drift); ingest: member/owner accepted, non-member refused, removed party refused on a room while a desk party is admitted; observed identity refused |
| 01B.2 | `room_management_requires_managing_the_owning_unit`, `room_management_generic_edits_cannot_open_a_room`, `room_management_audits_every_change` | owner/admin/unit lead allowed, member and sibling lead refused; roster command on a desk not found; generic edit refusals and revision move; six audit rows with acting role, truncated label, history entry |
| 01B.3/4 | `room_membership_competing_*` (6) | add‖remove agree; one of two adds at the bound; settings edit and roster removal supersede a queued inbound commit (`AppError::Superseded`), retry refused for the removed member; retirement without the gate supersedes the queued commit and leaves no roster/grant; add‖agent deletion leaves no row |
| 01B.3/5 | `room_retirement_removal_revokes_grants_and_notices`, `room_retirement_leaving_and_rejoining_revives_nothing`, `room_retirement_room_unit_and_company_deletion` | notice withdrawn; leaving removes roster+grants, rejoin (same principal) has no access; agent deletion; room with a thread refused (`Conflict`), empty room deletes with cascades; unit with a room not deleted; company delete leaves no roster rows |
| F6 | `room_goal_visibility_not_from_room_roster` | `goal_visible` false for a room-only member of the goal unit |

Not exercised in p01 (deferred, 09R-C001): binding/turn/discussion cancellation and the turn-admission race.

### B1 checks (author, 2026-11-25)

Fixture: dev DB `openbot_p09p01_mac02` (dropped, recreated, migrated fresh before the SQLx check), test DB
`openbot_p09p01_mac02_test` (per-test own databases); local Postgres, user `mac02`, no password. Toolchain stable for
tests, `1.95.0` for clippy. All logs under `logs/`.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| Room family (dev iterations) | `cargo test --locked --offline --lib -- tests::rooms:: channel::tests::room_` | runs 1–4 failed (fixture defects, see "S3 as built" and the learning), run 5 27 passed | `b1-dev-room-run1..5.txt` |
| Affected families | `cargo test --locked --offline --lib -- access_mode department desk channel notification thread schema association follow goal_ unit_archive delegated root_ company_invite team pages:: participant identity relay` | 1881 passed, 4 failed, 12 ignored | `b1-dev-affected-run1.txt` |
| — disposition | three revision-step failures (`access_mode_ownership_blocks_deletion_until_reassigned`, `a_commit_queued_behind_a_settings_edit_is_refused_with_nothing_stored`, `a_settings_edit_queued_behind_a_commit_applies_after_it`) | **REGRESSION**, fixed by narrowing F2 (see "F2 as built") | |
| — disposition | `doop_agent_current_preparation_reaches_ready_before_model_io` (`left: 9, right: 7`) | **UNRELATED, pre-existing**: the test pins prepared `version` 7, `PREPARED_AGENT_VERSION` is 9 at base `a2884c8d` (`src/application/workflow/agent.rs:29`, unchanged); neither file in this diff; recorded failing in plan 08 p02 (then 8 vs 7) | |
| Fix rerun | the four failures + room family | 30 passed, doop still fails as above | `b1-dev-fix1-run1.txt` |
| Format | `cargo fmt --all --check` | run 1 failed (layout only), applied `cargo fmt`; final pass | `b1-fmt-run1..4.txt` |
| Clippy | `cargo +1.95.0 clippy --offline --locked --all-targets -- -D warnings -A clippy::redundant_field_names -A clippy::nonminimal_bool` | run 1: 2 lints in `room_tests.rs` (fixed); run 2 pass | `b1-clippy-run1..2.txt` |
| Migration + SQLx | fresh `createdb`, `sqlx migrate run`, `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets` | migrate ok, check exit 0, no `.sqlx` change | `b1-sqlx-prepare-check-run1.txt` |
| Focused final | room family + the three revision tests + `access_mode_unverified_account_can_use_only_its_principal_bound_grants` + `department_schema_grant_provenance` | 32 passed | `b1-focused-final-run1.txt` |
| Stack budget | `bash scripts/stack-budget.sh --offline -- tests::rooms:: channel::tests::room_` | 27 passed at 2 MiB | `b1-stack-budget-run1.txt` |

Not run in B1: the full database-backed suite (final gate of the whole plan), `trail build`/`trail check` (before any
commit; no commit authorized). Unproved by stand-ins: the affected run predates the F2 narrowing; the narrowing's
consumers are the three fixed tests plus the room-edit assertion, rerun on the final code.

### B1 correction for 09R-P01-B1-R1 (round 09R-P01-B1-R2)

B's review (`09R-P01-B1-R1-N1`) accepted the F2 narrowing as D1 r3, the reviewer-eligibility consolidation and S3 as
built. Dispositions:

- **`09R-P01-B1-R1-F1` (low, verification) — fixed with cases where p01 can build them, deferred otherwise:**
  - `room_authorization_equivalence_matrix` now has 5 provenance rows × 4 people = 20 cases: adds a
    `department_membership` desk (the person joins its unit through `DepartmentUseCases::add_member`, the real writer)
    and the company admin (unverified email, no grant). Expected: principal-bound grants (room roster, department
    membership) admit everyone; email-bound ones only the verified member; the owner always; the admin otherwise never.
  - `room_authorization_reads_members_managers_owner_and_strangers` now reads a posted room thread through
    `ThreadUseCases::readable_thread`: member and owner find it, the admin and a foreign viewer get `None`.
  - Reviewer eligibility's rewritten channel branch is exercised on desk runs by the existing follow tests
    (`workflow_reviewer_follow_actual_desk_ownership_writer_refreshes_derived_visibility` — department membership on
    and off; `workflow_reviewer_follow_actual_configured_grant_edit_refreshes_without_changing_context` and the
    `accounts::` tests — allowlist with and without email proof; the competing-channel-writers test). Run:
    `logs/b1-r2-follow-run1.txt`, 115 passed.
  - **NOT EXERCISED, owner p03:** reviewer eligibility and `inspectable_runs` on a *room* run, and removal racing a
    notification/turn in a room. No workflow run, turn or room notice can exist on a room before p03 (agent turns);
    09R-C001 r2 already obliges p03 to recheck the live roster row at admission/publication, with competing tests.
    p01 covers removal vs notice withdrawal sequentially (`room_retirement_removal_revokes_grants_and_notices`) and
    removal vs inbound commit as races (`room_membership_competing_*`).
- **`09R-P01-B1-R1-S1` (optional) — adopted:** the demotion trigger comment now says only the roster-row locks are
  ordered, and why nothing depends on the delete's order. Comment only; the migration checksum changed, so both
  scratch DBs were recreated (`logs/b1-r2-db-reset.txt`).

Checks (fresh DBs): room family 27 passed (`b1-r2-room-run2.txt`; run1 failed only on the stale DB checksum,
`VersionMismatch(20260817000000)`); follow families 115 passed; fmt pass; clippy pass; SQLx prepare check exit 0
(`b1-r2-fmt.txt`, `b1-r2-clippy.txt`, `b1-r2-sqlx-prepare-check.txt`).

### Root acceptance (2026-11-25)

- B: PASS `09R-P01-B1-R2-N1` at digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e`; root recomputed the
  same digest (same exclusions) and validated `logs/09R-P01-B1-R2.evidence.json`.
- Coordination revision 5: 09R-C001 r2 and 09R-C002 r1 target p03 (responses pending); p01 does not contradict them.
- Correction to the F1 disposition wording (per B): a notice row naming a room *can* be built in p01 (the
  sequential retirement test does); what cannot exist before p02/p03 is a product path that creates one, or a room
  run/turn. The NOT EXERCISED disposition stands.
- Remaining unverified for p01: the full database-backed suite (plan final gate, p06); the p03 items above.
- Known unrelated failure: `doop_agent_current_preparation_reaches_ready_before_model_io` (pre-existing).
- Status: accepted in phase; not committed (no commit authorization); not integrated.
