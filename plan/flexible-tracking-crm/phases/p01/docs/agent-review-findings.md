# FTC p01 — reviewer findings (B)

Shared context for every entry below unless stated: date 2026-12-08; workflow
`implement-opus-reviewed-2_4`; records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch 01A+01B+01C;
stage architecture gate; review round [FTC-P01-G-R1](agent-review-notes.md#ftc-p01-g-r1); reviewer
Fable 5.2 (`claude-fable-5-2`), effort medium as assigned; phase `p01`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; reviewed object: gate decisions G1–G10,
decision revision r1, immutable text in [logs/FTC-P01-G-R1.gate.md](logs/FTC-P01-G-R1.gate.md);
code at `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` (no implementation exists). Paths below are
relative to `services/attribution/`. All defects here originate in the gated decision text, not in
an implementation.

## FTC-P01-G-F1 — No index on `organization_id`; tenant purge and FK checks scan profiles

- Classification: actionable defect, medium, architecture/schema (G2, G10).
- Evidence: G2 lists indexes for identifiers and tags but none for
  `attribution_profiles(company_id,store_id,organization_id)`. G10 purges profiles with the
  predicate "no remaining person references it" (a `NOT EXISTS` on `organization_id`), and every
  delete of a profile row runs the self-referencing FK check on the same column. Purge runs with
  `SET LOCAL statement_timeout='2s'` (`src/adapters/retention/mod.rs:70`) in chunks through
  `delete(... LIMIT $2)` (`mod.rs:40-62`). Without the index each deleted row costs a scan of the
  tenant's profiles twice (predicate and FK trigger), so a large tenant's purge statement can
  exceed 2 s on every pass and never finish; phase 06 erasure of an organization hits the same
  path. Required: an index that serves both the predicate and the FK check, e.g.
  `(company_id,store_id,organization_id) WHERE organization_id IS NOT NULL`, and a purge predicate
  written to use it.
- Missing verification: the planned lifecycle test ("deleted company purges all four tables")
  passes on a small fixture either way. Ask for the purge test to include an organization with
  members and a chunk smaller than the tenant so the resume-same-table path runs.
- Instruction lesson: observation — the credential rotation chain was used as the model, but that
  table is small. Candidate (scope: `services/attribution`): "every foreign-key referencing column
  that purge or erasure deletes through needs a supporting index; name it in the schema decision."
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-G-R2 against decision revision r2 (logs/FTC-P01-G-R2.gate.md): fixed in the decision — partial index `(company_id,store_id,organization_id) WHERE organization_id IS NOT NULL` and a purge test with members and a small row budget. Batch review to confirm the purge predicate binds `store_id` so the index is used.

## FTC-P01-G-F2 — Secret-shape rule refuses legitimate identifiers the plan exists to hold

- Classification: actionable defect, medium, requirements/correctness (G9).
- Evidence: G9 applies to all kinds a prefix list (`ak_`, `sk_`, `sk-`, `pk_`, `rk_`, `xox`,
  `AKIA`, `eyJ`, `Bearer`, …) and "any run of ≥ 40 characters from `[A-Za-z0-9_+/=-]` mixing upper
  case, lower case and digits".
  - The README's first step resolves `external: google_place:…`. Google place IDs are opaque
    base64url-like strings with mixed case and digits; the common ones are 27 characters, but
    address- and route-type IDs run past 40. Those are refused as secrets, as is any other system's
    opaque base64 id of 40+ characters. This is the main use of `external`.
  - Bare prefixes match ordinary domains and mailboxes: a domain beginning `sk-` or `xox`
    (`sk-ii.com`, `xoxoday.com`), a local part beginning `sk_`, `pk_`, `sk-`.
  - The text does not say whether the test runs on the raw input or the normalized value. After
    lowercasing, `AKIA`, `eyJ` and `Bearer` can never match an email or domain, and the mixed-case
    rule cannot either, so the answer changes behavior.
- Required: keep the plan's refusal of secret-looking values but make it precise: say which string
  is tested (raw or normalized; for `external`, the value after the namespace), anchor each prefix
  to the token's actual shape (prefix plus minimum length and charset, e.g. `xox[abprs]-`,
  `sk-` followed by a long token), and either drop the generic 40-character rule for `external` or
  bound it so a place ID passes. Add the place-ID and `sk-`/`xox` domain cases to
  `attribution_profiles_normalize_` as accepted values.
