# 03 · Customer analysis

> **No backward compatibility.** Edit the init migration in place when needed. Reset incompatible databases. No backfills, dual paths or compatibility shims.

[Sequence](README.md) · [Previous 02](../../../bizi44/plans/next-level/02-customer-evidence.md) · [Next 04](../../../bizi44/plans/next-level/04-opportunity-register.md)

**First result** — `reorder-review` on `nl-insights` explains a group due to reorder and returns a candidate for campaign preparation. Track verified repeat purchases per mature eligible group. Requires the 02 fixture and [01 controls](01-workflow-foundation.md).

## A · Compare like with like

Use a read-only step to fetch one group and one equal-age comparison. Check watermark, denominator, currency, metric version and visibility. Give `nl-customers` a compact table and allowed predicates. Require a proposed rule choice, rationale, supporting references, uncertainty and next review date. `nl-performance` explains CAC, payback and observed value only where released. A projection must state its future horizon and assumptions.

**Check A** — Run scripted cases for a due group, zero denominator, censored comparison, missing spend and masked profits. Inspect the model input and run history. Reject invented product references and claims that discount exposure caused retention.

## B · Request eligible reach

Resolve the chosen rule through 02. For an authorized campaign use C2's `list_audience_sources` and `save_campaign_audience` to persist the supported rule under its purpose and current revision. Preview eligible reach through C2. Give `nl-email` exclusion totals and the next allowed step. If C2 or a confirmed source is absent return the rule proposal to staff and stop before saving an audience. Recompute before use. Retain the comparison reference for opportunity ranking.

**Check B** — Start with a synthetic 47 due and 31 eligible, withdraw one between previews and verify 30 on refresh. Refuse an expired group and a switch to an unrelated purpose. Two runs produce one recommendation. No addresses, uploads or delivery.

**Later model gate** — Backtest forecasts of next purchase, churn and LTV on time-separated cohorts against the 02 rules. Predeclare forecast error, calibration, coverage and profit measures. Reject leakage or an unmeasured improvement. Require owner review before using a new model. Keep security and eligibility decisions deterministic.
