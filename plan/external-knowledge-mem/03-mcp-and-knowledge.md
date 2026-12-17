# 03 — Streamable HTTP and the knowledge library

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Requires [02](02-oauth-and-connected-apps.md). Use [01's authorization](01-authority-and-policy.md)
and the [common checks](README.md). The first working desktop journey ends with a cited passage
and a direct read of that exact document layer.

## A. Serve the protected resource

Enable `server` and `transport-streamable-http-server` alongside the root crate's existing
client features on the pinned `rmcp` version. Update the lockfile. Mirror the stateless,
JSON-response setup in `services/memory/src/adapters/http/mod.rs::router`. Reuse its pattern
for passing authenticated request parts into each handler. Verify propagation with two
interleaved users. Keep that service and its tool catalogue independent.

Mount `/mcp` on the public router with **mandatory bearer middleware** outside the rmcp service.
Keep browser-only routes under `require_auth`. Reject missing, malformed, duplicate or wrong
audience tokens at the HTTP boundary, even during initialization. Browser cookies, query tokens,
client-supplied identity headers and `Mcp-Session-Id` confer no authority. Check configured
Host and any present Origin against the deployment origin, allow native clients with no Origin,
and preserve same-origin cookie defenses. No OAuth redirects for RPC failures.

Use SDK negotiation, initialization, notifications, `tools/list` and `tools/call`. Only advertise
implemented capabilities. Handle unsupported HTTP verbs per the negotiated transport. Build
tool descriptions, strict schemas, required scopes and handler selection from one finite
registry. Validate authorization even if a cached tools list names a previously allowed tool.
Allow one bounded RPC per request. Reject batches and duplicate authority-bearing fields.
Cap request bytes at 32 KiB before parsing, buffered response at 256 KiB including JSON escaping
and any text mirror, total request time at 15 seconds and active RPCs at 64 per process and
4 per grant. Use a bounded admission map and a 60 calls/minute per-grant budget. Honor tighter
existing backend limits. Cancel work on shutdown, limit contention or deadline.

| Situation | Response |
| --- | --- |
| Missing, expired or revoked bearer | HTTP 401 with discovery challenge |
| Valid bearer missing a required scope | HTTP 403 with insufficient_scope challenge when known at HTTP admission, otherwise a generic denied tool error |
| Bad RPC method, unknown tool or bad arguments | SDK protocol error with safe message |
| Hidden, missing, stale or foreign object | Identical `unavailable` tool error for direct reads |
| Authorized search with no hits | Successful empty array |
| Backend failure | Bounded `temporarily_unavailable` tool error. No raw service body or SQL. |

For valid tool results use structured data with the SDK's interoperable text representation.
Tag retrieved text as untrusted reference material in tool descriptions. No embedded
instructions, credentials, internal links granting access or executable UI. `whoami({})`
returns the consenting person's display identity, company, approved scopes, effective level,
expiry and current selected memory department if authorized. It reveals no other memberships.
Never accept `user_id`, `company_id`, ceilings, namespace IDs, raw SQL or tool-selected grants.

**Check A** — `external_mcp_transport_`. Exercise a real SDK client over loopback through
`create_app`, 401 discovery, protocol negotiation, call without listing, cookie-only request,
two-tenant concurrency, malformed input, body/deadline limits, cancellation and logout.
Re-run existing outbound MCP tests affected by Cargo feature unification.

## B. Restrict candidates before ranking

`search_knowledge({query, department_id?, limit?})` requires `knowledge.read`. Reuse
`KnowledgeSearchQuery::parse` with just the query, and `KnowledgeSearchLimit` (1–8, default 5).
Validate the optional department UUID before lookup. Parse strict DTOs, rejecting extra fields.

The existing `api_search` in `src/adapters/http/routes/knowledge/manual.rs` constructs
`KnowledgeScope` from a browser user. `KnowledgeLibrary::search_manual` in
`src/application/knowledge/service.rs` returns only the ranked JSON. Persistence currently uses
`permissions.actor.access_level` directly. Calling it unchanged and hiding high passages
afterwards would let them displace permitted results and change rank.

1. Factor the manual search pipeline so both adapters reuse preflight, local embedding,
   bounded candidate selection and `rank_chunks`. Preserve ordinary web callers. Pass a
   typed external grant restriction to the new path. Keep it separate from request JSON.
2. In `src/adapters/persistence/knowledge/search.rs::manual` share the `permissions::load`
   and `select_on` logic. In the actual candidate transaction reload external authority and
   bind the minimum ceiling as `CandidateQuery.ceiling`. Restrict company, active department,
   readable units and selected filter in SQL before the existing candidate bound. Preserve
   `All` versus an empty list. A requested department must pass `require_read`.
3. Keep the `KnowledgeObservation` through projection. Its `items()` and `highest()` carry
   evidence lost by `result().clone()`. Associate each returned passage with its exact
   document ID, chunk ID, department, name, heading, access level and document revision.
   Obtain the revision with the candidate row or in a checked projection against the same
   chunk. Preserve workflow JSON contracts. Fail closed on missing or mismatched evidence.
4. In the final authorization transaction batch-check the bounded returned identifiers
   against live units, level, revision and chunk/document ownership. Compare the exact set.
   If a high-ranked file moved, changed or disappeared, discard stale text. Do this after
   constructing the final size-limited result, before serializing to the socket.

**Check B** — `external_mcp_knowledge_search_` plus `knowledge_scope_` and `knowledge_search_`.
Give a level-8 manager a level-3 connection. Insert eight strongest level-4 matches and one
level-3 match. With limit one the permitted result wins. Check owners, managed grandchildren,
siblings, high-level filenames and zero results. Pause after embedding and again after ranking
to race demotion, document replacement and a move outside the readable set.

## C. Read the selected layer

`read_knowledge({document_id, revision, offset?})` requires `knowledge.read`. Add a scoped
document read under the existing knowledge persistence owner. The current `KnowledgeDocuments`
port covers listing and search. A library list alone cannot serve document content.
Use `knowledge_documents.id` and positive revision from search. Apply the same user, company,
department and ceiling predicates in the content query. Avoid lookup by name, which may have
several layers. Reject a stale revision. Return filename, revision, level, text and optional
next offset. Use zero-based Unicode scalar offsets and pages of at most 8,192 characters.
Bound offsets by the document size limit and ensure each returned page advances. Reauthorize
every page. Never issue a direct storage URL. Read and audit inside one short transaction.

**Check C** — `external_mcp_knowledge_read_`. Test equal names in two departments and at
two levels, foreign IDs, hidden layers, a replacement between pages, invalid offsets and
lossless multibyte pagination. Verify denied responses expose no title, length or level.
