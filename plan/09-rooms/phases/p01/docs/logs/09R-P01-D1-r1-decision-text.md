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
