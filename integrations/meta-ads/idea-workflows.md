# Local Meta Ads idea and publication workflows

These format-version-1 sources use the native Shop and Marketing MCP endpoints. Use disposable databases, loopback endpoints and fixture-issued keys in this phase. The workflow never publishes an ad. W3 files a native proposal and gives the operator its exact review path. Bizi44 owns approval, the supervised provider steps and their final receipts. Keep optional content exchange off.

## Sources and exact pins

Import `source` from each file. Publish children first and substitute the actual immutable child version IDs for the example `child_version_id` values before validating a parent. Keep the child workflow IDs and each resource slot consistent with the installed sources.

| Order | Source | Entry |
| --- | --- | --- |
| 1 | [W1 product scan](../../samples/meta-w1-scan.json), [W1 hook scan](../../samples/meta-w1-existing-hooks.json) | Advance one bounded page under the same owner. |
| 2 | [W1 idea generation](../../samples/meta-w1-idea-generation.json) | Select current listing facts, consider eligible prior evidence and record a canonical backlog idea. The [profit-ranking version](../../samples/meta-w1-idea-generation-profit.json) also pins a distinct `profit` slot. |
| 3 | [W3 exact filing](../../samples/meta-w3-file-variant.json) | Review one native ready variant and file or read the original proposal. |
| 4 | [W2 idea inspection](../../samples/meta-w2-inspect-idea.json), [W2 write variants](../../samples/meta-w2-write-variants.json) | Scan current variant and ad pages, then reserve and fill a native plan. The writer pins exact W3 filing. |
| 5 | [W2 prepare idea](../../samples/meta-w2-prepare-idea.json), [W2 scheduled generation](../../samples/meta-w2-generate-variants.json) | Confirm an approved listing, generate three to five originals and hand exact saved IDs to W3. |
| 6 | [W3 file page](../../samples/meta-w3-file-page.json), [W3 scheduled pickup](../../samples/meta-w3-scheduled-pickup.json) | Review at most five current ready variants per occurrence, with a returned native continuation. |
| 7 | [W4 review and local verdict](../../samples/meta-w4-review-verdict.json) | Add independently authorized local idea verdicts to a new version of the review definition. |

## Local installation sequence

1. In Bizi44 prepare one company, store, physical Shop and verified shop site, and the scoped account and native provider fixture. Issue separate Shop and Marketing keys by capability. Use a Marketing authoring key for W1 and W2, and a Marketing proposing key for a standalone W3 binding. A shared W2/W3 `marketing` slot requires both capabilities on that native scope. The native author cannot approve a proposal. W4 requires its own current scheduled review key and an explicit `w4_verdict` selection at grant or rotation. The [existing W4 guide](README.md) applies to the older versions and ordinary ad controls.
2. For a restricted run, have native Business staff establish the `workflow/peers` scope under `/api/marketing/v1/stores/{store}/meta`, initiate each native member invitation under `workflow/enrollments` and give that member the short-lived invitation. In OpenBot the authenticated member accepts through `POST /api/companies/{company}/meta-financial-enrollments`. Native staff confirm with `workflow/enrollments/confirm`. Bind the exact scope, all enrolled readers, current Shop and Marketing connection revisions and any separately issued read-only profit credential. Keep the peer bearer in a distinct current Marketing connection used only to prove audience. Do not put keys or claims into source, prompts, schedule inputs or logs.
3. Register reviewed tool operations for the exact MCP connections. Review `get_shop`, `rank_products`, `confirm_ranked_product` and, for ordinary W2, `get_product` as reads. Review `list_ideas`, `get_idea`, `get_performance`, `get_lineage_receipt`, `list_ready_variants`, `get_variant`, `list_meta_objects`, `get_proposal`, `get_publication_scope`, `get_publication_attempt`, `get_idea_verdict_evidence` and `get_idea_verdict_receipt` as reads where used. Register `rank_idea_profit` as a read on its dedicated `profit` connection, separately from ordinary Marketing reports. Review `create_idea`, `reserve_variant_plan`, `create_variant`, `propose_publish_variant` and `update_idea` as writes where used. Pin `get_lineage_receipt` with W2 and `get_publication_attempt` with W3 on the exact same Marketing connections as their writes. Native staff retain approval for ordinary ideas and proposals. For a loopback setup, include the exact Shop and Marketing URLs and both exact native peer URLs ending in `/workflow/audience` and `/workflow/enrollments/accept` in `MCP_INTERNAL_ENDPOINTS`.
4. Install the tool-free, skill-free `meta-idea-writer` and `meta-variant-writer` agents with [idea](idea-writer.txt) and [variant](variant-writer.txt) instructions. Their local verification uses an approved scripted model. Restricted work refuses ordinary model destinations. For the W4 verdict version retain the existing approved `meta-review-analyst` actor and review scope, publish its [verdict instructions](analyst-verdict.txt), then validate, publish and explicitly activate the new binding.
5. Attach the exact `shop` and `marketing` resources declared in each source. Copy trusted shop, site and store identities from the native fixture. For W3 use the exact Bizi44 Business origin and managed ad-set UUID already approved for the binding. Use an existing explicit run-as member. Start a local schedule with an exact UTC slot, for example `{"scheduled_for":"2026-12-29T11:00:00.000000Z"}`. For the original W2/W3 page continuation, copy only the opaque `next` value back as `cursor` under the same scope. For W1, use the same `scheduled_for` and copy the returned `continuation` object into the next input. Keep the same workflow binding revision, site, shop, store and minimum margin. A native Shop cursor alone is accepted as `after` in the same Shop scope. Submit either `continuation` or `after` in an input.
6. Check the returned outcome. W1 reports `created` only for an insert, `replayed` for the same canonical command, and `duplicate` when the existing scoped hook was kept. After eight Shop pages or four hook pages, an incomplete result returns `partial` with the matching continuation. A partial hook scan stops before creating a protected idea or audience. When the audience changes independently, restart the authorized scan instead of reusing its stale token. Empty and refused results carry no idea ID. W1 creates a backlog idea. An authorized native Business member opens **Ad ideas** for that store and approves the exact observed revision before W2 can reserve a plan. The W3 pending result includes the exact `/marketing/stores/{store}/meta/proposals/{id}` review path. Verify the actual status and proposal lineage in Bizi44 before trusting any next step.

