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
- a first-class **BYO-VM Company Runner** driver (outbound-only WSS agent paired in `/ui` and
  authenticated by a per-runner bearer credential over TLS, so each company can host its own VM
  with zero shared kernel across tenants), and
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
  - `sandbox_runners`: `(id, company_id, name, status, runtime_isolation_tier, token_hash, last_heartbeat_at, capabilities_json, revoked_at, created_at, updated_at)` — tracks company-owned BYO-VM hosts paired over an outbound WSS tunnel. Batch 01C adds the credential, connection-lease and protocol columns and the pairing and command tables.
  - `sandbox_computers`: `(id, company_id, runner_id, scope_kind, department_id, agent_id, provider_kind, provider_instance_id, state, access_level, cpu_millicores, memory_mib, disk_mib, idle_sleep_seconds, egress_allowlist_json, last_active_at, control_holder_user_id, control_lease_expires_at, lease_execution_id, lease_expires_at, created_at, updated_at)`
  - Strict state enum: `Provisioning`, `Sleeping`, `Waking`, `Running`, `AwaitingHuman`,
    `Stopping`, `Destroyed`, `Failed`.
  - Composite FKs tying `department_id`, `agent_id`, and `runner_id` to `company_id`.
- **Multi-tenant host-isolation guard:**
  - `SandboxComputerService` checks the resolved provider's `runtime_isolation_tier` (`Runc`,
    `Gvisor`, `Kata`, `MicroVm`, `ByoCompanyVm`) before provisioning.
  - When `SANDBOX_TENANCY=multi` (the default; see 01B), provisioning on a shared host with `Runc`
    is **rejected at runtime**; companies must either pair their own `ByoCompanyVm` runner or
    target a host driver configured with `Gvisor`, `Kata`, or `MicroVm`.
  - Plain `Runc` is allowed only when `SANDBOX_TENANCY=single` or when running *inside* a
    company's own dedicated BYO-VM runner.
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
- **Tenancy setting and startup guard:**
  - `src/infra/config.rs` reads `SANDBOX_TENANCY`, accepting `single` or `multi` and defaulting to
    `multi` when unset. Any other value fails startup with an error naming the key.
  - With `multi`, startup refuses a configuration in which any shared-host provider runs plain
    `Runc` (a `runc`-only Docker provider included), naming the provider and the key. `single`
    allows `Runc`. BYO-VM runners are paired at runtime and are not part of this check; the `runc`
    inside a company's own runner is allowed in both modes.
  - The runtime guard in 01A reads the same parsed value, so a provider resolved after startup is
    refused on the same rule.
  - `docs/deploy.md` names `SANDBOX_TENANCY`, its values and its default when this ships (05B),
    per the root `AGENTS.md` rule that documentation names only keys the application reads.

**Focused checks:** `sandbox_egress_proxy_` unit/network tests proving RFC1918/metadata/localhost
SSRF blocks and allowlist enforcement, plus `sandbox_docker_driver_` tests (gated gracefully when
Docker daemon is unavailable in minimal local runs, required in `./scripts/check.sh`), plus
`sandbox_tenancy_config_` unit tests: unset parses to `multi`, `single`/`multi` parse, any other
value fails startup, and with `multi` a `runc`-only provider configuration is refused at startup
while `single` accepts it.

## Batch 01C — BYO-VM Company Runner (company-hosted VM over outbound WSS)

Create `src/adapters/sandbox/byo_runner.rs`, `src/adapters/http/routes/sandbox_runners.rs`, and the
lightweight runner entrypoint (`deploy/sandbox-runner/`):

- **Company-scoped pairing in `/ui`:**
  - Company admin creates a BYO-VM runner in `/ui` -> OpenBots mints a single-use pairing token
    scoped to `company_id` that expires within 10 minutes (Cloudroom's `PAIRING_TTL_SECONDS` is
    600) and is stored only as a hash (`sandbox_runner_pairings(id, company_id, runner_id,
    token_hash, expires_at, consumed_at)`).
  - Admin installs and starts the runner daemon on their own VM (Linux/Docker or gVisor/Kata); the
    runner exchanges the pairing token for a rotatable per-runner credential (stored hashed in
    `sandbox_runners.token_hash`) and maintains an **outbound-only TLS/WSS control & stream
    tunnel** to OpenBots (zero inbound ports required on the customer VM).
