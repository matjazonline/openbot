# 06 — Sandboxed "Bot Computers" (Browser + Shell) with Human Takeover & Teach-by-Watching

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and status

Status: proposed implementation plan, 2026-12-06. Nothing in this plan is implemented.

Give OpenBots agents and deterministic workflows access to **isolated, sandboxed virtual
computers** (real Chromium browser, shell terminal, persistent/ephemeral filesystem, and virtual
display) with **live screen viewing**, **"Needs you" human takeover** (for SSO, MFA, or legacy
vendor portals), and **"Teach a task" screen recording** that synthesizes a reviewable OpenBots
skill or workflow draft.

This directly addresses the limitation noted in `README.md` ("Rig executes in the server process
and is not a sandbox") and fulfills the isolated execution backend roadmap in `plan/todo.md`, while
strictly preserving OpenBots' deterministic workflow architecture.

### Architectural strategy: keep Agent Runtime (Rig) and Computer Runtime strictly separate

Following clean hexagonal boundaries, Rig never executes shell commands or browsers inside the
OpenBots server process. Instead, computer actions are ordinary durable workflow/tool actions
dispatched across a pluggable **`SandboxProvider` port**:

```text
Workflow Engine / Rig Agent Step (server process, zero shell/browser privileges)
  ──> ActionService (marker-first, leased, approval-gated, budgeted)
  ──> SandboxComputerService (src/application/sandbox/)
        ├── SandboxProvider port (pluggable drivers: Docker | Kubernetes Pod | MicroVM / Remote API)
        │     └── Isolated Sandbox Container/VM (non-root, seccomp, no host network, egress proxy)
        │           ├── Browser Controller (CDP / Playwright daemon inside sandbox)
        │           ├── Shell & File Executor (bounded stdout/stderr, timeout, resource cgroups)
        │           ├── Credential Injector (origin-locked autofill/env injection, never sent to LLM)
        │           └── Authenticated Display Streamer (short-lived token proxy for live view/takeover)
        ├── ObjectStore (src/adapters/storage/) for bounded screenshots, downloads, and artifacts
        ├── Parked Run Takeover Gate (extends wait.event + /ui/work "Needs you" item)
        └── Skill Recorder -> Draft Skill / Procedure (reuses skill_library + plan/builder-workflow gate)
```

### Integration with existing OpenBots code

- **Extends Workflow Engine & `ActionService`:** Adds `computer.browser`, `computer.shell`, and
  `computer.file` step/tool handlers reusing existing `ExecutionLease`, marker-first action
  reconciliation, `decision.human` approval gates, and department budgets.
- **Reuses `wait.event` & Work List (`/ui/work`):** A bot hitting MFA, a login wall, or an
  unexpected portal prompt emits a structured `HumanTakeoverRequired` park state that surfaces in
  `/ui/work` and (when Plan 03 is enabled) in Slack/Teams—resuming the exact parked step once an
  authorized human completes the interaction and clicks **I'm done**.
- **Reuses `LocalIntegrationGateway` (Plan 05) & Encrypted Vault:** Site logins and API secrets
  are injected *inside* the sandbox boundary only when the active browser tab matches the secret's
  pinned HTTPS origin, never printed into model context or shell transcripts.
- **Reuses `ObjectStore` (`src/adapters/storage/`):** Screenshots, downloaded PDFs/CSVs, and
  execution artifacts are hashed, access-level scoped, and stored using the exact attachment
  storage pipeline already proven in production.
- **Reuses `skill_library` & `plan/builder-workflow`:** "Teach a task" recordings produce a draft
  skill or draft procedure that passes through the existing human review gate before publication.
- **Distinct from `integrations/cloudroom-plugin`:** Cloudroom bridges a customer's *existing*
  local developer machine over outbound WSS; Sandbox Computers are company-scoped, ephemeral or
  managed isolated execution environments controlled by OpenBots with strict egress/resource
  boundaries.

## Non-negotiable invariants

1. **Zero host escape or privilege escalation.** Sandbox containers/VMs run non-root with dropped
   Linux capabilities, read-only rootfs (writable workspace volume only), `no-new-privileges`,
   PID/CPU/memory/disk cgroup limits, and zero access to host Docker sockets, host filesystem, or
   OpenBots database/secrets.
2. **Strict network egress isolation.** Every sandbox routes outbound HTTP/HTTPS through a
   per-company egress proxy enforcing RFC1918/loopback/cloud-metadata (`169.254.169.254`) blocks
   and optional company domain allowlists. Eval sandbox companies (Plan 01) cannot spawn or wake
   live network-enabled sandboxes.
3. **Never bypass anti-bot/CAPTCHA gates automatically.** When a browser session encounters a
   CAPTCHA, MFA prompt, or human-verification gate, the agent must pause and request human takeover
   (`Needs you`) so a real human operator completes it in the visible viewer; automated solving or
   bypass is explicitly disallowed.
4. **Origin-pinned secret injection & protected recording.** Vault credentials injected into a
   browser or shell are bound to exact HTTPS origins and redacted from screenshots/stdout; during
   "Teach a task" recording, **Protected Input** mode masks keystrokes completely so passwords never
   enter the recorded trace or synthesized skill.
5. **Tenant-isolated live viewing & exclusive control leases.** Live screen streaming uses
   short-lived, single-company, RBAC-checked tokens; only one authorized operator can hold the
   **Take control** lease at a time, and every takeover/release is audited (`Plan 04`).

## Implementation order

| Step | Deliverable | Depends on |
| --- | --- | --- |
| [01 — Sandbox runtime port and isolation contract](01-sandbox-runtime-port-and-isolation-contract.md) | `SandboxProvider` port, `sandbox_computers` schema & lifecycle state machine, egress-proxy & cgroup isolation, Docker local driver + Kubernetes/MicroVM driver interface | Existing `ActionService`, `ObjectStore`, `guarded_http` |
| [02 — Browser, shell, and file workflow steps](02-browser-shell-and-file-workflow-steps.md) | Durable `computer.browser`, `computer.shell`, `computer.file` workflow actions, bounded artifact capture to `ObjectStore`, origin-pinned vault secret injection | 01 (and optional Plan 05 vault origins) |
| [03 — Live viewer and human takeover gates](03-live-viewer-and-human-takeover-gates.md) | RBAC-scoped live screen viewer proxy, exclusive `Take control` lease, `"Needs you"` parked-run pause/resume integrated with `/ui/work` and `wait.event` | 01–02 |
| [04 — Teach-by-watching skill recorder](04-teach-by-watching-skill-recorder.md) | Opt-in browser/shell demonstration recorder with `Protected Input` masking, draft skill/procedure synthesizer routed through existing authoring review gates | 02–03 and `skill_library` |
| [05 — Integration, verification, and operations](05-integration-verification-and-operations.md) | Network/egress escape tests, multi-tenant isolation, competing-operator takeover races, secret-redaction proofs, operator runbook, final full CI gate | 01–04 |

## Verification contract

Each batch specifies focused unit, container/mock-driver, and PostgreSQL-backed tests (including
competing-claimant tests for computer wake/sleep leases and human takeover). Run focused checks per
batch and execute `./scripts/check.sh` once in Step 05.
