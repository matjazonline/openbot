## Gate 11A-P03-D1 (revision 1)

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