- Impact if left: refusals are silent data loss for agents (400 on a real business), and loosening
  later is cheap for stored rows but the wire behavior and tests will already encode the rule.
- Instruction lesson: hypothesis — a heuristic was specified by listing what to refuse without a
  list of what must still be accepted. Candidate: "a refusal heuristic in a gate names accepted
  counter-examples drawn from the plan's own examples."
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-G-R2 against decision revision r2 (logs/FTC-P01-G-R2.gate.md): fixed in the decision — generic long-run rule removed; check limited to the normalized `external` value and email local part; prefixes anchored to token shapes; accepted counter-examples named (120-character place ID, `xoxo@`, `sk-design@`, `sk-shop.com`). Note: on a lowercased local part the case-sensitive `AKIA`/`eyJ…` rules cannot match; harmless.

## FTC-P01-G-F3 — G6 loosens the retry-identity contract rule without pinning what may use it

- Classification: actionable defect, medium, contract/verification (G6).
- Evidence: `contract/test_contracts.py:186-201` requires, for every non-GET `/v1/` operation with
  Session security, both idempotency headers, `x-retry-identity == "management-receipt"`, and 409
  and 410 responses. G6 adds a `natural` value and "requires 409 on natural ones".
  - Nothing limits which operations may declare `natural`, so any later management mutation can
    opt out of receipts by changing one string and the test stays green. The rule this test exists
    for then has no failing check. Required: the test pins the exact set of `natural` operations
    (by operationId or path+method) and fails on any other, and keeps `checked >= 17` for the
    receipt set.
  - "409 on natural ones" does not fit the operations: tag `DELETE`, suppression `POST`,
    suppression `DELETE` and `POST /v1/contactability` have no 409 outcome. Forcing a declared 409
    documents a response that cannot occur. Required: per operation, state the basis (existing
    row returned; revision precondition; set semantics; read-only POST) and require 409 only where
    a precondition exists (resolve, PATCH).
  - G6 does not mention `POST /v1/contactability` (a read sent as POST with Session security, so
    the test selects it) or suppression `DELETE` (second call: 204 or 404?). Both need a stated
    disposition, including whether contactability requires CSRF for users.
  - `README.md:221-228` says management mutations require `Idempotency-Key` and that receipts
    commit with the change. Root AGENTS.md requires documentation to describe what the application
    does; the p01 README edit (01C.4) must also say CRM routes carry no idempotency headers, and
    what a client does after a lost PATCH response (409 `stale_revision`, re-read).
- Assessment of the decision itself: skipping receipts is sound. `Receipt` stores a fingerprint
  of the normalized payload and the result JSON for 48 hours keyed by principal
  (`src/adapters/management.rs:99-151`); for CRM payloads that is a hash of low-entropy personal
  data and a profile copy that erasure cannot find. Later phases agree: 02 gives activities their
  own `activity_key`, 03 and 04 specify idempotent creates. The defect is the unpinned test and
  the unstated dispositions, not the choice.
- Instruction lesson: observation — matches root AGENTS.md "a raised limit must leave something
  that fails": an exemption added to a guard needs its own guard. Candidate (scope: repo): extend
  that rule's wording to contract-test exemptions.
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-G-R2 against decision revision r2 (logs/FTC-P01-G-R2.gate.md): fixed in the decision — `NATURAL_RETRY` allow-list of (path, method) → basis, enforced both ways; 409 only where the basis names it; contactability and suppression DELETE (204 when absent) have dispositions; README sentence planned. Not stated: whether contactability needs CSRF for users; carried to batch review (the contract must say which).

