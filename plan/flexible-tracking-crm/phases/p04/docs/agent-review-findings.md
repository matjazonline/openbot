# FTC p04 — reviewer findings (B)

Shared context unless stated: date 2026-12-09; workflow `implement-opus-reviewed-2_4`; records
[TASK.md](TASK.md), [REVIEW.md](REVIEW.md); batch B1 (04A+04B+04C); stage architecture gate; review
round [FTC-P04-G-R1](agent-review-notes.md#ftc-p04-g-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p04`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; reviewed object: gate decisions G1–G9 and the
verification plan, decision revision r1, immutable text in
[logs/FTC-P04-G-R1.gate.md](logs/FTC-P04-G-R1.gate.md); code context: commit
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d` plus the accepted p01–p03 working tree (digest
`24527d86…7634`). No p04 code exists. Paths relative to `services/attribution/` unless they start
with `plan/`. All defects here originate in the gated decision text.

## FTC-P04-G-R1-F1 — `variant_conflict` for an enrollment without a variant is a dead end

- Classification: actionable defect, low-medium, requirements (G6 step 9).
- Evidence: 04C.2 refuses a prospect link when the profile "is enrolled with another variant".
  G6 extends this to an enrollment with *no* variant. Phase 03 creates exactly such enrollments
  whenever an activity that names a campaign and carries a listed stage arrives before an explicit
  enrollment (03B.1, `advance` → `create(…, None, …)` in `src/adapters/crm/enrollments.rs`), and
  `POST /v1/enrollments` then returns the existing enrollment unchanged, whatever variant the
  repeat asks for (`enroll`, same file). No route sets a variant on an existing enrollment. So in
  the plan README's own flow — a review agent records `site.reviewed` for the campaign, then the
  sender asks for a prospect link — the request is refused for good, with no remedy.
- The plan is silent on the no-variant case; "another variant" does not obviously include "none",
  and nothing has been compared for an enrollment that never had a variant.
- Required: record this as a resolved ambiguity with its consequence. Either an enrollment without
  a variant takes the link's ad as its variant (stated in the contract, with a test that a later
  different ad is then refused), or keep the refusal and name the remedy a caller has. Test both
  the another-variant and the no-variant case against the stated behavior.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): fixed in the decision — an enrollment without a variant adopts the link's ad (`UPDATE … WHERE ad_id IS NULL` on the locked row, revision +1, audit `enrollment.variant`); another ad stays 409 `variant_conflict`; recorded as a resolved ambiguity; both cases tested.

## FTC-P04-G-R1-F2 — The legal acknowledgement is not durably recorded

- Classification: actionable defect, low-medium, requirements/compliance (G5).
- Evidence: the plan README's D6 allows prospect links "on only with a recorded acknowledgement";
  04B.1 asks for "an audit row naming the actor". G5 writes one audit action,
  `store.prospect_links`, for both turning on and turning off. `attribution_audit` has no detail
  column (`migrations/202611150001_foundation.sql`: actor, action, resource id, time), so the row
  does not say which way the setting moved or that an acknowledgement was given; and audit rows
  are deleted after `ATTRIBUTION_AUDIT_RETENTION_DAYS` (`src/adapters/retention/prune.rs`,
  `retained`), after which nothing records who acknowledged the legal basis for a setting that is
  still on.
- Required: record the acknowledgement where it lasts as long as the setting — for example
  `prospect_links_acknowledged_by` and `…_at` on the store row, set when it is turned on — and use
  distinct audit actions for on and off. State what the setting's `GET` returns.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): fixed in the decision — `prospect_links_acknowledged_by`/`_at` on the store row with CHECKs (on ⇒ acknowledged), set on each enable and kept on disable; distinct audit actions for on and off; `GET` returns the fields.

## FTC-P04-G-R1-F3 — Proposed notice FTC-N003 contradicts the plan for phase 06 and omits what p06 needs

- Classification: actionable defect, low-medium, cross-phase contract (G9).
- Evidence: G9 proposes to p06 that a profile's unsubscribe tokens be kept on erasure, "like
  suppression entries". The plan already decides this: `06-…md` item 3, "Its unsubscribe tokens are
  deleted unless the address is suppressed, so an old unsubscribe link then shows the not-valid
  page." A notice may not replace a plan requirement with a proposal.
- The notice also leaves out the facts p06 cannot derive: tokens have no profile key, so erasure
  must find them by the profile's identifiers before it deletes those identifiers;
  `attribution_links.profile_id` must be cleared (06 item 3) and the foreign key otherwise blocks
  deleting the profile; the new table's place in the purge order; and the new `recipient` and
  `service` actor kinds in the tables export will read.
- Required: rewrite the p06 part of FTC-N003 to carry those facts and to cite 06 item 3 as the
  rule. The p05 and cookie-plan parts are fine.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): fixed in the decision — the p06 part of the proposed FTC-N003 now follows plan 06 item 3 (tokens deleted unless the address is suppressed, found by the profile's identifiers before those are deleted), and adds clearing `links.profile_id`, purge positions, the new actor kinds and the chain helper. The notice is still a proposal inside the gate (coordination is at revision 8 without it); it must be issued in COORDINATION.md before the batch is frozen (see FTC-P03-B1-F1).

## FTC-P04-G-R1-F4 — Contract impact of the new actor kinds is not listed

- Classification: actionable defect, low, contract (G1, G8).
- Evidence: G1 adds `recipient` to suppressions and audit, and `service` to activities,
  enrollments and stage changes. G8 lists one schema change, `Link.profile_id`. The published
  schemas enumerate actor kinds: `Suppression.actor_kind` is `["user","merchant"]` in
  `contract/attribution.openapi.json`, and the activity, enrollment and history projections
  return `actor_kind` too (`src/adapters/crm/{activities,enrollments,postgres}.rs`). A response
  with the new value would not validate.
- Required: a contract-impact row for `ActorKind` naming every table CHECK, projection and schema
  enum that carries it, with its disposition, plus `Link.created_at` if the projection exposes it.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): fixed in the decision — per-table enum widening listed, with a contract test that compares each enum to the migration's CHECK list.

## FTC-P04-G-R1-F5 — What a recipient sees when the unsubscribe is not recorded

- Classification: actionable defect, low, failure behavior / verification (G4).
- Evidence: G4 defines the pages for a valid, unknown and malformed token and says "the tenant
  lifecycle still applies". It does not say what `POST /u/{token}` returns when the request is
  refused or fails: a suspended or deleted company (`lock_tenant` refuses), a stale company status
  (503), the semaphore or admission (429), or a lost commit acknowledgement. Errors without the
  `SafeError` marker are rewritten to a JSON problem body (`src/adapters/http.rs`
  `normalize_error`), which is what a person pressing the button would get. The one thing that
  must not happen is a confirmation for an unsubscribe that was not committed; the gate does not
  state it and the verification plan does not test it.
- Required: state the response for each refusal (a plain page saying the request was not
  recorded and to reply to the message, with a non-2xx status), state that an unsubscribe during
  suspension is not recorded (and put that in operations.md), and test: suspended or deleted
  company → no entry and no confirmation; lost commit acknowledgement → non-2xx, then a repeat
  confirms with one entry.
- Resolution history: 2026-12-09 open. 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): fixed in the decision — a table of recipient pages for every failure (404, 429, 503 for lifecycle refusal, storage error and lost commit acknowledgement), all HTML through the `SafeError` marker, no confirmation unless committed; an unsubscribe during suspension stated as not recorded; tests named. Batch review to confirm operations.md or the README carries the suspension statement.

## Optional suggestions (do not block acceptance)

### FTC-P04-G-R1-S1 — Measure the scanner check before adding an index to clicks
Optional, low. `attribution_clicks_link_time` is maintained on every click of every link to serve
a check that only prospect clicks run. Capture the plan for the 5-second check at a stated volume
(as in p02/p03) and compare with reading the profile's recent `link.clicked` activities through
the existing timeline index; keep the clicks index only if the plan needs it, and record why. Note
for the contract: by the plan's rule only the later click of a burst is flagged.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): answered — the clicks index is kept because the rule counts bot and prefetch clicks, which have no activity; insert cost and the probe plan to be measured at a stated volume and recorded, with a named fallback. Accepted; batch review reads the measurements.

### FTC-P04-G-R1-S2 — Two prospect links can end with the same profile, ad and destination
Optional, low. G6 lets a catalog `PATCH` change a prospect link's destination, so two links can
match the repeat lookup. Make the lookup deterministic (the oldest) and say so.
Resolution history: 2026-12-09 open (optional). 2026-12-09 recheck FTC-P04-G-R2 against decision revision r2 (logs/FTC-P04-G-R2.gate.md): adopted in r2 (oldest match).

---

# Batch B1 review (round FTC-P04-B1-R1)

Context: 2026-12-09; workflow `implement-opus-reviewed-2_4`; records [TASK.md](TASK.md),
[REVIEW.md](REVIEW.md); batch B1 (04A+04B+04C); stage batch review; round
[FTC-P04-B1-R1](agent-review-notes.md#ftc-p04-b1-r1); reviewer Fable 5.2 (`claude-fable-5-2`),
effort medium as assigned; phase `p04`; worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`; base and HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; artifact digest
`5d91a7d452d68bedf5e63bd3c1d43a4fa1824c55918cc2d534f222f283787d49` (exclusion
`plan/flexible-tracking-crm/phases`).

No actionable defect was found in this round.

## Optional suggestions (do not block acceptance)

### FTC-P04-B1-S1 — One `/u` failure still answers with JSON
Optional, low. Gate r2 says every `/u/{token}` failure is a recipient page. A body larger than the
global request limit is refused by the outer body-limit layer with the JSON 413 before the handler
runs (disclosed in TASK under "what the stand-ins leave unproved"); only a body between 1 KiB and
the global limit gets the HTML 413 page. No legitimate unsubscribe sends such a body. Either map
it in the boundary as the timeout and admission cases are, or keep the disclosure in the contract.
Resolution history: 2026-12-09 open (optional).

### FTC-P04-B1-S2 — Lifecycle and slot stand-ins
Optional, low. The failure test uses a deleted company for every lifecycle state and tenant
admission for the 16 public slots; both are named in TASK. A suspended company takes the same
`identity.tenant()` refusal, and the busy page is one function, so inspection supports them. If
phase 06's lifecycle family adds a suspended fixture, include `POST /u/{token}` in it.
Resolution history: 2026-12-09 open (optional).
