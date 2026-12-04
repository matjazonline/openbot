# Review Findings — `12R-P02`

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

No actionable defects were found in `12R-P02`. One optional observation is recorded below.

---

## `12R-P02-B1-R1-S1` — Minor doc-comment overstatement on Check 3 test (`relay_level_integration_tests.rs:320-321`)

- **ID and context:** `12R-P02-B1-R1-S1` · 2026-12-04 · `implement-neon-reviewed-2-4` · [TASK.md](TASK.md) / [REVIEW.md](REVIEW.md) · batch `12R-P02-B1` · batch review `12R-P02-B1-R1` · note `12R-P02-B1-R1-N1` · Gemini 4 Neon (High) · `12R-P02` · `/Users/mac02/orca/workspaces/openbot/plan08_ph1` · `b3904941` / digest `2c645825437478e321696fca7a051cbbd04f4ec10d779e54f0580aac7c79e032`.
- **Classification:** **Optional suggestion** · **low** · comment accuracy (non-blocking).
- **Evidence:**
  - The doc comment on `relay_level_integration_readme_sales_to_finance_example_end_to_end` (`src/adapters/persistence/workflow/relay_level_integration_tests.rs:320-321`) and `TASK.md:26` state *"readable by Finance level-3 viewer (restricted for level-2 viewer)"*, whereas Check 3 targets `AddressTarget::Principal(finance_principal)` and does not call `get_thread_history` for level-2/level-3 Finance viewers — that exact assertion is already exercised in Check 1 (`relay_level_integration_every_level_reader_agrees_across_a_relayed_hop`, `relay_level_integration_tests.rs:156-195`) on `finance_desk` (as well as in `relay_level_carry_tests.rs`).
  - Optional: trim that phrase from the Check 3 doc comment if touching the file later; no verification gap exists.
- **Instruction lesson:** No instruction change supported.
- **Resolution history:**
  - 2026-12-04 (`12R-P02-B1-R1`): **Open** (optional; does not block `12R-P02-B1` acceptance).
