# Author decisions

A reads this before writing a batch's decisions and again before freezing the batch. Gates and
batch reviews keep finding the same gaps in otherwise sound designs:
- a list built by following one call chain;
- a requirement only half met;
- a repository check that CI runs but the author did not.

These fields make those gaps visible to A before B looks. Keep them proportional: one line per
item, or `n/a` with a reason. Cite the repository rule behind an answer (`AGENTS.md` and the
scoped guides) rather than restating it.

## Inventories behind universal claims

Record an inventory for any decision or routine choice that relies on something holding
everywhere:
- every writer of a stored field or state;
- every construction site of a value the change switches on;
- every caller of a function being re-typed, fenced or given new authority;
- every key or store that holds a protected value;
- every surface that creates or changes the same thing (UI, API, Blueprint import, preview).

| Claim | Search (command, scope) | Hits | Disposition per hit |
| --- | --- | --- | --- |

Search exhaustively: the caller graph plus literal searches for the symbol, the column in SQL
text, enum literals and sibling constructors. A call chain followed from the starting point is
not an inventory. When a later decision changes the inputs of an earlier one, re-run the earlier
inventory and re-read the two decisions together.

## Risk prompts

Answer these for each batch, and again for each gated decision:

- **Production reach:** which startup path, route, worker or production caller reaches the new
  code or state, and which test enters there.
- **Trust:** what a caller must prove; what each label or classification promises and what
  enforces it; where untrusted content is rendered.
- **Provider contract:** the vendor documentation behind each assumed external behaviour, with
  its source.
- **State:** the exit for every non-terminal state; what a failure or refusal does to progress
  markers; what a redefinition resets.
- **Bounds:** each bound on the path and its default, compared with its neighbours; what holds
  an admission slot and for how long.
- **Concurrency:** the competing claimants, and the statement order that must hold.
- **Secrets:** every place a new secret or bearer code can be stored or shown, including after
  each failure path.
- **Copy:** docs and UI text that state a guarantee, against the invariant actually enforced.

## Before freezing

- Compare the diff with the inventories and risk answers. A fix can introduce its own failure
  mode, so new paths, bounds or secrets the implementation added get the same prompts.
- Confirm that every acceptance-mapping row, including the replayed reported scenario, has its
  planned test. Treat a gated or mapped test that was replaced, narrowed or dropped as a
  contradicted assumption: get B's agreement before freezing, rather than noting the substitution
  in the mapping.
- Run the repository gates tied to the touched paths along with the focused tests. In openbot,
  those are the boundary scripts listed in the root `AGENTS.md`.
- Re-read user-facing copy that the batch changed or affected against what the code enforces.
