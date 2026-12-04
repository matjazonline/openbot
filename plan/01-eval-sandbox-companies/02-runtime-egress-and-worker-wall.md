# 02 — Runtime egress and worker wall

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 01. Build a **fail-closed wall** so no sandbox company can send external mail, notify
real users, accept external SMTP or webhooks, fire wall-clock schedules, reach a real
HTTP/MCP/integration/local-agent endpoint or the memory service, or starve production workers.

The wall is built from a few choke points that code added later cannot route around, plus a CI
check that fails when a new outbound path appears. Patching each worker in turn is not the design:
about twenty non-test files build network clients today, and a per-worker filter fails open for
the next one (the Slack plan adds more).

## Two kinds of outbound traffic

| Kind | Examples | Sandbox rule |
| --- | --- | --- |
| **Business egress**: acts for a company toward a third party | SMTP and Resend mail, HTTP connections, MCP, Google and other integrations, typesafe/JEV connections, local-agent (Cloudroom) dispatch, model providers | Denied. The only exception is model inference through the explicit delegate in [02-company-evals/04](../02-company-evals/04-live-models-and-disposable-integrations.md) |
| **Platform services**: the application's own infrastructure | Object storage, the local embedding model, the memory service | Storage and the local embedder are allowed under sandbox-scoped keys. The memory service is never called for a sandbox |

## Batch 02A — Choke points for egress, ingress, and wall-clock work

1. **Credentials (layer 1).** A sandbox holds no secret, and nothing can resolve one for it.
   - No API key, OAuth token, secret header, or pairing secret is ever written to a row owned by a
     sandbox company. `company_model_connections.api_key` is NOT NULL and non-blank today; allow a
     null key only for a stub row in a sandbox company, enforced by a CHECK.
   - Every credential resolver refuses a sandbox `company_id` with a typed refusal
     (`sandbox.credential_refused`) before reading or decrypting anything: `model_api_key_on`,
     MCP credentials (`company_mcp_credentials`), integration grant resolution
     (`src/adapters/persistence/integrations/resolve/`), the Resend integration
     (`company_resend_api_integrations`), typesafe connections, and local-agent pairing.
     Enumerate them before editing and record the list.
   - Operators are real users. A credential that belongs to a user rather than a company (an
     integration account, a use grant) is still refused when the acting company is a sandbox.
2. **Destination policy (layer 2).** Outbound clients for a sandbox are built under a deny-all
   policy.
   - `HttpDestinationPolicy` and the MCP `EndpointPolicy` already decide which origins a client
     may reach. A sandbox company gets a policy that allows none.
   - The SMTP and Resend transports refuse any delivery whose company is a sandbox.
3. **Claim eligibility (layer 3).** One SQL predicate (or view) answers "may this company take
   part in external ingress and wall-clock work", true only for `production`. Use it in every
   claim and resolution that must skip sandboxes, instead of repeating a `kind` filter:
   - `ScheduleMaterializerWorker`: cloned schedules stay enabled in metadata and never fire on
     wall-clock time.
   - `SmtpServer`, webhook endpoints, `InboundEventWorker`: an address or token resolving to a
     sandbox is refused; internet traffic cannot inject into a sandbox.
   - `MemoryDeliveryWorker`, `MemoryLifecycleWorker`, the attribution worker, and the mailbox
     listener.
4. **Effect interception.** Layers 1–2 are the backstop; interception is what gives a sandbox run
   a realistic outcome.
   - `DeliveryWorker` settles a sandbox delivery as `sandbox_intercepted` and writes it to
     `sandbox_intercepted_effects` (kind `email.send`: envelope recipients, subject, headers,
     bounded body, triggering run/turn, timestamp) without reaching a transport.
   - `NotificationWorker` dispatches nothing external for a sandbox company. In-app rows may be
     recorded inside the sandbox for inspection.
