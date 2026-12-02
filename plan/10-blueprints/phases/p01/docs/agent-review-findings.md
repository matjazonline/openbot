# Reviewer findings — 10B-P01

Common context for every entry of round `10B-P01-D1-R1`: date 2026-11-28; workflow
`implement-opus-reviewed-2_4`; task record [TASK.md](TASK.md), review record [REVIEW.md](REVIEW.md); batch B1
(01A–01D); stage architecture gate; review-round note `10B-P01-D1-R1` in
[agent-review-notes.md](agent-review-notes.md); reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning effort as
run; phase `10B-P01`; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`; reviewed decision revision
`10B-P01-D1 r1` (TASK.md sha256 `c3a072ff…c9c485`, HEAD `964626c3`, no code). All six defects originate in the gated
decision, not in an implementation.

## 10B-P01-D1-R1-F1 — An HTTP tool grant names its connection by origin, which is not unique in a company

- **Classification:** actionable defect, medium, architecture / contract.
- **Evidence:** D1.2 ToolGrant `{http: {connection: <origin>, operation: <name>}}`; D1.6 `omitted`
  `connection: … http origin`. `workflow_http_connections` has only `PRIMARY KEY (company_id, id)`
  (`migrations/20260817000000_init_schema.sql:7590`) and a non-unique unit index (`:16042`); `create_http`
  (`src/adapters/persistence/workflow/http.rs:253-311`) inserts any origin up to 256 connections per company
  with no duplicate check. Two connections to one origin (for example one bearer, one not, or two credentials)
  are legal, and each has its own operations (`workflow_http_operations` keyed by `connection_id`, name). MCP is
  fine: `company_mcp_connections_company_id_slug_key` is unique among live rows (`:6378`).
  Required: design 9, "references are slugs and names", and 02A.3/02C.1 resolve a name to one thing. Observed: an
  exported grant for either of two same-origin connections is the same text; p02 cannot resolve it, and p03 could
  bind the other connection's credential. Export is not deterministic about which one a reader should assume.
- **Missing verification:** D1.10 has no case with two HTTP connections of one origin.
- **What would close it:** record how such a grant is exported and resolved — for example export refuses or lists
  it in `omitted` when the origin is ambiguous among the connections the agent may use and p02 refuses an
  ambiguous origin with a named refusal — and add the two-connection case to `blueprint_export_`.
- **Instruction lesson:** observation — the gate checked the reference kind exists but not that it is a key.
  Candidate (scope: verification-contracts, architecture gates): "for every reference a format carries, cite the
  unique constraint that makes it an identity." Hypothesis only; one instance.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R1-F2 — `default_model` is recorded as a reference with no statement of what p02/p03 can do with it

- **Classification:** actionable defect, medium, architecture / contract fit with 02 and 03.
- **Evidence:** D1.2 (correction) is right about storage: the default is `company_model_connections.default_for_unit`
  on a connection row owned by the unit, model `models[1]`. But `company_model_connections_pkey` is
  `(company_id, provider)` (`init_schema.sql:6421`): one connection per provider per company, owned by one unit.
  So (a) a unit the document creates can never own a connection at apply — connections are not in a document
  (design 8) and moves are not in the format (proposal 5) — and a stated `default_model` on a new unit is never
  appliable in that apply; (b) on an existing unit, stating a model that is not `models[1]` means reordering the
  connection's `models`, an edit of a connection definition, through `replace_unit_model_connections`
  (`src/adapters/persistence/company.rs:484`), which rewrites the unit's whole connection form. 03's
  `blueprint_roundtrip_` ("every carried kind with every field set", applied in a second company) cannot hold
  for this field as decided, and 02C.1 resolves "models that are ready" for the target, which is a different
  question from "this unit owns a default connection for the provider".
- **What would close it:** state in D1.2 what the field means for plan and apply (which refusal a new unit or a
  unit that does not own the provider gets; whether apply may reorder `models`), or take the field out of v1
  and list it in `omitted`, and name which of those the round-trip test asserts.
- **Instruction lesson:** observation — a "(correction)" changed the storage fact and kept the plan's field without
  re-deriving the consumer contract. Candidate (scope: this skill's architecture-gate text): "a corrected
  assumption carries its consequence for each consuming phase." One instance.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R1-F3 — Export's byte bound is not decided: a subtree inside every count bound can exceed 262,144 bytes

- **Classification:** actionable defect, medium, requirements / bounds.
- **Evidence:** 01C.2 refuses "a subtree over a bound of batch 01B", and 01B.1's first bound is 262,144 bytes
  serialized. D1.6 and D1.9 say only "over-bound subtree → `blueprint.too_large` naming the count"; D1.10 tests
  only a count overflow. `MAX_AGENT_TEXT_BYTES` = `MAX_SKILL_INSTRUCTIONS_BYTES` = 16,384
  (`src/application/agent/definition.rs:13`), so 16 full prompts already reach the byte bound while 64 agents and
  64 skills are allowed (about 2 MiB). Without the byte check, export returns a document that its own parser,
  02D's preview and 05's tools refuse — the "keep and recreate" use fails after the database is gone. The bound
  is also encoding-dependent (a YAML block scalar and a JSON string of one prompt differ in length) and D1.4/D1.7
  do not say which bytes the bound counts.
- **What would close it:** decide that export enforces the byte bound on the bytes it returns (or on both
  encodings), with `blueprint.too_large` naming bytes; bound the batch reads themselves (for example `LIMIT
  bound + 1` per table) so an oversized subtree is refused before it is loaded; add a byte-overflow case inside
  the count bounds to `blueprint_export_`.
- **Instruction lesson:** cause unknown; the plan sentence was paraphrased with one of its bounds dropped.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R1-F4 — The depth bound is checked after a recursive parse; the stack check uses only the valid depth

- **Classification:** actionable defect, low to medium, security / verification.
- **Evidence:** D1.4 "bounds checked at parse", D1.10 "stack budget … with a depth-8 document". `UnitSpec.units`
  is recursive, and typed `serde_json`/`serde_yaml` deserialization recurses to the parser's own limit (128
  levels; `unbounded_depth` is not enabled in `Cargo.toml`) before any `MAX_DEPARTMENT_DEPTH` check can see the
  value: about 64 nested units inside 262,144 bytes. 01B.5's argument "nesting is bounded by item 1, so the
  recursion is too" holds for normalization, not for the parse of untrusted input. The root `AGENTS.md` stack
  rule wants the thing that fails early; a depth-8 document is the friendly case, and 02/05 run this parser
  inside async chains in debug builds.
- **What would close it:** either refuse depth before typed deserialization (the YAML event pre-scan of D1.7 can
  count nesting; JSON needs an equivalent guard), or keep the order and put the deepest document each parser
  accepts before refusing, in both encodings, into the `scripts/stack-budget.sh` focused set, asserting
  `blueprint.invalid`.
- **Instruction lesson:** observation — the plan's own focused check names the valid extreme only. Candidate
  (scope: verification-contracts "discriminating cases"): "for a bound on untrusted input, the stack or
  allocation check uses the largest input the parser reads before refusing." One instance.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R1-F5 — An explicit `null` and "clear this field" have no decided meaning

- **Classification:** actionable defect, low, architecture / contract fit with 02.
- **Evidence:** D1.2 "every field except `slug` is optional (`Option`, serialized only when stated)". With a plain
  `Option`, `charter: null` parses as unstated and is silently ignored, and it has the digest of the document
  without it. The product distinguishes the two: `DepartmentEdit` is tri-state (`Some(None)` clears,
  `src/application/ports/department.rs:54-64`; `DepartmentUpdatePayload` with `present`,
  `src/adapters/http/routes/department.rs:103-128`), and `AgentWrite.provider/model = None` means the unit default.
  D1.2's "`model` (absent = unit default)" contradicts 02B.1/02B.3 for an existing agent, where absent means
  untouched. Adding "null clears" after 02 exists changes the type (`Option<Option<T>>`) and the digest.
- **What would close it:** decide one of: explicit `null` is refused as `blueprint.invalid`; or it is a stated
  clear for the nullable fields (description, charter, target_date, escalation, agent model, default_model). Record
  it in D1.2/D1.7, correct the "(absent = unit default)" wording to creation only, and add the case to
  `blueprint_document_`.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R1-F6 — `own: true` and the slug are two identities for one desk, and the new-unit case is not decided

- **Classification:** actionable defect, low, architecture / contract fit with 02, 03 and 04.
- **Evidence:** D1.5's correction is right (`department_desk_key`,
  `src/adapters/persistence/workflow/provisioning_department.rs:22`; "a slug edit does not move it",
  `src/domain/entities/department.rs:340`). But 02A.3 finds a desk by slug and 04A.2 says the own desk is "the
  desk whose slug is the unit's". Undecided: (a) a unit the document creates, with a desk at the unit's slug and
  no `own` — creation already makes a desk at that address (`provision_department_desk_on`, "a taken address is
  a conflict"), so read literally the document conflicts with itself, and that is the form the README sample
  and a builder would write; (b) `own: true` with a slug other than the live own desk's — rename or conflict;
  (c) `own: false`, and `own: true` on a root unit, which has no record.
- **What would close it:** record the rule in D1.5 (for example: `own` is `true` or absent; `own: true` identifies
  the desk by the record and its slug is then a stated field; in a unit being created an unmarked desk at the
  unit's slug is the own desk; `own: true` under a root is `blueprint.invalid` at plan), and note the supersession
  of 04A.2's wording so p04 does not implement the slug rule.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R1-S1 — Optional suggestions (not blocking)

- **Classification:** optional suggestions, verification and robustness.
- **Evidence and suggestions:**
  1. Digest portability: the "sorted keys" property rests on `serde_json` without `preserve_order`
     (true today: `Cargo.lock` `serde_json` 1.0.151 has no `indexmap` dependency), which any dependency can turn
     on through feature unification. Pin one known document to a literal digest in `blueprint_document_`.
  2. YAML pre-scan: besides "anchors and aliases refused", assert that `&` and `*` inside quoted, plain and
     block scalars are accepted, and that tags, merge keys (`<<`) and a multi-document stream are refused. State
     the safety contract of the unsafe module (parser and every event deleted on every path).
  3. Text normalization: the write paths trim and blank-to-`None` (`AgentWrite::normalize`,
     `ChannelWrite::normalize`); a document value they would change gives a plan that is never empty after apply.
     Decide whether parse refuses or normalizes such values, and refuse duplicates in set lists and a repeated
     `budgets` period.
  4. `blueprint_export_authorization_` "an agent actor": the HTTP route takes `AuthenticatedUser`, so name the
     production path that case exercises and what it does not prove.
  5. Export of an archived target unit, and of a member or role holder with no address, are not decided.
  6. A skill an agent holds that is owned neither in the subtree nor by an ancestor (reached through the agent's
     other unit) is presumably a slug reference; say so in D1.6.
- **Instruction lesson:** none supported.
- **Resolution history:** 2026-11-28 open, optional.

---

# Round `10B-P01-D1-R2` (recheck of decision revision r2, 2026-11-28)

Common context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P01-D1 r2"; batch B1;
stage architecture-gate recheck; note `10B-P01-D1-R2`; reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning
effort as run; phase `10B-P01`; same worktree; decision revision `10B-P01-D1 r2` (TASK.md sha256
`ac6679d3…f8e62d6`, HEAD `964626c3`, no code).

## Resolution updates for round R1 (appended; originals above are unchanged)

- `10B-P01-D1-R1-F1` — 2026-11-28 recheck r2: **fixed as a decision** (no HTTP grant in v1; HTTP and workflow
  bindings listed in `omitted`). The removal opens `10B-P01-D1-R2-F1`.
- `10B-P01-D1-R1-F2` — 2026-11-28 recheck r2: **fixed as a decision** (unit `default_model` out of v1, model
  connections in `omitted`; agent `model: default | {provider, model}`; `resolve_model_on` exists at
  `src/adapters/persistence/company_agent.rs:209`). This departs from 01A.3 and the README table ("documents carry
  … the default model") and from 03C's "set a default model" row; see `10B-P01-D1-R2-S1` item 1.
- `10B-P01-D1-R1-F3` — 2026-11-28 recheck r2: **fixed for JSON**; the YAML rendering is still not covered, see
  `10B-P01-D1-R2-F2`.
- `10B-P01-D1-R1-F4` — 2026-11-28 recheck r2: **fixed as a decision** (iterative pre-scan, `MAX_DOCUMENT_NESTING`
  48, before the typed parse; stack-budget run at exactly the limit and at depth 8; one over refused).
- `10B-P01-D1-R1-F5` — 2026-11-28 recheck r2: **fixed as a decision** (explicit `null` refused; clearing by `""`,
  `inherit`, `none`, `default`; "absent = unit default" withdrawn). Note for the implementation, not a finding: in
  YAML an empty value (`charter:`) and `~` are null and must be refused by the same rule.
- `10B-P01-D1-R1-F6` — 2026-11-28 recheck r2: **fixed as a decision** (`unit.desk`; `own` removed; p02 refusals
  named; 04A.2 superseded).
- `10B-P01-D1-R1-S1` — 2026-11-28 recheck r2: items 1, 2, 3 (duplicates, trim), 5 and 6 taken. Item 4 dismissed with
  a reason I accept: no agent can make the HTTP request, and `management_role` is person-only. The plan's focused
  check still names "an agent actor"; record it as NOT EXERCISED at p01 with p05 as the owner in the acceptance
  mapping rather than as a pass.

## 10B-P01-D1-R2-F1 — A stated `tools` list replaces the live list, but export now leaves two binding kinds out of it

- **Classification:** actionable defect, medium, architecture / contract fit with 02 and 03. Originates in the
  gated decision (r2's answer to R1-F1; the workflow-kind half was already in r1 and was missed in round R1).
- **Evidence:** r2 D1.2: `ToolGrant` is builtin or MCP; an agent's HTTP and workflow bindings go to `omitted`.
  02B.2: "a stated field is authoritative. That includes lists: … an agent's tools". `AgentWrite.tool_bindings`:
  "`None` preserves the draft's bindings on update" and `Some(list)` is the whole ordered set
  (`src/application/use_cases/agent.rs:53-54`). Export writes `tools` for an agent that also holds an HTTP or
  workflow binding. Applying that export to the same unit, unedited, then either plans the removal of those
  bindings (so `blueprint_plan_roundtrip_`, "`plan(export(state), state)` is empty", fails and the "Change" use
  silently strips tools a person granted) or p02 invents a merge rule the format never stated. `omitted` is
  "ignored by plan and apply", so it cannot carry the rule.
- **What would close it:** decide in D1.2 what a stated `tools` list means for bindings v1 cannot express — for
  example: the list replaces the builtin and MCP bindings only; HTTP and workflow bindings are untouched and keep
  their place after the stated ones (state the order rule and the `MAX_AGENT_BINDINGS` count over the union) —
  and add to D1.10 an export case for an agent holding all four kinds, with the rule named for p02's round trip.
- **Instruction lesson:** observation — excluding part of a replace-wholesale list changes what "stated" means.
  Candidate (scope: this plan's p02 brief): every excluded member of an authoritative list needs a stated
  untouched-or-removed rule. One instance.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R2-F2 — A YAML export can exceed the raw input bound that its own import applies

- **Classification:** actionable defect, low, bounds (remainder of R1-F3).
- **Evidence:** r2 D1.4: parse "checks raw input bytes first (either encoding), then the canonical JSON"; export
  checks canonical JSON only. YAML renders a multi-line text as a block scalar indented at its nesting: a prompt
  at unit depth 8 carries tens of spaces per line where JSON carries two bytes (`\n`). A document well under
  262,144 bytes of canonical JSON can therefore render to more than 262,144 bytes of YAML, be returned by
  `Accept: application/yaml`, and be refused on import by the raw-byte check.
- **What would close it:** one of: export also checks the bytes of the encoding it returns; or the raw YAML bound
  is a stated multiple of the canonical bound (the canonical check stays the real one); with a
  `blueprint_export_` case of a deep unit with long multi-line text exported as YAML and parsed back.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-D1-R2-S1 — Optional suggestions (not blocking)

- **Classification:** optional, records.
- **Suggestions:** (1) r2 removes two things the originals name (`default_model` in 01A.3, the README table and
  03C; the own-desk slug rule in 04A.2) and narrows 01A.5's tool grants. They are sound, but they live only in a
  phase TASK.md; add a COORDINATION notice so p02–p06 read them, and say whether the user is told that the default
  model does not travel. (2) Give `omitted` a count bound on input, since it is parsed strictly but ignored.
- **Resolution history:** 2026-11-28 open, optional.

---

# Round `10B-P01-D1-R3` (recheck of decision revision r3, 2026-11-28)

Common context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "Gate 10B-P01-D1 r3"; batch B1;
stage architecture-gate recheck; note `10B-P01-D1-R3`; reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning
effort as run; phase `10B-P01`; same worktree; decision revision `10B-P01-D1 r3` (TASK.md sha256
`7e19ea23…2339c7f`, COORDINATION revision 2 sha256 `36c550b9…3e6a544`, HEAD `964626c3`, no code).

## Resolution updates (appended; originals above are unchanged)

- `10B-P01-D1-R2-F1` — 2026-11-28 recheck r3: **fixed as a decision.** `{existing: <alias>}` keeps a live binding
  in place; export writes every binding in live order; plan refuses unresolved aliases together. The alias is an
  identity: `UNIQUE(agent_id,alias)` on `agent_draft_bindings` (`init_schema.sql:12562`). An `existing` entry can
  keep a grant and cannot add one, so it gives an imported or agent-authored document no new reach. Verification
  planned: `blueprint_export_` four-kind agent; p02 `blueprint_plan_roundtrip_`.
- `10B-P01-D1-R2-F2` — 2026-11-28 recheck r3: **fixed as a decision** (export checks canonical JSON and the
  returned encoding; YAML parse-back and YAML-over-bound cases planned).
- `10B-P01-D1-R2-S1` — 2026-11-28 recheck r3: **taken** (notice `10B-C001` r1 in COORDINATION revision 2, items
  1–4 match r2 and r3; `omitted` bounded at 256 on input).
- `10B-P01-D1-R1-F5` — YAML empty value and `~` now stated as refused. `10B-P01-D1-R1-S1` item 4 — recorded NOT
  EXERCISED at p01, owner p05.

## 10B-P01-D1-R3-S1 — Optional: say that export also keeps `omitted` within its 256-entry input bound

- **Classification:** optional suggestion, bounds; not blocking. To be looked at in the batch review.
- **Evidence:** r3 bounds `omitted` at 256 entries on input; export lists one entry per HTTP or workflow binding
  per agent, per connection and per archived unit, and 64 agents × up to 32 bindings can exceed 256. r2's "export
  obeys the input bound … (or the count it exceeded)" covers this only by implication. An export over 256 entries
  would be refused by its own parser.
- **Suggestion:** state it (refuse `blueprint.too_large`, or aggregate to one counted entry per agent and kind) and
  add the case to `blueprint_export_`.
- **Resolution history:** 2026-11-28 open, optional.

---

# Round `10B-P01-B1-R1` (batch review of B1, 2026-11-28)

Common context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "B1 implementation";
[REVIEW.md](REVIEW.md); batch B1 (01A–01D); stage batch review; note `10B-P01-B1-R1`; reviewer Fable 5.2
(`claude-fable-5-2`), low reasoning effort as run; phase `10B-P01`; worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`; artifact digest
`e77f4dc970818922a66b8c51721bfac04ddcb06617ac9072eec61fc1444dd000` on base and HEAD `964626c3`; gate
`10B-P01-D1` r3; coordination revision 2, notice `10B-C001` r1. These are implementation or verification defects,
not defects of the gated decision, unless an entry says otherwise.

