# 17 · Channel pilot

> **No backward compatibility.** Edit the init migration in place when needed. Reset incompatible databases. No backfills, dual paths or compatibility shims.

[Sequence](README.md) · [Previous 16](../../../bizi44/plans/next-level/16-channel-contract.md) · [Next 18](../../../bizi44/plans/next-level/18-joint-acceptance.md)

**First result** — `channel-pilot` compares one selected channel against the existing mix or explains a hold. Measure qualified outcomes and incremental contribution over the registered window. Requires 16. If deferred, exercise A only and leave B explicitly disabled.

## A · Demonstrate isolation

Have `nl-ads` or `nl-web` review intent, approved creative, destination, coverage, opportunity cost and stop conditions. `nl-experiments` supplies the registered comparison. Require a dedicated approved connection for this channel and a read-only readiness probe. Reuse the campaign ID. A missing grant ends with a scoped blocker. Keep Google Ads, LinkedIn and organic operations distinct even if their review steps resemble each other.

**Check A** — Run the base campaign with the new channel absent. Verify no discovery against an unconfigured endpoint, no new requests to existing providers and no invented default channel. With a fixture definition, reject an unrelated connection and unauthorized audience.

## B · Propose, observe and stop

On `nl-studio` publish one bounded proposal workflow and one read-only monitor. Route the exact decision to Bizi44. Verify the plan is still current before each new operation. Keep publication, credentials and billing in Bizi44. Read provider delivery and spend separately from deduplicated first-party outcomes. `nl-performance` compares the result with 15's next-best use of budget and recommends hold, repeat or retire.

**Check B** — Rehearse lost proposal response, provider outage, exhausted shared limit, overlapping exposure and pause of this provider alone. Resolve uncertainty through the original receipt. Verify no independent execution or budget transfer. Record the fixture and live evidence separately for 18.
