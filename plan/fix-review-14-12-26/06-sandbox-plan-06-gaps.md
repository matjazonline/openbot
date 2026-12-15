# Fix review 06 — Gaps in plan 06 (BYO-VM runner and isolation guard)

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Source:** commit `e0aa730b`, which changed only `plan/06-sandboxed-bot-computers/{README,01,05}.md`.

**Status:** done, 2026-12-14. This phase edits plan 06 only; no code. It must land before
plan 06 batch 01C is implemented.

## Outcome

Plan 06 states how each of the following works, and its batches carry checks for each:

- a step reaches a runner tunnel held by another app instance;
- the customer-installed daemon is versioned against the server;
- what OpenBots can and cannot guarantee about egress on customer hardware;
- what credential the runner presents;
- how the server knows it is multi-tenant.

## Gaps

### 6.1 Multi-instance routing is unspecified

**Where:** `01-sandbox-runtime-port-and-isolation-contract.md` batch 01C.

**Problem:**
- A runner holds one outbound WSS connection, which terminates on one app instance.
- The workflow step that calls `ByoRunnerProvider` can run on any instance.
- The plan does not say how a command reaches the instance that holds the tunnel. The live-viewer
  stream (plan 06 phase 03) has the same problem.

**Required plan text:**
- Pick a mechanism:
  - a DB-backed command queue claimed by the tunnel-holding instance, woken by `LISTEN/NOTIFY`,
    with results written back and the caller waiting with a deadline; or
  - instance-addressed forwarding with a recorded owner lease.
- State the behaviour on failure:
  - when the owning instance dies mid-command, use the `ActionService` markers;
  - when two instances both believe they own a runner, fence the owner lease by connection
    generation.
- Add a focused check: two app instances in one test, with the command issued on the instance
  that does not hold the tunnel.

### 6.2 The daemon's wire protocol has no versioning

**Problem:**
- The runner daemon runs on customer VMs, and the operator does not control when it is upgraded.
- The repository's "reset the database" policy covers server data, not installed software.

**Required plan text:**
- A versioned hello handshake. The server refuses a daemon below the minimum supported version
  with a clear error in `/ui`.
- A documented upgrade path for the daemon.
- A compatibility test pair: old daemon against new server, and new daemon against old server.
- Reuse the Cloudroom connection machinery rather than building a second tunnel stack. It already
  has framing, a bounded hello, a capacity bound, revocation, TLS tests and a compatibility probe
  (`src/adapters/http/routes/local_machine_connection/`, `integrations/cloudroom-plugin/src/protocol.ts`).
  State in the plan what is shared and what differs.

### 6.3 Egress isolation on a BYO VM cannot be enforced by OpenBots

**Where:** the README's invariant 2 says every sandbox routes egress "solely through a
per-company egress proxy".

**Problem:**
- On a company's own VM, the daemon, Docker and the network belong to the customer.
- The `169.254.169.254` and loopback blocks are defaults the daemon applies. OpenBots cannot
  guarantee them.

**Required plan text:**
- Restate invariant 2 per runtime: enforced for managed runtimes, and runner-enforced and
  customer-trusted for BYO.
- The `/ui` and `docs/deploy.md` copy say the same. This follows the root `AGENTS.md` rule "Docs
  and UI copy state what is enforced".
- State what OpenBots still enforces server-side for BYO:
  - tenant binding of every frame;
  - credential injection rules;
  - knowledge-level limits on what is sent to the runner.

### 6.4 "mTLS" in the heading, a hashed bearer token in the schema

**Where:** batch 01C's heading says mTLS, but the pairing text and schema describe a per-runner
credential stored as `token_hash`.

**Decision D6.1:**
- Use a per-runner bearer credential over TLS, pinned to the deployment's certificate chain and
  stored hashed.
- Drop "mTLS" from the plan.
- The pairing token is single-use, expires within minutes, and is stored hashed.
- Credential rotation overlaps briefly. Revocation closes the tunnel within a stated bound.

### 6.5 "Multi-tenant mode" has no configuration key

**Problem:**
- The runtime guard refuses shared plain `runc` "in multi-tenant deployments" and allows it in
  "single-tenant/dev mode".
- No configuration key is named.

**Required plan text:**
- Name the key read in `src/infra/config.rs`, for example `SANDBOX_TENANCY=single|multi`, and
  default it to `multi`.
- Startup refuses a `runc`-only provider configuration when tenancy is `multi`.
- `docs/deploy.md` names the key. This follows the root `AGENTS.md` rule that docs name only keys
  the application reads.

## Steps

1. Edit `plan/06-sandboxed-bot-computers/README.md`:
   - invariant 2 (6.3);
   - the architecture paragraph (6.1, 6.2).
2. Edit `01-sandbox-runtime-port-and-isolation-contract.md`:
   - batch 01C (6.1, 6.2, 6.4);
   - batch 01B's runtime guard (6.5).
   - Add each new focused check to the batch it belongs to.
3. Edit `05-integration-verification-and-operations.md`:
   - the two-instance routing test;
   - the daemon compatibility pair;
   - the BYO egress statement in the runbook.

## Focused checks

- `python3 scripts/check-integration-docs.py`: reset notices and links.
- Read the edited plan once against the root `AGENTS.md` rules for docs, configuration keys and
  concurrency tests.

## Results

Implemented 2026-12-14. Documents only.

- `README.md`: the architecture section gains a routing and a versioning paragraph, the Cloudroom
  bullet says the runner reuses its connection code, invariant 1 names `SANDBOX_TENANCY`, and
  invariant 2 is stated per runtime (enforced on managed runtimes; runner-enforced and
  customer-trusted on BYO, plus what the server still enforces).
- `01-…`: a 01B "Tenancy setting and startup guard" section; 01C rewritten "…over outbound WSS"
  with credential (D6.1), routing and versioning sections and their checks.
- `05-…`: the two-instance routing test, the daemon compatibility pair, the revocation bound and
  the BYO egress text for the `docs/deploy.md` runbook.
- Routing decision: a PostgreSQL command queue claimed by the tunnel-holding instance, woken by
  the process listener, fenced by connection generation; a dead owner ends the step as outcome
  unknown through the `ActionService` markers. Revocation closes the tunnel within 30 s (plan
  target); pairing tokens expire within 10 minutes.
- "mTLS" removed everywhere except plan 06 file 01 line 80, which describes the socket inside the
  sandbox, not the runner credential; left for the owner to decide.
- `python3 scripts/check-integration-docs.py`: passed.
