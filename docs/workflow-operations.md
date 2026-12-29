# Workflow operations and fresh cutover

This release uses one workflow engine and Rig agent runtime. It requires a fresh database;
there is no business-data migration, compatibility decoder, or old-worker coexistence mode.
Local verification is release evidence, not evidence that a particular deployment has passed its pilot.

## Observe and locate work

`GET /metrics` returns JSON. The `gauges` object contains deployment-wide durable workflow
observations, without company/run/action identifiers or payload labels. Every process samples the
same database: do not sum these gauges across replicas. Scrape through the deployment's access
controls. These gauges do not grant permission to inspect a run.

The sampler runs every 30 seconds with a four-second application deadline, a three-second database
operation budget, a two-second statement timeout and a 250 ms lock timeout. It uses one read-only,
repeatable-read transaction. Failure sets `workflow_metrics_collection_ok` to zero and retains the
last successful values and `workflow_metrics_last_success_timestamp_seconds`; missing gauges before
first success mean unavailable. Alert on failure or stale timestamps before interpreting zero backlog.
A large database can exceed the query budget; collection failure is explicit, never a partial count.

| Gauges (all prefixed `workflow_`) | Meaning and response |
| --- | --- |
| `ready_jobs`, `oldest_ready_seconds` | Due pending workflow jobs and maximum age since due time. Sustained age calls for checking capacity, fairness, poison jobs and provider availability. |
| `active_runs`, `waiting_runs` | Queued/running and parked runs, respectively. Terminal runs are excluded. |
| `expired_leases`, `retries_last24h` | Processing jobs past lease expiry; workflow attempts numbered above one started in the last 24 hours. Inspect recovery and repeated failures. |
| `completed_steps_last24h`, `step_duration_p95_seconds_last24h` | Completed executions and p95 activation-to-completion elapsed time, including parked time. Zero latency with zero observations means no sample. |
| `open_decisions`, `oldest_decision_seconds` | Decisions whose wait is still open and maximum age since creation. |
| `expired_run_deadlines`, `expired_wait_deadlines` | Live runs/open waits past deadline. A persistent count indicates maintenance delay or failure. |
| `reconciliation_runs`, `unknown_actions` | Parked reconciliation runs; action states needing reconciliation or applied without a result. An in-flight possible dispatch is not counted as known uncertainty. |
| `unknown_deliveries`, `delivered_last24h`, `dead_deliveries_last24h` | Delivery outcome unknown; accepted deliveries by delivered time; currently dead-lettered deliveries updated in the last 24 hours. Includes non-workflow mail handled by the shared delivery worker. Acceptance is not proof the recipient read the message. |
| `model_reserved_tokens`, `model_charged_tokens_last24h` | Outstanding input/output reservations; actual usage where known, otherwise conservative reserved usage for calls requested in the last 24 hours. These can overlap. |
| `channel_calls_open`, `channel_calls_past_deadline`, `channel_call_oldest_seconds` | `channel.call` waits still open; open ones past their deadline; age of the oldest call whose child is still working or whose caller has not yet consumed the answer. See [Channel calls](#channel-calls). |
| `channel_calls_review_waiting`, `channel_calls_response_ready` | Call children waiting on the desk's final-reply review (a `decision.human` step inside the child is not counted); call children that succeeded but whose answer no caller has consumed yet. |
| `channel_calls_child_stalled`, `channel_calls_caller_stalled` | Calls whose child, or whose resumed caller, has a job that is not progressing: processing past its lease, or due for more than five minutes. Check worker capacity and the stuck job before anything else. |
| `model_reserved_estimated_usd`, `model_charged_estimated_usd_last24h`, `unpriced_model_calls` | Those amounts at current company/provider/model prices; unpriced calls in the same live/24-hour scope. Missing prices are excluded from the monetary sums, so a zero estimate is not free usage. Historical price changes affect estimates. This is not a bill; department spend caps (below) are enforced separately from their own counted totals. |
| `change_watch_lag_seconds`, `change_watchers_auto_paused`, `webhook_deliveries_dead_letter_last24h` | Maximum seconds past `next_check_at` among active change-watchers; change-watchers auto-paused after 3 consecutive upstream authentication failures (`status = 'paused' AND consecutive_auth_failures >= 3`); dead-lettered inbound webhook deliveries received in the last 24 hours. See [External event triggers](#external-event-triggers). |

Two budgets bound model work. A run's root budget caps its own activations, model calls,
repetitions and tokens and is enforced during the run: exhausting it fails the run with
`workflow.root_budget_exhausted`, except that a token allowance may instead park the run for a
reviewer's approval. A department's spend caps (per UTC day and month, see
[Departments](departments.md#spend-caps)) are checked when a run is admitted: from the run's
department upward, the first department whose counted spend reached a cap refuses the run with
`budget.unit_exhausted`, and a refused schedule occurrence or message records that code. A run
that serves a goal is then checked against the goal's total cap, which counts the goal's work in
every department: at or over it, the run is refused with `budget.goal_exhausted` (see
[Goals](departments.md#goals)). Admitted runs are not stopped by a cap.

A goal's work is followed from the company's **Goals** tab: each goal's open, waiting and failed runs
and its spend against its total cap, and, once chosen, its status by department (see
[Goals](departments.md#goals)). "Runs for this goal" opens the runs page and board filtered to the
goal (`goal_id`, offered only for goals the viewer may see); the JSON run listing has no goal
filter.

### Read a workflow map

In the workflow editor, choose **Save and validate** to see the map below the editor
controls. Open an action or a decision to see its authored routes and, for an
authorised reader, the rule's checks.
The list under the drawing is available at every width, including on phones. A stage
can group several consecutive actions. Open it to see their individual steps.

Open a run to see its saved workflow version. **This run** shows the recorded routes
and current step states. **Workflow** shows the possible routes on that same version.
A pending decision is still waiting for a choice. A bypassed route is an alternative to
the recorded route. A stopped step did not finish. An alert below a closed stage opens
the step that needs attention.

Open a map step and choose an activation to load its saved details, including any
available worker attempts. **Back to map** returns to the activation link. Open stages,
steps, attempts and tool disclosures stay open as the same run refreshes. The pane reads
step details and an open agent history again for the current viewer. It clears an
inspected exchange if the viewer loses access. Keyboard focus returns to the same
control or disclosure if it is still available and the reader has not moved focus.
The timeline, decision links and authorised controls are in the same run pane.

Use the company Workflows/Runs page to filter failures/waits and open the exact run, execution,
action and decision. The authenticated read API is
`GET /api/companies/{company_id}/workflow-runs/{run_id}`; list runs under the same prefix at
`/workflow-runs`, newest first, paged with `after` and `limit`. The listing filters by:

- `binding_id`;
- `state`;
- `agent_id`: runs of versions that use that agent of the company, including branches a run never
  took. Another company's agent is not found.
- `lineage`: `top_level` leaves out child runs. Without it, child runs are listed with their
  parent named.

`/workflow-runs/board` reads the same runs as a board: one column per state, top-level runs only,
each card with its `children` counted by `total`, `open` and `failed`. Open columns hold every open
run, oldest first. Finished columns hold runs that finished inside `window`, most recently
finished first: `day`, `week` (the default) or `month` (30 days). Each run carries its
`finished_at`. A column shows at most 50 cards; its `total` counts the runs you may see, and
`cut` says it showed only the first 50. It takes `binding_id` and `agent_id` as the listing does,
and names the `window` and `cutoff` it read.

In the app, `/ui/workflow-runs` also filters list and board by `department_id`: the runs on the
desks that department owns now (another company's department is not found). Its third view,
**Waiting on a person** (`view=waiting`), lists the team's open decisions and the run problems
escalated to a person, grouped by the department of their desk, at most 100; the work queue
(`/ui/work`) has the rest. The JSON listing and board above take no department. See
[departments](departments.md).

Decision links use `/ui/workflow-decisions/{decision_id}`. Visibility is checked
against current company/desk membership. Keep identifiers in restricted incident records and
links, not metric labels. Retain receipts and audit events; never repair status with SQL updates.

## Safe operator actions

The API paths below are relative to `/api/companies/{company_id}`. Use the UI where possible;
control commands use the revision just read and a stable `command_key`. Re-read after a conflict.

| Situation | Procedure |
| --- | --- |
| Failed run | Inspect its failed step and receipts. `POST /workflow-runs/{run_id}/retry` requires managing the run's department and viewing its desk or direct thread (a deskless run belongs to the root), and accepts only a failed top-level run whose failed step is safe to repeat. It resumes frozen work, not edited configuration. Do not force a rejected retry by clearing attempts, reservations or receipts. |
| Human review | Read the exact proposal, revision and artifact digest; submit a declared choice, feedback and structured data. Comments do not advance work. Late or stale submissions cannot settle a replacement decision. |
| Reviewer unavailable | A parked `decision.human` with `reviewers_follow_role: true` moves to the role's new holders in the same commit as the role change: assign the role to someone available. Pinned reviewers, and decisions that do not follow their role, have no live reassignment endpoint. Assess completed/unknown effects, cancel the old run, publish corrected reviewers, configure the new version, and explicitly start replacement work when safe. The old decision and history remain closed records. Never silently transplant approval to new work. |
| Role refusal at admission | A role step or role reviewer that cannot be resolved from the desk's department refuses admission with a typed code: `workflow.role_no_holder`, `workflow.role_wrong_kind`, `workflow.role_ambiguous`, `workflow.role_depth_bound`, `workflow.role_too_many`, `workflow.role_unavailable` or `workflow.role_needs_department`, naming the step and role. No run is created: the message stays delivered and its intent settles without retrying, schedules record the refusal, and manual starts return a bad request. Assign the role or fix the desk's department, then start new work; on a binding with `escalation` the refusal also escalates. |
| Escalation | On a binding with `escalation`, a failure no authored route handles reaches the department role's holders, then the parent lead, then the owner's **Waiting on a person** view; see [departments](departments.md#escalation). `GET /workflow-escalations/{decision_id}` reads the case and the caller's allowed actions; `POST /workflow-escalations/{decision_id}/submit` takes `command_key` and `choice`: `{"kind":"acknowledge"}`, `{"kind":"reassign","principal":UUID}` or `{"kind":"cancel","expected_run_revision":N}`. A repeated command key returns its first result; a changed payload under the same key conflicts. Cancelling stops the run like any cancel and compensates nothing. |
| Cancel | `POST /workflow-runs/{run_id}/cancel` requires managing the run's department and viewing its desk or direct thread (a deskless run belongs to the root), fences further workflow progress and supersedes unsent owned work. Inspect any in-flight or already accepted effects; cancellation is not compensation. |
| Unknown HTTP/MCP write | Retain invocation, dispatch, connection and provider evidence. The reconciliation endpoint records an annotation in production; no trusted provider verifier is installed, so it cannot prove absence or resume dispatch. Resolve the external business result and arrange safe fresh work only after evidence supports it. See [reconciliation safety](workflow-reconciliation-safety.md). |
| Unknown delivery | Inspect the provider using the saved outbound identity and its audit trail. Do not resend an uncertain part. Already successful destinations remain completed if siblings fail. A run retry cannot override uncertainty. |
| Agent publication or revoked capability | Inspect the saved draft, active revision and exact binding/assignment in [Agents](agent-authoring.md). Publish agent changes independently of workflow versions. To restore a revoked capability, select and publish a fresh incarnation; existing runs keep their captured manifest and still require current authority. Never retarget an old saved call to today's replacement. |
| Disabled/revoked connection | Restore access only if the resource and frozen operation remain authorized. Configuration changes do not rewrite an admitted run or authorize a stale approval. Otherwise cancel and publish/start appropriate fresh work. |
| Expired wait | Allow deadline maintenance to settle it. Human, timer/event, child, message receipt and reconciliation waits have durable deadline/recovery paths. Inspect persistent overdue gauges and worker logs; do not extend deadlines by hand. Budget waits retain the run deadline. |

Worker capacity is `WORKFLOW_WORKER_SLOTS` (1–16, default 2) per process. Startup requires
`DATABASE_MAX_CONNECTIONS >= 14 + 2 × WORKFLOW_WORKER_SLOTS` (default pool 20): fourteen connections
cover shared workers/listener/headroom including the final-reply publisher, metrics sampler and
the memory lifecycle and delivery workers; two per workflow slot cover
work and renewal. Job limits and fair polling are additional controls; increasing slots does not
remove them. Mixed-load tests exercise full tenants, unsupported work, poison,
waiting and hung work, quiet tenants and sustained refill. Inspect queue age before increasing
capacity, and retain the lease and stock-stack CI budget alarms.

### Job limits

Two limits bound how many workflow jobs run at once, whatever the number of slots: a total across
all companies (default 16, at most 1024) and a limit per company (default 2, always below the
total). Deployment operators (`OPERATOR_EMAILS`) change both at `/ui/operator/companies`, and can
give one company its own limit on that company's page.

- A change applies to the next job claimed; nothing restarts. Lowering a limit stops no running
  job: new ones wait until the count is below the limit.
- A company's own limit must be below the total when it is saved. If the total is lowered under it
  later, one less than the total applies, so another company can always run a job.
- The total does not add capacity. At most the sum of every process's `WORKFLOW_WORKER_SLOTS` jobs
  run at once; the page shows that number and says when it is below the total. Changing the slots
  needs a restart.
- The list page records who last changed its limits. Both pages refuse a save made from an outdated
  page, and both kinds of change are logged with the operator's account id.

The same forms set what else one company may hold, as a default and, on a company's page, its own:

| Limit | Default | Range | Past it |
| --- | --- | --- | --- |
| Webhook and watcher runs, active | 32 | 1–1024 | Deliveries are [deferred](#webhook-rate-limit-tuning); watchers check again later. |
| Runs waiting to start (top-level, not yet started) | 10000 | 1–10000 | Messages, schedules and webhook deliveries are held without spending an attempt and retried for up to 24 hours, then recorded as `queue_full` (a delivery as `deferral_expired`). A room turn waits until its discussion's deadline. A manual start is refused with `429` `run.queue_full`. |
| Inbound provider events at once, per process | 2 | 1–3 | The event waits for one of the process's 4 slots. |
| Memory calls during runs, per process | 2 | 1–31 | The call waits, within its deadline. |
| Background memory calls | 1 | 1–15 | Saves stay queued; lifecycle calls wait. |

Runs admitted at the same moment can each pass the check on runs waiting to start, so that count can
end slightly above its limit. Child runs, and runs an agent starts with a tool call, belong to work
that already started: they are not counted and never held back.

`/ui/operator/companies` lists companies, the busiest first, with running and queued jobs, active
and waiting runs, and runs failed in the last 24 hours. A company's page adds its current runs
(workflow, desk, step, state and deadline, never their content), runs finished and model tokens
used in the last 24 hours, and how many webhook and watcher runs and runs waiting to start it holds
against its limits, and links to its queue, latency and delivery metrics.

## Company workflow templates

Each company has one shared library of company workflow templates alongside the shipped
starters:

- **Who manages them.** Only company owners and admins can save a published workflow version
  as a company template, edit its title/description, replace its source from another published
  version, or delete it (from a workflow's **Versions** tab, **Workflows → New**, or
  `/api/companies/{company_id}/company-workflow-templates`). Anyone who manages any unit in
  the company can view company templates (`ListManaged`), and anyone who may create a workflow
  in the company (owners, admins, and managers of their default unit, `CopyTemplate`) can copy
  one into a new draft; plain members and outsiders see none.
- **Limit and concurrency.** A company can hold at most **64** templates. Creating a 65th is
  refused with `409 Conflict` ("This company already has 64 workflow templates. Delete one
  first."). Updates and deletes require `expected_revision`, and copies require the revision
  shown; a stale revision returns `409 Conflict` so the caller reloads first.
- **Independent copies.** A copy is an independent revision-1 draft with its own workflow ID.
  Editing, replacing, or deleting a template never modifies existing copies, published
  versions, or running workflows (a copy's header notes when its template was deleted). A
  template keeps only title, description, and rebased source — never bindings, schedules,
  connection operations, credentials, or grants.

## Deliberate fresh cutover

1. Name the application, database, environment, release digest, operators and controlled recipients.
   Obtain explicit authority for that target and any reset. Retain any required export securely
   outside this release's migration scope. Record external effects that must survive the reset.
2. Close ingress and configuration access at the routing/deployment layer; deactivate admission
   bindings and stop schedule materialization. Stop all old web/worker/delivery processes and join
   or time out their shutdown under supervision. Account for in-flight effects with providers.
   Old and new dispatchers must never send concurrently from the same inbox.
3. Provision the fresh database and deploy the same release everywhere. Apply the squashed init
   migration; verify readiness. Retain the non-root image and proxy port mapping. Configure actual
   keys from [deployment settings](deploy.md), including database, encryption, domain and transport.
   Startup validates local configuration, not remote credentials, provider readiness or pilot results.
4. Recreate company membership, desks, model connections, agents, approved HTTP/MCP resources
   and credentials. Install validated workflow templates, publish and configure bindings while
   keeping them **inactive**. Keep schedules and external ingress closed. No legacy runtime flag
   or alternate dispatcher is needed. Memory and classifier-selected capability profiles are out
   of this release; see [exclusions](https://github.com/matjazonline/openbot/blob/19bab48c28c76a929f20a19f46e44bfb75c24cae/plan/workflow-foundation/NOT_PLANNED.md).
5. Run isolated samples first: confirm no customer deliveries or external writes. In a restricted
   pilot, deliberately activate only the controlled binding and exercise manual, email and schedule
   starts. Verify classification/context, comments and revision feedback, the exact accepted reply
   and threading, two independent same-thread runs, and restart recovery. Exercise a controlled
   unknown effect without resending it. Verify configured model/MCP credentials at the endpoint.
6. Record run/decision/action IDs, provider counts and receipts, metric freshness, release digest
   and pass/fail results without secrets. Open selected production bindings and ingress only after
   the required checks and pilot pass. Keep unselected bindings inactive. Observe queue age,
   waits, retries, failures and reservations during the first live window.
7. Emergency stop: close ingress, deactivate bindings, pause schedules and stop dispatchers;
   cancel scoped runs where appropriate, then inventory unknown/in-flight effects. Deactivation
   alone stops new admission, not already admitted work. Accepted provider effects cannot be undone
   by shutdown, a database reset or cancellation. Prefer fix-forward; never put an old binary
   against a schema/checkpoint contract it cannot enforce.

Current ownership: ingress creates durable message intents; bindings admit immutable runs;
`WorkflowEngine` owns polling and maintenance; executions own outputs/routes; action invocations
own remote uncertainty; human decisions own review; the shared delivery worker owns transport
attempts. Obsolete desk-owned agent dispatch and the alternative runtime were removed in phase08.
The old [replacement inventory](https://github.com/matjazonline/openbot/blob/19bab48c28c76a929f20a19f46e44bfb75c24cae/plan/workflow-foundation/REPLACEMENT-MAP.md) records that baseline,
not supported APIs. [Release evidence](workflow-verification.md) maps the acceptance scenarios.


## TypeSafe Jev evaluation

Company Settings manages TypeSafe connections separately from agent model providers.
Owners and company admins can create, rotate, disable and restrict exact allowed
model versions. The API is `/api/companies/{company_id}/typesafe-connections`,
with `PUT /{id}` for availability/models and `POST /{id}/rotate` for a replacement
key; updates carry `expected_revision`. Views expose readiness and revision only,
never stored credentials. Ready means the connection is enabled. The list does not decrypt the credential
or probe TypeSafe; current authorization and credential decryption are checked at
provider use. Reload after a revision conflict.

Choose a ready connection in the workflow Bindings tab. A published `jev.evaluate`
step fixes its exact `jev-MAJOR.MINOR.PATCH` model and typed questions; aliases are
rejected. Noul's `noul` value is already its probability, so it has no separate
confidence. Use explicit downstream rule thresholds; confidence is not correctness.
The catalogue shows exact answer paths and a compiling mixed example. The
`samples/jev-triage.json` automatic/human scenarios and `samples/jev-image.json`
experimental Box fixture run with supplied results and usage only.

Jev calls use `https://api.typesafe.ai/v1/systemone`, a 5-second connection timeout,
a deadline of at most 30 seconds and 64 KiB request/response limits. Each provider
entry reserves one model call and tokens regardless of question count. Unconfirmed
calls retain conservative usage; a crash after provider use but before durable
settlement may incur another charged call on retry. A committed validated result
is reused after recovery without another provider call. Usage and run-step views
show provider `typesafe`, pinned model and tokens with no agent association.

Disable a connection or remove its model to stop subsequent authorized provider
entry; no replacement connection is selected. An already authorized in-flight call
can finish. Rotation keeps the same connection ID and uses the new key at next use.
Current company, connection and image-file authority are checked at the final
provider boundary; loss of a lease cancels work and fences stale settlement.
Authentication/model/validation refusals are terminal; bounded transport or rate
failures follow the normal retry/deadline policy. Inspect failure codes and usage
without copying keys, provider bodies or image bytes into incident notes.

Images/Box remain experimental. Only private authorized immutable attachment
references are accepted; PNG/JPEG images must be still, at most 24 KiB, 280–1024
pixels per side, with at most four assets and the same aggregate 64 KiB wire cap.
Images require Jev 1.13/1.14 and Box 1.14. A missing storage configuration or revoked,
changed or oversized attachment produces an explicit failure, never an external URL
fetch. See the exact [image contract](workflow-language-v1.md#experimental-jev-images-and-box).

## Desk responses and human questions

A room has no **Automatic response** card: each agent member answers through its own room member
binding, with the room reply contract (`body` from `/input/body`, addressed members from
`/input/mentions`) and no final approval policy ([rooms](rooms.md#agent-turns)). The rest of this
section is about desks.

The desk's **Automatic response** card chooses one active message binding and a version1
subject/body projection from its final business result. Other bindings observe. Selection requires
current management of the desk's department ([Administration](departments.md#administration)),
desk visibility, run-as visibility (`binding.run_as_cannot_see_desk` on desk binding, responder
and schedule saves when the binding's `run_as` person cannot see the desk) and resource readiness.
`GET` and `PUT /api/companies/{company_id}/channels/{channel_id}/response` use the same checks.
PUT carries `expected_revision` (null for the first save), `responder` (null to clear), and optional
`approval_policy`. A responder contains `binding_id`, `expected_binding_state_revision`, and
`contract`, for example:

```json
{"format_version":1,"subject":{"literal":"Response"},"body":{"ref":"/input/body"}}
```

References select required string fields of the declared final output. The optional final approval
policy is `{"reviewers":[{"kind":"principal","id":"CURRENT_ADMIN_PRINCIPAL_UUID"}],"review_timeout_seconds":300}`.
Reviewers must currently be company admins who can see the desk. Re-read after a revision
conflict; a stale form keeps its typed values and offers an explicit reload. Clearing selection
persists a new revision. Replaying a native create command never restores a cleared responder.
Fresh native assistant desks select only their new active binding in the provisioning transaction.
Native templates return typed `{body}` output, with no explicit final send. Editable business review
publishes the approved/edited body; rejection closes review and finishes without reply. This differs
from rejecting protected final publication, which refuses that final effect.

`channel.no_reply` (**Finish without reply**) returns its explicit business value and must route
success to `$end`. It suppresses only this run's automatic final reply. Business schemas still apply;
null or empty business output is valid when its schema permits it. Earlier explicit messages remain.
A child cannot suppress its parent's response. Native custom steps cannot route directly to `$end`
unless they use a terminal response type: this one, `channel.deny` (**Deny request**) or
`channel.hand_off` (**Hand off to another run**). Normal AfterReply work returns the saved reply afterward;
composition refuses paths exceeding the unchanged activation budget.

`message.ask` atomically posts a prompt and registers a human wait. Only a correlated reply from the
expected source author resumes it; provider acceptance does not resolve the human wait. In a
room, a member's message that answers the wait resumes the waiting turn, and the turn that message
would have opened is settled `room.wait_answered` with no run; a question asked during a turn that a person's email opened is emailed to
that person, and their emailed answer resumes it. Formal
review remains private and separate. The authoring reference includes five runnable response examples.
Samples accept optional sample-only response mapping/policy, include both in their frozen identity,
and preview automatic, unmapped, suppressed or waiting outcomes. They create no live run, delivery
or reviewer notification. Sample results cannot authorize production publication.

Run and conversation response panels link the exact original message even outside the current
message window. At most 50 response roots are displayed; truncation is explicit. Execution success,
human/reviewer waiting, canonical publication and provider delivery remain separate facts:

| Display | Meaning |
| --- | --- |
| Processing | Business work is active. |
| Waiting for your response / reviewer | Work is parked; an accepted prompt does not imply a human answer. |
| Work completed; reply pending | Business success is retained while publication or delivery proceeds. |
| Completed; reply posted / sent | Local publication or provider acceptance, never a read receipt. |
| Work completed; reply needs attention | Business result remains completed; inspect the linked delivery. |
| Completed without reply | Trusted terminal suppression; prior explicit messages remain. |
| Failed / cancelled | Earlier message history remains authoritative. |

Safe queue retries reuse the same canonical message, delivery and accepted parts. Do not retry a
completed business run to repair delivery. The delivery page provides inspection/reload, not a
manual blind resend command. Unknown provider outcomes remain quarantined; inspect saved provider
identity/evidence. Existing cancellation fences unsent work and never recalls accepted messages.
Final publication survives a valid successful run's historical deadline but still requires current
authority, policy, knowledge release and a genuine publication claim. Review payloads and proposal
identities are absent from public conversation outcomes; restricted source/run content hides the
corresponding response metadata.

Structured final-response logs contain company/run/execution/intent/proposal/message/delivery IDs
and bounded status codes. Staged logs precede transaction commit; re-read durable state to establish
commit. `workflow_channel_reply_publications_total` uses only bounded outcome labels: published,
failed, retry, lease_lost, error. Existing delivery unknown/dead/retry and overdue-work monitoring
continues to apply. Never add message text, recipient lists or approval tokens to logs or labels.
These changes require a fresh database using the sole initialization migration; no old rows are
rewritten and there is no compatibility rollout.

## Channel calls

`channel.call` lets an agent ask another desk to do a piece of work and receive the answer as the
tool's result, in the same agent step. It is an opt-in built-in: the agent's capabilities list
offers it, and nothing grants it automatically. An agent without the binding is prepared without
the tool and cannot invoke it. The call itself needs no approval; the destination desk's own final
review applies.

**Which desks.** The call names a desk by `channel_id`, and the desk's selected responder handles
it with its own configuration. Launch admits a call only when all of these hold:

- the desk is public, or the calling run's department may ask the desk's department: the same
  department, a calling agent that is a member, role holder or neighbouring head of the desk's
  department, or a request rule on the desk's department for the run's department or one above it
  (see [requests between departments](departments.md#requests-between-departments)). On a
  members-only desk a `participate` grant or the owner's own run is not enough without that. A
  public desk without a rule answers at level 0;
- the desk is enabled and its unit is not archived;
- the desk has a selected, active, message-triggered responder;
- the desk is not one the calling run's chain already answers (`channel_call.cycle`).

Otherwise the call answers a typed error (`channel_call.target_unavailable`, `channel_call.cycle`,
`request.above_level`, the intake errors) or a `denied` closure (`channel_call.desk_disabled`, `channel_call.no_responder`,
`channel_call.destination_unavailable`, `budget.unit_exhausted` for the destination's department
and `budget.goal_exhausted` for the calling run's goal). Each `denied` refusal before launch is
recorded, so a goal's status counts it. A principal's direct inbox is never a call target, and
neither is a room: a call to a room is denied `channel_call.room_target` ("A room is not a desk"),
and rooms are never listed. A caller whose department may not ask the room's
department gets `channel_call.target_unavailable` instead, so it learns nothing about the room.

**What the agent sees.** The tool's description lists the public desks launch would admit when the
agent step is prepared: id, name and declared intake fields, at most 20 desks and 6 KiB. The list
is frozen with the prepared step, so a resume or retry sees the same list, and launch still re-checks
everything. A desk changed later is refused with the usual error. Members-only desks are never
listed; agents call them by an id from their instructions, when the run's department may ask the
desk's department. Nothing is listed while the run can
answer an external correspondent: a customer's trigger message, a customer message on its thread,
or a customer `source_message` in its input. A run inside a call subtree answers the calling agent,
so it is internal. Sample runs list no desks. The desk's **Calls from agents** block, on its
Automatic response card, shows whether agents can call it (and the first reason when not), the
copyable desk id, the responder's label and whether a final review applies.

**Outcomes.** The result's `closure` is `done` (the approved response), `handed_off` (the desk
settled with `channel.hand_off`; the result names the nested run as `run_id` and carries its
content), `denied` (with
a code and reason, including `channel.denied` from `channel.deny`) or `no_reply`. Failures are typed
errors: `workflow.child_failed`, `workflow.child_cancelled`, `channel_call.review_rejected`,
`channel_call.review_expired`, `channel_call.revoked`, `channel_call.response_invalid`. A call
child cannot ask a human (`message.ask` answers `channel_call.interactive_unsupported`), because
its requester is an agent.

**Revocation.** Authority is judged again when the result is consumed. If the request rule was
removed, or lowered below the level the child reads at (a public desk keeps level 0), the desk
was made members-only without a rule, the desk was disabled, the responder binding was deactivated, or the agent was republished without
`channel.call` meanwhile, the call answers `channel_call.revoked` with no content, and the caller's
level is not raised.

**Retries and replay.** A worker restart or a safe retry replays the saved call from its record. It
never starts a second child and never re-selects the responder: a responder chosen while the call
waits does not affect it. Reusing a saved call id with other arguments answers
`channel_call.invalid_input`. A result is consumed once; a replay returns the same receipt.

**Cancellation.** Cancelling the calling run cascades to the call child, including one waiting for
review. A cancelled caller cannot start a new child, and a late child result cannot resume it.

**Approval.** The destination desk's final review policy, reviewers and deadline apply. Only the
approved response becomes the tool result; reviewers approve or reject it. Rejection or expiry closes the call with
`channel_call.review_rejected` or `channel_call.review_expired`. The review shows that approval
returns content to a calling agent, not a message to a customer.

**Limits.** Call children count against the calling tree's existing limits; past the continuation
limit, the call answers `workflow.tool_limit`. An optional `deadline` must be earlier than the
caller's deadline (`channel_call.deadline_invalid`). The child runs to the call's deadline, or else
the caller's; expiry fails the child, and the caller sees `workflow.child_failed`. Call fields are
bounded at 16 KiB, and a result larger than the tool-result bound answers `workflow.tool_result_too_large`.
**Levels.** A run's read ceiling comes from four sources:
1. the access level of the person who started it (manual starts);
2. the access level of its `run_as` person (scheduled and automatic bindings);
3. the access level of the least-cleared person on its thread (level `0` when an external correspondent or no person is on the thread); and
4. for a `channel.call` request, the lowest of the calling run's ceiling, the request rule's level (`0` on a public desk without a rule) and the level of the asked desk's `run_as` person.

A call whose calling run has read content above that ceiling is refused before the child exists with `request.above_level`: "This run has read content at level N; the destination desk accepts this request up to level M". The child's content level joins the caller's when the result is consumed.

**Retention.** The call record and its stored result belong to the calling run's execution and are
deleted with it. A tree retires whole under the ordinary run retention. The messages a call leaves
on the desk's thread, and the caller's note, stay with those threads.

**Inspecting calls.** A calling run's page lists its calls (newest first, at most 50) under
**Desk calls**, and each agent step lists its own. A row shows the call id, the desk, the child
run, the child's own dependency scope, the deadline and the call's phase. It never shows the
request, the fields or the answer. The phase comes from durable rows only:

- **Settled** (with its closure and code): the caller consumed the answer and the result is stored.
- **Child running**, or **Child stalled** when the child's job is not progressing.
- **Awaiting final review**: the child waits on the desk's final-reply review, linked to the
  decision when the viewer may open it. A human decision step inside the child shows as **Child waiting (decision)** instead.
- **Response ready**: the child succeeded and the caller has not resumed yet. **Child failed** or
  **Child cancelled** likewise wait for the caller to resume.
- **Awaiting the caller**, or **Caller stalled**: the call's wait completed and the caller has not
  consumed the answer.
- **Closed without a stored result**: the caller consumed a `revoked` answer, or the caller ended
  first.

A child run's page says which call it answers. The links follow the viewer's access: a child or
caller the viewer cannot read is named without a link, a desk the viewer cannot see is "a desk", and
the responder is shown only to viewers who may read the desk's response settings. The child's
provenance names its own dependency scope, selected when the call launched; ordinary children keep
the root's. The counter `workflow_channel_call_outcomes_total{outcome}` counts dispatch
observations (`launched`, `done`, `denied`, `handed_off`, `no_reply`, `refused`, `error`). It is a
rate signal; find stuck calls from the gauges and phases.

**Samples.** A sample may script `channel.call`. List the desks it may reach under the sample's
call targets, at most 10. Capture freezes each desk's launch facts, responder, final-review
setting, intake and result fields, and needs the author to be able to read the desk's response
settings (otherwise the desk is not found). So a sample may target a members-only desk the author
can manage, although the agent's list shows only public desks. The simulated call runs launch's
checks over the frozen facts. A call refused at launch answers its typed error or `denied` closure,
with no scripted output. For a desk with final review, the script sets `approval`: `true` returns
the scripted answer and `false` returns `channel_call.review_rejected`. Otherwise the scripted
`output` is the answer: a `done`, `handed_off`, `denied` or `no_reply` closure whose `fields` match
the responder's declared result fields, or any object when it declares none. The report labels it
"Simulated call result (author fixture)". A missing desk, review or answer stops the sample with
`channel_call.sample_target_undeclared`, `channel_call.sample_review_undeclared` or
`channel_call.sample_result_undeclared`. A sample does not simulate the call cycle check,
destination admission and audience rules, the caller's level release, the tree's continuation
limit, the desk unit's spend cap, the responder's workflow, or revocation at consumption.

These checks run when a call launches and when its result is consumed. Startup does not validate
grants, desks or responders.

## Agent memory tools

An agent bound to the memory tools can search, browse and read memories of three scopes: the
company's, its own (the agent's), and the person's own private memory. Results never exceed the
run's read ceiling, and a run that reads memory is classified at the highest level it was shown
before the model sees it. `save_memory` saves to the agent's memory by default, or to the
person's private memory; the save is delivered in the background and labelled by what the run has
seen. Saving into company memory is a workflow step, not a tool.

An agent bound to `search_memory` also recalls automatically while memory is enabled: before its
first model call, a pack of its scopes' memories within the read ceiling is frozen into the run's
context as untrusted data, at most a quarter of what the request leaves after its output reserve
and mandatory context, and never more than 8,192 tokens. A slow (past
`MEMORY_SERVICE_RECALL_DEADLINE_MS`) or unavailable service lets the run continue without it. A
run resuming after an interruption re-checks the memory it was shown earlier, recalled or read by
its tools, before calling the model again: memory deleted, corrected or above the ceiling since
fails the step with `memory.context_revoked`, as does memory having been disabled for the
company since; if the service cannot answer, the step retries with `memory.context_unavailable`.

An owner or admin can also turn on capture per agent in company Settings (Memory → Capture),
separately for private sessions and for threads, each with a token allowance per window, an
output limit and an expiry, and a reason that is recorded with who changed it. A completed
exchange is then sent to the memory service to be summarized into memory: only its input and the
agent's accepted answer, never tool arguments or results, recalled memory or internal notes.
Private-session capture covers a person's own manual runs in a private session that is not
attached to a desk or thread and lands in that person's private memory; scheduled,
message-triggered and child runs never reach private memory. Thread capture covers every
completed exchange of the agent in a thread (a desk's, a room's or a direct one), whatever started
the run (customer messages included), and lands where the agent's default save would: the desk's
or room's department, the agent's home outside them, or personal memory for a private agent
(below). It is labelled
at the thread's lowest-reader level, so a reader of that memory cleared to that level can recall
it, and a thread with a public or external reader is captured at level 0. Child branches, failed or cancelled runs and
samples are never captured. Capture stays idle while the operator's generation cap for
the company is 0 and while the deployment has no memory service configured; the first exchange after turning it on can be missed while the target memory
is still being created. Captures are delivered in the background with the same request on every
retry until their expiry; switching capture off stops new windows, not ones already queued.

Restricting agent access to **Selected users** forces new saves and thread captures into the
agent's own memory. All selected users interact with the same agent memory. The owner can
change capture settings, and the previous memory setting applies again if access is widened.

For other agents, an owner or admin can also keep an agent's memory private in the same settings ("Memory outside a
desk"), with a reason that is recorded with who changed it. The manager of the agent's home
department cannot change it. A run of a private agent outside a desk or room then saves and
captures to personal memory instead of its home department: the agent's own memory, or in a
person's own private session that person's private memory. It still reads its home, and desks and
rooms always write to their own department. The setting is read when a run is admitted, so runs
already started keep the value they began with, and changing it moves nothing already saved.

Private memory is reachable only from a person's own manual start in a private session (not in a
desk or thread), and from children of that run run as the same person. Scheduled and
message-triggered runs never reach it. The author of the workflow, its binding or its agent is not
checked: a person who manually runs a colleague's workflow lets that workflow's agent read their
private memory, and the workflow can send what it read wherever its author chose. Run only
workflows you trust with your private memory, as authorized admins can already inspect a private
run.

## Feedback learning passes

Each department with learning on runs the `learning-review` template on its own desk every 1, 6
or 24 hours ([feedback learning](learning.md)). A pass is an ordinary workflow run, so it is
observed and operated like one:

- **Failures.** A failed pass appears in the run-failure attention list like any other run. Its own
  failure never becomes a learning signal. Signals it had claimed are returned to the queue by the
  next pass with one deferral; a signal deferred twice is dropped and counted.
- **Reviews.** A pass that needs review parks a `decision.human` for the department's lead and
  reviewer role holders with a 7-day deadline. An expired or rejected review applies nothing.
- **Spend.** The analyst's model calls run as the pass's `run_as` manager and count against the
  department's spend cap. A pass with no pending signals and no fold-due layer ends after
  `learning.gather` without a model call, so a quiet department costs no tokens.
- **One at a time.** A second pass of the same department that starts while one is unfinished ends
  at once with `state: "busy"`.

**The signal cap is the early warning.** A department holds at most 500 pending signals; feedback
beyond that is dropped and counted in "Dropped signals" on the department's Learning section,
which also shows "Skipped above level" for pending signals the pass could not read. A rising
dropped count means the pass is not keeping up (failing, waiting on reviews, or running too
rarely); a nonzero skipped count means the pass runs as someone cleared too low. Fix the cause
rather than raising the cap: it bounds both the queue and what one department can store.

## Agent history and retention

`agent.run` automatically stores its exact supplied context and accepted logical JSON output. A
trusted message thread shares one stream for each actual agent. Manual/scheduled work uses its
authenticated private session; an explicit authenticated session reference can reuse it. Business
JSON cannot select a conversation. Each child branch has its own private history, even when it
uses the same agent as its parent. Classifiers and agent decisions do not create logical exchanges.
Human questions, tool approval, delivery continuation and safe retries resume the same exchange.
A genuinely new task receives a new ordered exchange. A room turn's history is the newest exchanges
of the room thread that fit both the model's context and what its discussion's 128,000-token
allowance has left, never less than the step's mandatory input; it is frozen when the step is
prepared ([rooms](rooms.md#limits)).

The run step's **Agent history** disclosure lists at most 16 metadata entries per page and can
inspect one bounded payload at a time. It uses current run-inspect authority (managing the run's
department and viewing its desk or direct thread; a deskless run belongs to the root) and current
access level, including for private and child runs. An otherwise authorized
manager can inspect a private run they manage; ordinary membership or customer thread access alone is insufficient.
A lower authorized viewer sees only restricted order/state/timing. Each cursor, source and detail
request authorizes again. Completed accepted pairs use their immutable exchange classification;
in-flight input also observes the current source run classification. Source links separately check
the source's current permission and level. Retirement of an agent does not erase retained history.

The authenticated API is
`GET /api/companies/{company_id}/workflow-runs/{run_id}/steps/{execution_id}/history`.
`limit` is 1..16 (default 16); pass its opaque `next` value as `after` to read older entries.
`exchange={exchange_id}` inspects one exchange of that derived stream and takes no page parameters.
The run/execution anchor must be genuine. A sample ID, another stream's cursor or an unrelated
source handle grants no access. Reads neither dispatch work nor call a model.

**Produced** means the agent accepted a logical output, including JSON `null`. Workflow, desk
response and delivery status appear separately. A later workflow failure, cancellation or permanent
delivery failure does not erase Produced. Queued, waiting for an agent turn, active, waiting for
human input, and failed/cancelled before output are distinct states.

The next call selects only completed retained pairs within its current ceiling: at most 16 pairs
and 64 KiB of logical seed, with mandatory current input/output reservation taking priority in the
request budget. The frozen view shows the exact selected pairs, eligible-budget omissions and
request budget. Hidden or expired pairs are not presented as eligible omissions. Preparation stays
frozen through retry/resume: it is never silently refreshed. If an old selected source expires,
a retained owning preparation still shows its exact copied seed and labels the old source expired.
If the owning payload expires, the inspector says so and does not reconstruct it. It never exposes
a raw checkpoint, provider continuation or dispatch credential configuration.

These initial history limits are code-owned, with no new configuration keys:

| Resource | Limit |
| --- | --- |
| Retained payload records, including queued/active | 128 per conversation; 2048 per company |
| Recent terminal payload target | 64 per conversation; eligible payloads also expire after 90 days |
| Company pressure | Above 1536 retained payloads, expire oldest eligible copies toward 1536; sparse streams have no guaranteed minimum |
| Metadata, including expired rows | 4096 per conversation; 32768 per company |
| Conversations | 2048 per company |
| Pending work | Existing 32 per conversation; 256 per company |
| Individual stored input/output, frozen preparation, provenance | 1 MiB/1 MiB, 2 MiB, 256 KiB |

The existing supervised storage worker runs every 60 seconds, uses at most 4 company candidates
per discovery page and a 256-record cleanup budget split between payload expiry and unused scopes.
Each operation has the existing 6-second application budget and native statement/lock bounds. Its
cursors advance past protected/busy/error prefixes and wrap. A terminal history copy can expire
after its own execution/job has retired even when later workflow steps are still running. Active
turns, live human/tool continuations, failed exchanges or failed own jobs before their original source deadline (including produced output
needed for same-execution retry), unresolved
effects and required delivery/audit pins stay protected. At a hard bound, preparation backs off
without creating another history record/checkpoint or entering the provider. Existing activation
replay reuses its stored slot. There is no history reset control.

Expiry clears only history's output/preparation copies. Immutable digests, original identity,
classification, timing and Produced proof remain. `expired_count` includes deleted old metadata;
`expired_through_order` is the contiguous expired prefix rather than the largest hole. Source
workflow/checkpoint/audit copies remain under the existing90-day whole-root policy and its effect,
usage and external-rerun pins. They are not silently rewritten to satisfy history-copy limits.
Only safely expired metadata cascades with eligible source retirement. Empty scopes are pruned
only without live scoped work or native references; a later recreated stream has a new window ID.

Use the existing cancel, safe retry and reconciliation controls when a turn is stuck. Resolve
unknown effects/delivery through their existing owners; never erase fencing or issue SQL repairs
to make space. Safe retry keeps its logical exchange and recorded effects. A new task is separate
work. A separate workflow-conversation product and replacement-conversation controls remain future
support, not an available recovery action.

Structured `agent_history.*` events contain identifiers, counts, states and numeric levels.
`durability=staged` describes work inside an uncommitted transaction, including terminal output
and turn release; it is not evidence of commit. Public preparation/checkpoint verification, committed cancellation and
expiry/pruning report verified outcomes; an unresolved checkpoint acknowledgment is explicitly
unknown. Correlate the exact source execution/checkpoint with its durable state before recovery.
Fixed counters include `agent_history_payloads_expired_total`, `agent_history_payloads_skipped_total`
and `agent_history_scopes_pruned_total`; these in-process counts complement durable state and are
not a multi-instance audit ledger. Bodies, credentials and approval tokens are excluded.

## External event triggers

Signed inbound webhooks and diff-gated change-watchers admit immutable workflow runs through the
same workflow admission spine and per-department spend caps as email and scheduled triggers, and
also enforce a per-company active-run ceiling (default `32`, set by [operators](#job-limits)) on external trigger admissions
(`Webhook` and `ChangeWatch`). Manage both under `/ui/triggers` (linked from `/ui/schedules`).
Access follows strict per-unit management authority: company admins manage company-wide and desk
triggers; delegated unit managers see and manage only triggers attached to their managed desks;
plain members, outsiders, and cross-unit managers receive `404`.

### Signed inbound webhooks (`POST /hooks/{company_slug}/{endpoint_key}`)

Inbound webhook deliveries are unauthenticated by session cookies and verified exclusively by
cryptographic signature before queueing or inspecting binding state. Any unknown company/endpoint,
paused trigger, missing secret, invalid signature, stale timestamp, or sandbox-blocked company
returns a uniform `401 Unauthorized` JSON response
(`{"accepted":false,"error":"Webhook verification failed"}`) with zero database rows created and
zero existence or state disclosure.

| Verifier preset (`verifier_kind`) | Required / recognized headers and payload fields |
| --- | --- |
| `StandardWebhooksV1` | `webhook-id`, `webhook-timestamp`, `webhook-signature` (`v1,<base64>` space-separated list). The secret is `whsec_` followed by base64 of 24–64 bytes; any other secret verifies nothing |
| `StripeV1` | `stripe-signature` (`t=<unix>,v1=<hex>`); deduplicate by JSON event ID via `idempotency_key_path` (e.g., `$.id`). Stripe issues the secret: see the runbook below |
| `GitHubSha256` | `x-hub-signature-256` (`sha256=<hex>`); `x-github-delivery` and `x-github-event` are shown in the inspector only |
| `LinearSha256` | `linear-signature` (`<hex>`) and the signed JSON body field `webhookTimestamp`, which must be present and fresh. The `linear-timestamp`, `linear-delivery` and `linear-event` headers are shown in the inspector only |
| `GenericHmacSha256` | Set in the create form: `signature_header` (required), optional `signature_prefix`, `encoding` (`hex` default, or `base64`), optional signed `timestamp_header`, optional `delivery_id_header` (shown only), `tolerance_seconds`. A configuration the verifier would refuse is refused at create |

Code-owned webhook ingress bounds (not separate environment variables):

- **Pre-authentication body cap:** `1 MiB` (`MAX_INBOUND_EVENT_PAYLOAD_BYTES`) rejected with `413`
  before signature verification.
- **Per-trigger payload cap:** `max_payload_bytes` defaults to `256 KiB` (configurable `1 KiB..=1 MiB`)
  and is enforced after signature verification (`413`). Malformed JSON with a valid signature
  returns `400` without queuing a delivery.
- **Signature header & replay window:** signature headers are capped at `2048` bytes and at most
  `8` signature candidates. Replay `tolerance_seconds` defaults to `300` seconds; configured values
  outside `10..=3600` seconds fail closed (`401`) rather than clamping.
- **Deduplication & filter/projection:** deliveries deduplicate per
  `(company_id, trigger_id, idempotency_key)` and return `202` idempotently. The key is only ever
  something the signature covers: the value at `idempotency_key_path` in the body, the signed
  Standard Webhooks `webhook-id`, or a hash of the signed timestamp and body. A provider's
  unsigned delivery header (GitHub, Linear, Generic `delivery_id_header`) never makes a replay a
  new delivery. As a consequence, GitHub's **Redeliver** of a delivery that is still retained is a
  duplicate. Filter rules and input
  projection run inside `WebhookTriggerWorker` on the queued delivery with bounded JSON-path
  evaluation; unmatched deliveries settle cleanly as `ignored` (`filter_not_matched`) with zero
  workflow runs admitted. The projected input may be up to `2 MiB`, above the largest accepted
  payload. Before storing a delivery its filter keeps, ingress builds the input the worker will
  build and checks it against the bound workflow version's `max_context_bytes` (bytes, nodes and
  depth, as admission does). An input the workflow cannot take is answered `413 Payload Too
  Large` and stored nowhere, so the sender sees the failure. A delivery whose binding is
  reconfigured to a smaller limit after it was accepted, or whose input fails the workflow's own
  `input_schema`, still settles `ignored` (`schema_mismatch`); **Test trigger** shows both.
- **Backlog bound:** a trigger holding `1,000` unsettled deliveries (`pending`, `retryable` or
  `processing`) answers a new delivery `429 Too Many Requests` and stores nothing, so the provider
  retries it later. A duplicate of a stored delivery still gets `202`.
- **History bound:** each stored delivery removes up to `64` of the trigger's settled deliveries
  (`completed`, `ignored`, `dead_letter`) beyond its newest `max_dedup_rows` (default `10,000`), so
  deduplication covers that many recent deliveries. Deliveries older than `retention_days` are
  removed by the worker's periodic sweep. Unsettled deliveries are never pruned. Workers claim
  each company's oldest due deliveries first, so one company's backlog never holds back another's.

### Webhook secret custody and rotation runbook

- Signing secrets are encrypted at rest in `workflow_webhook_triggers` (`enc:v2` AES-256-GCM bound
  to `(company_id, trigger_id, slot)` AAD) using `CREDENTIAL_ENCRYPTION_KEYS` and
  `CREDENTIAL_ENCRYPTION_ACTIVE_VERSION`, and are included in the standard credential KEK rotation
  command inventory.
- Creating a webhook or clicking **Rotate secret** in `/ui/triggers` returns the plaintext secret
  once with `Cache-Control: no-store`, in a container htmx keeps out of its history cache.
  Subsequent `GET` views never re-display persisted secrets or envelopes.
- **Provider-issued secrets:** **Set signing secret** stores a secret the provider shows, sealed
  like a generated one and with the same grace window. Surrounding whitespace is trimmed; a secret
  is `16..=256` visible ASCII characters, and Stripe and Standard Webhooks secrets start with
  `whsec_`. Stripe always issues its secret, so a Stripe trigger is created `paused` with no
  secret, offers no **Rotate secret**, and activates only after its secret is set. Every other
  scheme can also take a provider's secret this way.
- **Zero-downtime rotation:** choose a dual-secret grace window (`0h`, `1h`, `24h`, or `72h` in the
  UI; server enforces `0..=168` hours). During the grace window, the previous primary secret stays
  valid as the secondary slot while you update the external provider; `0h` revokes the prior secret
  immediately.
- **Blueprint imports:** Blueprint exports never contain signing secrets. Imported webhooks start
  `paused` with no primary secret and refuse activation until an authorized manager sets or
  generates a secret and explicitly resumes the trigger.
- **Inspector & dry run:** `/ui/triggers` shows the last `50` deliveries with sensitive-key
  scrubbing, fail-closed `redact_json`, and `<= 512`-byte UTF-8 truncation. The preview is computed
  once, when the delivery is stored, so rendering the inspector never reads the payloads. **Test trigger**
  validates filter rules, projected input, and the binding's compiled workflow `input_schema`
  without writing deliveries, firings, or runs (sample payload capped at `64 KiB`, headers at
  `8 KiB`).

### Webhook rate-limit tuning

- **Per-trigger transactional admission limit:** configure `max_runs_per_minute` (`1..=600`) per
  webhook trigger. A delivery over the admission budget, or over the company ceiling (default `32`)
  queued or running runs admitted by external triggers (other runs do not count), or arriving while
  the company's [limit on runs waiting to start](#job-limits) is reached, is deferred
  rather than dropped: it returns to `retryable` with last error class `deferred`, its attempt
  given back, and is offered again after a quarter of its age (`15` seconds to `5` minutes).
  A delivery still deferred `24` hours after it was received is dead-lettered as
  `deferral_expired`. Refusals and deferrals surface on `/ui/work` under binding refusals.
- **Per-process ingress limiter:** each app instance also enforces an in-memory ingress ceiling of
  `max(60, 4 * max_runs_per_minute)` requests per minute per trigger (tracking up to `4096`
  triggers per process). Requests above that ceiling receive `429 Too Many Requests` JSON without
  entering PostgreSQL.

### Diff-gated change-watchers

Change-watchers poll read-only, non-approval HTTP, MCP, or integration-backed operations on a
configured interval (`300..=86400` seconds / 5m–24h), compute deterministic digests in Rust at zero
LLM cost, and admit workflow runs only on detected change (or when `emit_on_no_change` is enabled).

- **Start safely with `seed_without_firing`:** enable `seed_without_firing` when creating a watcher
  against an existing collection so the first poll records baseline digests (`baseline_seeded`)
  with zero runs instead of backfilling historical items.
- **Choose the right diff mode:** use `WholeSnapshotHash` (with `ignore_paths` for volatile fields
  such as timestamps or request IDs) for single-document snapshots, and `ItemCollection`
  (`items_path`, `item_id_path`, optional `cursor_path` or `track_removals`) for lists of records.
  `track_removals` and `cursor_path` are mutually exclusive.
- **Code-owned watcher bounds:** upstream responses are capped at `1 MiB`, for owned connections
  and connected apps alike (an action step's reply stays at `32 KiB`); a larger response is a
  configuration error (`config_error`), not a transient one. `ItemCollection` polls fail closed
  above `500` items per poll (`MAX_WATCHER_ITEMS_PER_POLL`); `watch_seen_items` retains at most
  `max_seen_items` per watcher (default `10,000`, configurable `500..=100,000`, never below one
  poll's `500`-item page; `30`-day default retention, pruned in `1,024`-row batches; `5,000`-item
  cap `MAX_TRACKED_REMOVAL_ITEMS` when `track_removals = true`); emitted diff payloads are strictly
  bounded to `<= 64 KiB`.
- **Query template placeholders:** `{{now_iso}}` and `{{last_checked_iso}}` render as UTC to the
  second with `Z` (`2026-12-09T09:00:00Z`); `{{today}}` and its offsets use the watcher's timezone.
  `{{last_checked_iso}}` is the start of the last poll whose changes were all recorded (the
  watermark): a failed poll, a refused one, or one with more changes than `max_runs_per_poll` keeps
  it, so the next poll asks for the same window again. Before the first recorded poll it is the
  current time. In a raw HTTP operation's `path`, placeholders are percent-encoded as URL
  components; a `path` that is exactly `{{cursor}}` (a next-page path) is used as written. Spec
  operations, MCP tools and connected apps receive the values as is.
- **Redefining a watcher:** a Blueprint update that changes its source kind, connection, operation,
  query template, diff mode or diff configuration starts it again as if new. The preview says so;
  the apply clears the baseline, digest, cursor, watermark and seen items, ends any poll in flight
  (its commit is refused), and the next poll seeds again under `seed_without_firing`.
- **Workers:** a worker claims one due watcher at a time and keeps its lease alive while fetching,
  so a slow source never delays another watcher's poll past its lease.
- **Checked before it runs:** `/ui/triggers` and Blueprint apply the same rules to a watcher's
  query template, diff configuration and ranges, so neither stores one the worker would refuse as
  configuration. Creating or resuming a watcher on `/ui/triggers`, and a Blueprint apply that
  starts one, require an enabled, reachable, read-only operation that needs no approval.
- **Origin edits during a poll:** a poll sends its request only to the origin it resolved when it
  started. If the connection's origin is edited while it fetches, that poll ends as `config_error`
  and the next poll uses the new origin; no resume is needed.
- **Auth failures, backoff, and recovery:** transient `5xx`/`429` errors back off exponentially
  (`30s` doubling to `1h`), honouring upstream `Retry-After`, and never poll sooner than the
  watcher's own interval. A `403` with a retry hint (`Retry-After`, or `x-ratelimit-remaining: 0`
  with `x-ratelimit-reset`, as GitHub sends) is a rate limit, not an authentication failure. Three
  consecutive authentication failures (`401`/`403`/revoked grant) auto-pause the watcher
  (`status = 'paused'`, `consecutive_auth_failures >= 3`) and surface a high-priority **Watcher
  paused** item in `/ui/work` with a manager-only link to `/ui/triggers`. After reconnecting
  credentials, use **Poll now (dry run)** on the paused watcher to verify live upstream
  connectivity and diff output with zero database mutations before clicking **Resume**.
- **Skipping irrelevant items (`watch.skip_item`):** `ItemCollection` runs include each changed
  item's `"content_digest": "sha256:<64 lowercase hex>"` — at top level on `PerItem` `added` and
  `updated` runs (omitted on `removed`, preserved on `item_truncated` runs) and on each element of
  `added` and `updated` in `Batched` runs (preserved on `items_truncated` runs; `removed` remains
  an array of `item_key` strings). Workflows started by an `item_collection` change-watcher can call
  `watch.skip_item` with `{item_key, content_digest}` to mark that item `skipped` in
  `watch_seen_items` and record `skipped_by_run_id`. The compiler requires every workflow (and
  `workflow.call` / `flow.repeat` child workflow) containing `watch.skip_item` to declare a
  watcher-compatible `input_schema` (accepting `PerItem` or `Batched` item payloads); at runtime,
  `watch.skip_item` fences writes to the `item_collection` watcher that started the root run
  (stopping at cross-desk `workflow_channel_calls` boundaries), failing terminally with
  `watch.not_watcher_run` for manual, message, schedule, webhook, or `WholeSnapshotHash` runs. If
  the item's digest has already changed or the item is no longer tracked, `watch.skip_item` returns
  `{skipped: false, reason: "digest_mismatch" | "item_not_found", item_key, content_digest}`
  without failing the run. What a skip changes: an unchanged item is never reported again anyway,
  skipped or not, so a skip does not silence later changes. When the skipped item's content
  changes, the next poll reports it as `updated` and the skip ends. With `track_removals`, a
  skipped item that disappears upstream produces no `removed` event. The `/ui/triggers` watcher
  inspector shows `skipped_by_run_id` for each
  skipped row, and **Unskip** / **Reset all skipped** clears `skipped_by_run_id`, sets `status =
  'seen'` with `recheck_pending = true`, and causes the very next poll to report the item again
  (protected against concurrent in-flight poll touches).
- **Dry runs:** each makes a live request, so a watcher may be dry-run once every `10` seconds and
  a company may have two in flight (per process). A refused source shows why; a transient failure
  shows only "The upstream could not be reached", with the detail in the server log under the
  watcher id. Other errors are answered as server errors.

### External trigger telemetry

In-process counters emitted on `monitoring::counter=info` (preserve `monitoring::counter=info` and
`monitoring::gauge=info` in `RUST_LOG`):

- `webhook_triggers_received_total` (labeled by `scheme` and `result`: `stored`, `duplicate`)
- `webhook_signature_failed_total` (labeled by `reason`, plus `scheme` on signature/timestamp errors)
- `webhook_triggers_rate_limited_total` (labeled by `stage`: `ingress`, `backlog`)
- `webhook_triggers_deferred_total` (labeled by `reason`: `rate_limited`, `budget_exceeded`)
- `change_watch_polls_total` (labeled by `outcome`: `baseline_seeded`, `no_change`, `changed`,
  `heartbeat`, `refused`, `config_error`, `transient_error`, `auth_error`, `auto_paused`)

Durable deployment-wide gauges on `GET /metrics`: `workflow_change_watch_lag_seconds`,
`workflow_change_watchers_auto_paused`, and `workflow_webhook_deliveries_dead_letter_last24h`.
Inspect `/ui/work` (`team_work`) for auto-paused watchers and repeated external trigger refusals.

### Workflow run retention metrics

The storage worker reports `workflow_storage_oldest_terminal_root_finished_timestamp_seconds`
as the oldest finish time among terminal run trees eligible for retirement apart from their
age. This includes recent roots that have not reached the 90-day cutoff. A successful
observation with no eligible roots reports zero. The
`workflow_storage_protected_terminal_roots` gauge counts terminal trees with a retirement
blocker on the root or any descendant, once per tree. A learning signal still claimed by a
pass protects that pass's tree. Historical learning source snapshots remain available after
the source runs retire.

## Google Sheets operations and recovery

Named Google Sheets (`google-sheets-v1`) actions record sanitized run, execution, invocation, tool,
connection revision, outcome, and timestamp telemetry without logging raw spreadsheet rows or OAuth
credentials. OpenBot approval and Google's own sharing/confirmation policy are evaluated
independently; use the run step diagnostics panel (`/ui/workflow-runs/{run_id}`) to classify and
recover from failures:

- **Deleted file or renamed tab (`mcp.tool_error`):** definitive provider tool errors end the call
  with zero retries. Verify the file and tab name in Google Sheets, update the workflow's literal
  A1 range or spreadsheet ID, publish a new version, and grant any replacement file on the
  department's `sheets_mcp` connection.
- **Revoked or disconnected Google account (`mcp.authentication_rejected`):** pre-dispatch
  authorization checks fail closed with zero provider calls. Reconnect the owner's personal Google
  account in Vault, verify selected files via Google Picker, and reset/reconfirm the department
  connection.
- **Interactive confirmation required (`mcp.interaction_required` / JSON-RPC `-32021`):** Google
  reported `MissingRequiredClientCapability`. OpenBot stops cleanly without retrying,
  auto-accepting, or switching endpoints, and does not park the run in write reconciliation.
  Inspect the file's Google sharing list and permissions in Google Drive or Google Sheets
  (private owner-only files typically run unattended, while files shared with other accounts can
  trigger interactive Google policy prompts).
- **Quota or rate limit (`mcp.quota_exceeded` / HTTP `429` / `-32029`):** wait before starting a
  new run; OpenBot stops cleanly without auto-reappending.
- **Schema drift (`mcp.integration_catalog_changed`):** Google's offered tool schema no longer
  matches the reviewed contract. Refresh discovery and re-review the connection's tools and sheet
  grants before starting a new run.
- **Invalid Sheets read (`mcp.invalid_result`)** ends the step without reconciliation. Check the
  range and reviewed output schema before starting another run. A malformed write response
  still requires reconciliation if the write could have reached Google.
- **Uncertain append or update (`waiting (reconciliation)` / `mcp.unresolved`):** when a response
  is lost after a write could have reached Google, OpenBot enters the reconciliation flow and
  never automatically reappends. Inspect the target Google Sheet using your stable business
  reference (such as `lead_id`), record a reconciliation note if needed, and verify whether the
  row already exists before starting any fresh run so rows are not duplicated. Read-only
  `google-sheets-v1` runs remain eligible for standard reruns. A Sheets write anywhere in the
  original or candidate version, including a pinned child or workflow tool, blocks a rerun.