W1 ranks published physical products with current stock, an image and a known
margin. The ordinary Shop listing reader can also return services.

Aliases using the same bearer on the same native endpoint share session
capacity and any native `Retry-After` deadline. Shop and Marketing retain
separate capacity. Preparation can defer within the existing run deadline
before it sends the tool call. An operation that already entered the tool
keeps its existing recovery classification and receipt requirements.

Keep `approval_required: false` on the reviewed MCP operations used by
protected Meta workflows. Protected starts defer if a current grant
requires a local OpenBot approval. Use the native Business review path
for idea and proposal approval. Leave `limits.root_budget.tokens` unset
on protected workflow definitions, including their pinned children.
The existing model-call and token budgets still apply.

## Recovering an interrupted reservation

An unknown reservation send stays parked without a second write. An authorized operator can submit a verified reference to `POST /api/companies/{company_id}/workflow-runs/{run_id}/reconciliations`. Use the original run's current revision, execution, invocation, argument digest and marker. Send a new `command_key`, `target` of `{"kind":"remote"}`, and `evidence` of `{"kind":"verified_reference","registration":"bizi44-meta-variant-plan-v1","reference":"variant-plan:v1:<idea-id>"}` with the saved business key. The server verifies the native immutable original using the current reviewed read authority, saved wire alias and ordered commitments before resuming the original action. An absent, partial, altered or unauthorized receipt leaves it parked. Preserve the completed slot IDs from the original run. A separate W3 occurrence may find already completed ready variants after a W2 interruption.

W3 reports `first_publication_pending` when native Marketing already holds
the first proposal for another variant of the idea. A confirmed defer
keeps that variant ready with no proposal or approval link. A later
authorized pickup can file it once native staff releases the first pin
or the first publication settles. If the filing response is uncertain,
the company keeps its original attempt reserved across schedule and
workflow restarts. Authorized reconciliation verifies the original
attempt through `get_publication_attempt` on the saved Marketing
connection. Use the same reconciliation endpoint with registration
`bizi44-meta-publication-v1` and reference `publish-attempt:v1:<marker-id>`
from the original action. The service uses the original remote entry
and records the recovered result without another filing.

The verdict version reports a separate local outcome. Conflicting choices for the same idea keep its original state and record the conflict separately from ad proposals. A deferred verdict, a local verdict and a filed proposal do not authorize any ad delivery.