## Resolution update for an earlier round

- `10B-P01-D1-R3-S1` — 2026-11-28 batch review: **taken.** Export aggregates HTTP and workflow bindings to one
  entry per agent and kind (`agent_spec`, `export.rs`) and runs the parser's own `validate`, which refuses more than
  `MAX_OMITTED` entries, so an export over 256 entries is refused rather than returned. Inspection only: no test
  drives an export past 256 `omitted` entries.

## 10B-P01-B1-R1-F1 — The stack-budget set never makes the typed parser recurse to the depth the pre-scan admits

- **Classification:** actionable defect, low to medium, verification (security bound on untrusted input).
- **Evidence:** gate r2 (R1-F4): "the focused `scripts/stack-budget.sh` run parses a document at exactly
  `MAX_DOCUMENT_NESTING` and a depth-8 unit tree". The at-limit case in
  `blueprint_document_bounds_nesting_before_the_typed_parse` (`document_tests.rs:707`) is `"[" × 48 + "]" × 48`;
  the typed parse of a `Blueprint` refuses a top-level array at its first element, so it recurses one or two levels,
  not 48. The only unit trees parsed are `nested_units(8)` and `nested_units(9)` (`document_tests.rs:574-576, 888`).
  The pre-scan admits 48 levels, which is about 23 nested units through `units: [ … ]`, and `validate`'s
  `MAX_DEPARTMENT_DEPTH` check runs only after the typed parse has built all of them
  (`parse.rs` pipeline: pre-scan → `serde_path_to_error::deserialize` → `tidy` → `validate`). That 23-unit input is
  the deepest recursion an untrusted document can cause in `serde_json` and `serde_yaml` with the path-tracking
  wrapper, and nothing runs it — at 2 MiB or at all. The mapping's "01B.5 nesting/stack" row therefore claims more
  than the tests exercise; p02 and p05 will call this parser from inside async chains.
