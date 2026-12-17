# External knowledge and memory for desktop MCP clients

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Proposed implementation, 2026-12-17. A person connects Codex or another compatible desktop
harness to one OpenBot URL. They sign in with their existing OpenBot account, pick a company,
choose permissions and approve a ceiling. On the next tool call a demotion takes effect even
if the desktop still has a valid token. An administrator can disable all external access.

## Implementation order

Implement one file at a time in this order. Read this contract and the current file before
starting each phase. Later phases add scopes to the same connection model. Older grants
never acquire a new permission automatically. Each phase should build and pass its focused
checks independently. Release the feature after 07.

| Order | Deliverable | Completion test |
| --- | --- | --- |
| [01](01-authority-and-policy.md) | Company opt-in, live human authority, data model, audit | Changing a member or policy changes the next authorization |
| [02](02-oauth-and-connected-apps.md) | Browser consent, OAuth, connected apps and revocation | A real signed-in user can issue, rotate and revoke one grant |
| [03](03-mcp-and-knowledge.md) | Streamable HTTP, discovery, identity, knowledge search and read | Restricted layers never enter ranking or direct reads |
| [04](04-memory-and-context.md) | Personal and department recall, fetch and combined context | Both backends respect the same ceiling and separate ownership rules |
| [05](05-personal-saves.md) | Explicit personal saves and durable delivery | Retries create one correctly classified observation |
| [06](06-reviewed-department-saves.md) | Author confirmation and independent department review | Only approved text enters the department namespace |
| [07](07-integration-and-release.md) | End-to-end tests, Codex setup, documentation and release | A real client completes the journey and the full suite is recorded |

## Architecture and trust

```text
Desktop  ── browser login and consent ──> OpenBot web session
         <── code + PKCE exchange ─────> OpenBot OAuth endpoints
         ── bearer, POST /mcp ─────────> OpenBot external MCP adapter
                                           │
                             live grant + company + person
                                ┌──────────┴───────────┐
                       KnowledgeLibrary           MemoryClient
                       scoped Postgres SQL        namespace credentials
                                                  private memory service
```

