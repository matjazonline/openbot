## Gate 11A-P02-D2 (revision 2): private memory per agent (answers `11A-P02-B1-R1-F2`)

r2 (2026-12-03) answers `11A-P02-D2-R1-F1` to `-F3` and takes the useful parts of `-S1`. The rewritten parts are
D2.3 (scope), D2.3a (base rows), D2.4 (wording), D2.5 (inheritance, concurrency, existing content), D2.6 and D2.7.

**User decisions (2026-12-02), on F2's two consequences.**
- *Memory.* An agent homed at the root is like any other home: its default write and thread capture go to the root's
  memory. The user chose this option plus a per-agent setting that keeps an agent's memory private. The question and
  answer concerned runs outside a desk (the home case).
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
- It is company memory policy, not agent configuration. It is not in agent revisions, the agent API or blueprints.
- It goes with the agent and with the tenant. No production code deletes a tenant row, so the tenant cascade means
  the company is gone.

**D2.2 Who sets it.**
- The setter is `set_privacy_on`, shaped like `set_capture_on`. Only an owner or admin may use it
  (`tenants::lock_authority`, which takes the company row `FOR NO KEY UPDATE`; concealed `NotFound` otherwise).
- Lock order: company → tenant (`FOR SHARE`) → agent (`FOR SHARE`) → privacy row (`FOR UPDATE`), the
  `memory/tenants.rs` order, with this table placed beside `memory_agent_capture`.
- It needs a reason (1–500 characters) and an expected revision (a stale one is a `Conflict`), and needs the tenant
  row in any state. The setting writes nothing itself, so it is allowed while memory is disabled.
- It logs ids and the new value, never the reason.
- Owners and admins set it, while the home's manager manages the agent's configuration. Memory policy (capture,
  privacy) is company settings; the docs say so in one sentence.

**D2.3 Effect: runs outside a desk or room only, frozen at admission (r2, F1).**
- `capture_agent_on` (`workflow/run_scopes.rs`) builds each acting agent's run scopes. It reads the agent's row only
  when the run has no desk (`desk.is_none()`), which is exactly when the chain comes from the agent's home. A room
  turn passes the room as its desk, so rooms are excluded too.
- When the row says private, `capture_agent_on` clears `write_unit` before `insert_units_on`, so that acting agent
  gets no unit `write` row. A desk or room run of a private agent is unchanged: it writes to the desk's or room's
  unit as under D1.
- Everything below follows from the agent's frozen rows, with no other code path changed:
  - the preamble says `Memory write scope: personal`;
  - `MemorySaveTarget::Default` resolves to personal for the memory tool;
  - thread capture targets personal (`agent_history/capture.rs`), and so does its readiness check (`recall.rs`);
  - an explicit `scope: "unit"` save by the tool is refused with `memory.scope_unavailable`;
  - reads (own unit, ancestors, a lead's direct children) are unchanged;
  - private-session capture goes, as before, to the person's private memory.

**D2.3a Base rows are never changed (r2, F2).** The run's base rows (`acting_principal_id IS NULL`) keep their write
row. Their readers keep their behaviour:
- budgets, usage attribution and the goal roll-up;
- resource reach;
- the Builder's run unit;
- the workflow `memory.save` step, which resolves `scope: {unit: own}` from the base rows.

A workflow step is the procedure's write, with the scope its author stated, not the agent's own memory. The setting
governs only the agent's own writes: its memory tool and its thread capture.

**D2.4 UI.** The company memory page lists each agent with a form beside capture, labelled "Memory outside a desk:
shared with its home department / kept in the agent's own memory". The form shows the current state, revision and last
change with its reason, and takes a reason. The view type gains `MemoryAgentPrivacy { private, revision, changed }` on
`MemoryAgentCapture`, read by the same bounded agent list (100 agents; the page already says when more are not
listed).

**D2.5 Failure modes, inheritance and existing content.**
- No tenant: the setter refuses with `BadRequest("Memory is not enabled")`, and admission sees no row (shared).
- Agent deleted: the row cascades.
- Inheritance: child runs and native continuations copy sealed scopes, so they keep the value their root run was
  admitted with.
- Concurrency: the setter holds the company row `FOR NO KEY UPDATE`; admission holds it `FOR SHARE` from its first
  scope row. So each admission sees the value from before or after a change, never a mixture. The competing test
  (D2.6) proves both orders.
- Existing content: facts and captures already written stay where they are when the setting changes, in either
  direction.

**D2.6 Verification plan.**
- The setter:
  - an admin sets and clears it;
  - a member gets `NotFound`;
  - a stale revision is a `Conflict`;
  - with no tenant it is refused.
- A desk-less run of a private agent homed at the root:
  - its rows have no unit write, and the scope context has `write_unit: null`;
  - the preamble says personal;
  - a default tool save is delivered to the agent's personal namespace;
  - thread capture targets the agent's personal namespace;
  - an explicit unit save is refused with `memory.scope_unavailable` and creates no intent (this restores the
    refusal test p02 retargeted);
  - the base rows keep their write row.
- A desk run of the same private agent: its unit write row is present.
- A desk-less run with two acting agents, one private: only that agent loses its unit write.
- Inheritance: a child run's copied scopes keep the root run's value.
- Cleared again: the next desk-less run writes to the root.
- A competing setter and admission, in both orders behind a held company lock: the admitted run's rows match the
  value that committed first.
- The UI form renders and posts.
- Run the memory, run-scope and capture families.

**D2.7 Docs and records.**
- `docs/agent-authoring.md` (desk-less run: home; the private setting).
- `docs/workflow-operations.md` (the memory settings page: the new form, who sets it, what it affects).
- `plan/11-access-rules/README.md` (record the user's decision with the p02 rulings).

