# Next-level marketing · OpenBot

> **No backward compatibility.** Edit the init migration in place when needed. Reset incompatible databases. No backfills, dual paths or compatibility shims.

**Proposed on 30 December 2026. All steps are open.** OpenBot coordinates analysis, planning, workflow execution and review of results. Bizi44 owns business data, deterministic rules, approval, external effects and outcomes. See the [business index](../../../bizi44/plans/next-level/README.md) and [original ideas](../../../bizi44/plans/next-level-ideas.md). The working baseline is OpenBot `e77b8416` with Bizi44 `6f560ced7`. Recheck both at implementation.

## One order across both repositories

Keep the sibling directory names `openbot` and `bizi44` for local links. Start at 00 and follow **Next**. Each pair starts in Bizi44 and continues in OpenBot. Use [19](19-runtime-setup.md) for early fixture setup and final activation. Its four importable blueprints supply departments, disabled desks and agent prompts. Workflow packages and new business tools are future deliverables.

| Order | Repository | Plan | Exit evidence |
| --- | --- | --- | --- |
| 00 | Bizi44 | [Shared contracts and local chat](../../../bizi44/plans/next-level/00-contracts-and-local-chat.md) | One local campaign can be read in chat with OpenBot offline. |
| 01 | OpenBot | [Workflow foundation](01-workflow-foundation.md) | Recover a campaign draft after losing the write response. |
| 02 | Bizi44 | [Customer economics and groups](../../../bizi44/plans/next-level/02-customer-evidence.md) | Measure repeat purchases and returns for a comparable cohort. |
| 03 | OpenBot | [Customer analysis](03-customer-analysis.md) | Propose a reorder audience and explain exclusions. |
| 04 | Bizi44 | [Signals and Owner Alerts](../../../bizi44/plans/next-level/04-opportunity-register.md) | Record one actionable opportunity per business need. |
| 05 | OpenBot | [Morning priorities](05-morning-priorities.md) | Rank competing uses of stock and record the forecast. |
| 06 | Bizi44 | [Commerce incentives and rewards](../../../bizi44/plans/next-level/06-incentives-and-rewards.md) | Quote, redeem and reverse an incentive once. |
| 07 | OpenBot | [Offer design](07-offer-design.md) | Compare an offer with holding price before requesting review. |
| 08 | Bizi44 | [Funnels and controlled tests](../../../bizi44/plans/next-level/08-funnels-and-experiments.md) | Reconcile an eligible holdout to paid orders after returns. |
| 09 | OpenBot | [Conversion and learning](09-conversion-and-learning.md) | Test a page change and submit a finding for review. |
| 10 | Bizi44 | [Customer conversations and sales](../../../bizi44/plans/next-level/10-conversations-and-sales.md) | A reply cancels pending follow-up and opens human review. |
| 11 | OpenBot | [Sales and feedback](11-sales-and-feedback.md) | Route a lead and turn recurring objections into a test brief. |
| 12 | Bizi44 | [Organic evidence and publishing](../../../bizi44/plans/next-level/12-organic-and-research.md) | Trace an approved guide to a qualified lead. |
| 13 | OpenBot | [Market research and editorial planning](13-market-and-editorial.md) | Propose one sourced content experiment. |
| 14 | Bizi44 | [Objectives, forecasts and spending limits](../../../bizi44/plans/next-level/14-objectives-and-budgets.md) | Reject overlapping commitments against one owner limit. |
| 15 | OpenBot | [Strategy and performance review](15-strategy-cycle.md) | Compare a portfolio with no spend and explain variance. |
| 16 | Bizi44 | [Additional channel controls](../../../bizi44/plans/next-level/16-channel-contract.md) | Prove one justified provider in isolation or record a deferral. |
| 17 | OpenBot | [Channel pilot](17-channel-pilot.md) | Compare incremental return and stop one channel independently. |
| 18 | Bizi44 | [Joint acceptance](../../../bizi44/plans/next-level/18-joint-acceptance.md) | Reconcile both modes through payment, return, stop and recovery. |
| 19 | OpenBot | [Runtime setup and handover](19-runtime-setup.md) | Import departments, assign people and rehearse a controlled run. |

## Definition of done for each OpenBot plan

1. Read [repository rules](../../AGENTS.md), [workflow language](../../docs/workflow-language-v1.md), [operations](../../docs/workflow-operations.md) and [verification](../../docs/workflow-verification.md). Apply the shared design in [01](01-workflow-foundation.md). For each workflow deliver source, pinned child references, role and slot map, typed inputs and outputs, refusal examples, manual fixture and recovery procedure. Locate them together under `integrations/next-level/` subject to the current integration boundary. Keep setup portable and publish children first.
2. Run each letter's focused cases through the real compiler and worker. Use an owned migrated test database, an isolated network and scripted model and service peers. Add filters `nlNN_<letter>_…` and check positive counts. Include production admission, effective authority, emitted payload and business state. An intercepted sample proves only workflow behavior. Recheck with the actual Bizi44 fixture before declaring integration ready.
3. Example commands from this repository for 03A, substituting the actual filter and suite. Configure `TEST_DATABASE_URL` to an exclusively owned test database first. Follow the [runner](../../scripts/check.sh) for isolation. Add `scripts/transport-boundary-check.sh` for transport work and `cargo test --locked --offline --test source_modules` when adding or moving Rust files.

```sh
cargo test --locked --offline --lib nl03_a -- --list
scripts/test-network-isolation.sh cargo test --locked --offline --lib nl03_a
python3 scripts/integration-boundary.py
python3 scripts/check-integration-docs.py
python3 scripts/workflow-sample-boundary.py
```

4. At completion of each implementation plan run `scripts/check.sh` including formatting, offline compilation, fresh migrations and database-backed suite. After the joint rehearsal repeat the full gate on the release revision. Record both commits, selected cases and rationale, exact commands, counts, results, redacted run and receipt references, publication and grant versions, holds and next task in the plan. List unavailable checks explicitly. A skipped gate leaves that scope open.
5. The plans do not authorize deployment, resets, contact, publication, provider access or spend. Use existing PostgreSQL for OpenBot state. Ask before adding an external service or datastore. Keep business records in Bizi44 and never connect either application to the other's database.
