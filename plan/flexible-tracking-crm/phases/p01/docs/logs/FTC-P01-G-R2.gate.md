# FTC-P01-G-R2 — immutable record of architecture gate text, decision revision r2

Copied verbatim from TASK.md (sha256 c49988a24a4a5cbbfbabf97ae63955a591550e752d20460f622a7e9214898f80) on 2026-12-08 by reviewer B: the r2 section plus the acceptance mapping and contract impact tables as reviewed. r2 amends r1 (logs/FTC-P01-G-R1.gate.md).

## Architecture gate revision r2 (2026-12-08; supersedes r1 where stated)

r1 text is preserved verbatim in `logs/FTC-P01-G-R1.gate.md`. Changes, by finding:

- **F1 → G2/G10.** Add index `attribution_profiles_organization (company_id,store_id,organization_id)
  WHERE organization_id IS NOT NULL`. Purge test: an organization with members and a small row
  budget resumes across chunks and removes everything.
- **F2 → G9.** No generic "long mixed-case run" rule (it refuses long Google place IDs). The secret
  check applies to the *normalized* value of `external` identifiers (the part after the namespace)
  and to the local part of `email` identifiers only; domain and phone values cannot carry a token
  (their character sets exclude `_` and the prefixes below need it or are matched only at those
  segments). Refused prefixes, anchored at segment start and case-sensitive: `sk_live_`,
  `sk_test_`, `pk_live_`, `pk_test_`, `rk_live_`, `sk-proj-`, `sk-ant-`, `ghp_`, `gho_`, `ghs_`,
  `github_pat_`, `xoxb-`, `xoxp-`, `xoxa-`, `xoxs-`, `eyJhbGci`, `eyJ0eXAi`, `AKIA` followed by
  ≥ 16 upper-case letters/digits, and this service's own key shape `ak_` with ≥ 40 characters.
  Tests include accepted counter-examples (`xoxo@`, `sk-design@`, `eyjolfur@`, a 120-character
  place ID, `sk-shop.com` domain).
- **F3 → G6.** `contract/test_contracts.py` gets an explicit allow-list `NATURAL_RETRY` of
  (path, method) → basis; every session-authenticated `/v1/` mutation not on it must still use
  `management-receipt`, and every operation marked `natural` must be on it. Bases:
  `POST /v1/profiles/resolve` existing-profile return (409 on identifier conflict);
  `PATCH /v1/profiles/{id}` required revision (409 stale); `PUT|DELETE /v1/profiles/{id}/tags/{tag}`
  idempotent set membership; `POST /v1/suppressions` idempotent per identifier;
  `DELETE /v1/suppressions/{id}` idempotent removal (204 also when already absent);
  `POST /v1/contactability` read-only, no state change. 409 is required only where the basis names
  it. README's "Stores, approved domains and merchant credentials" retry paragraph gets a sentence
  naming the customer-record routes as the exception, with their basis.
- **F5 → G3/G5.** A user-supplied `store_id` is checked with `enabled_store` under the tenant lock
  (unknown/foreign → 404, disabled → 403), exactly as catalog creates. Every table constraint has an
  application refusal in front of it: identifiers/tags/display names/reasons validated before SQL,
  attribute strings and keys refuse `\u0000` (`attributes_invalid`) because jsonb cannot store it,
  attribute size measured in the database before the write. A remaining CHECK or FK violation maps
  to 503 only as a defect signal; tests cover every refusal reaching its 4xx code.
- **F4 → G8.** The predicate is exactly two clauses: same `(kind,value)`, or `s.kind='domain'` and
  `i.kind='email'` and `i.email_domain=s.value`. (A domain identifier is covered by the first
  clause.) Negative case: a domain entry for another domain does not suppress.
- **F6 → G4 and mapping.** The resolve core is split into `lookup` and `apply`; `apply` reports a
  lost identifier insert and the core retries once from a savepoint. A test commits a competing
  identifier row from a second connection between a stale `lookup` and `apply` (no tenant lock in
  that harness), asserting the loss is detected and the retry returns the winner. The eight
  competing HTTP resolves still run (they prove the end state under the production lock path).
  Mapping rows added below.