## FTC-P01-G-F4 — G8 predicate's third clause has no value equality

- Classification: actionable defect, low, correctness (G8).
- Evidence: G8 writes the match as `(kind,value)` equal, or (`s.kind='domain'` and
  `i.email_domain=s.value`), or (`s.kind='domain'` and `i.kind='domain'`). The third clause as
  written matches every domain identifier against every domain suppression in the store. With
  `i.value=s.value` added it is already covered by the first clause. Required: delete the third
  clause or state the equality, and state that all three sides are bound to the same
  `company_id` and `store_id`. The planned "domain match" assertion should include a profile with
  a different domain identifier that stays `allowed`.
- Instruction lesson: cause unknown (likely shorthand).
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-G-R2 against decision revision r2 (logs/FTC-P01-G-R2.gate.md): fixed in the decision — two clauses only, email-domain clause bound to `i.kind='email'`, negative case added.

## FTC-P01-G-F5 — User-supplied `store_id` and other database-raised refusals would surface as 503

- Classification: actionable defect, low-medium, correctness/authorization (G3, G5).
- Evidence: the shared error mapping turns a unique violation into `Conflict` and every other
  database error into `Unavailable` (`src/adapters/postgres.rs:12-21`). G3 lets a user name
  `store_id` in the body but does not say how it is validated; relying on the composite FK gives
  503 for an unknown or foreign store, and nothing refuses a disabled store, while a key in the
  same store is refused by `enabled_store` inside `begin_merchant`
  (`src/adapters/setup/merchant.rs:134`). The catalog validates explicitly with `enabled_store`
  under the lock before each create (`src/adapters/catalog/postgres.rs:190,200,219`). Required:
  G3 states the same check for every user CRM write that names a store (404 unknown/foreign, 403
  disabled) and what user reads do for a disabled store.
  Same class, for G5: a string containing `\u0000` makes `$1::jsonb` raise, and any CHECK the
  application did not pre-validate raises too; both become 503 "retry later" for a request that can
  never succeed. Required: G5 states that every database constraint in G2 has an application
  refusal in front of it with a 4xx code, and the schema tests assert the constraint while route
  tests assert the 4xx.
- Instruction lesson: observation — the gate cited the catalog for CSRF but not for store
  validation. No instruction change supported yet.
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-G-R2 against decision revision r2 (logs/FTC-P01-G-R2.gate.md): fixed in the decision — `enabled_store` under the lock for a user-named store (404/403); application refusal in front of every constraint incl. `\u0000`; mapping row "F5 refusals" asserts 4xx, never 503. Disabled-store behavior for user reads is left as the catalog's (no check); accepted.

## FTC-P01-G-F6 — Acceptance mapping omits required cases and cannot reach the arbiter branch

- Classification: actionable defect, low, verification (acceptance mapping, G4).
- Evidence, against `01-profiles-identifiers-and-tags.md` focused checks:
  - 01B requires "permission and scope denial per route, a key reaching another store". The
    mapping has no row for it (the 01A.4 row covers issuing scopes only).
  - 01B requires eight competing resolves "of one new identifier and of overlapping identifier
    sets … no lost identifiers". The mapping names only one case.
  - 01C requires "normalization equality between the entry and the lookup"; not mapped. Also
    unmapped: contactability does not reveal profile existence (01C.3), suppression listing needs
    `integrations:manage` (01C.4).
  - G4 keeps the unique constraint as arbiter with a savepoint retry, and says the loss is
    "unreachable while the tenant lock holds". I confirmed every service write path takes
    `lock_tenant` (`setup/postgres.rs:93,444`, `setup/merchant.rs:111`, `catalog/postgres.rs:282`,
    `commerce/worker.rs:81`; retention locks the row itself, `retention/mod.rs:74`). So eight
    competing resolves prove serialization by the lock and never run the retry, the re-read, or the
    503. Plan 01B.2 asks specifically for "a writer that loses the insert re-reads and returns the
    winner's profile". Required: one test that makes the loss real — a fixture connection inserts
    the identifier without the tenant lock and commits while resolve waits on the unique index —
    asserting the winner's profile is returned and no orphan profile remains; or record the branch
    as NOT EXERCISED with the reason. Do not report the competing test as covering it.
