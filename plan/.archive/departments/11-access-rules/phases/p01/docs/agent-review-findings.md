# Plan 11 p01 — reviewer findings

Findings are appended; originals are not edited. Resolutions and corrections are appended below them.

## 11A-P01-B1-R1-F1 — A person who is both lead and deciding sponsor of a unit has each direct child counted twice against the knowledge read bound

- Kind: actionable. Severity: **low**. Inspection; not reproduced with a test.
- Evidence: `src/adapters/persistence/knowledge/permissions.rs:135-144` joins `department_roles AS holder` to the
  children and now filters `public.heads_unit(holder)`. One person may hold `lead` and the deciding `sponsor` on
  the same unit (the key is department, role, principal), so both rows match and every child comes back twice.
  The query is `LIMIT MAX_RUN_READ_UNITS + 1` and the next line refuses when `children.len() >
  MAX_RUN_READ_UNITS` (256). With `role='lead'` at most one row matched. So for such a person a unit with 129
  to 256 direct children now answers the scope limit where it answered before, which contradicts 01B.3
  ("nothing a person reads changes"). The later use of the rows tolerates duplicates (`add_reports`).
- `workflow/run_scopes.rs` is not affected: both callers pass an agent principal, and an agent's deciding
  sponsor row does not head. `ELIGIBLE` is a `UNION`, which removes duplicates.
- Suggested fix: `SELECT DISTINCT` on the children query (or an `EXISTS` over the holder), in both read sites so
  they stay the same query, and one assertion with a person holding both roles.

## 11A-P01-B1-R1-S1 — Optional notes

- Kind: optional.
- `heads_unit` is not inlined: its body has a subquery, and the plan shows `Filter: heads_unit(holder.*)`. It is
  a per-row call, and the kind lookup runs only for a deciding sponsor row. It is correct for the archived case
  (it answers for the row; callers keep their own archived filters) and for agents. Cost: the blueprint apply
  timing test, run alone at load about 6, stays inside every budget (Removals 4.62 ms a unit in debug against
  8). Nothing to change; do not rely on inlining if a hot path adopts it later.
- The competing test queues the two writers behind the company lock in each order but does not assert which
  committed first, so "both orders" rests on the lock queue being first in, first out. An assertion on the
  order (for example the desk's settings revision after each) would make it a fact.
- 01B.2: I found no role writer outside `write_placement_on` and `clear_department_role_on`; both sync the
  reach. The demotion trigger deletes the principal's derived grants itself. Reparent and delete sync the
  parents. Agreed that no call is missing.
- `docs/departments.md` defines the head in two places (the desk section and Administration); 01C says once.
  The two agree.

## Resolutions at `11A-P01-B1-R2` (digest `0edf5d38930f37beac3fa0371a6a50b55ca1b8733db46f1899dd3a435e6bb31c`)

- `11A-P01-B1-R1-F1`: **closed**. Both direct-children reads are `SELECT DISTINCT`, still ordered by a selected
  column. The new test gives one person `lead` and the deciding `sponsor` on a unit with 130 children and
  lists; the author's mutation log shows `knowledge.scope_limit_exceeded` without `DISTINCT`.
- `11A-P01-B1-R1-S1`: the desk section now points to the one definition under Administration. The order
  assertion in the competing test was not taken; it stays optional.
