These rules apply across the repository. More specific guides under `src/` add source-level and
subsystem rules.

# No backward compatibility

We don't need backward compatibility and will reset the database when needed. Do not add data
backfills, dual reads/writes, legacy decoders, compatibility shims, or staged rollouts for existing
data; when a schema or payload change does not apply cleanly to existing rows, reset the database.
Every plan under `plan/` carries this note, and new plans must too. `serve` logs it as a warning
at startup, listing every file that carries it (`NO_BACKWARD_COMPATIBILITY_NOTES` in
`src/main.rs`); add a new plan's path there as well.

Schema changes therefore edit the single init migration in place, so almost every session changes
it. When you save a learning with `trail note`, pass `--touches` with the files the learning is
about (its "In the code:" files). Name the init migration only when the learning is about the
schema. The default lists every file the session changed; a learning that claims the migration
makes `trail check` fail any later migration edit that shares a few words with it.

# Keep builds and deployment secure and reproducible

Run the production image as a non-root user unless a narrowly documented capability is required
for a privileged port. Prefer capability-based port binding or an outer proxy over running the
whole application as root.

Pin git dependencies by revision or tag in addition to committing the lockfile. Production
documentation and examples must name configuration keys the application actually reads and must
not promise validation that startup does not perform.

CI must exercise formatting, offline compilation, migrations, and the database-backed test suite.
When adding or changing a concurrency protocol, include a test with competing claimants rather
than relying only on sequential mocks.

# Docs and UI copy state what is enforced

Documentation, deploy guides and UI text describe behaviour that ships and is enforced. A feature
that production never reaches is not described as available, and a sentence that promises a
guarantee ("posting it anywhere else cancels it") must match the invariant the code actually
enforces. When a change alters behaviour, update the copy that describes it in the same change.

# Keep verification focused during implementation

- During implementation, run the smallest meaningful set of tests covering each changed behavior
  and its affected interfaces. Use focused unit tests and relevant database-backed tests for
  individual plan steps or batches; do not rerun the full suite after every batch.
- Focused checks include the repository gates for the paths you touched, which CI runs on every
  push: `scripts/transport-boundary-check.sh` for transport code, `scripts/integration-boundary.py`
  and `scripts/check-integration-docs.py` for integrations and their docs,
  `scripts/workflow-sample-boundary.py` for workflow samples, and
  `cargo test --locked --offline --test source_modules` when adding or moving Rust files.
  `python3 scripts/focused-gates.py` lists (or with `--run-fast`, runs) the gates and sibling test
  families triggered by your current diff; `scripts/check.sh` lists every gate.
- A defect fix is proven by replaying the reported scenario through the production entry point,
  not by a narrower case that happens to pass. Cover each part of the fix direction; a part left
  out is recorded with its reason, not silently dropped.
- Run the full verification suite once the entire task is implemented, before declaring
  completion, including formatting, offline compilation, migrations, and database-backed tests.
  Documentation-only changes do not require the Rust or database-backed suites.
- Run broader checks earlier when changes affect shared infrastructure or cross-cutting behavior.
  After final-verification fixes, rerun affected checks; repeat the full suite when the impact
  warrants it.
- Implementation plans must specify per-batch focused checks and a final full-suite gate. Record
  commands and results, explicitly report unavailable checks, and do not claim full verification
  when required checks could not run.

# A raised limit must leave something that fails when it is approached again

Raising a bound to clear a failure also removes the signal that the bound was being approached, and
the next report of it is a crash rather than a red build. So when you raise one, say what now
fails early instead, and keep that in CI.

The worked example is stack size. `.cargo/config.toml` gives test threads 16 MiB so the agent chain
cannot overflow them — which on its own would let that chain grow twelvefold unnoticed, and it had
already grown silently once. `scripts/stack-budget.sh` re-runs the suite at the stock 2 MiB and is
the thing that actually catches it. When it fails, shrink the chain before raising
`STACK_BUDGET_KIB`, and record the reason either way. Its threshold is calibrated per platform, so
treat a first failure on new hardware as calibration, not regression.

Settings that bound the same resource for different threads move together:
`RUNTIME_THREAD_STACK_BYTES` covers the threads the process spawns, `RUST_MIN_STACK` covers the
ones libtest spawns, and neither covers the other.

The same holds for exemptions added to automated contract or invariant guards (boundary scripts,
schema/metric/route checks): pin the exempted set bidirectionally — an explicit allowlist plus a
minimum floor on the guarded set — so future additions cannot opt out silently.

<!-- trail:start -->
## Trail — repo context graph

This repo is indexed in `.trail/cache/`: small linked markdown nodes that explain each
system and carry exact file:line spans, kept in sync with the code through git.

For ANY task here — understanding how something works, finding where code lives,
or scoping a change — get context from the graph before grepping or opening
source files. Re-ask freely (it's cheap) and reuse literal identifiers you
already have (symbol, error string, file name) as the query. New to this repo?
Run `trail map` first — a token-budgeted orientation (dir clusters, hubs,
hotspots), no LLM, no key.

- Run `trail ask "<your question>" --source` → ranked nodes with the relevant
  code spans inlined (each hit's ≤8-line crux by default; `--full` for whole
  definitions when the crux isn't enough). Match the tool to the task shape:
  for understanding or editing, the top node IS the answer — cite its
  `covers:` file:line spans and edit straight from `--source`. For
  exhaustive tasks ("every occurrence / every caller of this pattern"), ranked
  results are top-N, not complete — run `trail grep "<literal>"` instead
  (exhaustive over indexed files, grouped by enclosing symbol), falling back
  to raw `grep -rn` only for unindexed files.
- `trail skeleton <file>` → every definition's signature + span, ~10× cheaper
  than reading the file; use it to skim an API surface.
- `trail callers <symbol>` gives precomputed, exact edges — who calls this.
  Add `--direction out` for what it calls, or `--depth N` to walk
  transitively for the full blast radius. For structural questions, skip
  ranking and use this directly.
- Or browse: `.trail/cache/INDEX.md` lists every node; follow the links.
- Monorepos and folders of multiple repos rank fairly across sub-projects —
  hits carry `[scope/]` labels naming which one they're from. Narrow with
  `trail ask "<task>" --in <scope>/` once you know where you're working.

If a returned span is truncated ("+N more lines"), open the file at that exact
range before finalizing. Only open source files when a node genuinely lacks a
needed detail, and then at the exact file:line the node points to — never
re-read whole files.

After big code changes, refresh the graph with `trail build` (deterministic,
no API key, $0).
<!-- trail:end -->
