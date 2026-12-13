# FTC p01 — reviewer notes (B)

## FTC-P01-G-R1

**Identity.** Review round `FTC-P01-G-R1`, 2026-12-08, workflow `implement-opus-reviewed-2_4`.
Records: [TASK.md](TASK.md), [REVIEW.md](REVIEW.md). Batch 01A+01B+01C, stage: architecture gate.
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned (not independently observable).
Phase `p01`, worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`. Phase start, review
base and HEAD all `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Gated decisions G1–G10, decision
revision r1; immutable copy [logs/FTC-P01-G-R1.gate.md](logs/FTC-P01-G-R1.gate.md)
(sha256 `fce2bb86…ad63da`), taken from TASK.md at sha256 `8a25b65d…ece0f394`; TASK.md had the same
hash when this entry was written. Snapshot (exclusion `plan/flexible-tracking-crm/phases/p01/docs`)
digest `ae214203d80a713a01911b5965a3b638a1054a0a97ddf9243f93c264a365eb77`; it covers only plan
records (README decision answers, COORDINATION.md, unrelated deleted `plan/slack-integration`
files already in the tree) — no service code differs from the base commit.
Coordination: `plan/flexible-tracking-crm/COORDINATION.md` revision 1 (sha256 `1b216d62…e2b5b7`),
FTC-I001 r1, FTC-I002 r1, FTC-I003 r1 applicable; no cross-phase notices. Freshness: read at the
start and hash rechecked before writing this entry; unchanged. README records D1, D2, D5 approved
2026-12-08, matching FTC-I003.

**Coverage and evidence.** Requirements read in full: plan README, `01-profiles-identifiers-and-tags.md`,
root `AGENTS.md`, `services/attribution/AGENTS.md`. Phases 02–06 skimmed for what they need from
this gate (scopes per route, idempotency, purge, erasure, actor kinds). Code read (inspection
only; nothing executed, no database test run — none exists for this gate):
`src/adapters/setup/merchant.rs`, `src/adapters/management.rs`, `src/adapters/identity/tenants.rs`,
`src/adapters/retention/prune.rs` and `mod.rs` (`delete`, `batch`), `src/application/setup.rs`
(`KeyScope`, `Mutation::normalize`, `Retry`, `canonical_host`), the whole foundation migration,
`contract/test_contracts.py`, `src/adapters/http.rs` (request trace), `src/adapters/catalog/http.rs`
and `postgres.rs` (authorization, store validation, reads), `src/adapters/postgres.rs` (error
mapping), `src/adapters/setup/postgres.rs` (`user_transaction`, `enabled_store`), README lines
215–232.

Assumptions challenged and what I found:
- *Every tenant write takes the tenant row lock* (G4, G10): confirmed by inspection. All
  transaction entry points call `lock_tenant` (`setup/postgres.rs:93,444`, `setup/merchant.rs:111`,
  `catalog/postgres.rs:282`, `commerce/worker.rs:81`); retention takes the same row `FOR UPDATE`.
  Consequence: the unique-constraint retry in G4 cannot be reached by competing resolves
  (FTC-P01-G-F6). The lock is per transaction and is released before the body is read
  (`merchant()` rolls its check transaction back), which I read as satisfying 01B.2 "do not hold a
  lock across the request"; reads also take it, as catalog reads already do.
- *Skipping management receipts is safe and consistent* (G6): the choice holds (receipts would
  keep a payload hash and result copy for 48 h outside erasure; later phases define their own
  idempotency). The contract-test change and several dispositions are not safe as written
  (FTC-P01-G-F3).
- *Any-of scope re-check under lock* (G3): sound. `merchant()` fixes one held scope as
  `required`; `begin_merchant` re-reads the credential `FOR UPDATE` and checks that scope, expiry,
  revocation and `enabled_store`. No code path updates `scopes` after issue, so the fixed choice
  cannot go stale in a permissive direction; a stale choice fails closed. p01 routes each need one
  scope; the any-of form is first needed by 04 (`activities:write` or `profiles:write`). The
  example text "profiles:write or none-other" in G3 is unclear but harmless.
