# 02 — Browser, Shell, and File Workflow Steps

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Expose sandboxed browser automation, bounded shell execution, and workspace file operations as
first-class, durable OpenBots workflow steps and agent tools—preserving marker-first action
reconciliation, approval gates, zero-trust credential injection, and `ObjectStore` artifact
custody.

Depends on [01 — Sandbox runtime port and isolation contract](01-sandbox-runtime-port-and-isolation-contract.md)
and existing `ActionService` (`src/application/workflow/`).

## Batch 02A — `computer.browser`, `computer.shell`, and `computer.file` action handlers

Extend the workflow step/tool registry (`src/domain/workflow/graph.rs`,
`src/adapters/workflow_computer/`):

- **Three cohesive, bounded action primitives (usable both as deterministic workflow steps and as
  Rig agent tools with per-action approval flags):**
  1. **`computer.browser`**: `navigate`, `snapshot_ax_tree` (compact accessibility tree for low
     token cost), `screenshot` (stored in `ObjectStore`, returning artifact handle + dimensions),
     `click`, `type`, `select`, `wait_for`, `download_last_file`, `fill_secret` (see Batch 02B),
     and `request_human_takeover` (transitions cleanly to Step 03's parked gate).
  2. **`computer.shell`**: executes a command inside `/workspace` with explicit `timeout_seconds`
     (capped at e.g. 120s), bounded stdout/stderr capture (e.g. 64 KiB head+tail truncation with
     full output saved as an `ObjectStore` artifact if larger), exit code, and explicit
     `requires_approval` policy for mutating or network-touching scripts.
  3. **`computer.file`**: `list`, `read_excerpt`, `write`, `import_thread_attachment` (copies an
     authorized thread/knowledge attachment from `ObjectStore` into `/workspace/in/`), and
     `export_artifact` (hashes a generated PDF/CSV/report from `/workspace/out/` into `ObjectStore`
     and attaches it to the workflow output or outbound reply).
- **Deterministic marker-first & budget enforcement:**
  - Every `computer.*` call passes through `ActionService` with a unique execution marker,
    per-step lease heartbeat, compute-minute budget accounting, and access-level check (an agent
    running at access level $L$ cannot attach to a `SandboxComputer` carrying data above $L$).
  - If a browser page signals a CAPTCHA, 2FA/MFA prompt, or blocked login, the browser controller
    returns a structured `HumanInterventionNeeded` outcome rather than looping indefinitely.

**Focused checks:** `workflow_computer_steps_` database-backed tests using a deterministic in-memory
fake `SandboxProvider`:
- `import_thread_attachment` -> `computer.shell` -> `export_artifact` round-trips a file through
  `ObjectStore` with SHA-256 verification and access-level enforcement.
- Oversized stdout truncates safely and spills to `ObjectStore`.
- Timeout and approval-required steps park and resume deterministically without duplicate execution.

## Batch 02B — Origin-pinned vault secret injection at the sandbox boundary

Bridge `LocalIntegrationGateway` (Plan 05 / existing vault) into `SandboxComputerService` so bots
can log in to web portals or call authenticated CLIs **without the LLM ever seeing passwords or
API keys**:

- **`computer.browser.fill_secret(vault_binding_slug, field_selector)`:**
  - Queries the browser controller for the active top-level frame's exact `https://origin`.
  - Verifies the vault credential's pinned origin matches `https://origin` identically (refuses
    HTTP, subdomain mismatches, or cross-origin iframes).
  - Resolves the secret inside the Rust server via `LocalIntegrationGateway`, sends it over the
    encrypted internal RPC channel directly into the DOM input field (never logged, never returned
    in step output or AX tree), and emits `AuditAction::CredentialUsed { tool: "browser_act" }`
    (Plan 04).
- **`computer.shell` scoped env injection:**
  - Accepts declared `secret_env_bindings` mapped from approved company vault slots; injects them
    only for the single child process lifetime and scrubs any matching byte sequence from captured
    stdout/stderr before returning to the workflow engine.

**Focused checks:** `sandbox_secret_injection_` tests proving:
- Origin mismatch or cross-origin iframe refuses injection before touching the vault.
- Injected secret never appears in step outputs, AX snapshots, stdout/stderr, or audit logs.