Keep the server inside the existing OpenBot process. The host already knows people, company
membership, departments and the knowledge library. The [memory service](../../services/memory/README.md#openbot-integration)
knows opaque namespaces and grants. Keep its credentials on the server. Its own `/mcp` is
a separate service endpoint. Never forward the desktop token to it. The existing company MCP
connections, local-machine sessions and workflow brokers represent different actors and
directions of traffic. Leave their credentials and workflow authorization paths separate.

**Authority belongs to the person.** OpenBot authenticates the person in the browser.
A desktop login to its model provider supplies no OpenBot identity. A client ID identifies a
public application registration and cannot attest to a particular binary, device or model.
Treat the desktop as a recipient that can copy anything returned. Revocation stops subsequent
access. It cannot erase local context, prevent onward sharing or classify arbitrary local files.

**Product choices for this plan**

- Default external access off. An owner/admin explicitly enables it and sets a maximum level
  from 0 to 9. Level 0 still requires authentication and scope. Consent may narrow it further.
- One grant binds one person, company, approved client, browser session and fixed set of scopes.
  Signing out of that OpenBot session disconnects its grants. Multiple companies use separate
  connections. Reconnect for a higher approved ceiling, a different memory department or more scopes.
- Knowledge follows the person's current library permissions, including managed subtrees.
  Personal memory means exactly the consenting person's own namespace. For department memory,
  let the person pick **one** department per grant where they hold a direct membership or role,
  including the root if selected. This is a new human delegation rule. It avoids exporting every
  managed or inherited memory namespace. No implicit agent, desk, thread or other person's access.
- Start with read permissions. Personal writes and shared proposals each require separate
  opt-in. Shared proposals require browser confirmation by the author and approval by a different
  eligible manager. No automatic desktop transcript capture, agent execution, learning changes,
  knowledge uploads, generic memory-service proxy or general-purpose OAuth platform.
- A desktop can mix OpenBot results with other context. Classify saves at the fixed approved
  ceiling and refuse them while current permission is lower. The desktop and model cannot
  declare their own classification. This bounds disclosure from this grant only. Explain
  cross-connection and local-context risks at consent and shared submission.

### Permission contract

Use this table as the fixture for consent, discovery, tool listing and direct invocation.
Every row requires a live grant. The list is advisory. Recompute authorization for each call.
Only introduce a scope to the external client when its handler is wired. Phase 02 tests the
OAuth profile with the first read scope before phase 03 exposes the protected resource.

| Tool | Required scopes | Additional restriction |
| --- | --- | --- |
| `whoami` | Any live grant | Only the connected identity |
| `search_knowledge`, `read_knowledge` | `knowledge.read` | Current library units and effective level |
| `search_memory`, `read_memory` | `memory.personal.read` or `memory.department.read` | Require the scope matching the requested owner |
| `get_context` | `knowledge.read` and the selected memory read scope | Both results pass the final check together |
| `save_memory` | `memory.personal.read` and `memory.personal.write` | Author's own namespace, full approved ceiling still available |
| `propose_department_memory` | `memory.department.read` and `memory.department.propose` | Selected unit, full approved ceiling and phase 06 review |

For example, a person at 7 accepts a limit of 4 under company maximum 5. Their knowledge
search and memory fetch both stop at 4. A personal save carries 4 even if the only result
was public. If the person's level falls to 2, the same access token can read at 2. Saving
through this grant is blocked. Raising the person to 9 still leaves the approved limit at 4.

## Common implementation rules

Use the repository's existing Rust layers. Put policy, typed inputs and use cases under
`src/application/external_mcp/`, HTTP and MCP conversion under `src/adapters/http/`, SQL and
locks under `src/adapters/persistence/`, and composition in `src/infra/`. These are proposed
locations. Extend the existing knowledge and memory owners where specified. Keep axum,
rmcp, SQL rows and backend credentials out of domain policy. Use the existing `AccessLevel`,
company, principal and department types. Give grant and operation IDs distinct types.

Read the applicable `AGENTS.md` files. Trace callers before changing shared code. Paths and
symbols below refer to the current tree. Check them against the implementation branch. The
enterprise identity plan, other pending fixes and archived phase workspaces are unnecessary
dependencies. Keep SQL in [the init migration](../../migrations/20260817000000_init_schema.sql).
Update the startup schema checks in `src/adapters/persistence/mod.rs` when their inventory
covers the new objects. Register new modules in their owning Rust module trees.

### Verification convention for every batch

The check names in each phase are **new test filters to implement**. For each batch run
`cargo test --locked --offline --lib FILTER` with its listed filter, replacing FILTER with the
literal prefix. Run listed existing suites separately. Confirm nonzero tests and actual database
execution. Use a disposable migrated development database and a dedicated `TEST_DATABASE_URL`.
Follow [persistence test rules](../../src/adapters/persistence/AGENTS.md), especially
`own_database` for global sweeps and competing workers. Use real competing Postgres transactions
with barriers for race tests. Do not assume a delay proves a lock.

- After schema changes recreate the disposable databases, run `cargo sqlx migrate run`,
  `cargo sqlx prepare -- --all-targets` and `cargo sqlx prepare --check -- --all-targets`
  online against the fresh schema. Commit generated metadata. Never reset a shared database.
- Each phase runs `cargo fmt --all -- --check`, `cargo check --locked --offline --all-targets`,
  `git diff --check` and, for new or moved Rust files, `cargo test --locked --offline --test source_modules`.
  Run affected boundary gates from [scripts/check.sh](../../scripts/check.sh). For UI changes
  include `./scripts/check-css.sh` and the affected browser protocol.
- Record commands, counts, failures, unavailable checks and remaining decisions with the phase.
  Keep a concise summary. Phase 07 runs the full suite once, after integration. Run `trail check`
  before committing. A skipped database fixture or unavailable client is an unverified case.