- **What would close it:** a `blueprint_document_` case that parses, in JSON and in YAML, a unit tree nested as deep
  as `MAX_DOCUMENT_NESTING` allows (and one level more, refused by the pre-scan), asserting
  `blueprint.invalid … units nest at most 8 deep`, and its presence in the `scripts/stack-budget.sh -- blueprint_`
  run. If it fails at 2 MiB, lower `MAX_DOCUMENT_NESTING` (a depth-8 tree needs about 24) rather than raise the
  budget.
- **Instruction lesson:** observation — a test named for a limit met the limit with a shape the code under test
  rejects before recursing. Candidate (scope: verification-contracts, "discriminating cases"): an at-the-limit case
  must reach the limit inside the component the limit protects. One instance.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-B1-R1-F2 — The no-secret test stores a secret on one of the three connection kinds the gate named

- **Classification:** actionable defect, low, verification (promised fixture versus actual fixture).
- **Evidence:** 01D.3: "exports a unit whose connections have stored secrets"; gate D1.8: "a unit whose MCP, HTTP
  and model connections hold secrets". In `blueprint_tests.rs` `connections()`: the model connection has a stored
  key (`api_key = 'sk-ant-SECRET…'`); the MCP connection is `auth_type 'none'` with the marker in `endpoint_url`
  and no `company_mcp_credentials` row; the HTTP connection is `bearer false` with no `workflow_http_credentials`
  row. By inspection the adapter selects none of those tables or columns (`blueprint.rs` reads `slug`, `origin`,
  `provider`, `default_for_unit` only), so I found no leak; but the enduring regression test would not notice a
  later read of the two credential tables, which is what it exists for. The YAML root export is also not searched
  (only the JSON root export is).
