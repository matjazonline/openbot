# 01 — Sandbox Runtime Port and Isolation Contract

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Define the tenant-scoped `SandboxComputer` domain model, PostgreSQL lifecycle/leasing state
machine, strict network/resource isolation contract, and the pluggable **`SandboxProvider` port**
with a production-hardened Docker driver (and clean driver contract for Kubernetes pods and
ephemeral cloud MicroVMs).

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
- **Schema (`sandbox_computers` and `sandbox_computer_leases`):**
  - `(id, company_id, scope_kind, department_id, agent_id, provider_kind, provider_instance_id, state, access_level, cpu_millicores, memory_mib, disk_mib, idle_sleep_seconds, egress_allowlist_json, last_active_at, control_holder_user_id, control_lease_expires_at, lease_execution_id, lease_expires_at, created_at, updated_at)`
  - Strict state enum: `Provisioning`, `Sleeping`, `Waking`, `Running`, `AwaitingHuman`,
    `Stopping`, `Destroyed`, `Failed`.
  - Composite FKs tying `department_id` and `agent_id` to `company_id`.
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
company quota enforcement, and competing-claimant wake/sleep race safety.

## Batch 01B — `SandboxProvider` port, hardened Docker driver, and egress proxy

Create `src/adapters/sandbox/{mod,docker,kubernetes_contract,egress_proxy}.rs`:

- **`SandboxProvider` trait (`src/application/sandbox/ports.rs`):**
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
    `--read-only` rootfs with tmpfs `/tmp` and bounded `/workspace` volume, `--pids-limit`,
    `--memory`, `--cpus`, and attachment ONLY to an internal Docker network (`--internal`) whose
    sole exit is the OpenBots **Egress Proxy**.
- **Per-company Egress Proxy:**
  - Enforces DNS resolution validation + CIDR deny list (RFC1918, loopback, link-local,
    `169.254.169.254`, IPv6 ULA/loopback) + optional company domain allowlist before forwarding
    CONNECT/HTTP traffic; logs destination hostnames to `organization_audit_events` (Plan 04).
- **Kubernetes & MicroVM driver readiness:**
  - Keep `SandboxProvider` completely decoupled from Docker CLI/API types so a Kubernetes Pod
    driver (using `NetworkPolicy` + gVisor/Kata runtimeClass) or remote MicroVM API (Fly Machines /
    Firecracker) plugs in with zero application-layer changes.

**Focused checks:** `sandbox_egress_proxy_` unit/network tests proving RFC1918/metadata/localhost
SSRF blocks and allowlist enforcement, plus `sandbox_docker_driver_` tests (gated gracefully when
Docker daemon is unavailable in minimal local runs, required in `./scripts/check.sh`).