- Instruction lesson: observation — the verification-contract reference already says to name
  what a stand-in does not prove; the mapping compressed the plan's check list. No change supported.
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-G-R2 against decision revision r2 (logs/FTC-P01-G-R2.gate.md): fixed in the plan — rows added for per-route denial, foreign-store key, overlapping sets, lost-insert branch, normalization equality, non-disclosure, list permission. The lost-insert test drives the production `lookup`/`apply` with a committed competitor; batch review must confirm it runs the real savepoint retry and asserts no orphan profile. The 503 second-loss path stays NOT EXERCISED unless a test is added. The overlapping-sets row has its own defect: FTC-P01-G-F7.

## Optional suggestions (do not block acceptance)

### FTC-P01-G-S1 — Bound identifiers per profile
Optional, low, architecture. Each resolve may add up to 8 identifiers and nothing caps the total,
while `GET /v1/profiles/{id}` returns all of them unpaginated. Tags have a 64 cap. The plan sets no
cap, so this is a suggestion: pick one (e.g. 64) with its own code, checked under the tenant lock.
Resolution history: 2026-12-08 open (optional). 2026-12-08 FTC-P01-G-R2: adopted in r2: 32 identifiers per profile, `identifier_limit` 409.

### FTC-P01-G-S2 — Audit only state changes
Optional, low. G7 says every CRM write inserts one audit row. A resolve that returns an existing
profile unchanged, or a repeated tag PUT, changes nothing and fits none of the listed actions;
agents use resolve as a lookup, so auditing no-ops multiplies audit volume. Suggest: one row per
request that changed at least one row. Resolution history: 2026-12-08 open (optional). 2026-12-08 FTC-P01-G-R2: adopted in r2.

### FTC-P01-G-S3 — State the ASCII-only email local part as a documented restriction
Optional, low. G9 refuses non-ASCII local parts; SMTPUTF8 addresses (plausible in the plan's
Slovenian example market) cannot be stored as email identifiers. Defensible, and loosening later
breaks no rows, but it should be in the contract description and README, with a Unicode
local-part case in the normalize tests asserting the refusal. Resolution history: 2026-12-08 open
(optional).