- *Store scoping for user sessions* (G3): matches the catalog model (company-level users, optional
  store filter, key store authoritative via `Authorized::filter`). Validation of a user-named
  store is unspecified (FTC-P01-G-F5).
- *jsonb size measurement* (G2): `octet_length(attributes::text)` is PostgreSQL's canonical
  rendering, not the client's bytes; it is deterministic, identical in the pre-check and the
  CHECK, and already used for click and observation dimensions. Accepted. NUL handling noted in
  FTC-P01-G-F5.
- *Purge FK order with later tables* (G10): tags → identifiers → profiles → suppressions after
  campaigns and before stores is valid; enrollments (03) can precede campaigns and so profiles;
  activities, tokens and prospect-link columns (02, 04) have a valid position. The self-reference
  predicate is correct under chunking but unindexed (FTC-P01-G-F1). Phase 04 adds a `recipient`
  actor kind and phase 06 an erase marker and organization unlinking; the single in-place
  migration makes those cheap, so no finding.
- *Logs* (G7): the request trace records operation, id, status and time only; no URL.
- *Normalization* (G9): `canonical_host` behavior confirmed (IDNA to punycode, reserved suffixes
  including `.example` refused, 240-byte limit). Secret heuristic over-refuses (FTC-P01-G-F2).
- G1 layout and G5 error model fit `services/attribution/AGENTS.md` layering; no finding beyond F5.

Verification plan: checked the acceptance and contract-impact tables against the plan's focused
checks and the consumers I could find (`KeyScope` also appears in `assets/setup.html`,
`browser/topology.mjs`, README, REPORTING.md, the contract). Gaps recorded in FTC-P01-G-F6. No
evidence manifest applies to a gate round; nothing was executed.

Reviewed lightly: phases 02–06 (grep and targeted reads, not line by line); the OpenAPI document
itself (only the contract test); analytics and commerce callers of `merchant` (call sites listed,
bodies not read).