- **Optional adopted.** S1: at most 32 identifiers per profile (`identifier_limit`, 409). S2: an
  audit row only when a request changed something (a resolve that only matched writes none).
  S3: ASCII-only email local part, documented in the contract and tested. S4: `kind` is immutable
  after creation (not in PATCH). S5: deferred to 06B operations.md (identifier and tag text appear
  in request paths/queries seen by outer proxies; the service traces no URL) — recorded here so 06B
  carries it.
- **Answers to B's questions.** `kind` cannot change. A second suppression DELETE returns 204.

## Acceptance mapping (planned; actual tests filled after implementation)

| Criterion | Production path and case | Decisive assertion | Check | Status |
| --- | --- | --- | --- | --- |
| 01A.1/2 schema constraints | migration on real PostgreSQL | foreign store/company FK fails; non-object/oversize attributes CHECK fails; duplicate identifier unique fails; cross-store organization FK fails | `attribution_profiles_schema_*` | planned |
| 01A.3 normalization | `application::crm` normalize fns | Unicode/case/whitespace canonical outputs; secret-shaped and control chars refused | `attribution_profiles_normalize_*` | planned |
| 01A.4 scopes | `KeyScope`, credential CHECK, admin page | key with new scopes issued; 9 scopes accepted; unknown refused | `attribution_profiles_scopes_*` | planned |
| 01A.5 purge/lifecycle | `prune::purge`, `lock_tenant` | deleted company purges all four tables; suspended refused on routes | `attribution_profiles_lifecycle_*` | planned |
| 01B.1/2 resolve | `POST /v1/profiles/resolve` | create/match/add/409 naming both; 8 competing resolves → 1 profile, all identifiers kept | `attribution_profiles_resolve_*` | planned |
| 01B.3–5 read/update/tags | GET/PATCH/PUT/DELETE routes | pagination cursors scope-bound; stale revision 409; null removes key; tag idempotency/limit | `attribution_profiles_*` | planned |
| 01B.6 audit | audit table | rows exist, contain no identifier/attribute/tag text | `attribution_profiles_audit_*` | planned |
| 01C suppression | suppression routes, contactability, profile read | idempotent add; domain match; key cannot delete; competing suppress+resolve ends suppressed | `attribution_suppressions_*` | planned |
| 01B per-route denial | every new route | read-only user 403 on writes; key without scope 403; key on user-only routes 403 | `attribution_profiles_denial_*` | planned |
| 01B key reaching another store | key A on store-B profile id/list/tag | 404, nothing written | `attribution_profiles_store_scope_*` | planned |
| 01B.1 overlapping identifier sets | competing resolves of {a,b},{b,c},{c} | exactly one profile, a,b,c all present | `attribution_profiles_resolve_*` | planned |
| 01B.2 lost-insert branch | `apply` after stale `lookup` with committed competitor | loss detected; retry returns winner | `attribution_profiles_resolve_lost_insert_*` | planned |
| 01C normalization equality | suppression `A@Shop.com` vs lookup `a@shop.com ` | suppressed | `attribution_suppressions_*` | planned |
| 01C contactability non-disclosure | known vs unknown identifier, unsuppressed | identical responses (shape and value) | `attribution_suppressions_*` | planned |
| 01C list permission | list as read/links:manage user and as key | 403; integrations:manage 200 | `attribution_suppressions_*` | planned |
| F5 refusals | foreign/disabled store, NUL attribute, oversize attributes | 404/403/400 codes, never 503 | `attribution_profiles_*` | planned |
| contract | OpenAPI + examples | contract tests pass with new routes | `scripts/check-contracts.sh` | planned |

## Contract impact (planned)

| Changed contract | Producers/consumers | Disposition | Focused checks |
| --- | --- | --- | --- |
| `KeyScope` enum + credential CHECK cardinality 1..9 | `Mutation::normalize` (len ≤ 5 → ≤ 9), `merchant`, setup page, contract `KeyScope` schema, credential tests | update all | setup credential tests `attribution_setup_*credential*`, contract |
| merchant authenticator any-of | catalog, analytics, commerce callers of `merchant` | old single-scope signature kept as wrapper; behavior unchanged | `attribution_links_`, `attribution_analytics_` key tests |
| purge order | `prune::purge`, retention tests | extend order | `attribution_retention_*` purge tests + new lifecycle test |
| router | `adapters::http::router` | merge CRM router under setup | route tests |
| contract retry identity rule | `test_contracts.py` | add `natural` | contract checks |

