# 19 · Runtime setup and handover

> **No backward compatibility.** Edit the init migration in place when needed. Reset incompatible databases. No backfills, dual paths or compatibility shims.

[Sequence](README.md) · [Previous 18](../../../bizi44/plans/next-level/18-joint-acceptance.md)

**Use A today to preview an organization.** B and C describe installation as the numbered workflows and Bizi44 capabilities become available. Start with a disposable company and no real customer data. Operational handover requires [18](../../../bizi44/plans/next-level/18-joint-acceptance.md) for the enabled paths.

## A · Import the department template

1. Use the four OpenBot [format 1 blueprints](../../docs/blueprints.md) below in order. Create Growth planning first, then select **Growth planning** as the import target for each remaining file. These are standing departments. All four desks start disabled, members-only, with third parties off. All twelve agents use `model: default`, no explicit tools or skills and no public access. No people, responders, request rules, connections, credentials, schedules, procedures or spend caps are provisioned.
2. As a manager, open **Departments** and select the intended parent. Verify its ready default model can be resolved for the new units. Check the effective model provider, data handling and inherited access before import. Default model selection is pinned at planning time. Export the current setup for reference. It excludes credentials and history.
3. In **Blueprint → Import**, upload the JSON or paste it, then preview. Use fresh slugs. A matching agent may move or receive a new published prompt. Empty tool and skill lists replace existing lists. Omitted bindings can remain active. Cancel on any unexpected update, move, inherited access or collision. Change slugs consistently in a working copy and review the mapping before retrying.
4. Inspect the work budget and all prompts. Apply only the reviewed preview. Check History before moving on. If a preview is stale, review it again. Each file commits independently. After an interruption re-preview the last file against the same parent and verify the applied state before continuing. Export the finished Growth planning subtree for inspection.
5. Assign real staff from the company directory. Give each desk's run-as person the minimum department membership and clearance needed to see the desk and its resources. Verify the [department access rules](../../docs/departments.md) with a second member. Keep sales content restricted and out of shared memory. Set a human escalation recipient and test availability before enabling any binding.

| Department and desk | Agents with their exact addresses | Human seats and responsibility |
| --- | --- | --- |
| `nl-growth` · Growth planning | `nl-strategy`, `nl-opportunities`, `nl-campaigns` | Commercial lead, finance reviewer and workflow operator own priorities and escalations |
| `nl-insights` · Customer and experiment analysis | `nl-customers`, `nl-experiments`, `nl-performance`, `nl-research` | Analytics lead and evidence reviewer check coverage, source rights and comparisons |
| `nl-studio` · Campaign studio | `nl-creative`, `nl-ads`, `nl-email`, `nl-web` | Marketing lead and channel reviewers coordinate separate content, site and channel decisions |
| `nl-revenue` · Sales coordination | `nl-sales` | Sales lead, assigned sellers and support escalation owner handle private cases |

| Import order | File | Select this department before import | New operations on a clean fixture |
| --- | --- | --- | --- |
| 1 | [growth.blueprint.json](growth.blueprint.json) | Intended parent, for example the company root | 5 |
| 2 | [insights.blueprint.json](insights.blueprint.json) | Growth planning | 6 |
| 3 | [studio.blueprint.json](studio.blueprint.json) | Growth planning | 6 |
| 4 | [revenue.blueprint.json](revenue.blueprint.json) | Growth planning | 3 |

Keep the imports separate. One combined document passed preview but exceeded the time allowed for apply in a local debug build. The four imports individually passed preview, apply and repeat preview with zero changes on PostgreSQL 18 using a fixture model and the production time limits. The resulting subtree exported and parsed successfully. This exercised the application use cases directly. Browser upload, real models and future workflow activation remain separate checks.

Use a human lead for each department. A desk is visible to the owner, its department members and role holders, and heads one level above or below. Check that the Growth planning lead may see the Sales coordination desk. Keep customer transcripts in Bizi44. Place sensitive connections at the narrowest applicable department because descendants can reach ancestor resources. Keep reviewer and run-as identities distinct where required.

For a time-limited objective create a separate **goal** under `nl-growth` only if useful. Set the target date and one human deciding sponsor. Reference the Bizi44 objective revision in the charter without copying confidential figures. A sponsor decision cannot authorize business execution.

**Check A** — In the fixture preview, apply, export and re-preview. Verify homes, desk state, model revisions and empty grants. No new runs or external delivery. Check a name collision, missing model, unauthorized importer and stale preview. To undo an unintended setup, disable affected bindings and desks, revoke access and archive only the newly created subtree after reviewing dependencies. An export cannot delete new entries.

## B · Install the workflows as they land

Set department day and month model budgets in USD micros and bound each workflow's steps, model calls, tokens, time and output. Choose amounts with the operator before running. Bizi44's currency-specific campaign and portfolio limits govern marketing costs separately. Never copy a marketing spend allowance into an OpenBot model budget.

Create reviewed company HTTP MCP connections using the Business origin over HTTPS. Store each secret in managed connection configuration only. Use separate Bizi44 principals restricted to the same approved business scope. The following **suggested local names** are independent slots, not preinstalled grants. Split a connection further where roles or the discovered tool budget require it. Preserve M08 and Meta's existing binding names when reusing their workflows.

