# 11A-P03 — Requests between units

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

- **Phase.** p03 of plan 11 (`plan/11-access-rules/03-requests-between-units.md`), workflow implement-opus-reviewed-2_4,
  records `plan/11-access-rules/phases/p03/docs/`.
- **Roles.** Root = A: Opus 5.5 (`claude-opus-5-5`), effort xhigh as confirmed for this session. B = Fable 5.2 at high
  effort (user instruction 2026-12-02), agent `a5d8041a0d7a0f611` continued via SendMessage.
- **Worktree.** `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, starting commit `a5c98fb3`.
  Preserved prior work (uncommitted): p01 accepted in phase at `0edf5d38…`; p02 accepted in phase at
  `ef7d0ba0f24f4cd74176cc701c2333fc4a825f37a48d52c50a472f777c78a7a8`. p03 builds on p02's artifact.
- **Prerequisites.** p01, p02 accepted (above). Proposal 1 confirmed 2026-11-22 and adopted in agent-workflow-call
  (`plan/agent-workflow-call/phases/p01/docs/logs/AWC-P01-D1-r3-decision.md`); proposals 2–8 ruled 2026-12-02.
- **Coordination.** `plan/11-access-rules/COORDINATION.md` r4 (checked 2026-12-03). Notice `11A-C001` r1 targets p03:
  **disposition (p03, 2026-12-03): request rules enter the blueprint document in this phase** (field reference,
  export, plan, apply, `blueprint_docs_fields_`). Plan 10 landed before this plan, so by its README the work is this
  plan's; leaving it out would make export/apply drop a unit's rules silently. p05 verifies.
- **Environment.** DATABASE_URL `openbot_p09p01_mac02`; tests on `TEST_DATABASE_URL` `openbot_p11p03_mac02_test`
  since the p03 migration edits (`openbot_p11p02b_mac02_test` before; a fresh one is needed after any init-migration
  edit); toolchain 1.95.0; target `scratchpad/target-b3`. Don't run
  `scripts/reset-db.sh`.

## Batches

- **03A–03D as one batch** (rule, allowance, checks, levels, pages, docs, blueprint fields): one architecture gate
  (`11A-P03-D1`: schema, the allowance function, the authorization points, the level rule, concurrency) before
  dependent edits, one batch review `11A-P03-B1`.

## Trace (at `ef7d0ba0…`)

Mapped 2026-12-03 (read, not run). Plan anchors that drifted are corrected here.

- **Agent → agent address.** `relay.rs:132-137` builds `IngressOrigin::Internal { agent_principal, .. }` from
  `authenticate_on` (`persistence/thread/relay.rs:71-93`, SQL `internal_relay_source`, init schema ~L19876), which
  needs a `workflow_message_producer_seals` row with a producer run but returns only the sender.
  `policy.rs:165-182` `internal_context()`: principal = agent, membership `Member`, level `PUBLIC`. `routing.rs:260-301`
  `addressed_inbox` → `Principal::direct_access` (`participant.rs:67`): an agent target accepts `trusted ||
  open_to_public`, so every agent sender. A refusal is indistinguishable from an unknown slug. SQL twins:
  `principal_direct_can_participate` (~L17419) via `validate_targets_on` (`relay.rs:99-120`) at commit, and the
  deferred `message_internal_relay_target_guard` (~L19953).
- **Agent → members-only desk.** `Channel::participant_access` (`channel.rs:253-271`): public, listed (a `participate`
  grant) or owner. SQL twin `relay_desk_can_participate` (~L19858). Default-category senders already hold a derived
  grant (`department_desks.rs` `ELIGIBLE`), so for relays the rule arm, and the same-unit arm for an agent staffing a
  desk outside its home, are what add access.
- **`message_internal_relays`** (~L19839): company, message, delivery, part, `source_channel_id` |
  `source_principal_id`, `sender_principal_id`. No sending run, ceiling, unit or allowance.
- **`channel.call` exists.** `application/workflow/channel_call.rs`: `ALLOWANCE_WITHOUT_REQUEST_RULES = PUBLIC`
  (L65), `DeskFacts.writable` (U2 write right), `decide_target` (missing/unwritable → `channel_call.target_unavailable`),
  `child_ceiling = caller.min(allowance).min(run_as)` (L670), `release_request` (`content > ceiling` →
  `channel_call.audience_refused`, L680). Persistence `channel_call_target.rs`: `agent_writes_on` (L473) used by
  `target_on` (start, `desk_listing_on`), `sample_capture.rs:154`; `channel_call_dispatch.rs`
  `still_authorized_on` (L323) re-checks the write right at launch/consume (AWC B.4). The call child's ceiling is
  already written from the call (`children.rs` `insert_child_on` ~L500), not copied.
- **Levels.** `knowledge.rs` `admission_levels_on` (~L132): message arm ceiling = thread audience (people; no
  readers → `PUBLIC`), content above it → `knowledge.trigger_above_ceiling`, after the message is stored. No
  internal-relay arm. Sends to internal destinations are not refused by level (`knowledge_release.rs:92-117`).
- **Rooms.** A room turn calls through the same `start_on`; its run's `channel_id` is the room, whose unit is the
  natural asking unit.
- **Management writes.** `begin_department_write` + `require_department_management_on` + `audit::record_on`
  (`department.rs`, `department/audit.rs`). `may_assign_level` refuses non-admins; `may_assign_connection_level`
  (owner unbounded, else `≤` own level) fits a unit manager.
- **Heads.** `heads_unit` (lead, or a deciding sponsor who is a person); the one-step desk grants union members, role
  holders, heads of the parent, heads of direct children (`department_desks.rs` `ELIGIBLE`, no archived filter).

## Gate 11A-P03-D1 revision 5 (delta on revision 4)

r5 (2026-12-03) records a user decision taken during batch review `11A-P03-B1-R1`; revisions 4, 3 and 2 stand except
where this section replaces them.

- **User decision (2026-12-03).** A **public** desk is callable by `channel.call` without a request rule, at level 0.
  A rule raises the level, and still opens members-only desks. Asked why a call needs a rule on a public desk, the
  user chose this over the confirmed proposal 1's "the request rule is the only way in": at level 0 a public desk
  answers anyone who mails it, so the rule protects no content there; `message.send` already works this way.
- **D1.5 call (replaces "call writable = allowance not NULL").** The call allowance is
  `COALESCE(request_allowance(company, agent principal, run_asking_unit(company, run, agent), desk unit),
  CASE WHEN desk public AND NOT department_is_archived(company, desk unit) THEN 0 END)`, one SQL fragment shared by
  `call_allowance_on` (launch, consume recheck, sample capture) and the listing. A `participate` grant still admits
  no call, and the owner's run has no exemption on a members-only desk (unchanged from r2). A room is never public
  (`channels_room_access`), so the public arm never reaches a room.
- **D1.7 levels.** Unchanged formula; without a rule a public desk's child reads at most level 0.
- **Consume.** Unchanged form: allowance NULL or below the frozen child ceiling → `channel_call.revoked`. A desk
  switched from public to members-only, with no rule, revokes a waiting call; a public desk's rule removed while its
  child reads at 0 does not.
- **Listing (replaces F6's candidates).** Public desks of non-archived units (U8 stands); askable = the same fragment.
- **Consequences (replaces "U2 ends twice").** U2 ends once: an explicit `participate` grant no longer admits a
  call. A public desk of an unrelated unit stays callable, at level 0.
- **Tests.** `channel_call_authority_` gains: public desk with no rule starts at ceiling 0; members-only desk with a
  grant and no rule, and the owner's run there, refused; public→members switch revokes; rule removal on a public desk
  at 0 does not. Mutations re-run: the call-allowance mutation now drops the request-rule arm for members-only desks.

## Gate 11A-P03-D1 revision 4 (delta on revision 3)

r4 (2026-12-03) answers B's `11A-P03-D1-R3` (F1 low, S1). Revisions 3 and 2 stand except where this replaces them.

- **R3-F1, `message.send` for every origin (replaces r3's R2-F3 scope).**
  1. The write predicate is in `send_target_on` for every origin, the agent tool and the workflow step alike.
  2. The sender is the message's author when it is an agent. For a system author (a step-origin send with no agent
     address), the predicate is: a public desk; or, for `kind='desk'`, a non-NULL `request_allowance` with a NULL
     sender and the run's asking unit (so the same-unit and rule arms apply, the principal arms do not); a room is
     refused. D1.3 accepts a NULL sender for exactly this: its principal arms are skipped. A run with no channel and no
     agent has no asking unit, so a system author reaches public desks only.
  3. `RouteCheck::Channel` rechecks the same predicate at publication (`recheck_routes_on`), so a reviewed message
     whose rule was removed while it waited for approval is refused at publication, as a route that stopped existing
     is today.
  `request_relay_` gains: a step-origin send by an agent author; a system-authored send to the run's own unit's
  members-only desk (accepted) and to another unit's (refused without a rule, accepted with one); a publication
  recheck after the rule's removal (refused).
- **R3-S1.** `request_relay_` gains a forged `asking_unit_id` insert refused by `message_internal_relay_guard` (the row
  guard is its only tenant proof, `src/adapters/persistence/AGENTS.md`). D1.8 adds `docs/rooms.md` and
  `docs/agent-authoring.md` (the send rule). The 03 document's `request_level_` line now names only the call parts.

## Gate 11A-P03-D1 revision 3 (delta on revision 2)

r3 (2026-12-03) answers B's `11A-P03-D1-R2` (F1–F3 low, S1). Revision 2 below stands except where this section
replaces it.

- **R2-F1, the deferred guard at COMMIT (D1.6 addition).** A rule removed between the relay commit's checks and its
  `COMMIT` makes `message_internal_relay_target_guard` fail at commit. That failure is mapped, next to
  `message_internal_relay_guard` (`thread/inbound.rs`), to the superseded outcome, so the relay is routed again and
  then refused by routing under the new rule. Order: checks → removal commits → relay `COMMIT` fails the guard →
  re-route → refused. Added to `request_competing_`.
- **R2-F2, the asking unit's key (replaces D1.5 "Relay row" FK).** `message_internal_relays.asking_unit_id` has **no
  foreign key**. A deleted unit leaves an id that names no unit; `request_allowance` returns NULL for a missing unit
  (D1.3), so later uses refuse — the outcome `SET NULL` aimed at, with no update of a guarded row (the row guard
  refuses every update, and unit deletion must not trip it). Department ids are never reused. Test: delete a unit that
  has relayed (succeeds; a later use of the relay refuses). `docs/inter_channel_agent_communication.md` joins D1.8 (its
  two admission rules change).
- **R2-F3, `message.send` to a channel (D1.5 addition).** The agent tool `message.send` with a channel destination
  (`workflow/message.rs` `send_target_on`, today: the channel exists) applies the same write predicate as a relay from
  that agent, with the run's asking unit: a public desk accepts; a members-only desk needs the agent's `participate`
  grant or, for `kind='desk'`, a non-NULL allowance; a room needs its roster (grant). A refusal is the tool's existing
  unavailable-destination error, naming nothing new. 03B.2 reads as covering it; the invariant "an agent reaches
  another unit's … members-only desk … only through the allowance" now holds for it. `request_relay_` gains the
  `message.send` cases (members-only desk without and with a rule; a room not on the roster).
- **R2-S1.**
  - `still_authorized_on` runs at consume only (its one caller is `consume_on`); "launch" in r2 means call start,
    which `target_on` covers.
  - `hold_principal_settings` runs before `authenticate_on` today. The commit now authenticates first (a plain read:
    `internal_relay_source` takes no row locks), right after the company `FOR KEY SHARE`, and every later check
    (`hold_principal_settings`, `validate_targets_on`) uses its asking unit.
  - A NULL or missing asking unit for an agent sender refuses outright (D1.3: missing unit → NULL), including the
    principal arms.
  - D1.2's bound: the requested level is at most the actor's own, whatever the current level (owner unbounded). A
    level-5 manager may lower a rule from 9 to 5 or below, not to 7.
  - The 03 document's `request_level_` line keeps the moved clause; a note there points to plan 12 (done with the
    Batch 03C note).

## Gate 11A-P03-D1 (revision 2)

r2 (2026-12-03) answers B's `11A-P03-D1-R1` (F1–F6, S1); r1 is kept below unchanged.

**User decision (2026-12-03, on F1).** Relayed messages are to carry their level (option c), as their own plan:
[12-relay-levels](../../../../12-relay-levels/README.md), registered in `NO_BACKWARD_COMPATIBILITY_NOTES`. The plan 11
README and 03 record it. So in p03 relays get the request rule for **who may write**, and stay level 0; every level
change in p03 is `channel.call`'s.

**D1.1 Rules table** (as r1). `unit_request_rules(company_id, asked_unit_id, asking_unit_id, max_level 0–9,
changed_by, changed_at)`, PK per pair, both units by `(company_id, id)` FK `ON DELETE CASCADE`, CHECK asked ≠ asking,
≤ 64 per asked unit (row trigger counting under the writer's locks, D1.6; the writer refuses the 65th first with
`request_rule.limit`). Setting an existing pair changes its level.

**D1.2 Writer** (S1: level bound simplified). Under `begin_department_write` (company `FOR NO KEY UPDATE`, the actor's
rows), the asked unit's own manager (`unit_management_role(actor, asked)`, else `NotFound`). Both units live and
active in the company (archived → `BadRequest unit.archived`; foreign/missing → `NotFound`). Level: the requested
level is at most the actor's own (owner unbounded); lowering or removing any rule needs management only. Audit kinds
`request_rule_set` / `request_rule_removed`, columns `request_unit_id`, `request_unit_label`, `request_level`,
required for exactly those kinds.

**D1.3 `request_allowance(company, sender, asking_unit, asked_unit) → smallint`, NULL = refused** (S1: arm 2 mirrors
`ELIGIBLE`). Asked or asking unit archived, missing or foreign → NULL. Asking = asked, or the sender is a member or
holds any role of the asked unit, or heads (`heads_unit`) its parent or a direct child → 9 — exactly the principals
`ELIGIBLE` grants the asked unit's desks (no archive filter on the heads' own units, as there). Else the highest
`max_level` of the asked unit's rules naming the asking unit or an ancestor. Else NULL.

**D1.4 The asking unit, read live** (S1). A run's: the unit of `workflow_runs.channel_id` (desk or room) now, else the
acting agent's active home now — current permission, as desk grants are; not the frozen scope row. A relay's: the
sending run's, from the producer seal (`internal_relay_source`); when that run row is gone the relay is refused as
unauthenticated. A sample's (no run): the agent's home. SQL `run_asking_unit(company, run, agent)`.

**D1.5 Where it is checked.** Person senders are unchanged until p04 04F.
- *`channel.call`.* `DeskFacts.writable` = allowance(calling agent, calling run's asking unit, desk's unit) is not
  NULL. One reader replaces `agent_writes_on` in `target_on` (start, desk listing), `sample_capture.rs` (asking unit:
  the agent's home) and `still_authorized_on`. Missing and refused stay one answer, `channel_call.target_unavailable`.
  `ALLOWANCE_WITHOUT_REQUEST_RULES` is deleted; the allowance feeds `child_ceiling`.
- *A running call (F3).* At launch and at consume, `still_authorized_on` settles the call as lost caller access (no
  further effects, no result disclosure, AWC B.4) when the current allowance is NULL **or below the child's frozen
  ceiling**. A rule lowered to a level still at or above that ceiling changes nothing.
- *Relay to an agent's address.* `internal_relay_source` also returns the sending run's asking unit;
  `AuthenticatedRelaySource` and `IngressOrigin::Internal` carry it. Routing (`addressed_inbox`) accepts an agent
  sender when the target is `open_to_public` or the allowance for the target's home is not NULL, else the
  unknown-slug refusal. The SQL rule `principal_direct_can_participate` gains an `asking_unit` parameter (NULL for
  non-agent writers: unchanged) and applies the same predicate. Every caller (F5): `hold_principal_settings`
  (`inbound_target.rs`) and `validate_targets_on` get the asking unit from `authenticate_on`'s result, passed down
  (the relay row does not exist yet); the deferred target guard and workflow admission of a message on an agent's
  direct binding (`admission_source.rs`) read it from the trigger message's relay row.
- *Relay to a members-only **desk** (F2).* Listed, or — for `kind = 'desk'` only — the allowance for the desk's unit
  is not NULL; a refusal stays `IngestRejection::Unauthorized`. Rooms keep their roster as the only way in, in routing
  (`room_participant_authorized` untouched), in `relay_desk_can_participate` (new `asking_unit` parameter, rule arm
  guarded by `kind='desk'`) and in the guard. Public desks unchanged for relays.
- *Relay row.* `message_internal_relays` gains `asking_unit_id` only (levels are plan 12's), FK
  `(company_id, asking_unit_id) → departments ON DELETE SET NULL`; an insert from an agent sender requires it (insert
  trigger, not a table CHECK). The row guard proves it equals `internal_relay_source`'s value. A NULL (unit since
  deleted) makes the guard and admission refuse a later use for an agent sender. The asking unit is the sender's, one
  per message; the allowance is computed per target, so one row serves every intent (F5).
- A request rule creates no desk grant or desk view.

**D1.6 Concurrency, per reader (F4).** No new lock.
- *Rule writers:* company `FOR NO KEY UPDATE` → the actor's `principals`/`department_members` rows `FOR UPDATE`
  (`lock_team`) → the rule row.
- *Call start and consume:* already under `prelock_channel_call_on` → company `FOR NO KEY UPDATE`
  (`action_account_hints.rs`), taken before the allowance is read in a later statement. Rule writes and calls are
  fully serialized: a call sees the rule before or after a change.
- *Relay commit:* company `FOR KEY SHARE` first (no conflict with writers), then channel gates and target rows; the
  allowance is a point read in later statements. A commit whose read precedes a removal's commit is stored, which is
  the serial order "relay, then removal" (the removal reads no relay). No lock a writer holds is taken, so no
  inversion is added.
- *Run admission from a relay:* under the company row (`authorize_person_with_locks`); `admission_source.rs` rechecks
  the direct rule live with the relay row's asking unit, so after a removal a relay to an agent's address starts no
  run. A relay already stored on a members-only desk starts its run as a stored message does today after a grant is
  revoked (the request was judged when it was made).
- `request_competing_`: removal vs call start, vs call consume (settled revoked), vs relay commit then admission, in
  both orders.

**D1.7 Levels (call only).** `child_ceiling = min(caller ceiling, allowance, run_as level)`. Content above it is
refused before the child exists with **`request.above_level`** (replacing `channel_call.audience_refused`); the error
stays `{code, message}` (AWC D2) and the message names both levels. The answer raises the caller's content level as
a child's result does. Nothing records the source unit. Relays: level 0, unchanged (plan 12).

**D1.8 Pages, docs, blueprints.** Unit page card "Requests from other units" (managers): rules, add/change form (a
unit other than this one; a level up to the actor's own), remove. Docs: `docs/custom_tools.md`,
`docs/agent-builder-context.md` (a refused request returns a reason code, never a principal or unit the caller could
not see), `docs/departments.md` (rules, defaults, levels), `docs/workflow-operations.md` (calls now need the
allowance, F6). Blueprints (`11A-C001`): unit field `requests`, a set of `{from, max_level}` with `budgets`' set
semantics; `from` resolves to a unit of the target company or one the same document creates, rule writes ordered
after unit creation; authority `Unit(asked)` and the viewer's level as the bound; apply through the D1.2 writer;
`blueprint_docs_fields_`.

**Consequences recorded (F6), from 03B.3 and confirmed proposal 1.**
- (Superseded by r5: U2 ends once, by the grant; public desks stay callable at level 0.) AWC U2 ends twice: a public desk of an unrelated unit can still be messaged but no longer called without a rule,
  and an explicit `participate` grant no longer admits a call. The user is told.
- Desk listing: candidates are askable **public** desks (U8 stands: members-only desks are never listed), selected in
  SQL by the allowance in the existing order and window of 40; the count is askable public desks beyond the window.
- An archived asked unit now gives `channel_call.target_unavailable` (03A.3: an archived unit allows nothing); the
  `unit.archived` closure is unreachable for calls, removed from the call's decision, tests updated.

**Invariants.** One rule per pair; ≤ 64 per asked unit; no self rule; only the asked unit's manager writes; no rule
raised above its writer's level (owner excepted); an agent reaches another unit's agent or members-only desk, or calls
any desk, only through the allowance; rooms only through their roster; a call's child reads ≤ min(caller, allowance,
run-as) and loses disclosure when the allowance falls below that.

**Failure modes.** Rule write: `NotFound` (not the manager), `BadRequest` (level above own, 65th, archived). Refused
request: relay to an agent's address → unknown-slug bounce; to a desk → `Unauthorized`; call →
`channel_call.target_unavailable`; never naming a unit. Above-level call → `request.above_level`.

**Affected contracts.** `request.above_level` replaces `channel_call.audience_refused` (views list
`channel_call_views.rs:304`, docs); `DeskFacts.writable` meaning; desk listing candidates and count; `unit.archived`
for calls; `AuthenticatedRelaySource`/`IngressOrigin::Internal` (asking unit); `principal_direct_can_participate` and
`relay_desk_can_participate` signatures and all their callers; `message_internal_relays.asking_unit_id` and its
guard; administration event kinds/columns; blueprint schema (`requests`).

**Verification plan.** `request_rule_` (cross-company FK, self, 65th, manager only, level above own, lowering above
own allowed, audit rows); `request_allowance_` (SQL matrix: same unit, member, a role holder who is not a head, head
one up/down, rule on asking unit and on its ancestor, sibling/cousin without rule, archived each side, highest of
several; every agent `ELIGIBLE` grants gets 9); `request_relay_` (agent → other unit's agent refused/admitted;
members-only desk the same; an agent with an allowance for a room's unit but not on its roster refused by routing and
the SQL twin; person senders unchanged; the SQL rule and Rust routing agree; a deleted asking unit refuses);
`request_level_` (call ceiling the lowest of three; above → `request.above_level`; answer raises caller content);
`request_competing_` (D1.6 list); `channel_call_authority_` (rule cases; owner's run no exemption; public desk and
explicit grant without rule refused; lowered-below-ceiling and removed rule settle revoked; lowered-but-above does
not; desk listing askable only); `blueprint_` (`requests` round trip, `from` in-document and existing, missing →
refusal, authority); unit page card. Mutations: drop the call allowance check; drop the relay rule arm's `kind='desk'`
guard.

### Revision 1 (superseded by r2, kept for the record)


Decisions that are costly to unwind after dependent code exists: schema, the allowance function, where it is checked,
the level rule, and the lock that orders rule writes against admissions.

**D1.1 Rules table.** `unit_request_rules(company_id, asked_unit_id, asking_unit_id, max_level smallint 0–9,
changed_by uuid, changed_at)`, PK `(company_id, asked_unit_id, asking_unit_id)`, FKs `(company_id, asked_unit_id)` and
`(company_id, asking_unit_id)` → `departments(company_id, id)` `ON DELETE CASCADE`, CHECK asked ≠ asking. At most 64
per asked unit: a deferred-free row trigger counts under the asked unit's row lock (D1.6), and the writer refuses the
65th first with a readable error. Setting a rule for an existing pair changes its level (one row per pair).

**D1.2 Writer.** `set_request_rule` / `remove_request_rule` in department persistence, through the department
use case. Under `begin_department_write`, then the asked unit's row `FOR NO KEY UPDATE` (D1.6), then
`unit_management_role(actor, asked)` — the asked unit's own manager, as for its spend cap (not the parent's), a
refusal is `NotFound`. Both units must be live, active units of the company (archived either side → `BadRequest
unit.archived`; foreign or missing → `NotFound`). Level: `may_assign_connection_level(actor, current, requested)` —
the owner unbounded, anyone else neither above their own level nor changing a rule already above it. Removal needs
management only. Each write records an administration event: new kinds `request_rule_set`, `request_rule_removed`,
new columns `request_unit_id`, `request_unit_label jsonb`, `request_level smallint`, required exactly for those kinds
by the shape check.

**D1.3 `request_allowance(company, sender_principal, asking_unit, asked_unit) → smallint` (NULL = refused).** STABLE
SQL, one definition used by Rust and SQL callers:
- either unit archived, missing or foreign → NULL;
- asking = asked, or the sender is a member or role holder of the asked unit, or the sender heads (`heads_unit`) the
  asked unit's parent or one of its direct children → 9 (the one-step desk rule; for an agent, membership is its
  home);
- else the highest `max_level` of the asked unit's rules whose asking unit is the asking unit or one of its
  ancestors;
- else NULL.

**D1.4 The asking unit** of a run: the unit of `workflow_runs.channel_id` (a desk or a room); for a run with no
channel, the acting agent's active home. SQL `run_asking_unit(company, run, agent)`.

**D1.5 Where it is checked (agent senders; person senders unchanged until p04 04F).**
- *`channel.call`* (03B.3). `DeskFacts.writable` becomes "the allowance of (calling agent principal, calling run's
  asking unit, desk's unit) is not NULL"; public desks are no longer exempt for calls (a call is a request). Same
  answer for missing and refused: `channel_call.target_unavailable`. The allowance feeds `child_ceiling` in place of
  `ALLOWANCE_WITHOUT_REQUEST_RULES`, which is deleted. One reader replaces `agent_writes_on` in `target_on` (start
  and `desk_listing_on`, so the model is offered only askable desks), `sample_capture.rs`, and
  `still_authorized_on` (launch/consume: a removed rule ends the call as lost caller access, AWC B.4; a lowered rule
  does not re-ceiling a launched child, whose ceiling is frozen at launch).
- *Relay to an agent's address* (03B.1). `internal_relay_source` also returns the sending run's asking unit and
  ceiling (from the producer seal's run); `AuthenticatedRelaySource` and `IngressOrigin::Internal` carry them.
  `addressed_inbox` asks a new participant-persistence read `request_allowance` for the target agent's home: an
  agent sender is accepted when the target is `open_to_public` (public ingress, unchanged) or the allowance is not
  NULL; otherwise it is the unknown-slug refusal. `principal_direct_can_participate` and the deferred target guard
  apply the same predicate, reading the asking unit from the relay row.
- *Relay to a members-only desk* (03B.2): listed, or the allowance for the desk's unit is not NULL; public desks
  unchanged. Same in `relay_desk_can_participate` and the guard.
- *Relay row.* `message_internal_relays` gains `asking_unit_id`, `sender_ceiling smallint`, `allowance smallint`
  (all NULL for a system relay; for an agent sender `asking_unit_id` and `sender_ceiling` are required). Written by
  `prove_internal_relay` with the values it authenticated.
- A request rule creates no desk grant and no desk view; the asked desk stores the request in a thread of its own.

**D1.6 Concurrency.** Rule writers lock the asked unit's `departments` row `FOR NO KEY UPDATE` after the company
row. Every admitting reader of the allowance (call start, launch/consume recheck, relay commit and target guard)
first takes the asked unit's row `FOR SHARE`, which conflicts. So an admission sees the rule before or after a change,
and a refused/admitted request matches a committed state: refused, or admitted with the old rule's level, in both
orders (`request_competing_`). Lock order everywhere: company (when held) → asked unit → rows below.

**D1.7 Levels (03C).**
- *Call:* `child_ceiling = min(caller ceiling, allowance, run_as level)`; content above it is refused before the
  child exists with **`request.above_level`** (replacing `channel_call.audience_refused`), the refusal carrying
  `content_level` and `ceiling`. A missing allowance cannot reach here (the target is refused first).
- *Relay:* routing refuses a relay leg whose message content level exceeds `min(sender_ceiling, allowance or 0)`
  before the leg is stored, as an undeliverable entry with reason `request.above_level` and both levels (the run-as
  term is unknown until a binding is chosen; that residual stays the admission refusal
  `knowledge.trigger_above_ceiling`). `admission_levels_on`, message arm: when the trigger message has a relay row
  with an agent sender, ceiling = min(sender_ceiling, allowance or 0, run_as level, audience of the people on the
  thread when there are any). So an agent-only thread can read above level 0; with no rule (a public desk, an
  open agent) the term is 0, as AWC U4 accepted.
- The answer is labelled by what the asked run read and raises the caller's content level (unchanged mechanism:
  the call result; a relayed reply arrives as a message at its level). Nothing records the source unit.

**D1.8 Pages, docs, blueprints.**
- Unit page card "Requests from other units" (managers of the unit): the rules, an add/change form (a unit of the
  company other than this one; a level up to the actor's own), remove. Writes through the use case above.
- Docs: `docs/custom_tools.md`, `docs/agent-builder-context.md` (a refused request returns a reason code, never a
  principal or unit the caller could not already see); `docs/departments.md` (the rule, the defaults, the levels).
- Blueprints (notice `11A-C001`): unit field `requests`, a set of `{from: <unit slug>, max_level}` with the same
  set semantics as `budgets`; export writes the unit's rules; the planner resolves `from` in the target company
  (missing → plan refusal) and authorizes each write as D1.2 (`Authority::Unit(asked)` plus the level bound);
  apply writes through the D1.2 writer; `blueprint_docs_fields_` lists the field.

**Invariants.** One rule per pair; ≤ 64 per asked unit; no rule names its own unit; only the asked unit's manager
writes; no rule level above its writer's (owner excepted); an agent sender reaches another unit's agent or
members-only desk, or calls any desk, only through the allowance; the asked run never reads above min(caller,
allowance, run-as).

**Failure modes.** Unauthorized rule write → `NotFound`; level above actor → `BadRequest` naming the bound; 65th rule
→ `BadRequest request_rule.limit`; refused request → unknown-slug bounce (relay) or `channel_call.target_unavailable`
(call), never naming the unit; content above → `request.above_level` with both levels.

**Affected contracts.** `channel.call` refusal code `channel_call.audience_refused` → `request.above_level` (docs,
views list at `channel_call_views.rs:304`); `AuthenticatedRelaySource` / `IngressOrigin::Internal` fields;
`message_internal_relays` columns and guard; `department_administration_events` kinds/columns; blueprint document
schema; `DeskFacts.writable` meaning.

**Verification plan.** The plan's checks: `request_rule_` (cross-company FK, self, 65th, manager only, level above
writer, audit row each), `request_allowance_` (SQL matrix: same unit, member, head one up and one down, rule on the
asking unit, on its ancestor, sibling/cousin without rule, archived each side, highest of several), `request_relay_`
(agent → other unit's agent: refused without rule, admitted with; members-only desk the same; person senders
unchanged; SQL twins agree), `request_level_` (call ceiling the lowest of three; agent-only thread above 0 with a
relay ceiling; above → `request.above_level`; answer raises caller content), `request_competing_` (rule removal vs
call admission and vs relay commit, both orders), `channel_call_authority_` additions (rule cases; owner's run gets no
exemption; public desk without rule refused for calls; launch recheck after removal), `blueprint_` (`requests` round
trip, plan refusal for a missing unit, authority), and the unit page card. Mutations: drop the allowance check at call
start; drop the relay check.

## Implementation (batch 11A-P03-B1, per gate r4)

- **Schema** (init migration, in place): `unit_request_rules` (FKs to company-tied units, no self row, 64-row trigger);
  `request_allowance`, `run_asking_unit`; `relay_desk_can_participate` and `principal_direct_can_participate` take the
  asking unit (rule arm only for `kind = 'desk'`); `internal_relay_source` returns `(sender_principal_id,
  asking_unit_id)`; `message_internal_relays.asking_unit_id` (no FK, R2-F2) proved by `message_internal_relay_guard`;
  the deferred `message_internal_relay_target_guard` on `thread_messages` rechecks the rule at `COMMIT`.
- **Rules** (03A): `set_request_rule` / `remove_request_rule` in `department/roles.rs` → `request_rules.rs`, under
  `begin_department_write`; `MAX_REQUEST_RULES = 64` in `application/ports/department.rs`; audit actions
  `RequestRuleSet` / `RequestRuleRemoved` with `request_unit` and `request_level`.
- **Relays** (03B): relay commit records the proved asking unit; the target guard failure at `COMMIT` maps to
  `AppError::Superseded` (`thread/inbound.rs`); admission from a relay rechecks the direct rule live
  (`admission_source.rs`).
- **`message.send`** (R3-F1): `RouteCheck::Channel { channel, writer }`; `send_admits_on` (`message_writer.rs`) is
  the one rule for planning (`send_target_on`, refusal = the existing missing-channel error) and the publication
  recheck (`recheck_routes_on`, now taking the run).
- **`channel.call`** (03B.3, 03C): `call_allowance_on` (`channel_call_target.rs`); `DeskFacts.allowance`;
  `decide_target` filters on it; `child_ceiling = min(caller, allowance, run_as)`; `request.above_level` replaces
  `channel_call.audience_refused`; `UnitArchived` removed (archived → NULL allowance → `target_unavailable`); the
  listing SQL selects askable public desks only; consume revokes when the allowance is NULL or below the child's
  frozen ceiling (`channel_call_dispatch.rs`); sample capture carries per-agent allowances.
- **Unit page** (03D): "Requests from other units" card (`company_departments.rs`), routes `requests` /
  `requests/remove` (`ui_departments.rs`), history lines.
- **Blueprint** (11A-C001): `requests` (`RequestSpec`), parse/validate, canonical sort, export, `SetRequestRule`
  operation (level authority), plan (stated set replaces the live rules; unknown → `UnknownReference`; archived
  refused only when a write is needed), apply through the rule writer, preview, `docs/blueprints.md`.
- **Docs**: `departments.md` (new "Requests between departments", relay/direct-address paragraphs, administration
  row, history), `custom_tools.md`, `agent-builder-context.md`, `workflow-operations.md` (Which desks, errors,
  listing, revocation, levels), `inter_channel_agent_communication.md`, `rooms.md` (tool table),
  `agent-authoring.md` (the send rule).
- **Existing tests converted** (behaviour changed by the gate, each recorded): `room_origin_workflow_writer_system_send_into_a_room_is_refused`
  (was a header-less room entry; a system author has no roster, R3-F1); `channel_call_response_tests` ops desk set
  public; `escalation_origin_relay_tests` reads `denied_destinations` before retirement (a retired producer run is
  unauthenticated, see Risks); call fixtures set a root→desk-unit rule at level 0 (`CallSetup::with_tools`), the
  allowance every call had before rules; `taint` raises the rule to 2;
  `room_origin_structured_spans_on_email_and_relay_ingress_are_refused` forged its relay with a *person* as the
  writer, which the old Rust roster check admitted. Routing now asks `relay_desk_can_participate`, the commit
  guard's rule, which counts agents only. A production relay's writer is always an agent
  (`internal_relay_source`), so the fixture now relays as an agent on the roster.

## Verification mapping (gate r4 → tests)

| Gate item | Tests (decisive assertion) |
| --- | --- |
| D1.1/D1.2 rule writer | `request_rule_writer_bounds_and_audit` (manager only → NotFound; above own level → BadRequest; self refused; audit rows with unit and level), `request_rule_limit_is_sixty_four_per_asked_unit` (65th refused by writer and trigger) |
| D1.3 allowance | `request_allowance_sql_matrix` (same unit, member, heads up/down, rule on asking/ancestor, sibling/cousin NULL, archived either side NULL, highest of several, missing unit NULL) |
| D1.5 relay: desk | `request_relay_another_units_members_desk_needs_a_rule` (SQL twin false→true with rule; missing asking unit false; delivered; stored `asking_unit_id` = proved unit), `..._without_a_rule_is_refused` (dead_letter, 0 hops) |
| D1.5 relay: agent address | `request_relay_another_units_agent_address_needs_a_rule` (home moved; SQL and delivery agree, both rule states) |
| D1.5 relay: room, `kind='desk'` | `request_relay_room_needs_its_roster_not_the_allowance` (allowance 9 yet refused off-roster; same-unit members desk admitted) |
| R3-S1 / R2-F2 row guard | `request_relay_forged_asking_unit_is_refused_by_the_row_guard` (forged id → `message_internal_relay_guard`; proved id accepted; no FK in catalog) |
| D1.5 relay: open address (B1-R1-F1) | `request_relay_another_units_agent_address_needs_a_rule` third case: no rule, `open_to_public` → SQL admits and delivered |
| R3-F1 `message.send` | `request_relay_system_send_to_another_units_members_desk_needs_a_rule` (step send refused `message.rejected` with 0 rows / written with rule), `request_relay_agent_send_needs_a_rule_and_a_room_its_roster` (agent model tool: refused `agent.rejected` 0 rows; with rule 1 row; room off-roster refused), `request_relay_system_send_rechecks_the_rule_at_publication` (real `recheck_routes_on` passes, then fails after removal), `room_origin_workflow_writer_system_send_into_a_room_is_refused` |
| D1.6 competing | `channel_call_integration_launch_races_revocation` (call start vs removal through the writer), `channel_call_resume_revocation_races_consumption` (consume vs removal), `request_competing_relay_stored_then_rule_removed_starts_no_run` (stored relay, removal → no run; kept → one run), `request_competing_rule_removed_before_relay_commit_fails_the_deferred_guard` (removal commits without waiting; relay `COMMIT` fails with `message_internal_relay_target_guard`, which `inbound::commit_error` maps to `Superseded`) |
| D1.7 levels | `request_level_child_ceiling_is_the_lowest_of_caller_rule_and_run_as` (3 cases, each bound binding), `request_level_content_above_the_allowance_is_refused` (code + both levels, no rows; at the ceiling starts), `request_level_the_answer_raises_the_callers_content` (caller content 3), `channel_call_snapshot_request_above_level_refused`, unit `channel_call_authority_child_ceiling_is_the_lowest_of_three`, `channel_call_authority_request_above_the_ceiling_is_refused` |
| D1.5 call authority (r5) | `channel_call_authority_target_checks_run_in_order_behind_the_write_rule` (unit), `channel_call_authority_public_desk_at_level_zero_members_desk_needs_a_rule` (owner's run: public desk without rule → started at ceiling 0 with caller and run_as at 5; members-only without rule, with and without grant → `target_unavailable`, no rows; rule → started), `channel_call_authority_public_to_members_revokes_a_waiting_call` (switch → revoked; rule removed on a public desk at 0 → consumed), `channel_call_target_facts_request_rule_not_grant_opens_a_desk`, `channel_call_resume_revoked` (`Rule`, `Lowered`), `channel_call_authority_lowered_rule_revokes_only_below_the_child_ceiling` (3 and 2 ≥ ceiling 2 consumed; 1 revoked), authoring listing test (r5: a public desk without a rule is listed; the archived unit's desk is not) |
| D1.8 page | `request_rule_unit_page_card_lists_rules_and_bounds_the_form`, `request_rule_unit_page_routes_set_change_and_remove`, history assertion in `department_ui_tests` |
| D1.8 blueprint | `blueprint_plan_requests_replace_the_live_rules`, `..._refuse_missing_and_archived_units`, `..._permitted_up_to_the_viewers_level`, `blueprint_plan_roundtrip_carries_request_rules`, `blueprint_apply_requests_through_the_rule_writer`, `blueprint_docs_fields_match_the_parser_both_ways` |

**Mutations** (all caught; code restored and compared byte-for-byte to the saved copy). r5 re-run of the first:
treating every missing call allowance as level 0 fails 5 tests, including both r5 authority tests
(`logs/mutation1-r5.log`). The r4 runs:
- Drop the call allowance check (`channel_call_target.rs`: missing allowance treated as level 0): 4 failures,
  including `channel_call_authority_owner_public_desk_and_grant_need_a_rule` and
  `channel_call_target_facts_request_rule_not_grant_opens_a_desk` (`logs/mutation1.log`).
- Drop the `kind = 'desk'` guard in `send_admits_on`: `request_relay_agent_send_needs_a_rule_and_a_room_its_roster`
  fails (`logs/mutation2a.log`).
- Drop the `kind = 'desk'` guard in `relay_desk_can_participate` (migration, on a throwaway DB
  `openbot_p11p03mut_mac02_test`, dropped after): `request_relay_room_needs_its_roster_not_the_allowance` fails
  (`logs/mutation2b.log`).

**Not proved by these stand-ins.** The `Superseded` mapping of the target-guard failure is a one-line match on the
constraint name in `thread/inbound.rs`; the test proves the database raises exactly that constraint at `COMMIT`,
not the worker's retry after it (the re-route's refusal is the no-rule delivery test). Relay levels stay at 0
(plan 12).

## Checks (B1, 2026-12-03)

Environment: `TEST_DATABASE_URL` `openbot_p11p03_mac02_test` (fresh after the migration edits), `DATABASE_URL`
`openbot_p09p01_mac02`, toolchain 1.95.0, target `scratchpad/target-b3`.

| Check | Command | Result | Log |
| --- | --- | --- | --- |
| fmt | `cargo +1.95.0 fmt --all -- --check` | clean | — |
| diff check | `git diff --check` | clean | — |
| Clippy | `cargo +1.95.0 clippy --locked --offline --all-targets` | exit 0; the same 10 pre-existing warnings as p02 (none on lines this phase wrote; three of this phase's fixed) | `logs/11A-P03-clippy.txt` |
| Earlier focused runs | call, workflow and blueprint filters | pass after the fixes recorded above | `logs/11A-P03-call-1.txt`, `-call-2.txt`, `-workflow-1.txt`, `-blueprint-1.txt` |
| Focused batch set | `cargo +1.95.0 test --locked --offline --lib -- request_ channel_call blueprint_ goal_ department_ ui_departments room_origin escalation_origin message_thread knowledge_message relay_identity` | 611 passed, 1 failed (`room_origin_structured_spans_on_email_and_relay_ingress_are_refused`, deterministic: fixture forged a person writer; converted above), 6 ignored | `logs/11A-P03-focused-2.txt` |
| After the fix | `... -- room_origin_structured_spans room_addressing` | 12 passed | — |
| Mutations | as above | 3/3 caught | `logs/mutation*.log` |

**Unrelated failure (recorded, not changed).** A broad run earlier in this phase failed one doop document-version test
that also fails without this phase's changes (pre-existing; outside the touched code). A shared-memory test failed
once under load and passed alone (flake).

## Risks and deviations

- **Retired producer (new, for B and the user).** A relay's sender and asking unit are proved from its producer run
  (`internal_relay_source`). A delivery whose producer run is retired before the relay commits is now
  unauthenticated and dead-lettered, where before it relayed as the agent. Runs retire under retention long after
  their deliveries settle, so this needs a delivery outliving its run's retention.
- **Gate text vs build (`11A-P03-B1-R1-F2`, recorded).** (1) Gate r3 said a NULL or missing asking unit "refuses
  outright, including the principal arms". As built, it fails only the rule arm: a public desk, a `participate`
  grant, an open address (`open_to_public`) and the agent's own address still admit. Reason: those arms do not depend
  on who asks, and they admitted before this phase; refusing them would make an agent with no provable unit unable
  to write where any sender may. The room fixture relies on it (`asking_unit: None` on a rostered agent). (2) The
  own-address arm (`actor.id = recipient.id` in `principal_direct_can_participate`) is a new arm the gate does not
  name: an agent may relay to its own direct address, which a rule could never be needed for. Both stand as built.
- **Optional `11A-P03-B1-R1-S1`.** `workflow_action_dispatch_delayed_first_poll_checks_monotonic_window` failed once in
  `logs/11A-P03-workflow-1.txt` and passed alone (B's run too): timing flake, outside the touched code.
  `save_request_rule` accepts any unit of the company as asking unit, not only the ones the card offers; an archived
  one allows nothing (`request_allowance`), self and foreign units are refused by the writer and FKs, so no change.
  The suggested extraction of the commit-error mapping is taken (`thread::inbound::commit_error`).
- **User answers (2026-12-03).** Builder's reach: option (a), a root-homed Builder works where its person manages
  (README updated; closes the p02 residual). U2's replacement by request rules accepted; `channel.call` and
  `message.send` both stay. Stale test DBs `openbot_p11p01/p02/p02b_mac02_test` dropped. Trail learning
  `l-3045b61f` is not committed.
- **Told the user (from B, R4):** U2 ends twice; `message.send` to another unit's members-only desk needs a rule;
  a system-authored step can no longer send into a room.

## Status

- 2026-12-03: p03 started; records created; trace done; gate `11A-P03-D1` r1 written for B.
- 2026-12-03: B `11A-P03-D1-R1`: F1–F3 (medium), F4–F6 (low), S1. F1 to the user, who chose that relays carry their level, as plan 12 (`plan/12-relay-levels/`, written and registered). Gate revised to r2.
- 2026-12-03: B `11A-P03-D1-R2`: R1 findings resolved; F1–F3 (low), S1. Gate r3 (delta) written.
- 2026-12-03: B `11A-P03-D1-R3`: R2 findings resolved; F1 (low), S1. Gate r4 (delta) written.
- 2026-12-03: B `11A-P03-D1-R4` **PASS** on gate r4 (r2 + r3 + r4 deltas). Implementation started. To tell the user (B): U2 ends twice; `message.send` to another unit's members-only desk needs a rule; a system-authored step can no longer send into a room.
- 2026-12-03: User decision (asked why a call needs a rule on a public desk): option (b), a public desk is callable
  at level 0 without a rule. Gate delta r5 written; B notified during `11A-P03-B1-R1`.
- 2026-12-03: Implementation, focused checks, mutations and docs done. Artifact frozen for batch review `11A-P03-B1`:
  digest `b4faddbc3e6a9529e62853208597711f65a04991fb628837813d7368a297c732` at HEAD `a5c98fb3`, exclusion
  `plan/11-access-rules/phases/p03/docs` (`logs/11A-P03-B1-snapshot.txt`). The working tree also holds p01 and p02
  (accepted in phase, uncommitted) and the untracked trail learning `l-3045b61f` (not a deliverable; the user chose
  not to commit it). User answers recorded under Risks and deviations. Sent to B.
- 2026-12-03: B `11A-P03-B1-R1`: changes required, F1 (low, docs + test), F2 (low, records), S1. Digest b4faddbc did
  not reproduce (COORDINATION written after the snapshot); B reviewed `d35c5d97…` at r4. Corrections: r5
  implemented (`CALL_ALLOWANCE` fragment, tests and docs), F1 fixed (docs + open-address case), F2 recorded, S1
  taken in part. Call filters after r5: 183 passed (`logs/11A-P03-r5-call.txt`).
- 2026-12-03: Focused set after the R1 corrections and r5 (`request_ channel_call goal_ room_origin room_addressing
  relay_identity inbound_tests escalation_origin`): 315 passed, 1 failed, 1 ignored (`logs/11A-P03-focused-3.txt`).
  The failure, `workflow_escalation_origin_admission_first_preserves_its_only_root_when_source_retention_retries`,
  is a 10 s advisory-barrier timeout ("real owner reached the advisory barrier: Elapsed") under the parallel load; it
  passed 3/3 alone and in `focused-2`. Load flake, not this phase's code. Clippy: the same 10 pre-existing warnings
  (`logs/11A-P03-clippy-2.txt`); fmt and diff check clean.
- 2026-12-03: B `11A-P03-B1-R2`: gate r5 PASS; B1-R1 F1/F2/S1 resolved; F1 (low, plan documents) and S1. Fixed in the
  README ruling, the 03 document and two doc sentences.
- 2026-12-03: B `11A-P03-B1-R3` **PASS** at `1a89331e365c441a33050dfa85f7fec099cfa110bc2276acee2213f9bc6fa08e`.
  Root recomputed the digest: equal. **p03 accepted in phase.** Carried to p05 (B): full suite, stack budget, the
  declared proof gaps (superseded relay retry end to end; publication recheck through approval), the unit page in a
  browser. The user asked to commit p01–p03, push to main and stop.
- 2026-12-03: p01–p03 committed (`b517cdad`). Merged `origin/main` (`bc7696ed`); conflicts and semantic joins in
  HANDOFF "Merge with main". On the merged tree: offline build of all targets, fmt, clippy (1 pre-existing
  warning), `cargo sqlx migrate run` and `cargo sqlx prepare --check -- --all-targets` on a fresh DB, CSS check,
  and the full suite `cargo test --locked --offline --all-targets` on fresh `openbot_merge11_mac02_test`:
  lib 5678 passed, 0 failed, 39 ignored; other targets 6 and 8 passed (`logs/11A-P03-merge-full-suite.txt`).
  `scripts/stack-budget.sh` and the browser-protocol gates were not run (p05). Pushed to main; stopped at the
  user's request before p04.