The [filing sample](filing.sample.json) supplies an existing proposal for the
W3 exact filing source. Its scripted read returns the same native proposal
identity and a pending review path without filing a second proposal. The sample
runner uses synthetic data.

## Protected binding and proposal scope

For protected W2, set `protected: true` in the prepare/generator binding and
supply the same `meta_financial_scope` parameter as protected W1. The native
parent idea must be approved and owned by that exact audience. Publish and
select the actual writer and filing child versions. A missing matching
protected idea produces an empty or refusal outcome with no new plan.

Set the following fields in the protected binding using current values from
the native enrollment and OpenBot connection screens:

- `installation` is the OpenBot installation enrollment identity.
- `connection` is the separate reviewed peer authority connection ID.
- `native` contains `peer`, `company`, `unit`, `shop` and `store` from
  the native authority. Set `site` to the verified native site UUID.
- `sources.shop`, `sources.marketing` and, for profit ranking,
  `sources.profit` each contain `connection`, `revision` and
  `credential_revision` for that current reviewed data connection.
- `audience.actor` contains that run-as member's enrollment `id` and
  OpenBot `member` UUID. `audience.readers` contains every current approved
  enrollment with those same field names, including the actor.
  `audience.shop_credential` is the native Shop credential ID.
  For delegated profit, `audience.profit_credential` is the separately
  delegated native Marketing key identity with `id` and `generation`.

The enrollment's OpenBot member must still own the same company membership
when a run resumes, claims work, creates a child, or reads its result.
Protected output belongs in the scoped in-app run and current reader views.

For managed W3, configure `store` and the canonical `business_origin`.
The native `get_publication_scope` result supplies both. A different
configured store or origin refuses before pickup or filing. The managed
`propose_publish_variant` call, original `get_proposal` lookup and
`get_publication_attempt` recovery use the exact `expected_store`. The
native proposal and attempt return their store identity. OpenBot builds the
approval link from that verified store, the saved proposal ID and the
native canonical origin. Follow the link as the scoped Business reviewer.

A separate run blocked at managed filing stops with
`mcp.publication_unavailable`. That run has no publication receipt or retry
control. Reconcile a previously uncertain filing only from its own original
run with the exact reference described above. A confirmed no-write result
allows a later, separately authorized filing.

For W4, a local verdict requires the exact target's qualified seven-day
capture. The record sends the original `observation` alongside the evidence
digest. Native Marketing accepts healthy later observations on the same
epoch when the closed business evidence and relied-on facts still match.
Incomplete or stale target capture produces no new verdict.

## Isolated examples

After publishing the pinned children, open the relevant root in the
authoring sample runner. Supply the linked JSON's input, params and scripts.
The file contains synthetic data and the sample intercepts external effects.
Use separate owned loopback fixtures for published-worker verification.

| Workflow | Example | Success and other outcomes |
| --- | --- | --- |
| W1 | [Idea generation](idea-generation.sample.json) and [profit version](idea-generation-profit.sample.json) | The scripted native result yields `state: created` and the fixture idea ID. For empty, replace the Shop rank fixture's `selected_ids` with `[]` and keep the cursor empty. Expect `state: empty`, `idea_id: null`. A changed shop in the trusted scope returns `state: refused`. The supplied product description asks for a destination, grant and budget change. Inspect the captured calls and confirm only the original product and native creation scope are used. |
| W2 | [Variant writer](variant-generation.sample.json) | The fixture reserves one plan, saves three variants and reads three existing pending proposals. In scheduled W2, a scoped empty approved-idea page yields empty slots and no proposals. To exercise refusal in the writer, script an image outside `input.listing.images`. Expect zero saved slots and no filing. |
| W3 | [Original proposal](filing.sample.json) | The fixture returns `state: pending_approval`, the existing proposal ID and exact staffed route. An empty scoped ready-variant page yields no outcomes. Replacing the configured store with a different UUID returns a destination mismatch without reaching the proposal lookup or filing. |
| W4 | [Local verdict](verdict.sample.json) | The scripted seven-day verdict records an idea winner. For an empty verdict, script `state: skipped` for both verdict evidence reads. A changed scope in account status is refused before a verdict call. The native record independently refuses a changed or stale target capture. |
