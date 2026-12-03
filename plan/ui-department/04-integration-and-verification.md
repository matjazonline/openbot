# Batch 4 — Integration and verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Depends on batches 1–3. This is the final implementation gate, not a record of checks already run.

## Integration and cleanup

- Register Departments in the real router, application state, module exports, and shell rail.
  Preserve authentication middleware, no-store sensitive responses, company selection, theme,
  request-error handling, and cleanup when navigating away.
- Update read-only department links from agent/desk/work contexts to the new full department
  page where appropriate. Keep configuration destinations pointing to real management forms;
  do not keep duplicate renderers or mutations for the same operation.
- Rebuild `assets/app.css` from its source with the existing npm toolchain. Extend the existing
  icon registry and JS assembly; do not add a graph/UI framework or floating CDN dependency.
- Update `docs/departments.md` with routes, direct ownership vs company totals, work not on a
  desk, attention overlap and managers' subtree attention, UTC completion windows, inspectable-desk
  permissions, the spend panel, refresh behavior, settings, and limits.
- Wire the real-markup fixture exporter and `scripts/tests/departments-browser.mjs` into CI
  and the corresponding local verification path. Keep test case names under the consistent
  `department_workspace_` prefix so focused commands exercise the intended tests.
- After implementation, run `trail build` to refresh the graph and `trail check` before review,
  commit, push, or PR. Record conflicts and resolve or explain them.
- Preserve the copied mockups as design references. Add actual implementation screenshots to
  the review evidence; do not overwrite the reference images with runtime captures.

## Required acceptance evidence

| Area | Passing evidence |
| --- | --- |
| Map | Company grouping, nested real departments, selected inspector, icons, human/AI lead avatars, per-department settings; owned desk chips and working zoom/Fit |
| Directory | Same values/selection as map; working search, stable sort, pagination, per-row settings, no-results state |
| Detail | Scoped summary, attention and work previews, About/desks panels, all five working tabs, valid review/settings/member/desk destinations |
| Counts | All six run states, parent/child deduplication, distinct attention identities and overlap, current ownership, midnight/period boundaries, retries, summary equals sum of visible cards, non-desk work excluded, exact totals despite page caps |
| Authorization | Owner/root admin/root lead/child lead/ancestor lead without desk grant/plain member/outsider; manager attention scope; spend panel managers only; private desk; hidden ancestor; foreign company/department/desk/run; no count or avatar leakage; removal during refresh |
| Refresh races | Reversed selection responses, old company response, poll overlapping tab/search change, late response after navigation, no duplicate timers, errors and reconnect recovery |
| Accessibility | Semantic headings/table/list, visible focus, named icon buttons, keyboard menus/tabs/zoom, no color-only status, reduced motion, 200% zoom, menu focus restoration |
| Responsive/theming | Screenshots at 1600×1000, 1024×768, and 390×844; computed field/focus styles in both themes; no body overflow |
| Scale | More than 100 departments, deep eight-level tree, paged large rosters/desks/activity, bounded previews, visible truncation, query-count and EXPLAIN evidence |
| Honest states | Root-only company, no lead/avatar, no work/desks/activity, no search hits, unavailable source action, initial load failure, stale refresh, revoked authorization |

Use fixtures matching the reference's four departments for visual comparison and separate fixtures
for correctness cases. Captures must come from rendered application pages. Assert stable layout
and behavior, not exact generated pixels or fictional portrait identities.

Readiness requires the ability to click every visible control. The mockup's illustrative global
search/footer are not grounds to add unrelated functionality or leave fake input controls.

## Focused preflight

After the final UI changes, rerun only affected focused tests and the new browser suite. Confirm
each filter lists actual tests; a command that matches zero tests is not passing evidence.
Review generated CSS and SQLx cache diffs. Use genuine database-backed tests, never
`ALLOW_MISSING_DATABASE_URL=1` as a substitute.

## Final full-suite gate (once after implementation)

Prepare dependencies and **dedicated disposable** schema/test databases with a role allowed to
run the repository's database/performance fixtures. Do not point test support at a development
or shared server database, and do not reset anyone else's data. Use the environment-specific
setup instructions already established for the machine rather than inventing credentials.

Run the repository local gate:

```sh
DATABASE_URL="$UI_DEPARTMENT_SCHEMA_DATABASE_URL" scripts/check.sh
```

It creates its own isolated test database and includes formatting, offline all-target compilation,
Clippy, migrations, SQLx metadata validation, source-module reachability, database-backed tests,
and the stack budget. Do not bypass failures or raise existing stack/resource bounds to make the
new path pass.

The local script does not currently mirror every job in `.github/workflows/ci.yml`. Also run
the new department browser fixture export and browser tests, existing browser regressions affected
by shell/navigation changes, and retain the complete required CI results. Wire the new suite into
both local and CI entry points so it cannot be silently omitted.

At minimum the final evidence must explicitly contain these commands/results, whether invoked
by the script or separately:

```sh
cargo fmt --all -- --check
git diff --check
SQLX_OFFLINE=true cargo check --locked --offline --all-targets
SQLX_OFFLINE=false DATABASE_URL="$UI_DEPARTMENT_SCHEMA_DATABASE_URL" cargo sqlx migrate run
SQLX_OFFLINE=false DATABASE_URL="$UI_DEPARTMENT_SCHEMA_DATABASE_URL" cargo sqlx prepare --check -- --all-targets
SQLX_OFFLINE=true TEST_DATABASE_URL="$UI_DEPARTMENT_TEST_DATABASE_URL" cargo test --locked --offline --all-targets
node --test scripts/tests/departments-browser.mjs
```

Do not rerun the whole Rust suite separately merely because the checklist repeats the command
already executed successfully by `scripts/check.sh`. Add the new fixture exporter before the
browser invocation and document its actual environment variables. Verify compiled CSS via the
existing working-tree comparison/local gate and the CI generated-CSS check.

If any required environment, browser, database, or CI check is unavailable, record it as NOT RUN
with the concrete reason and exact remaining command. Do not claim complete verification.
After a fix, rerun affected checks; repeat the full gate only when its impact warrants it.

## Evidence record and release condition

During implementation, append one concise batch record containing changed behavior, commands,
exit results, unavailable checks, query plans where relevant, and screenshot paths. Keep evidence
local to this plan and free of credentials, email bodies, or private work data. Do not invent
successful test results in advance.

The feature is complete only when the three reference flows work with authorized persisted data,
all settings/review destinations are real, the acceptance matrix is demonstrated, and the final
gate is green. Creating this plan or the prior PNG mockups does not satisfy that implementation
condition.

