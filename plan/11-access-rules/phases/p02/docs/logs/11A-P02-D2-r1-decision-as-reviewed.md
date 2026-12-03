## Gate 11A-P02-D2 (revision 1): private memory per agent (answers `11A-P02-B1-R1-F2`)

**User decisions (2026-12-02), on F2's two consequences.**
- *Memory.* An agent homed at the root is like any other home: its default write and thread capture go to the root's
  memory. The user chose this option plus a per-agent setting that keeps an agent's memory private.
- *Builder.* The user named no option for the Builder. The recommended option stands, and the user may still
  overturn it: a Builder homed at the root works where its person manages, like a Builder in any unit. The docs
  change (F3).

**D2.1 Storage.** A new table, beside the capture policy and shaped like it:

```sql
memory_agent_privacy (company_id, agent_id, private boolean NOT NULL, revision bigint NOT NULL CHECK (revision > 0),
  changed_by uuid NOT NULL, reason text NOT NULL CHECK (char_length(reason) BETWEEN 1 AND 500), changed_at timestamptz NOT NULL,
  PRIMARY KEY (company_id, agent_id),
  FOREIGN KEY (company_id) REFERENCES memory_tenants(company_id) ON DELETE CASCADE,
  FOREIGN KEY (company_id, agent_id) REFERENCES agents(company_id, id) ON DELETE CASCADE)
```

- A missing row means "shared", the D1 behaviour.
- It is company memory policy, not agent configuration. It is not in agent revisions, the agent API or blueprints,
  and it goes with the agent and with the tenant.

**D2.2 Who sets it.**
- The setter is `set_privacy_on`, shaped like `set_capture_on`, and only an owner or admin may use it
  (`tenants::lock_authority`; concealed `NotFound` otherwise).
- It locks the agent `FOR SHARE`, needs a reason (1–500 characters) and an expected revision (a stale one is a
  `Conflict`), and needs the tenant row in any state. The setting writes nothing itself, so it is allowed while
  memory is disabled.
- It logs ids and the new value, never the reason.

**D2.3 Effect, frozen at admission.**
- `capture_agent_on` (`workflow/run_scopes.rs`) builds each acting agent's run scopes. When the agent's row says
  private, it clears `write_unit` before `insert_units_on`, so the run gets no unit `write` row.
- The read is a plain read, with no row lock and no new lock order. A change applies to runs admitted after it
  commits; a run being admitted concurrently sees either value.
- Everything else follows from the frozen scopes, with no other code path changed:
  - the preamble says `Memory write scope: personal`;
  - `MemorySaveTarget::Default` resolves to personal, for the memory tool and for thread capture
    (`agent_history/capture.rs`, which reads the same frozen scopes);
  - an explicit `scope: "unit"` save is refused with `memory.scope_unavailable`;
  - reads (own unit, ancestors, a lead's direct children) are unchanged;
  - private-session capture to the person's private memory is unchanged.
- The setting applies to every run of the agent, desk runs included.

**D2.4 UI.** The company memory page lists each agent with a "Memory writes: shared with its unit / private" form
beside capture: current state, revision, last change with its reason, and a reason field. The view type gains
`MemoryAgentPrivacy { private, revision, changed }` on `MemoryAgentCapture`, read by the same bounded agent list.

**D2.5 Failure modes.**
- No tenant: the setter refuses with `BadRequest("Memory is not enabled")`, and admission sees no row (shared).
- Agent deleted: the row cascades. Tenant removed: the row cascades.
- A concurrent change during admission: either value. Each run's frozen scope is self-consistent.

**D2.6 Verification plan.**
- The setter: an admin sets and clears it; a member gets `NotFound`; a stale revision is a `Conflict`; there is no
  tenant.
- Admission with private set, for a root-homed agent:
  - the scope context has `write_unit: null` and the preamble says personal;
  - a default save is delivered to the agent's personal namespace;
  - thread capture targets the personal namespace;
  - an explicit unit save is refused with `memory.scope_unavailable` and creates no intent. This restores the
    refusal test that p02 had to retarget.
- The same agent after the setting is cleared: the default save goes to the root.
- The UI: the form renders and posts.
- Run the memory, run-scope and capture families.

