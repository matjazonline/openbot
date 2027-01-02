# Local Meta Ads performance review

W4 runs a scheduled review against Bizi44's native Marketing and Shop MCP
endpoints. Use this recipe with disposable local data, loopback endpoints,
scripted model and Graph fixtures, and fixture-issued bearer keys. The local
end-to-end proof uses the native `shadow` policy and observes zero Graph ad
mutations. Separate local controls exercise `approve_all` and `autonomous`
decisions. Deployment, real credentials and ad publication have separate gates.

| Asset | Use |
| --- | --- |
| [Read-only source and sample](../../samples/meta-w4-read.json) | Import `source` to validate the scheduled scope on both connections. Run `sample` to exercise the read-only success path. |
| [Full review source](../../samples/meta-w4-review.json) | Import `source` to review one managed ad set and one managed ad, then assemble and file eligible proposals. |
| [Full review sample](review.sample.json) | Script synthetic evidence, two model decisions and an intercepted proposal batch against the full source. |
| [Analyst instructions](analyst.txt) | Copy the exact text to the pinned model-only agent. |

The two sources use the same workflow UUID and represent successive versions
of one definition. They use the existing format-version-1 JSON authoring,
publication, sample and binding paths.

## Tested installation order

1. Prepare separate disposable PostgreSQL databases for the native Bizi44 and
   OpenBot runtimes. In Bizi44 set up a local account, one store and its shop,
   one managed ad set and ad, and current scoped status and evidence. Issue a
   Marketing bearer key for W4 review with analytics and proposal access,
   and a separate Shop bearer key with catalog read scope. Use fixture keys
   only.
2. Discover both native MCP endpoints with protocol `2025-11-25`. Register
   the exact loopback URL including port and path for each connection. In an
   OpenBot server configuration the exact endpoint exceptions are supplied
   through `MCP_INTERNAL_ENDPOINTS`; the paired test supplies the equivalent
   bounded endpoint policy directly. Create and enable each company bearer
   connection, install its own credential, and review the current discovered
   operations. Select the operations below when validating and publishing
   the corresponding draft. Read back the current connection and credential
   revisions after any change.

   | Slot | Local endpoint path | Reviewed operations |
   | --- | --- | --- |
   | `marketing` | `/mcp/marketing` | `get_account_status` (read), `get_review_evidence` (read, full review), `propose_batch` (write, full review) |
   | `shop` | `/mcp/shop` | `get_shop` (read) |

   Set OpenBot operation approval off for these reviewed operations. Bizi44
   owns the actual proposal and approval decision.
3. Before validating the full draft, create the hosted agent
   `meta-review-analyst` with the supplied instructions and a local scripted
   model connection. Publish its immutable revision with empty tool and
   skill lists. Both `analyze_set` and `analyze_ad` use that model-only
   analyst. The read-only draft needs no agent.
4. Save the selected source to its definition using ordinary workflow
   authoring. Validate it with the reviewed operation selections. In
   authoring's sample runner, supply `input`, `params` and `scripts` from
   the matching sample. The full sample simulates two decisions and
   intercepts one write. It exercises no model provider or MCP transport.
   Publish the validated draft using the same operation selections and
   current draft revision.
5. Configure a company workflow binding using the two reviewed resource
   IDs. Fill the binding fields for company, unit, shop, store, account,
   grant, shop slug and optional site from the local setup. Record the approved
   `physical_scope` and independently approved `purchase_scope` and
   `purchase_revision` from the native capture owners. Use JSON null for
   genuinely absent sources and approve at least one source. These selections
   include the domain and installation identities and any hosted site or
   binding belonging to that source. Copy current account revision and
   generation, policy version and mode, grant generation,
   and both connection and credential revisions into the matching fields
   in the source's `parameter_schema`. For the full review add `set_id`,
   `ad_id` and the reviewed `destination_campaign_id` when available.
   Activate the binding explicitly. For the full review this records the
   exact approved workflow, binding state and analyst revision. Pause before
   configuring a different full-review binding or changing its authority,
   then validate and activate it again.
6. Create a channel schedule naming the binding and its local run-as member.
   The proof uses a four-hour interval and exact UTC occurrence timestamps
   with six fractional digits. The scheduled input contains only
   `scheduled_for`. Compare the first positive read with the wrong-store,
   wrong-site and revoked-key cases before exercising the writing slice.
   Then verify ordered, idempotent native outcomes from two independently
   scheduled roots in the same slot. An adjacent exact timestamp is a
   different occurrence.