| Local connection | Endpoint and minimum purpose | Bind only where needed |
| --- | --- | --- |
| `nl-read` | `/mcp/marketing` campaign capabilities and scoped status | 01 manual probe and campaign monitoring |
| `nl-analysis` | `/mcp/marketing` approved aggregate groups, funnels and results. Financial access separate | 03, 09, 13, 15 analysis |
| `nl-plan` | `/mcp/marketing` campaign and opportunity drafts, strategy proposals and matching receipt reads | 01, 05, 07, 15 deterministic steps |
| `nl-content` | `/mcp/marketing` M07 scoped work, preparation, findings and review requests | 09, 13 and M08 |
| `nl-email-ops` | `/mcp/marketing` C2 previews, then individually delegated C3 or C6 operations only when approved | Campaign coordination, initially capture only |
| `attribution` and `shop` | `/mcp/marketing` reviewed Meta subset and `/mcp/shop` product reads on distinct credentials | [Meta W1–W6](../../../bizi44/plans/meta-ads/08-openbot-rollout-and-final-gate.md), no execution tools |
| `nl-sites` | `/mcp/sites` restricted `site:read`, optional separate draft writer | 09, 13. Leave publication and lead details off |
| Dedicated specialty slots | Use the actual 06, 08, 10, 12, 14 or 16 manifest for Commerce, experiments, sales, sources, portfolio and pilot work | Omit unavailable tools. Never invent an endpoint or broaden another credential |

1. Review discovery, effect classifications, tool versions, current grants, output schemas and limits. Match resources to authorized units. Use [01](01-workflow-foundation.md) for deterministic writes and recovery. No provider keys or business mutations in model prompts. Cross-department requests stay off by default. Prefer scoped Bizi44 work references. If desk calls are required, allow only the approved asking unit at a reviewed maximum level, accounting for descendants.
2. Publish the exact [agent revisions](../../docs/agent-authoring.md) and reviewed child workflows before parents. Select explicit operations when publishing. Configure desk bindings inactive with explicit run-as people and resource slots. Leave message responders, webhooks, watchers, external recipients and schedules off. Verify each trigger's actual admission rules before activation. Do not bind a general incoming message to a spending or delivery path.
3. Start with `campaign-check` only. Enable its controlled desk and binding in the fixture, run manually against a scoped test campaign and inspect **Runs**. Then test `campaign-prepare` and `operation-recovery` with a lost reply. Use the subsequent workflow sources from each odd step in order. If a capability is missing keep that binding inactive.
4. To reuse a verified workflow, an owner or admin saves its published version as a company template from **Versions**. Copy through **Workflows → New**. Review and publish the copy with fresh selections. [Company templates](../../docs/workflow-operations.md#company-workflow-templates) carry source and description. Rebind operations, agents, resources, people and schedules in each company. Export a reviewed department blueprint for repeat installations and inspect its omitted items.

**Check B** — Attempt a run under the wrong member, revoke a tool after discovery, lose a write response and change a workflow revision. Confirm no wider access and that a replay never doubles the business effect. Record redacted company, unit, desk, binding, workflow and agent versions, operation manifest, business scope, owner and test results.

## C · Activate by capability and stop safely

Use this starting cadence only after owner review. Choose the business time zone and define the intended business day in the workflow. OpenBot interval schedules use elapsed seconds. A daily interval alone cannot guarantee a fixed local hour across daylight-saving changes. For a fixed local window, use a bounded periodic check and one persisted business intent per local date. Skip out-of-window runs.

| Order | Binding purpose | Pilot cadence and expected result |
| --- | --- | --- |
| 1 | Campaign check, group review, opportunity ranking | Manual, then one morning shortlist per business day |
| 2 | Evidence, experiment, pipeline and portfolio reviews | Weekly or after the registered observation window. One dated report |
| 3 | Content, offer, sales and campaign preparation | One pending work item per controlled run. Stop for native decisions |
| 4 | Authorized operations and extra channels | Enable individually after upstream and 18 evidence. Keep Bizi44 in charge of delivery times, cancellations and provider execution |

For the first exercise give the strategist the objective from [14](../../../bizi44/plans/next-level/14-objectives-and-budgets.md). Ask for a no-spend comparison, one evidence-backed choice, its risks and the next required decision. Inspect results in Bizi44. Verify that a staff rejection ends the path. Review run age, unresolved effects, approval backlog, budget refusals, coverage and forecast error at each handover.

**Stop drill** — Pause affected schedules and ingress, deactivate bindings, inspect in-flight runs and cancel where safe. Independently use Bizi44 campaign and provider controls to block new authorizations. Check what already left the system. Keep transactional mail and withdrawal available. Reconcile from original receipts and provider evidence. An OpenBot annotation alone cannot resolve an unknown external write. Revalidate grants, budgets and versions, retest read-only, then restore one approved path at a time.

**Check C** — Rehearse a duplicate schedule slot, time change, budget exhaustion, staff rejection, emergency pause and recovery. Verify [18](../../../bizi44/plans/next-level/18-joint-acceptance.md) with OpenBot absent as well. Run the [final gates](README.md) and retain the release decision per enabled capability.
