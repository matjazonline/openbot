# 04 Integration and verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

The Building view is proven in a real browser against a real database, production is measured to
serve browsers over HTTP/2, the documentation describes what was built, and the full suite passes
once. Last of four batches; see the [README](README.md).

## Batch 04A Browser proof

Extend `scripts/tests/departments-browser.mjs` and its fixture company.

| Area | What is proven |
| --- | --- |
| Growth | A company with 3 departments has one office floor; adding the ninth office adds a floor; the lift lists them |
| Grouping | A new sub-department appears beside its parent and later offices move up |
| Authority | A plain member sees offices and no work; a manager sees work for inspectable desks only; an unreadable desk cannot be opened |
| Seats | One agent on two desks is two seats, counted as one agent and two seats |
| Live | A run started in the fixture lights its desk and seat without a reload; finishing it clears them |
| Recovery | Dropping the stream shows the shell's "Live updates paused" notice and reconnecting restores state |
| Navigation | Drag, zoom, fit, lift, Back and Forward, refresh, selection kept across updates |
| Fallback | With the 3D context disabled, the list is shown and every link works |
| Motion | With reduced motion requested, no figure moves |

The test browser draws with software rendering. This was measured locally with the repository's
Playwright; confirm it in CI in this batch, and if CI cannot create a 3D context, run the state
assertions against the list fallback there and say so in the record.

Capture one screenshot of each zoom range from the running application for the record. They are
evidence, not assertions.

## Batch 04B HTTP/2 in production

Decision 8 relies on production serving browsers over HTTP/2. Measure it; do not assume it.

1. Against the production hostname: `curl -sI -o /dev/null -w '%{http_version}\n' https://<host>/`
   must print `2`. Record the command, the host and the result in the phase record. The app name in
   `fly.toml` did not resolve as a public host when this plan was written, so use the real one.
2. If it prints `1.1`, turn on HTTP/2 at the proxy that terminates TLS, not in the application.
   Check the proxy's current reference for the setting before changing `fly.toml`, measure again,
   and record both results.
3. The application's own listener is unchanged. Local development stays on HTTP/1.1, where a
   browser allows about six connections per site across all tabs; note that in the developer
   documentation instead of working around it.
4. Deployment documentation must describe only what was measured, and must name only configuration
   the deployment actually reads.

## Batch 04C Documentation

- `docs/departments.md`: the Building view, what an office, desk, seat and light mean, who sees
  work, and that outside workers and idle wandering are decoration.
- The developer documentation: the scene kit as the single place for the look, how to re-render
  the plan's images, and the HTTP/1.1 note above.
- Record the dependencies: the pinned three.js files, their version and where they are loaded;
  and the Polyfork models, with the licence they are taken under and the credit line.

## Final gate

Run once, after all batches, and record every command and result. Report any check that could not
run; do not claim full verification without it.

1. Formatting and offline compilation.
2. Migrations on a fresh database. This plan adds none; the check proves that.
3. The database-backed test suite and `scripts/stack-budget.sh`.
4. `npm run check:css`, `npm run test:departments` and `npm run test:run-counts`.
5. `scripts/check-integration-docs.py` and the content-policy tests.
6. `scripts/check.sh` as the single entry point where it covers the above.

After fixes from this gate, rerun the affected checks, and the full suite again when a fix touches
shared code.

## Limits and what guards them

| Limit | Value | What fails first if it is outgrown |
| --- | --- | --- |
| Offices per floor | 8 | Layout unit test for the ninth office |
| Desks drawn per office | 6 | Projection test asserts the reported remainder |
| Seats drawn per desk | 3 | Projection test asserts the reported remainder |
| Moving figures | 40 | Browser test counts moving figures on a crowded fixture floor |
| Model files | 64 files, 16 MiB | Model inventory test |
| Changed desks per read before one `floor` event (`05`) | 20 | `building_stream_sends_one_floor_event_when_more_than_twenty_desks_change` asserts one `floor` event above `FLOOR_RESYNC_AFTER` |
| Spacing between stream reads (`05`) | 250 ms | `the_building_stream_timing_is_the_one_its_limits_list` asserts `BUILDING_REFRESH`; `continuous_wakes_never_start_reads_closer_than_spacing` proves the scheduler holds reads that far apart |
| Stream recheck (`05`) | 30 s | `the_building_stream_timing_is_the_one_its_limits_list` asserts `BUILDING_REFRESH`; `the_debounce_holds_a_burst_in_one_pass_and_records_lag_and_recheck` sees the recheck pass 30 s after the stream opens on it, and the stream recheck tests inject a short interval to prove what a recheck sends |

Raising any of these needs the reason recorded and its test updated in the same change.

*Amended by `05-review-fixes.md` 05A.2:* the row "Desks per coalesced window | 20" is gone with the
`Coalescer` it guarded; the changed-desks row above carries the same limit for the read that
replaced it.
