# 07 — Desktop journey, operations and release

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Requires [01–06](README.md). Prove the assembled application through production routes and
workers. This file is also the release record. Fill it in during implementation.

## A. Integration tests

Start the assembled OpenBot router on loopback with real session persistence, real knowledge
search and disposable Postgres. Use a separate public-client test harness that performs
discovery, browser authorization, PKCE exchange and MCP initialization over HTTP. Drive the
actual consent page. A helper may create fixtures but must never insert the successful grant
or bypass the HTTP authorization path. Use synthetic data with unique canary strings.

| Journey | Observation required |
| --- | --- |
| First connection | A logged-out user signs in, picks company A instead of B, consents to a subset, sees only those tools, then reconnects after sign-out |
| Ceiling | Member 7, company maximum 5, approved 4. Search and fetch return level 4, exclude level 5. Lower the member to 2 with the same bearer and limit both stores to 2. A write is refused. |
| Ownership | Same department names in two companies, two personal namespaces, same filename at several levels. Guessing a foreign ID gives the same answer as a missing ID. |
| Authority race | Pause each backend, then revoke the grant, remove membership, change a role, move a document or cycle memory. No invalid response passes the final check. |
| Token family | Rotate, race refreshes, replay the loser and check the winning token is dead. Exercise disconnect, account security change, expiry and company disable/re-enable. |
| Personal save | Queue, lose the first acknowledgement, retry, deliver and recall once at the approved level. Confirm the other person sees nothing. |
| Department proposal | Draft hidden, author submits, second cleared manager approves once, another eligible person recalls the exact text. Denial, withdrawal and expiry create no observation. |
| Recovery | Restart after enqueue and after remote acceptance. A recovered worker reuses the same key. Verify ambiguous completion, cleanup, tenant disable and stale-fence behavior. |
| Leakage | Search for canaries in denied bodies, headers, UI counts, audit events, spans, metrics and errors. Test HTML-looking content and unknown fields. Verify no server or downstream credential reaches the desktop. |

Use `external_mcp_e2e_` for regular cases. Add an ignored
`memory_integration_live_external_mcp_` journey using the real service fixture pattern in
`src/adapters/persistence/memory/live_tests.rs`. The existing `scripts/memory-integration.sh`
selects `memory_integration_live_`. Make its count check explicitly require the new journey
so an accidentally unregistered module fails CI. Include search, fetch, delivery and recall
through the public endpoint. A fake remains useful for deterministic delays and dropped replies.

**Check A** — run the new E2E filter, `scripts/memory-integration.sh` with its documented
prerequisites and `node --test scripts/tests/external-mcp-browser.mjs` after fixture generation.
Record executed counts separately for live and fake-backed cases.

## B. Verify Codex and document operations

Use a disposable client profile, test accounts and a test deployment over HTTPS. Confirm
the installed client's flags against `codex mcp add --help` and `codex mcp login --help`.
Replace the example origin in both places. The following is the target setup, to verify
against the implemented server before publishing.

```sh
codex mcp add openbot --url https://openbot.example.com/mcp \
  --oauth-client-id openbot-codex --oauth-resource https://openbot.example.com/mcp
codex mcp login openbot --scopes knowledge.read,memory.personal.read,memory.department.read
```

Adding a server may start login immediately. Verify the granted scopes in the consent UI and
`whoami`. Test selecting only knowledge, then explicitly reconnect with personal and department
read permissions. Separately opt into `memory.personal.write` and `memory.department.propose`
with their corresponding read scopes. Check actual callback, resource, issuer, refresh and
disconnection. If a supported version differs, capture the version and sanitized parameter
names, resolve the mismatch against the protocol and keep a regression fixture. Never
loosen redirect or audience validation to pass a demo.

Add `docs/external-knowledge-mem.md` and link it from the department and deployment guides.
Document supported clients/versions, issuer and proxy requirements, where to enable access,
scope names and destinations, read and write examples, review steps, limits, retention,
revocation and diagnosis of sign-in loops, no results and unavailable memory. Explain the
difference between the public OpenBot URL and the backend service URL. State the actual
session lifetime, consequences of reconnecting and what the desktop can retain. Describe
how to disable access, inspect pending and ambiguous saves, and reconnect safely. Never
recommend resubmitting an uncertain write under a new ID.

**Check B** — record Codex version and observed results for discovery, consent, both searches,
one write and revocation. Verify the instructions from a clean profile. Run
`python3 scripts/check-integration-docs.py` and check all added relative links. Keep tokens,
authorization URLs, raw logs, documents and memory text out of the committed evidence.

## C. Final gate

Run `./scripts/check.sh` once after all work is integrated, with dependencies documented in
the root README. Check that the transport fixture has a working `rg` executable on PATH.
Record formatting, locked offline build, migrations, SQLx cache, database tests, stack
and lease budgets, browser protocols, service integration, image and remaining gate results.
Ensure the new browser protocol runs in local checks and CI. Run `git diff --check` and
`trail check`. Refresh the graph with `trail build` after the implementation changes.

For failures, record the failing case, reproduce it through the real entry point, fix the
cause and rerun affected checks. Repeat the full suite if the change warrants it. Record
missing prerequisites and unexecuted tests explicitly. A passing subset cannot establish
full verification. Keep external access disabled by default.

### Release record

Pending implementation. For each batch and final gate record the commit, date, exact command,
executed/passed/failed/ignored counts, and any unverified behavior. Include the client
version, real-service journey, concurrency cases and remaining operational limitations.
