# 01 — Sandbox Runtime Port and Isolation Contract

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Define the tenant-scoped `SandboxComputer` and `SandboxRunner` domain models, PostgreSQL
lifecycle/leasing state machine, strict multi-tenant host/network/resource isolation contract, and
the pluggable **`SandboxProvider` port** with:

- a hardened **Docker driver** (supporting `runsc`/gVisor and `kata` OCI runtimes for shared-host
  isolation, while restricting plain `runc` strictly to local dev, single-tenant mode, or execution
  inside a company's own BYO-VM),
- a first-class **BYO-VM Company Runner** driver (outbound-only WSS/mTLS agent paired in `/ui` so
  each company can host its own VM with zero shared kernel across tenants), and
- a clean driver contract for Kubernetes pods (gVisor/Kata `runtimeClass` + `NetworkPolicy`) and
  ephemeral cloud MicroVMs (Firecracker / Fly Machines).

Depends on existing company/department scopes (`docs/departments.md`), `src/adapters/crypto/`,
and `src/adapters/guarded_http.rs`.

## Batch 01A — Domain model, schema, and leased computer lifecycle

Add `src/domain/entities/sandbox_computer.rs`, `src/application/sandbox/mod.rs`, and extend
`migrations/20260817000000_init_schema.sql`:

- **Scope model (Team vs. Private):**
  - `SandboxScope::Department { department_id }` (shared team workspace volume for agents in a
    department, each run getting an isolated browser profile/tab or explicit shared session).
  - `SandboxScope::AgentPrivate { agent_id }` (isolated workspace volume and browser profile for
    sensitive roles like Finance/HR).
  - `SandboxScope::EphemeralRun { run_id }` (fresh zero-state sandbox torn down immediately when
    the workflow run terminates—ideal for untrusted document/CSV analysis).
- **Schema (`sandbox_runners`, `sandbox_computers`, and `sandbox_computer_leases`):**
  - `sandbox_runners`: `(id, company_id, name, status, runtime_isolation_tier, token_hash, last_heartbeat_at, capabilities_json, revoked_at, created_at, updated_at)` — tracks company-owned BYO-VM hosts paired via outbound WSS/mTLS.
  - `sandbox_computers`: `(id, company_id, runner_id, scope_kind, department_id, agent_id, provider_kind, provider_instance_id, state, access_level, cpu_millicores, memory_mib, disk_mib, idle_sleep_seconds, egress_allowlist_json, last_active_at, control_holder_user_id, control_lease_expires_at, lease_execution_id, lease_expires_at, created_at, updated_at)`
  - Strict state enum: `Provisioning`, `Sleeping`, `Waking`, `Running`, `AwaitingHuman`,
    `Stopping`, `Destroyed`, `Failed`.
  - Composite FKs tying `department_id`, `agent_id`, and `runner_id` to `company_id`.
- **Multi-tenant host-isolation guard:**
  - `SandboxComputerService` checks the resolved provider's `runtime_isolation_tier` (`Runc`,
    `Gvisor`, `Kata`, `MicroVm`, `ByoCompanyVm`) before provisioning.
  - In multi-tenant deployments, provisioning on a shared host with `Runc` is **rejected at
    runtime**; companies must either pair their own `ByoCompanyVm` runner or target a host driver
    configured with `Gvisor`, `Kata`, or `MicroVm`.
  - Plain `Runc` is allowed only when the server is explicitly configured in single-tenant/dev mode
    or when running *inside* a company's own dedicated BYO-VM runner.
- **Idle-sleep & reaper worker (`SandboxLifecycleWorker`):**
  - Fenced by `ExecutionLease`; puts idle running computers to sleep after `idle_sleep_seconds`
    (preserving persistent workspace volume for Department/AgentPrivate scopes; destroying
    EphemeralRun instances) and cleans up orphaned provider containers/pods on startup recovery.
- **Company quotas & Plan 01 wall:**
  - Per-company cap on concurrent running computers and total monthly compute-minutes (wired into
    department budget tracking).
  - Refuses provisioning for non-`production` sandbox companies (`company_kind != 'production'`)
    unless explicitly running in zero-egress mock mode.

**Focused checks:** `sandbox_computer_lifecycle_` database-backed tests verifying state transitions,
company quota enforcement, multi-tenant plain-`runc` rejection, composite `company_id` runner
scoping, and competing-claimant wake/sleep race safety.

## Batch 01B — `SandboxProvider` port, hardened Docker driver, and egress proxy

Create `src/adapters/sandbox/{mod,docker,kubernetes_contract,egress_proxy}.rs`:

- **`SandboxProvider` trait (`src/application/sandbox/ports.rs`):**
  - `isolation_tier() -> RuntimeIsolationTier` (`Runc | Gvisor | Kata | MicroVm | ByoCompanyVm`)
  - `provision(spec) -> ProviderHandle`
  - `wake(handle)` / `sleep(handle)` / `destroy(handle)`
  - `exec_command(handle, cmd_spec) -> ExecResult` (bounded bytes + hard timeout)
  - `browser_rpc(handle, browser_cmd) -> BrowserResult`
  - `read_file` / `write_file` (scoped strictly inside `/workspace`, symlink-escape checked)
  - `open_display_stream(handle, viewer_session) -> StreamEndpoint`
- **Hardened container/sandbox image contract (`deploy/sandbox-computer/Dockerfile`):**
  - Non-root UID/GID (`sandbox:sandbox`), Chromium + minimal CLI tools (Python, jq, poppler,
    libreoffice-headless optional), lightweight in-sandbox RPC daemon listening only on a
    mutual-TLS or per-boot random-token Unix/internal socket.
  - Docker driver enforces: `--cap-drop=ALL`, `--security-opt=no-new-privileges:true`,
    `--read-only` rootfs with size-capped tmpfs `/tmp` and disk-quota-enforced `/workspace` volume,
    `--pids-limit`, `--memory`, `--cpus`, optional `--runtime=runsc` (gVisor) or `--runtime=kata`
    (Kata Containers) for kernel-isolated multi-tenant hosts, and attachment ONLY to a **dedicated
    per-sandbox `--internal` network** (or `com.docker.network.bridge.enable_icc=false`, zero
    east-west container traffic) whose sole exit is the OpenBots **Egress Proxy**.
- **Per-company Egress Proxy:**
  - Enforces DNS resolution validation + CIDR deny list (RFC1918, loopback, link-local,
    `169.254.169.254`, IPv6 ULA/loopback) + optional company domain allowlist before forwarding
    CONNECT/HTTP traffic; logs destination hostnames to `organization_audit_events` (Plan 04).
- **Kubernetes & MicroVM driver readiness:**
  - Keep `SandboxProvider` completely decoupled from Docker CLI/API types so a Kubernetes Pod
    driver (using `NetworkPolicy` + gVisor/Kata `runtimeClass`) or remote MicroVM API (Fly Machines
    / Firecracker) plugs in with zero application-layer changes.

**Focused checks:** `sandbox_egress_proxy_` unit/network tests proving RFC1918/metadata/localhost
SSRF blocks and allowlist enforcement, plus `sandbox_docker_driver_` tests (gated gracefully when
Docker daemon is unavailable in minimal local runs, required in `./scripts/check.sh`).

## Batch 01C — BYO-VM Company Runner (company-hosted VM over outbound WSS/mTLS)

Create `src/adapters/sandbox/byo_runner.rs`, `src/adapters/http/routes/sandbox_runners.rs`, and the
lightweight runner entrypoint (`deploy/sandbox-runner/`):

- **Company-scoped pairing in `/ui`:**
  - Company admin creates a BYO-VM runner in `/ui` -> OpenBots mints a short-lived, single-use
    pairing token scoped to `company_id`.
  - Admin installs and starts the runner daemon on their own VM (Linux/Docker or gVisor/Kata); the
    runner exchanges the pairing token for a rotatable per-runner credential (stored hashed in
    `sandbox_runners.token_hash`) and maintains an **outbound-only TLS/WSS control & stream
    tunnel** to OpenBots (zero inbound ports required on the customer VM).
- **`ByoRunnerProvider` (`SandboxProvider` implementation):**
  - Routes `provision` / `wake` / `sleep` / `destroy` / `exec_command` / `browser_rpc` / file ops /
    `open_display_stream` over the authenticated tunnel to the runner's local hardened Docker
    backend—reusing the exact same sandbox image, workspace caps, and live-viewer protocol.
  - Strict tenant binding: `ByoRunnerProvider` verifies `sandbox_computer.company_id ==
    runner.company_id` on every frame; revoking or rotating a runner token immediately closes the
    tunnel and refuses further dispatch.
  - Optional company-local egress policy: on a BYO-VM runner, the company admin may explicitly
    allowlist specific private CIDRs/internal portals reachable from their own VM while keeping
    cloud metadata (`169.254.169.254`) and host loopback blocked by default.

**Focused checks:** `sandbox_byo_runner_` integration tests using an in-process mock runner peer:
- Pairing exchange, token rotation, and immediate disconnect/rejection on revocation.
- Strict `company_id` isolation: Company B cannot dispatch commands or open streams on Company A's
  runner.
- Clean fail/retry behavior when a company's runner disconnects mid-step (no duplicate side effects
  under `ActionService` markers).
