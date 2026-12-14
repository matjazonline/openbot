# 05 — Integration, Verification, and Operations

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Verify end-to-end sandbox security, egress isolation, human takeover concurrency, secret redaction,
and operational readiness, then pass the repository's full CI gate.

Depends on Steps [01](01-sandbox-runtime-port-and-isolation-contract.md) through
[04](04-teach-by-watching-skill-recorder.md).

## Batch 05A — Adversarial isolation, takeover, and end-to-end verification

Add integration suites under `src/adapters/sandbox/` and `src/adapters/persistence/workflow/`:

1. **Container, east-west, & egress escape tests:**
   - Inside a real Docker sandbox (CI required), verify: non-root UID, read-only rootfs outside
     `/workspace` and `/tmp`, blocked access to `127.0.0.1`, RFC1918 subnets, and
     `169.254.169.254`, blocked east-west traffic between two concurrently running sandboxes,
     blocked symlink traversal (`../../etc/passwd`) in `computer.file`, and cgroup memory/PID/disk
     enforcement.
2. **Multi-tenant isolation, runtime guard, & BYO-VM runner tests:**
   - Multi-company provisioning on a shared plain-`runc` Docker host is refused unless `gvisor` /
     `kata` / `microvm` or a company-owned `ByoRunner` is configured.
   - Company B cannot view, stream, take control of, or execute steps against Company A's
     `SandboxComputer` or paired `SandboxRunner`.
   - Full BYO-VM runner lifecycle: pair over outbound WSS -> execute `computer.browser` /
     `computer.shell` + live stream -> revoke runner token -> immediate disconnect and dispatch
     rejection.
   - A low-access-level agent/user cannot attach to a high-access-level department computer or
     download its `ObjectStore` screenshots.
3. **Full `"Needs you"` & `"Teach a task"` end-to-end journey:**
   - Workflow navigates to local test portal -> portal demands MFA -> step parks as
     `awaiting_human_takeover` -> shows in `/ui/work` -> operator acquires exclusive `Take control`
     lease -> completes MFA using `Protected Input` -> clicks `I'm done` -> workflow resumes,
     exports CSV to `ObjectStore`, and attaches it to the reply.
4. **Competing-claimants concurrency suite:**
   - Concurrent wake/sleep transitions, concurrent `Take control` acquisitions, and concurrent
     `I'm done` vs. timeout escalation races.

## Batch 05B — Operational runbook, resource sizing, and final full-suite gate

- Document sandbox sizing, multi-tenant host isolation requirements (why shared plain `runc` is
  blocked across companies, how to enable `--runtime=runsc`/Kata/MicroVMs, and how companies pair
  and revoke **BYO-VM runners**), egress allowlist defaults, and incident teardown procedures in
  `docs/deploy.md` (naming only real `src/infra/config.rs` env vars).
- Update `README.md` to clarify the boundary between in-process Rig reasoning and sandboxed
  `computer.*` execution.
- Refresh Trail index (`trail build`) if needed and run `trail check`.
- Run the **final full verification suite** before declaring completion:
  ```sh
  cargo fmt --check
  git diff --check
  python3 scripts/check-integration-docs.py
  ./scripts/check.sh
  ```
  Record exact commands, results, and any unavailable environment prerequisites explicitly.
