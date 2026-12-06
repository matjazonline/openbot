# 03 — Live Viewer and Human Takeover Gates

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Let authorized company operators watch a bot computer's screen live inside `/ui`, take interactive
mouse/keyboard control (`Take control` / `Release control`), and resolve **"Needs you"** parked
workflow steps (such as MFA, SSO login, or portal confirmations) so the workflow resumes cleanly
from the exact parked step.

Depends on [01 — Sandbox runtime port and isolation contract](01-sandbox-runtime-port-and-isolation-contract.md)
and [02 — Browser, shell, and file workflow steps](02-browser-shell-and-file-workflow-steps.md).

## Batch 03A — Authenticated live screen viewer and exclusive `Take control` lease

Create `src/application/sandbox/viewer.rs` and `src/adapters/http/routes/sandbox_viewer.rs`:

- **Short-lived, RBAC-checked viewer sessions:**
  - Opening the Computer panel in `/ui` (from a Desk, Room, Agent, or Run detail view) authorizes
    the signed-in user against the computer's company, department scope, and `access_level`.
  - Mints a short-lived (e.g., 5 min, renewable while tab active), single-use WebSocket ticket
    proxied through OpenBots (`GET /ws/companies/{company_id}/computers/{computer_id}/stream`)—
    sandbox display ports are **never** exposed directly to the public internet.
  - Default mode is **read-only view** (watch live + **Save screenshot** button that downloads a
    redacted PNG).
- **Exclusive `Take control` lease:**
  - Clicking **Take control** acquires a fenced lease on `sandbox_computers`
    (`control_holder_user_id`, `control_lease_expires_at`, 120s TTL with client heartbeat) using an
    atomic compare-and-swap SQL update.
  - While a human holds control:
    - All agent/workflow `computer.browser` and `computer.shell` mutations against that computer
      pause cleanly (refused with `ComputerHeldByHuman`, never racing the human's cursor).
    - Other viewers see a live banner: *"Controlled by Maya Chen"*.
  - Clicking **Release control** (or lease expiry after idle disconnect) clears the lease and
    emits an audit event (`sandbox.control.released`).

**Focused checks:** `sandbox_viewer_auth_` and `sandbox_takeover_lease_` database-backed tests:
- Plain member outside the department/access-level ceiling receives `404` on stream ticket and
  takeover endpoints.
- Competing-claimants test: two operators clicking **Take control** simultaneously result in
  exactly one lease holder and a clean `409 Conflict` naming the active holder for the second.

## Batch 03B — `"Needs you"` parked workflow gate and `/ui/work` integration

Integrate human takeover directly into OpenBots' existing parked-run & Work List architecture:

- **Reuse `wait.event` + Work List (`/ui/work`):**
  - When a `computer.browser` step or agent invokes `request_human_takeover(reason, instructions)`
    (e.g., *"Enter SMS verification code on vendor portal"*), the step parks the workflow run in
    `awaiting_human_takeover` (extending the existing decision/wait projection so `/ui/work` shows
    it alongside `decision.human` items, with a direct **Open computer & take control** button).
  - Keeps the sandbox computer warm for a bounded takeover window (`TAKEOVER_WAIT_TIMEOUT`, e.g.,
    30 min default; if timed out, fails or escalates via the existing workflow escalation ladder in
    `src/domain/entities/workflow_escalation.rs`).
- **Deterministic completion (`I'm done` / `Skip` / `Cancel`):**
  - When the operator resolves the prompt on screen and clicks **I'm done** (or **Skip** with an
    optional operator note), OpenBots releases the control lease, captures a post-takeover browser
    snapshot summary, records the settlement atomically (fenced against duplicate clicks), and
    enqueues immediate workflow resumption.
  - When Plan 03 (Slack/Teams/WhatsApp) is enabled, sends a notification card with a direct link to
    the authenticated OpenBots viewer page.

**Focused checks:** `sandbox_needs_you_gate_` database-backed tests verifying:
- Parked step appears in `/ui/work`, blocks agent mutations during takeover, resumes on **I'm done**
  with operator attribution, and escalates cleanly if unaddressed past deadline.
- Concurrent **I'm done** + **Skip** submissions settle exactly once.
