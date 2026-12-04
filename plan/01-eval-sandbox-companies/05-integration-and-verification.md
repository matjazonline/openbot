# 05 — Integration and verification

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 01–04. Prove end to end that sandbox companies are tenant-safe, zero-egress, fair to
production workers, and round-trip cleanly through clone → edit → promote → teardown before
[02-company-evals](../02-company-evals/README.md) builds on them.

## Batch 05A — Focused checks and adversarial two-company acceptance

Record exact commands, nonzero selected/executed test counts (`-- --list` before execution),
results, and any unavailable checks per batch:

| Group | Focused test families | Additional proof |
| --- | --- | --- |
| 01 | `sandbox_model_`, `sandbox_visibility_`, `sandbox_auth_`, `sandbox_identity_`, `sandbox_quota_` | DB constraints, reserved slugs, every authority resolver behind the gate, stand-in powers, quota race |
| 02 | `sandbox_credential_wall_`, `sandbox_egress_mail_`, `sandbox_ingress_refusal_`, `sandbox_schedule_exclusion_`, `sandbox_tool_wall_`, `sandbox_model_wall_`, `sandbox_memory_wall_`, `sandbox_worker_fairness_` | Counted fake SMTP/HTTP/MCP/model/memory servers, zero external hits, per-source capacity, boundary script and its self-test |
| 03 | `sandbox_clone_blueprint_`, `sandbox_clone_stubs_`, `sandbox_clone_principals_`, `sandbox_clone_bounds_`, `sandbox_clone_procedures_`, `sandbox_clone_readonly_`, `sandbox_clone_knowledge_`, `sandbox_snapshot_instantiate_`, `sandbox_instantiate_cost_` | Zero secret copy, every omission has an outcome, unedited clone promotes as an empty plan, snapshot reproducibility, recorded cost |
| 04 | `sandbox_ui_authoring_`, `sandbox_promote_`, `sandbox_teardown_` | Browser protocol fixture, promotion preview/apply, fidelity check, TTL/delete races |
| 05 | `sandbox_e2e_` | Two-company adversarial escape, full lifecycle, teardown hygiene |

Two-company integrated acceptance (`sandbox_e2e_`, using `own_database` for global worker claims
and whole-table assertions):

- Two production companies (A and B) with real encrypted model/HTTP/MCP credentials, nested
  departments, rooms, desks, schedules, skill files, and multi-level knowledge documents.
- Clone company A into an `eval_sandbox`. Verify zero secret bytes in any row owned by the
  sandbox, that company B cannot see or touch A's sandbox even with known IDs, that a low-access
  admin of A is blocked when confidential knowledge is snapshotted, and that an admin of A who is
  demoted mid-session loses the sandbox on the next request.
- Attempt every escape inside the sandbox: send outbound email, trigger a human escalation
  notification, call an HTTP and an MCP tool against counted local servers, resolve each kind of
  credential, address SMTP and a webhook to the sandbox, leave a cloned schedule already due and
  run the materializer, run a memory step with the memory service configured, and invoke a model
  with neither scripted nor delegated authority. Assert **0 external hits** on every counted
  server and full capture in `sandbox_intercepted_effects`.
- Run saturated work across several sandboxes of company A concurrently with a company B workflow
  and assert B makes bounded progress and A's sandboxes stay within the per-source limit.
- Edit the sandbox (department charter, agent prompt, desk binding), diff against production A,
  promote through Blueprint preview → apply, assert production A reflects the approved delta with
  all credentials intact and the fidelity check reports a match, then tear down the sandbox and
  assert no row or file owned by it remains.

## Batch 05B — Final full-suite gate and operations

Run once all groups in this plan are integrated against a fresh disposable PostgreSQL database
(matching `.github/workflows/ci.yml`):

- `cargo fmt --all -- --check` and `git diff --check`
- `cargo check --locked --offline --all-targets` and `cargo clippy --locked --offline --all-targets -- -D warnings`
- `SQLX_OFFLINE=false cargo sqlx migrate run` and `SQLX_OFFLINE=false cargo sqlx prepare --check -- --all-targets`
- `scripts/test-network-isolation.sh cargo test --locked --offline --all-targets`
- `scripts/test-network-isolation.sh scripts/stack-budget.sh --offline`
- `scripts/test-network-isolation.sh scripts/lease-budget.sh --offline`
- `npm run check:css` (rebuild `assets/app.css` for any new Tailwind classes), `npm run test:run-counts`, browser protocol tests (including the new sandbox authoring browser test)
- All transport, sample, integration-docs, deploy, and key-rotation boundary scripts, plus the new
  sandbox outbound-path boundary script and its self-test.

Document in `docs/` (naming only configuration keys the app actually reads):

- who may use sandboxes, operators and stand-ins, quotas, and TTL defaults;
- the three setup classes, the Blueprint bounds that refuse a clone, and what each omission means;
- the egress rules;
- **what a sandbox cannot test:** real external services, delay-based escalation, timeouts, and
  schedule cadence (there is no simulated clock), and production memory.

Refresh the trail/graft index and keep `NO_BACKWARD_COMPATIBILITY_NOTES` in `src/main.rs` updated.

## Exit criteria

Sandbox companies are proven tenant-safe, zero-egress, non-starving, and cleanly removable under
adversarial concurrency, and a promotion is shown to leave production matching what was promoted,
giving [02-company-evals](../02-company-evals/README.md) a sound execution substrate inside the
production application.
