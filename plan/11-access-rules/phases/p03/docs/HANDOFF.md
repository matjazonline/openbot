# 11A-P03 handoff

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## State (2026-12-03): p03 accepted in phase; p01–p03 committed, merged with main and pushed

- **Phase.** p03 (requests between units) of plan 11, workflow implement-opus-reviewed-2_4, records
  `plan/11-access-rules/phases/p03/docs/`.
- **Acceptance.** B (Fable 5.2, high effort, agent `a5d8041a0d7a0f611`) `11A-P03-B1-R3` **PASS** at digest
  `1a89331e365c441a33050dfa85f7fec099cfa110bc2276acee2213f9bc6fa08e` (HEAD `a5c98fb3`, exclusion
  `plan/11-access-rules/phases/p03/docs`), gate `11A-P03-D1` revision 5. Root recomputed the digest: equal.
  p01 (`0edf5d38…`) and p02 (`ef7d0ba0…`) were accepted earlier.
- **Commits.** `b517cdad` commits p01–p03 on `plan08_ph1`. The merge of `origin/main` (`bc7696ed`: the
  ui-department ws2 workstream and the building-3d and customer-records plans) follows it; see "Merge with main".
  The user asked (2026-12-03): "when phase 3 complete write handoff, push to main and stop".
- **Not committed, on purpose.** `.trail/learnings/2026-12-03-messages-between-agents-are-capped-at-mac02.md`
  (learning `l-3045b61f`): the user chose not to commit it. It stays untracked in this worktree.

## Merge with main

`origin/main` had 14 commits this branch lacked. This branch had plans 09 and 10 and plan 11 p01–p03, none on
main. Conflicts and resolutions:

- Both-sides additions kept: `src/application/mod.rs`, `src/infra/setup.rs` (blueprint and department-workspace
  wiring), `src/main.rs` (`NO_BACKWARD_COMPATIBILITY_NOTES`: plan 12 and the ui-department and building-3d plans),
  `src/adapters/http/app_state.rs`, `scripts/check-support.sh`, `scripts/check.sh`, `.github/workflows/ci.yml`
  (room and departments browser protocols both run), `src/adapters/http/pages/mailbox.rs` (both scripts; the
  rail has 13 destinations; both sections in the shell match).
- `company_departments.rs`: plan 09's desks-and-rooms card kept; main's `id="department-desks-card"` added to it
  (the workspace's settings-anchor test needs it).
- `ui_departments_tests.rs`: both new tests kept whole.
- `assets/app.css`: rebuilt from the merged sources (`npm run build:css`; `scripts/check-css.sh` clean).
- Semantic joins the compiler found:
  - Main added a department `icon`. Blueprint apply passes `icon: None`: the default icon for a new unit, the
    icon left as it is on an edit. The field-coverage tests list it as excluded. **Follow-up:** the blueprint
    document does not carry a unit's icon; add it to the format (and `docs/blueprints.md`) in a later phase.
  - Main's paged `desk_page` (Departments workspace) predates rooms. It now lists desks only (`kind = 'desk'`),
    keeping its meaning, and sets `DepartmentDesk.kind`.

Checks on the merged tree (fresh DBs `openbot_merge11_mac02_test`, `openbot_merge11sqlx_mac02`): offline build of
all targets, fmt, clippy (one pre-existing warning, `attribution/mod.rs`), `cargo sqlx migrate run`,
`cargo sqlx prepare --check -- --all-targets`, CSS check, and the full suite (`cargo test --locked --offline
--all-targets`, `logs/11A-P03-merge-full-suite.txt`); results in TASK status.

## Next (when work resumes)

- Plan 11 **p04** (authority corrections), then **p05** (integration and final verification). Carried to p05
  by B: the full suite and `scripts/stack-budget.sh` at the final artifact; the declared proof gaps (the worker's
  retry after a superseded relay commit end to end; the publication recheck through approval); the unit page in a
  browser; notice `11A-C001` verification (request rules in blueprints); the blueprint icon follow-up above.
- Plan 12 (relay levels) is written and registered and depends on plan 11.
- Read `plan/11-access-rules/COORDINATION.md` (revision 6) and the README rulings first.

## Environment

- Worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, toolchain 1.95.0, target
  `scratchpad/target-b3` (session scratchpad; rebuild elsewhere if gone).
- `DATABASE_URL` `openbot_p09p01_mac02`; test DB for p03 `openbot_p11p03_mac02_test`; merge DBs above. Do not run
  `scripts/reset-db.sh`. A fresh test DB is needed after any init-migration edit.

## User answers on record (2026-12-03)

- Builder's reach: option (a), a root-homed Builder works where its person manages (README ruling).
- U2's replacement by request rules accepted; `channel.call` and `message.send` both stay.
- Calls to public desks: option (b), callable at level 0 without a rule (README ruling, gate r5).
- Stale test DBs `openbot_p11p01/p02/p02b_mac02_test` dropped.
- Told: `message.send` to another unit's members-only desk needs a rule; a system-authored step cannot send into a
  room; a relay whose producer run was retired before it is refused.