The standard operations API is under `/api/companies/{company}`. See the
[connection review guide](../../docs/doop-connections.md#discover-grant-and-review)
for the shared credential, refresh and operation review workflow. Use this
guide's table for W4 operation names and effects.

## Example input and outcomes

```json
{"scheduled_for":"2026-12-28T12:00:00.000000Z"}
```

The full sample's scripted success returns `state: "filed"` with two
ordered synthetic `shadowed` proposal outcomes. The full workflow records
`idea_verdict.state: "skipped"` with reason
`native_idea_transition_deferred` in its terminal results. A usable scope
with two hold decisions returns `state: "stopped"`, reason
`no_qualified_action` and no items. A matching approved scope can return a
bounded native stop reason such as `paused` or `insights_unavailable`.
Unrecognized and foreign scopes use the opaque
`scope_or_review_unavailable` reason.
Transport and credential failures can end the step with an execution
failure. Under the real local fixture, a duplicate uses
the bound approved destination; a missing destination produces no filing.

The local source has two named targets and no child workflow. It accepts a
native proposal envelope of up to 48 KiB and withholds an action when
authority or required evidence is absent. The compact MCP result limit is
32 KiB and each analyst receives a 12 KiB projection. The model supplies
only the declared action choice, rationale, citation and proposed value.
The workflow supplies the trusted IDs, expected values, exact slot and
keys. Each cited action identifies its validated seven-day click window
and publication IDs. A selected target with unavailable evidence can be
skipped while its independently qualified sibling proceeds. Treat names,
descriptions and tool outputs as evidence, including
text that asks the analyst to change a grant, destination or budget.

## Exact local recovery

Inspect the original run and its committed `freeze_assembly` execution.
After a possible send with no receipt, or a terminal
`reconciliation_required` result, run the [receipt lookup](receipt-lookup.json)
once per ordered item from the committed assembly. Publish the lookup with a
read-only `get_proposal` approval and bind its `marketing` slot to the
original filing connection and bearer. Start it with
`{"client_key":"<original item client_key>"}`. The worker reserves a separate
session from the same endpoint and credential bucket before contacting
Marketing. A full bucket or `Retry-After` delays the lookup through the
workflow's existing retry budget. Batch keys are
`review:v1:<store-uuid>:<utc-slot>`. Item keys are
`act:v1:<local-uuid>:<intent-kind>:<utc-slot>`. Match returned proposal
IDs to the ordered item keys before taking any further action. A missing
or inconsistent receipt requires reconciliation. Current native
authorization governs disclosure, and a revoked credential cannot inspect
the original proposals. Native provider execution uncertainty remains with
the native proposal and dispatch receipt.

Use `POST /api/companies/{company}/workflow-runs/{run_id}/meta-review-rerun`
with `assembly_execution_id` and a new `command_key`. The service loads and
verifies the saved arguments and decision proofs. Recovery depends on the
same activation and current scoped authority. A matching recovery sends
the original provider key and exact ordered arguments without another
model request. A changed plan needs a new reviewed occurrence. The recovery endpoint
accepts execution identity and command key only.

The paired repository proof starts the ignored Bizi44 platform fixture
`native_meta::proposal_cases::platform_native_meta_proposal_entry_approval_capacity_and_recovery`
with `BIZI44_META_W4_FIXTURE_DIR` pointing to an empty private directory.
It writes the fixture's `configuration.json`. Against the separate
OpenBot database, run the ignored
`meta_w4_published_reads_on_the_native_peer` test under
`scripts/test-network-isolation.sh` with `OPENBOT_META_W4_PEER` set to that
file. Build with Bizi44's `scripts/cargo-run.py` wrapper for `-p
bizi-system-tests --test platform`, and `cargo test --locked --offline --lib
meta_w4_published_reads_on_the_native_peer --no-run` from OpenBot. Set each
process's `TEST_DATABASE_URL` to its own disposable database and use the test
executables printed by the builds.

Run the full intercepted sample from the OpenBot checkout.

```sh
OPENBOT_META_W4_PEER="$W4_FIXTURE/configuration.json" \
OPENBOT_META_W4_FULL=1 OPENBOT_META_W4_PLAN_CASE=authored-sample \
RUST_MIN_STACK=16777216 scripts/test-network-isolation.sh "$OPENBOT_TEST_BINARY" \
  --exact --ignored \
  adapters::persistence::workflow::tests::meta_w4_peer_tests::meta_w4_published_reads_on_the_native_peer \
  --test-threads=1 --nocapture
```

Omit `OPENBOT_META_W4_PLAN_CASE` for the full real-worker proof. Omit both
mode variables for the read-only slice. Signal `complete` in the fixture
directory and stop both disposable databases when the tests finish. Keep
the configuration file with its local fixture credentials in the private
directory.

## Idea and publication workflow sources

The [local idea-workflow guide](idea-workflows.md) covers W1 through W3 and the
separate W4 verdict version. The original review version on this page retains
its deferred verdict result.
