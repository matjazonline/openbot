# 07 · Offer design

> **No backward compatibility.** Edit the init migration in place when needed. Reset incompatible databases. No backfills, dual paths or compatibility shims.

[Sequence](README.md) · [Previous 06](../../../bizi44/plans/next-level/06-incentives-and-rewards.md) · [Next 08](../../../bizi44/plans/next-level/08-funnels-and-experiments.md)

**First result** — `offer-comparison` returns a reviewable discount proposal or a no-change recommendation. Track additional units needed to preserve profit and later measured contribution per eligible buyer. Requires 06.

## A · Assemble comparable choices

On `nl-growth`, let `nl-opportunities` select one allowed opportunity. Fetch regular price and bounded alternative quotes through Commerce. Compare a discount with a bundle or shipping threshold under identical horizon, product, currency and quantity assumptions. Use server-calculated margin and minimum volume. Include the cost of rewarding buyers who would have paid full price. Compare required units with stock, service and cash limits.

**Check A** — Replay the 06 €100 fixture. Demand can rise 20% at most. Reject the 10% discount as a profit-preserving plan under those assumptions. Test a feasible alternative, unsupported stacking and a missing cost. A model-supplied price cannot override the quote.

## B · Hand off exact terms

`nl-campaigns` requests a draft under the authorized policy. Pin the quote and expected revision. Wait for native review, then refresh validity before passing the reference to `nl-creative` and the C2 planner. Block outdated creative and stop affected preparation if stock, capacity or commercial approval changes. Keep offer issuance with the native sales path.

Model loyalty and referral ideas through the same quote flow. Track reward cost, maturity and return exposure separately. Route the eligible treatment and comparison to 08–09 after those steps land. Until then label comparisons as forecasts.

**Check B** — Exercise two same-intent runs, a lost draft reply, review refusal, expired coupon, stale approval and returned referral. Verify a single draft, zero grants of credit by agents and zero sends. Hand the experiment team a regular-price control and an approved candidate.