- **What would close it:** store a marker in `company_mcp_credentials` and `workflow_http_credentials` (envelope
  shapes as their checks require) and in a bearer HTTP connection, and assert its absence in both encodings of
  both exports; or record in the mapping exactly which stored secrets the test covers and that the two credential
  tables are covered by inspection only.
- **Instruction lesson:** cause unknown.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-B1-R1-F3 — Two new functions are past the split threshold of `src/AGENTS.md`

- **Classification:** actionable defect, low, repository instruction (maintainability).
- **Evidence:** `src/AGENTS.md`: "a function past ~80 lines … should be split now, while you're in it".
  `validate_unit` (`src/application/blueprint/parse.rs`, about 115 lines) checks the unit's own fields, budgets,
  roles and sponsors, members, then walks five child collections; `Context::unit`
  (`src/application/blueprint/export.rs`, about 105 lines) builds fields, roles and members, skills, agents,
  channels, five kinds of omission and children. Both have the seams the rule describes (roles and sponsors;
  omissions).
- **What would close it:** extract the roles/sponsors validation and the budgets validation from `validate_unit`,
  and the omissions (and the skills block) from `Context::unit`; both are synchronous, so the async-depth caveat
  does not apply.
- **Instruction lesson:** existing rule, not followed; no change supported.
- **Resolution history:** 2026-11-28 open.

