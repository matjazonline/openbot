# 04 — Scoped memory recall and combined context

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Requires [03](03-mcp-and-knowledge.md). Apply the [common checks](README.md) and
[01 authority](01-authority-and-policy.md) to all tools, including requests by known ID.

## A. Resolve one authorized owner per memory read

Introduce `memory.personal.read` and `memory.department.read` in consent, metadata and the
tool registry. Offer them only with a configured, enabled memory service. A user may grant
either or both. Use an explicit enum `personal | department` on every memory call.
The department is the single selection recorded at consent. Show that selection in `whoami`.
Use a bounded, paginated picker at consent and validate the submitted ID again. Reject
unauthorized selections. No fallback from unavailable personal memory to department memory.

- Personal requires the source browser session and live person in 01. Resolve
  `NamespaceOwner::Principal` with `memory::person_principal_on`. This is a new delegated
  human entry point. Preserve `workflow/memory_tool_checkpoint.rs::user_scope_owner_on`
  and its manual-run requirements for workflow callers.
- Department requires the selected direct placement or role and live department in 01.
  Use `NamespaceOwner::Unit`. No role, desk or thread namespace. No recursive lookup.
- Extract the owner-to-credential part of `workflow/memory_steps.rs::namespace_on` into
  `src/adapters/persistence/memory/` so both paths use the same tenant-before-namespace locks,
  ready state, matching owner columns and `CredentialContext::memory_client_credential`.
  `ready_for_owners_on` alone returns IDs, not opened credentials. Preserve workflow-specific
  checks outside the shared helper. Record the tenant disable epoch, namespace ID, owner and
  credential ID as internal evidence. Never expose the envelope or service credential to MCP.
- Release DB locks before `MemoryClient` I/O. Use the existing configured client and
  `with_correlation` in `src/application/memory/ports.rs`. Feed a backend credential refusal
  into the existing re-verification path. Return unavailable while provisioning or disabled.
  Keep discovery of missing namespaces in the existing lifecycle owner. Never manufacture a
  credential or call a provisioner using desktop authorization.
- On return, recheck grant, current target access, tenant state and epoch, ready namespace,
  credential identity and level before release. Refuse mismatches, including a disable/enable
  cycle in flight. Service-side visibility is evaluated when the service reads. New calls
  always read current data. An external client cannot be forced to forget an earlier result.

**Check A** — `external_mcp_memory_scope_` plus `memory_scope_`. Two people, an agent,
two departments and two companies. Test a personal-only token, department-only token, role
loss, root selection, archived department, wrong owner, disabled tenant, unready namespace
and credential rotation. Assert the exact server-chosen namespace and ceiling in fake requests.

## B. Implement search and fetch

| Tool | Server action | Returned data |
| --- | --- | --- |
| `search_memory({scope, query, limit?})` | `MemoryClient::search` on one namespace, effective read ceiling, 1–8 hits, default 5 | observation ID, revision, title, snippet, kind, time, scope, level |
| `read_memory({scope, observation_id, revision})` | `MemoryClient::fetch` for exactly that UUID on the authorized namespace with the current ceiling | same identity and metadata, body in place of snippet |

Trim and require 1–1,000 characters for queries. Reject invalid UUIDs and nonpositive revisions.
Validate the returned count, IDs, revisions and levels. Check `max(item levels) <= exposed_level
<= effective` for nonempty results. Include the service's reported exposure in the final check
and audit even if it exceeds the visible snippet's level. For fetch, require the requested
revision and exactly one matching item. Do not retry a miss in other namespaces. Apply output
bounds to the fully encoded response. Signal a size failure instead of silently cutting a
whole observation. Never return credentials, internal provenance handles or another owner's ID.

**Check B** — `external_mcp_memory_read_` plus `memory_access_level_`. Use the existing
`src/adapters/memory_service/contract_fake.rs` for held replies, above-ceiling exposure,
mismatched IDs and service failures. Check one real-service save/search/fetch in 07. Include
a read at level 0, hidden detail, stale revision, a revoked bearer and demotion during I/O.

## C. Compose one bounded context result

`get_context({query, memory_scope, department_id?})` requires `knowledge.read` and the read
scope selected by `memory_scope`. The optional department narrows knowledge only. Describe
both destinations explicitly in the schema. Hide this tool if either capability is absent.
Use the same internal search functions with a maximum of four hits each. Reuse typed results,
without a loopback HTTP request, new index, model call, saved conversation or automatic capture.

Authorize both sources up front, apply one deadline, and assemble separate `knowledge` and
`memory` arrays with citations, source labels, levels and a truncation flag. Bound the encoded
result by dropping complete trailing hits deterministically. Keep the higher reported exposure
for safety. Perform **one final release check** covering both source sets and one audit event.
A revoked source, changed grant or unavailable backend fails the whole operation. An authorized
empty search is valid. Keep the individual tools available for independent use.

**Check C** — `external_mcp_context_`. Race department removal after memory returns while
knowledge is pending, and document movement in the opposite order. Cover one empty source,
missing scope, result truncation, unavailable memory with working knowledge, and untrusted
document text containing apparent tool instructions. Confirm no outbound actions occur.