### FTC-P01-G-S4 — Say whether `kind` can change
Optional, low. G2 checks "target is an organization" in the application. If PATCH may change
`kind`, an organization with members can become a person. State that `kind` is immutable after
creation (simplest; phase 04's D5 check then also holds), or that the change is refused while
members exist. Resolution history: 2026-12-08 open (optional). 2026-12-08 FTC-P01-G-R2: adopted in r2: `kind` immutable, not in PATCH. 2026-12-08 FTC-P01-G-R2: adopted in r2.

### FTC-P01-G-S5 — Identifier and tag text in URLs
Optional, low. The service's own trace deliberately records no URL (`src/adapters/http.rs:186`),
so G7 holds inside the service. The plan's `GET /v1/profiles?identifier=…` and
`/v1/profiles/{id}/tags/{tag}` still put that text in URLs seen by any outer proxy. Worth one line
in operations.md when the README is updated. Resolution history: 2026-12-08 open (optional). 2026-12-08 FTC-P01-G-R2: deferred by A to 06B operations.md, recorded in r2; accepted (optional).

## FTC-P01-G-F7 — Overlapping-sets test fixture cannot guarantee its own assertion

- Context: as the header, except review round
  [FTC-P01-G-R2](agent-review-notes.md#ftc-p01-g-r2), correction recheck, decision revision r2
  ([logs/FTC-P01-G-R2.gate.md](logs/FTC-P01-G-R2.gate.md)). Introduced by the r2 mapping row added
  for FTC-P01-G-F6; not a defect in decisions G1–G10.
- Classification: actionable defect, low, verification (acceptance mapping).
- Evidence: row "01B.1 overlapping identifier sets" runs competing resolves of `{a,b}`, `{b,c}`,
  `{c}` and asserts "exactly one profile, a,b,c all present". Resolves are serialized in
  arbitrary order by the tenant lock. If `{a,b}` and `{c}` both run before `{b,c}`, two profiles
  exist and `{b,c}` correctly returns 409 `identifier_conflict` — the protocol working as G4
  specifies. The assertion then fails, so the test is order-dependent (flaky) or will be weakened
  to pass. Required: use sets that share one identifier (e.g. `{a,b}`, `{a,c}`, `{a,d}` across
  eight callers) for the "exactly one profile, every identifier present" assertion; if the
  chain-shaped case is kept, assert the order-independent invariant instead (each identifier owned
  by exactly one profile, every request answered 200/201 or 409 naming existing profiles, no
  identifier lost from a profile that accepted it).
- Instruction lesson: observation — a competing-claimant assertion must hold for every
  serialization order. Candidate (scope: verification-contracts reference): "for a concurrency
  test, state why the assertion holds under each interleaving, or assert an invariant."
- Resolution history: 2026-12-08 open. Does not change a gated decision; A corrects the mapping
  row in TASK.md and B verifies the fixture at batch review. 2026-12-08 FTC-P01-B1-R1 (digest 632e011b…99de): fixed — `attribution_profiles_resolve_competing_writers_end_with_one_profile` uses eight `{shared, own_i}` sets and asserts one profile owning all 9 identifiers; executed by B, pass.

---

# Batch B1 review (round FTC-P01-B1-R1)

Context for the entries below: 2026-12-08; workflow `implement-opus-reviewed-2_4`; records
[TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 (01A+01B+01C); stage batch review; review round
[FTC-P01-B1-R1](agent-review-notes.md#ftc-p01-b1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p01`; worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`;
base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; reviewed artifact digest
`632e011bd89974ee4ce8483f33f7d6022b5544746fe9b1f4e2ff8f773b1699de` (matched at the start of the
round). Paths relative to `services/attribution/`. None of these originates in a gated decision.

## FTC-P01-B1-F1 — Artifact changed after the freeze; the recorded digest no longer reproduces

- Classification: actionable defect, low (process/verification); blocks naming a digest in a PASS.
- Evidence: the digest was `632e011b…99de` when I started. Recomputed before replying with the
  same command and exclusion it is `0725cd0180891bbebbc41b26e92a781f749c6b59eceac208e6378edab80f3309`.
  The file list differs from `logs/FTC-P01-B1-R1.snapshot.txt` by exactly one added untracked file,
  `.trail/learnings/2026-12-08-the-attribution-sql-boundary-check-reads-mac03.md` (written 22:38,
  after the 22:37 freeze). No file under `services/attribution` is newer than the snapshot record.
  I read the new file: it is a note about the boundary checker, consistent with the code, and
  changes no behavior.
- Required: freeze again (new digest and file list including the learning file, same exclusion),
  rebind the evidence manifest to it or issue a new one, and keep the tree still during the
  recheck. The code review below applies unchanged to that content.
- Instruction lesson: observation — a learning note saved after the freeze is part of the
  snapshot. Candidate (scope: skill, freeze step): "save Trail learnings before freezing, or after
  acceptance; never between."
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-B1-R2 (digest 9bb2802c…3349a): fixed — re-frozen with the learning file inside the digest; digest reproduced by B at the start and end of the round; manifest `logs/FTC-P01-B1-R2.evidence.json` validates against it.

## FTC-P01-B1-F2 — Resolve without `display_name` fails for an identifier longer than 200 characters

- Classification: actionable defect, low, correctness (not in a gated decision).
- Evidence: `src/adapters/crm/postgres.rs` `apply`, no-owner branch: when the request has no
  `display_name` the name defaults to `request.identifiers[0].value` and is then passed through
  `display_name(&name)?`, which refuses more than 200 characters. A valid email (up to 254 bytes)
  or external reference (up to 233) sorted first therefore returns 400 `display_name_invalid` for
  a field the caller never sent. The default itself is not in the contract: `ProfileResolve`
  describes `display_name` as optional and says nothing about what is stored.
- Required: make the default always valid (e.g. truncate to 200 characters on a character
  boundary) and state the default in the contract description; add one case to the resolve test
  with a >200-character identifier and no name.
- Not reproduced by execution (I may not add tests); established by reading both functions.
- Instruction lesson: cause unknown; no instruction change supported.
- Resolution history: 2026-12-08 open. 2026-12-08 recheck FTC-P01-B1-R2 (digest 9bb2802c…3349a): fixed — `default_display_name` cuts the first normalized identifier to 200 characters (identifiers are ASCII after normalization, so the result always passes `display_name`); `apply` uses it; the contract states the default; the resolve test creates a profile from a 204-character external reference without a name (201). Test executed by B, pass.

## Optional suggestions (batch B1; do not block acceptance)

### FTC-P01-B1-S1 — Suspended company on the new routes is covered by inspection only
Optional, low, verification. Plan 01A.5 names suspended and deleted refusals; the lifecycle test
exercises deleted (fixture mode 5) through the routes. Suspended takes the same `lock_tenant`
branch (`state != "active"`, `src/adapters/identity/tenants.rs`), which the identity tests exercise
directly, and every CRM function enters through `Authorized::begin`. The HTTP fixture has no
suspended mode. Suggest saying "suspended: by inspection of the shared branch" in the mapping
rather than leaving it implied. Resolution history: 2026-12-08 open (optional). 2026-12-08 recheck FTC-P01-B1-R2 (digest 9bb2802c…3349a): adopted as a mapping note in TASK.md.

### FTC-P01-B1-S2 — A cursor can exceed the 512-character limit the service enforces
Optional, low. `ProfileCursor` embeds the identifier filter (up to 254 bytes) and tag; sealed and
base64-encoded it can pass 512 characters, which `limit()` then refuses as `pagination_invalid`.
Reachable only by a user listing without a store filter, by a long identifier that exists in more
stores than `limit`. Suggest keeping a hash of the filters in the cursor instead of the values.
Resolution history: 2026-12-08 open (optional). 2026-12-08 recheck FTC-P01-B1-R2 (digest 9bb2802c…3349a): adopted — the cursor seals company, a SHA-256 of the filters and the position; bound length regardless of filter size; test asserts a 64-character tag filter pages with a cursor of at most 512 characters. (A's note that the identifier case is unreachable holds per store; across stores a user list can match more than one profile, so the change was worth making.) Executed by B, pass.

### FTC-P01-B1-S3 — List cost under the tenant lock is unmeasured
Optional, low. A user list without `store_id` filters `company_id=$1 AND id>$2 ORDER BY id` with
no `(company_id,id)` index, and each row evaluates `SUPPRESSED`, whose join has an `OR` across two
suppression lookups. All of it runs while holding the tenant row lock that every write of the
company waits on. Fine at fixture size and consistent with catalog lists; look at the plan with a
realistic volume before phase 05 builds segments on the same projection.
Resolution history: 2026-12-08 open (optional). 2026-12-08 recheck FTC-P01-B1-R2 (digest 9bb2802c…3349a): deferred by A to p05 as an open item; accepted.

### FTC-P01-B1-S4 — Small response inconsistencies
Optional, low. (a) A non-empty body on tag PUT/DELETE or suppression DELETE returns 413 (from
`to_bytes(…, 0)`) and the `body_invalid` branch after it is unreachable. (b) `PATCH` with
`organization_id: null` on an organization returns `organization_invalid` although it asks for
the state the row already has. (c) An `Authorization` header on the two user-only routes returns
403 without checking the key, so an invalid key gets 403 rather than 401.
Resolution history: 2026-12-08 open (optional). 2026-12-08 recheck FTC-P01-B1-R2 (digest 9bb2802c…3349a): not changed, reasons recorded by A in TASK.md; accepted (optional).