## 10B-P01-B1-R1-S1 — Optional suggestions (not blocking)

- **Classification:** optional.
- **Suggestions:**
  1. Refinements 1, 2 and 4 change the format contract after gate r3 (three `omitted` connection kinds; a role
     holder cleared with `""`; aliases ≤ 16, allowlist ≤ 128, reviewers ≤ 128, required tools ≤ 32). I accept them
     as implemented; add them to notice `10B-C001` (a new revision) so p02–p06 read them. The product has no alias
     or allowlist bound, so a live desk with 17 aliases makes its whole unit unexportable; say so in p06's docs.
  2. `blueprint.too_large` is also returned when the live state fails a non-size rule of the parser (for example
     a reserved alias). A separate code, or the wording "does not fit the format", would read truer; the message
     already carries the parser's path.
  3. `blueprint_export_authorization_` calls the handler directly; the route registration in `router()` is not
     requested. A router-level request (or a note in the mapping) would cover the path string.
  4. `agents()` and `bindings()` join `skills` and `agent_capability_bindings` by id without a company predicate
     (the foreign keys make it safe); the persistence guide prefers the tenant in every predicate.
  5. `BlueprintReads` returns whole `Department` and `Channel` entities (including `created_by`), while 01C.1 and
     the port's own comment say "the columns the document states and nothing else". No secret is among them.
  6. An MCP binding whose connection was soft-deleted would export the dead connection's slug, which a live
     connection may reuse; I did not trace whether deletion removes such bindings.
  7. An agent's slug comes from `agents.slug` where it is written and from `addresses` where it is named in
     `members` and rosters; one source (or an assertion that they agree) would keep a document self-consistent.