5. **Sandbox control operations.** The only writers of inbound work into a sandbox are three
   internal application operations, each requiring a current operator or an eval run's authority:
   inject an inbound message or event, fire a named schedule now, and deliver a decision or reply
   for a stand-in ([01B](01-sandbox-company-model-and-authority.md)).
   - A fired schedule runs at the real current time. There is no simulated clock.

**Focused checks:** `sandbox_credential_wall_`, `sandbox_egress_mail_`, `sandbox_ingress_refusal_`,
and `sandbox_schedule_exclusion_` database-backed tests with the real `DeliveryWorker`,
`NotificationWorker`, and `ScheduleMaterializerWorker` and counted fake SMTP/Resend sinks: every
enumerated resolver refuses a sandbox company, zero external sends, a schedule that is already due
is not materialized, an explicit fire runs once, and the intercepted sink holds the capture.

## Batch 02B — Tools, models, memory, capacity, and the boundary check

1. **HTTP, MCP, integration, and local-agent tools.**
   - For a sandbox company, `http.*`, `mcp.*`, integration token resolution, and local-agent
     dispatch go to a **`SandboxEffectDispatcher`** at the application port, before any socket,
     credential lookup, or machine bridge.
   - With no fixture attached (interactive `eval_sandbox`), a call returns a deterministic
     `sandbox_no_fixture` outcome and the attempted call (operation, validated arguments, caller
     agent/run) is recorded in `sandbox_intercepted_effects`.
   - With a fixture table bound (by [02-company-evals](../02-company-evals/README.md)), the
     dispatcher matches validated fixtures by operation, arguments, and logical call occurrence.
     Unexpected or exhausted calls fail visibly; there is no fallback to a live adapter.
   - An unknown or newly added external step or tool kind fails closed for a sandbox company.
2. **Model inference.**
   - `WorkflowAgentRuntime` reaches a provider for a sandbox company only through a **scripted
     sandbox provider** (no network, usage labeled `synthetic`) or the **delegated live
     provider** (only with an attached, authorized live-eval grant from the source company).
   - With neither attached, dispatch fails before network entry (`sandbox.model_not_configured`).
3. **Memory and knowledge.**
   - A sandbox never calls the memory service and never reads or writes the source company's
     memory namespace or knowledge library. Memory steps resolve against fixtures stored in
     PostgreSQL under the sandbox company.
   - Knowledge retrieval uses sandbox-owned rows and the local embedding model.
4. **Capacity keyed on the source company.**
   - `workflow_capacity_policy` limits runs globally and per company. Each sandbox is its own
     company, so without a change one tenant's N sandboxes would get N times its share.
   - All sandbox companies of one source count against a single sandbox limit keyed on
     `source_company_id`, and a global sandbox limit sits strictly below `global_limit`, so
     production always keeps reserved slots. Apply the same rule to message admission and room
     turns.
   - Many short-lived companies also enter the worker poll rotation; the fairness test below
     covers that.
5. **Boundary check that fails on a new outbound path.**
   - Add a script beside `scripts/transport-boundary-check.sh` holding the allowlist of files
     that may construct a network client or mail transport, each classified as business egress
     (and therefore behind layers 1–2) or platform service.
   - A new construction site outside the allowlist fails CI until it is classified. Give the
     script its own self-test under `scripts/tests/`, and make it fail, not pass, when `rg` is
     missing.

**Focused checks:** `sandbox_tool_wall_`, `sandbox_model_wall_`, `sandbox_memory_wall_`, and
`sandbox_worker_fairness_` database-backed tests with counted local HTTP/MCP/SMTP/model/memory
servers: zero hits from sandbox runs, an unknown tool kind fails closed, competing claimants
cannot exceed the per-source sandbox limit, and a production company keeps making progress while
many sandbox companies of one source are saturated. Run the new boundary script and its self-test.

## Exit criteria

No worker, tool, delivery, notification, schedule, webhook, integration, memory, or model path can
cause an external side effect or touch production state for a sandbox company; the guarantee rests
on credential refusal, destination policy, and claim eligibility rather than on each caller; and
CI fails when an unclassified outbound path is added.