- **Runner credential (decision D6.1):**
  - The runner presents a per-runner **bearer credential over TLS**. There is no client
    certificate. The daemon pins the deployment's certificate chain, which the pairing bundle
    carries, and refuses a server that does not present it.
  - The server stores only the credential's hash, with a `credential_generation` on
    `sandbox_runners`.
  - Rotation overlaps briefly: after a new credential is issued, the previous one is accepted for
    at most 5 minutes or until the runner first connects with the new one, whichever comes first.
  - Revocation sets `revoked_at` and bumps `credential_generation`. Queued commands for the runner
    fail at once, and the owning instance closes the tunnel within **30 seconds** (plan target). It
    learns of the revocation through a `NOTIFY` and also re-checks the credential generation on
    every heartbeat (15 s, as Cloudroom's `HEARTBEAT_SECONDS`), so a missed notification still
    closes the tunnel inside the bound.
- **Multi-instance routing (decision):** a runner holds one tunnel, which terminates on one app
  instance, while the step calling `ByoRunnerProvider` can run on any instance. Commands reach the
  tunnel through a PostgreSQL command queue; instance-addressed forwarding is not used.
  - `sandbox_runners` gains `connection_generation`, `connection_owner` (instance id) and
    `connection_expires_at`, the same owner lease Cloudroom keeps on `local_machines`. Accepting a
    tunnel bumps the generation and takes the lease; heartbeats renew it.
  - `sandbox_runner_commands(id, company_id, runner_id, sandbox_computer_id, action_execution_id,
    kind, payload_json, state, claimed_generation, result_json, error, deadline_at, claimed_at,
    completed_at, created_at)` with state `Queued | Claimed | Completed | Failed | Expired`,
    bounded payload and result sizes, and composite FKs to `company_id`.
  - The caller, after the `ActionService` possible-dispatch marker is committed, inserts a
    `Queued` row and sends `pg_notify` on a runner-command channel. It then waits for the row to
    reach a terminal state, woken by a completion notification and re-reading the row on a short
    interval in case a notification is missed, until `deadline_at` (the command's hard timeout
    plus a small margin).
  - The owning instance receives the notification through the per-process `PgListener` in
    `src/infra/events.rs`, claims `Queued` rows for its runners with `FOR UPDATE SKIP LOCKED`
    only while its generation equals `sandbox_runners.connection_generation`, records
    `claimed_generation`, sends the command over the tunnel, and writes the result back under the
    same generation check.
  - Two instances that both believe they own a runner (a reconnect landed elsewhere before the
    old socket closed): the newer accept has the higher generation. The older instance's claims
    and result writes fail the generation check, and it closes its socket.
  - The owning instance dies mid-command: its lease expires and the claimed row is marked
    `Failed` (owner lost). It is never re-queued. `computer.*` kinds are marker-owned effect kinds
    (`marker_owned_effect_kind` in `src/application/workflow/actions/failure.rs`), so the step
    resolves through the existing marker path as `EffectOutcomeUnknown` rather than being
    resent. A row that expires while still `Queued` was never sent and is retry-safe.
  - The live-viewer stream (step 03) uses the same routing: `open_display_stream` and takeover
    input are commands on this queue, and display frames return as bounded result chunks over the
    same table and notification path. Step 03 sets frame-rate and chunk bounds against this path;
    if they cannot be met, step 03 records a different stream route as its own decision and still
    honours the owner lease.
- **Wire protocol and versioning:**
  - The daemon is installed and upgraded by the customer, and the repository's reset policy
    covers server data, not installed software. The tunnel protocol therefore has a supported
    range `MIN_RUNNER_PROTOCOL..=RUNNER_PROTOCOL` rather than one exact version.
  - Hello handshake: the daemon sends its daemon version, the protocol range it speaks and its
    capabilities. The server picks the highest version both sides support. If none exists, it
    refuses the connection, records the issue on the runner, and `/ui` shows it on the runner page
    (daemon version, required minimum, upgrade instructions). A daemon refuses a server whose range
    is entirely below its own minimum and logs the reason.
  - Upgrade path: each server release supports the previous runner protocol version as well as the
    current one, so operators upgrade the server first and then each daemon. `deploy/sandbox-runner/`
    documents the steps (stop, replace, restart; credential and pairing are kept). This is a
    wire-protocol window for customer-installed software, not data compatibility; server data
    still follows the reset policy.
  - **Reused from Cloudroom** (`src/adapters/http/routes/local_machine_connection/`,
    `src/application/local_agents/bounds.rs`, `integrations/cloudroom-plugin/src/protocol.ts`),
    moved into shared code rather than copied:
    - chunked framing with its own frame version (`framing.rs`, `FRAME_VERSION`,
      `MAX_FRAME_BYTES`, `MAX_CHUNK_BYTES`, `REASSEMBLY_SECONDS`);
    - the bounded hello under a handshake deadline (`HANDSHAKE_SECONDS`, `driver::initialize`);
    - the per-process connection cap (`MAX_CONNECTIONS`, refusing with 503 when exhausted);
    - hashed credential verification and connection fencing (`acquire_connection`,
      `ConnectionFence` with connection generation and owner);
    - recording a refused protocol as a connection issue shown in `/ui`
      (`ConnectionIssue::IncompatibleProtocol`);
    - the TLS test harness (`tls_tests.rs`);
    - the compatibility-probe approach in `integrations/cloudroom-plugin/compatibility/`.
  - **What differs:**
    - Cloudroom requires an exact `PROTOCOL_VERSION` match in the `x-openbot-protocol-version`
      header and the hello; the runner negotiates within a range.
    - The runner has its own logical message schema (sandbox operations instead of agent-session
      commands) and its own protocol version constant.
    - The runner adds the cross-instance command queue above and pins the deployment's
      certificate chain.
    - Cloudroom's compatibility probe proves the plugin against pinned Cloudroom host builds;
      the runner's compatibility pair proves daemon and server against each other's previous
      release.
- **`ByoRunnerProvider` (`SandboxProvider` implementation):**
  - Routes `provision` / `wake` / `sleep` / `destroy` / `exec_command` / `browser_rpc` / file ops /
    `open_display_stream` through the command queue and the authenticated tunnel to the runner's
    local hardened Docker backend—reusing the exact same sandbox image, workspace caps, and
    live-viewer protocol.
  - Strict tenant binding: `ByoRunnerProvider` verifies `sandbox_computer.company_id ==
    runner.company_id` on every frame; revocation closes the tunnel within the 30-second bound
    above and dispatch is refused from the moment it commits.
  - Optional company-local egress policy: on a BYO-VM runner, the company admin may explicitly
    allowlist specific private CIDRs/internal portals reachable from their own VM while keeping
    cloud metadata (`169.254.169.254`) and host loopback blocked by default. These are defaults
    the daemon applies on hardware OpenBots does not control. The runner page in `/ui` says egress
    isolation on a BYO-VM is enforced by the runner and trusted to the customer, and lists what
    OpenBots enforces server-side (README invariant 2).

**Focused checks:** `sandbox_byo_runner_` integration tests using an in-process mock runner peer:
- Pairing exchange: the pairing token is single-use, refused after expiry, and stored only as a
  hash; rotation accepts the old credential only inside the overlap window; revocation refuses new
  dispatch at once and closes the tunnel within 30 seconds, including when the revocation
  notification is suppressed and only the heartbeat re-check sees it.
- TLS: the daemon refuses a server certificate outside the pinned chain (reusing the `tls_tests.rs`
  harness).
- Strict `company_id` isolation: Company B cannot dispatch commands or open streams on Company A's
  runner.
- Clean fail/retry behavior when a company's runner disconnects mid-step (no duplicate side effects
  under `ActionService` markers).

`sandbox_runner_routing_` database-backed tests with two app instances (separate instance ids and
listeners) on one database:
- The tunnel is held by instance A and the command is issued on instance B; the result reaches B
  before its deadline.
- Competing claimants: both instances hold an owner lease for the same runner at different
  generations; only the current generation claims and writes results, and the stale instance
  closes its socket.
- Instance A dies after claiming a command: the row ends `Failed` (owner lost), is never re-sent,
  and the step resolves through the marker path as outcome unknown.
- A command still `Queued` at its deadline ends `Expired`, and the step retries it.

`sandbox_runner_protocol_` tests:
- A mock daemon offering only `MIN_RUNNER_PROTOCOL` connects to the current server and negotiates
  it.
- A mock daemon whose range starts above `RUNNER_PROTOCOL` but includes it negotiates
  `RUNNER_PROTOCOL`.
- A daemon below the minimum is refused, the issue is recorded, and the `/ui` runner page shows the
  upgrade message.
- Expired, interleaved, corrupt and oversized chunks are refused (the cases Cloudroom's
  `framing_tests.rs` covers), a hello past the handshake deadline is refused, and a connection past
  the capacity bound gets 503 (as Cloudroom's `connection_resource_tests.rs`).