- **Resolution history:** 2026-11-28 open, optional.

---

# Round `10B-P01-B1-R2` (correction recheck of B1, 2026-11-28)

Context: workflow `implement-opus-reviewed-2_4`; [TASK.md](TASK.md) section "B1 corrections for 10B-P01-B1-R2";
note `10B-P01-B1-R2`; reviewer Fable 5.2 (`claude-fable-5-2`), low reasoning effort as run; artifact
`398eb855dde32effe9086c15ccb2eda97c33b880cb407748971b8bc2cb9e5a82` on base and HEAD `964626c3`; coordination
revision 3, notice `10B-C001` r2. No new finding in this round.

## Resolution updates (appended; originals above are unchanged)

- `10B-P01-B1-R1-F1` — 2026-11-28, artifact `398eb855…e5a82`: **fixed.**
  `blueprint_document_deepest_admitted_unit_tree_reaches_the_depth_rule_in_both_encodings` parses 24 nested units
  (nesting 48) in JSON and YAML and gets "at most 8 deep", which `validate` returns only after the typed parse has
  built the whole tree; 25 units get the pre-scan's refusal. It is in the author's 2,048 KiB stack-budget run
  (`logs/b1-R2-stack-budget.txt`, line 16, ok; log inspected, not rerun by me) and passed in my own run at the
  default test stack.
- `10B-P01-B1-R1-F2` — 2026-11-28, same artifact: **fixed.** `connections()` stores the marker in
  `company_mcp_credentials` and `workflow_http_credentials` (both connections bearer) and in the model key; the
  test asserts the three stored rows exist and that the unit's and the root's exports, JSON and YAML, do not
  contain the marker.
- `10B-P01-B1-R1-F3` — 2026-11-28, same artifact: **fixed.** `validate_unit` is 59 lines with `validate_budgets`,
  `validate_roles`, `validate_contents` beside it; `Context::unit` is about 72 lines with `skills_of` and
  `omissions`.
- `10B-P01-B1-R1-S1` — 2026-11-28, same artifact: item 1 taken (notice `10B-C001` r2 items 5–8; alias and
  allowlist bounds raised to 64 and 512, which changes a bound and is covered by the 65-alias export case and the
  byte bound); item 4 taken (company predicates on both joins, `blueprint.rs:482, 522`). Items 2, 3, 5, 6, 7
  dismissed by the author with reasons recorded in TASK.md; I accept them as optional. Item 6's reason moves the
  question to p02 (a missing connection is refused at plan); item 3 leaves the route path string covered by
  compilation only.
