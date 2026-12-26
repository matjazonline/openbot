# Google Sheets verification

All five phases of the [plan](README.md) passed review. Commit `6e7ea4d4` retains the
original phase records, review decisions and detailed logs.

| Phase | Accepted review | Scope |
| --- | --- | --- |
| 1 | `GS-P01-B1-R2` | Personal OAuth connection and Google Picker |
| 2 | `GS-P02-B1-R2` | Department access and per-file tool grants |
| 3 | `GS-P03-B1-R2` | Named spreadsheets, compilation and publication |
| 4 | `GS-P04-B1-R1` | Dispatch, recovery and reconciliation |
| 5 | `GS-P05-B1-R2` | Authoring and end-to-end workflows |

## Verification on 26 December 2026

- The recorded `./scripts/check.sh` run failed. Follow-up checks passed offline compilation,
  Clippy, fresh migrations, SQLx metadata verification and 69 browser tests. The database
  suite passed all 28 Sheets tests then present. Seven other tests failed in the external
  gateway and Cloudroom. PostgreSQL entered recovery during the stack check.
- On `0bc7606b`, `cargo test --locked --offline --lib sheets` and
  `scripts/test-network-isolation.sh scripts/stack-budget.sh --offline sheets` each passed
  all 29 tests on fresh databases, including the latter run at 2 MiB. Formatting, offline
  all-target compilation, integration boundary and documentation checks, and `trail check`
  passed. The full suite was not rerun on this revision.
- The tests used local fixtures. Live OAuth, Picker, sharing, token renewal and read-back on
  private Google files remain unverified.