**Outcome.** Changes required for decision revision r1. Actionable:
[FTC-P01-G-F1](agent-review-findings.md#ftc-p01-g-f1--no-index-on-organization_id-tenant-purge-and-fk-checks-scan-profiles),
FTC-P01-G-F2, FTC-P01-G-F3 (medium); FTC-P01-G-F5 (low-medium); FTC-P01-G-F4, FTC-P01-G-F6 (low).
Optional: FTC-P01-G-S1 … S5. All in [agent-review-findings.md](agent-review-findings.md).
G1, G4 (protocol), G7 and G10 (order) need no change beyond the linked findings. Unresolved
question for A: whether `kind` is mutable (S4) and the second-call status of suppression DELETE.

**Process and instruction feedback.** The gate was warranted and the right size: schema, lock
protocol, authorization and the contract rule are all costly to unwind and were presented
together. Useful: the gate named the existing code it relies on, which made each assumption
checkable. Missing: accepted counter-examples for the refusal heuristic, an index list derived
from the delete paths, and a disposition for each operation the changed contract test selects.
All six defects are in the gated decision text. Candidate instructions (not adopted; evidence in
the findings): (1) `services/attribution`: a schema decision lists an index for every FK column
that purge or erasure deletes through (F1); (2) repo: an exemption added to a guard test must be
pinned to an explicit set (F3), as an extension of the existing "raised limit" rule; (3) gate
template: a refusal heuristic names values that must still pass (F2).

## FTC-P01-G-R2

**Identity.** Correction recheck `FTC-P01-G-R2` of [FTC-P01-G-R1](#ftc-p01-g-r1), 2026-12-08,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch
01A+01B+01C, stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as
assigned. Phase `p01`, same worktree; phase start, review base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision revision r2 (amends r1): immutable copy
[logs/FTC-P01-G-R2.gate.md](logs/FTC-P01-G-R2.gate.md) (sha256 `74a7b222…95315ee0`) from TASK.md
at sha256 `c49988a2…14898f80`. Coordination revision 1 unchanged (sha256 `1b216d62…e2b5b7`),
FTC-I001..I003 r1, no notices; rechecked at the start of this round. Snapshot digest now
`8e22e3400aa1bc448805cee9c48420f4a5d5f3fdcb9c901c098a751a5bcf7106`: it changed because an
uncommitted pre-gate draft exists (`services/attribution/src/application/crm/{mod,profiles}.rs`,
`pub mod crm;` in `application/mod.rs`). The draft is not under review in this round; I listed its
function and test names only and did not review it.

**Coverage and evidence.** Recheck by finding ID of the r2 text and the new mapping rows against
the r1 findings and the plan's focused checks. Inspection only; nothing executed. Evidence from R1
(code reading at the same commit) reused; no service file it relied on changed. Dispositions are
in [agent-review-findings.md](agent-review-findings.md): F1–F6 fixed in the decision/plan; S1–S4
adopted, S5 deferred to 06B. Both R1 questions answered (`kind` immutable; second suppression
DELETE is 204). One new defect in an added mapping row: FTC-P01-G-F7 (the `{a,b}`,`{b,c}`,`{c}`
fixture does not guarantee "exactly one profile").

**Outcome.** PASS for decision revision r2 (G1–G10 as amended). FTC-P01-G-F7 (low, verification
plan) stays open; it changes no gated decision and is to be corrected in the mapping and verified
at batch review. Carried to batch review, not blocking: purge predicate binds `store_id`;
lost-insert test runs the real savepoint retry and asserts no orphan profile; 503 second-loss path
reported NOT EXERCISED unless tested; contract states whether contactability needs CSRF for users;
draft normalization aligned to r2 G9.

**Process and instruction feedback.** One correction round resolved all six findings; the author
answered by finding ID, which made the recheck short. The new defect came from a test fixture
written while fixing a mapping gap — candidate for the verification-contracts reference recorded
in F7. No other instruction change supported.

Follow-up, 2026-12-08, before returning FTC-P01-G-R2: TASK.md changed during the round (sha256 now
`2548319b…dfc8cf75`). The r2 gate section and both tables are byte-identical to
`logs/FTC-P01-G-R2.gate.md` (diffed), so the PASS stands for the recorded text; the change is
outside the gated section. Coordination still revision 1.

## FTC-P01-B1-R1

**Identity.** Batch review `FTC-P01-B1-R1`, 2026-12-08, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 = whole phase (01A+01B+01C). Reviewer
Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p01`, worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task` (the
request and git agree; earlier records say `bowhead`). Phase start, review base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; all changes are in the working tree. Artifact digest
`632e011bd89974ee4ce8483f33f7d6022b5544746fe9b1f4e2ff8f773b1699de` verified at the start
(exclusion `plan/flexible-tracking-crm/phases/p01/docs`); **at the end it is
`0725cd0180891bbebbc41b26e92a781f749c6b59eceac208e6378edab80f3309`** — one untracked learning file
was added after the freeze (FTC-P01-B1-F1); no service file changed. Gate: decisions G1–G10 r1 as
amended by r2 (`logs/FTC-P01-G-R1.gate.md`, `logs/FTC-P01-G-R2.gate.md`), passed in
FTC-P01-G-R2. Coordination `plan/flexible-tracking-crm/COORDINATION.md` revision 1 (sha256
`1b216d62…e2b5b7`, unchanged at start and end), FTC-I001..I003 r1, no notices. Evidence manifest
`logs/FTC-P01-B1-R1.evidence.json` validated with `check-evidence.py --expect-artifact 632e011b…`
(4 PASS, 1 NOT EXERCISED); it is bound to the old digest.

**Coverage and evidence.** Read in full: the migration diff; `src/application/crm/{mod,profiles}.rs`
(code; unit tests spot-read: secret-shape and resolve-request cases);
`src/adapters/crm/{http,postgres}.rs`; diffs of `prune.rs`, `setup.rs`, `http.rs`, `mod.rs`,
`setup.html`, the two fixture test files, `boundary.py`, `test_boundary.py`, `test_contracts.py`,
both READMEs. Tests read line by line: resolve, competing writers, both lost-insert tests,
lifecycle/purge, denial, store scope, audit, competing suppress/resolve; the read/update, tags,
list, schema and long suppression tests were read only in part and otherwise taken from the
mapping. OpenAPI: parsed old and new documents and diffed them structurally — only the eight new
paths, new schemas, `KeyScope` enum and two `maxItems` 5→9 differ; per-operation security, body
bounds, retry identity and responses for the new routes inspected by script.

Executed by me (log `logs/FTC-P01-B1-R1-reviewer-focused.txt`, sha256 `ab8e59b1…cb55c3b`; per-test
`as_test_*` databases on the local PostgreSQL, FTC-I002 environment, `RUST_MIN_STACK=2097152`):
`cargo test --locked --offline --all-targets attribution_profiles_` → 18 passed;
`… attribution_suppressions_` → 2 passed. Also a scratch probe of the boundary regex with the new
exemption against seven SQL shapes (not retained; results in F-none below). Not executed by me:
full suite, clippy, fmt, `verify.sh foundation`, contract tests — inspected A's logs only (140
passed / 3 ignored; 15 crm tests visible in the log). Setup browser test NOT EXERCISED (Playwright
missing); the page change is nine static checkboxes, asserted by string in the scopes test.

Requirements traced to code and assertions:
- 01A: four tables, composite FKs, generated `email_domain`, CHECKs, indexes including
  `attribution_profiles_organization`; scopes in enum, CHECK (1..9), normalization bound
  (`KEY_SCOPES`), setup page, contract; purge order tags → identifiers → profiles → suppressions
  before credentials/stores, leaf-first predicate binding company and store (carried item 1),
  exercised with 150 members across ≥4 chunks.
- 01B: resolve under the tenant lock with savepoint retry; the unique constraint decides
  (`ON CONFLICT DO NOTHING RETURNING`); conflicts name the profiles and write nothing; lost-insert
  test drives the production `resolve_core` with a committed competitor and asserts winner and no
  orphan (item 2); second loss → `Unavailable` (item 3). Read/list/PATCH/tags as specified;
  cursors AEAD-sealed and bound to company, store and filters; audit only on change, ids only.
- 01C: idempotent add, user-only integration-admin list and delete (keys refused before the
  body), `contact_status` computed on read with the two-clause predicate, contactability never
  reads profiles and requires CSRF for users (item 4, asserted), README names the table as the
  place an erased identifier remains.
- Gate r2 G9 matches the code (item 5). `NATURAL_RETRY` is enforced both ways.
- Authorization: key scope fixed at `merchant()` and re-checked under the lock by
  `begin_merchant`; user permission checked by the identity service per request; every function
  enters through `Authorized::begin`; every statement repeats company (and store where known).
- Logs: the one new trace (`lost_twice`) carries no data; the request trace records no URL.

Boundary checker change, challenged as asked: the exemption applies only when the name is in
`FUNCTIONS`, the keyword is FROM or JOIN, and `(` follows. `INTO unnest (`, bare `FROM unnest`,
`public.unnest(` and `unnest /*c*/ (` are still reported; a table inside the call
(`FROM unnest((SELECT … FROM companies))`) and a table joined after it are still reported.
Comma joins after any FROM item were never detected (pre-existing, unchanged). The checker test
runs in `scripts/verify.py`. Accepted. The `<>` rewrite of the self-reference CHECK is equivalent.

Known gaps accepted as stated by A: browser test; Python 3.9 shim for local runs; merchant any-of
deferred to p04 (no p01 route needs two scopes — confirmed against the plan).

**Outcome.** Changes required, both low: FTC-P01-B1-F1 (re-freeze; digest drift from a learning
file) and FTC-P01-B1-F2 (default display name can exceed 200 characters). Optional:
FTC-P01-B1-S1…S4. FTC-P01-G-F7 closed. No defect found in authorization, tenant/store scoping,
the resolve protocol, purge, or the contract rule. Recheck scope when requested: the F2 delta and
its test, the new digest and manifest; other evidence reusable if no other file changes.

**Process and instruction feedback.** One whole-phase batch (about 3,200 new lines plus the
contract) was reviewable in one pass; the actual-mapping table with test names made tracing fast.
Lightly reviewed parts are named above. The gate paid off: no schema, protocol or authorization
finding at batch review. Candidate instruction (skill freeze step): save Trail learnings before
freezing or after acceptance (F1). No other change supported.

## FTC-P01-B1-R2

**Identity.** Correction recheck `FTC-P01-B1-R2` of [FTC-P01-B1-R1](#ftc-p01-b1-r1), 2026-12-08,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md) ("Corrections for
FTC-P01-B1-R1"), [REVIEW.md](REVIEW.md); batch B1. Reviewer Fable 5.2 (`claude-fable-5-2`), effort
medium as assigned. Phase `p01`, same worktree; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Artifact digest
`9bb2802c3cbad14db9ebd6a2359ca904100ddfdba5dd45800ac68f3ef6b3349a`, same exclusion; reproduced by
me at the start and again after my checks. File list equals R1's plus the learning file. Gate
decisions r1+r2 unchanged. Coordination revision 1 (sha256 `1b216d62…e2b5b7`), FTC-I001..I003 r1,
no notices; unchanged. Manifest `logs/FTC-P01-B1-R2.evidence.json` validated against the digest
(3 PASS, 1 NOT EXERCISED).

**Coverage and evidence.** Delta only, by finding ID. Files changed since R1 (by modification
time and inspection): `src/application/crm/profiles.rs` (`MAX_DISPLAY_NAME`,
`default_display_name`), `src/adapters/crm/postgres.rs` (`apply` default, `ProfileCursor`,
`filter_digest`, list binds), `src/adapters/crm/http_tests.rs` (two tests extended),
`contract/attribution.openapi.json` (`ProfileResolve` description). `src/lib.rs` and `src/main.rs`
have a newer timestamp but no git difference. Read: the new functions, the changed list code, the
contract sentence, the two new assertions' locations. Executed by me
(`logs/FTC-P01-B1-R2-reviewer-focused.txt`, sha256 `9bebbdd6…2dc1a6`, FTC-I002 environment,
2 MiB stack): `attribution_profiles_` 18 passed, `attribution_suppressions_` 2 passed. Not
executed by me: full suite, clippy, `verify.sh foundation` (A's logs, covered by the manifest).
R1 evidence reused for everything else: no other file changed. Setup browser test still NOT
EXERCISED (Playwright missing).

Checked for side effects of the cursor change: the SQL still binds the same filter values; the
digest covers store, kind, tag and identifier, so a cursor reused with any other filter is still
refused (`cursor_invalid` assertion retained in the list test); `sha2` was already a dependency.

**Outcome.** PASS for digest `9bb2802c…3349a`. FTC-P01-B1-F1 and F2 fixed; S1 and S2 adopted; S3
deferred to p05; S4 unchanged with reasons. No open actionable finding for p01. Remaining
verification gap, unchanged and disclosed: the setup browser test.

**Process and instruction feedback.** Recheck was small and matched the request's file list.
No new instruction candidate beyond the one recorded in FTC-P01-B1-F1.
