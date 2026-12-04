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
- AWC U2 ends twice: a public desk of an unrelated unit can still be messaged but no longer called without a rule,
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

