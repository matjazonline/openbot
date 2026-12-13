# FTC p04 — reviewer notes (B)

## FTC-P04-G-R1

**Identity.** Review round `FTC-P04-G-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`.
Records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md). Batch B1 (04A+04B+04C), stage architecture gate.
Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p04`, worktree
`/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`; HEAD
`8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`; base is the accepted p03 tree (digest `24527d86…7634`;
not recomputed by me this round — no artifact is under review; root reports reproducing it after
the disk reconnect). Gated decisions G1–G9 and the verification plan, decision revision r1;
immutable copy [logs/FTC-P04-G-R1.gate.md](logs/FTC-P04-G-R1.gate.md), diffed against TASK.md
before returning. Coordination revision 8 (sha256 `bf50e22f…`): FTC-I001..I003 r1, FTC-N001 r2,
FTC-N002 r1 (both open, for p05/p06), p04 row added. FTC-N003 exists only as a proposal in G9.

**Coverage and evidence.** Requirements read: `04-prospect-links-and-unsubscribe.md` in full; the
README access table and D5/D6 (from p01); `06` item 3 (erasure of tokens and prospect links); `05`
searched for how variants are used; both AGENTS files. Code read this round (inspection only;
nothing executed): the redirect handler and `redirect_scope`
(`src/adapters/catalog/{http,postgres}.rs`), callers of `record_core`. Reused from earlier
reviews: `merchant`/`begin_merchant`, `Authorized`, `record_core`, `create`/`advance`,
`on_suppression`, `suppress`, the `secure` headers and `normalize_error`, the purge and retention
code, the actor-kind CHECKs.

Points the request asked me to challenge:
1. *G2 any-of scopes*: sound. `merchant()` fixes one held scope as `required`; `begin_merchant`
   re-reads the credential `FOR UPDATE` and checks revocation, expiry and that scope under the
   tenant lock. Scopes are never updated after issue, so the fixed choice cannot go stale in a
   permissive direction.
2. *G4 `POST /u/{token}`*: no CSRF token and an ignored body are right — the token is the
   capability, a one-click request cannot carry a session, and the form and RFC 8058 request become
   one path. Honouring it on a disabled store is right. `form-action 'self'` permits a same-origin
   post to the page's own path; the redirect is served on whatever host reaches the service, so
   `/u` at the public origin is "where tracked links are served". Missing: responses when the
   unsubscribe is not recorded (F5).
3. *G5 reserved type*: after the move, `record_core` has two callers — the HTTP `record`, which
   keeps the refusal, and the redirect. Type creation still refuses the name in
   `TypeWrite::normalize`. No other path creates or records it. Missing: a durable acknowledgement
   (F2).
4. *G6 no-variant conflict*: not the right reading as it stands (F1).
5. *G7*: a savepoint inside the redirect transaction is correct and matches 04C.4. The setting is
   read under the tenant lock that its `PUT` takes, so a click is either stored with its activity
   or not stored. The 5-second check is a handful of index probes per prospect link of the
   profile; its cost is the new index on every click (S1).
6. *Omissions and contradictions*: F3 (notice against 06 item 3), F4 (actor kinds in the
   contract). Everything else in 04A–04C maps to a decision.

Verification plan compared with the plan's three focused-check lists: all named cases present;
additions in F1 and F5.

Reviewed lightly: `html.rs` (not reopened), the contract file (one enum checked from p01
knowledge), phases 05–06 beyond the cited items.

**Outcome.** Changes required for decision revision r1. Actionable: FTC-P04-G-R1-F1, F2, F3
(low-medium), F4, F5 (low). Optional: FTC-P04-G-R1-S1, S2. All in
[agent-review-findings.md](agent-review-findings.md). G2, G3 and G7 need no change.

**Process and instruction feedback.** Gate warranted (public write route, hot-path change, new
actor kinds, a notice). The numbered challenge list in the request made the review faster. Two
findings (F3, F4) repeat the pattern from earlier phases — consumers of a changed contract and
later-phase obligations listed narrowly; the candidate instruction recorded in p02/p03 notes
applies. New: a proposed notice should be checked against the target phase's plan text before it
is issued (F3).

## FTC-P04-G-R2

**Identity.** Correction recheck `FTC-P04-G-R2` of [FTC-P04-G-R1](#ftc-p04-g-r1), 2026-12-09,
workflow `implement-opus-reviewed-2_4`, records [TASK.md](TASK.md), [REVIEW.md](REVIEW.md), batch B1,
stage architecture gate. Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase
`p04`, same worktree and branch; HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`. Decision
revision r2 (a full rewritten gate section with changes marked): immutable copy
[logs/FTC-P04-G-R2.gate.md](logs/FTC-P04-G-R2.gate.md). The author's retained r1
(`logs/TASK.gate-r1.md`) matches my r1 copy. Coordination revision 8 (sha256 `bf50e22f…`),
unchanged: FTC-I001..I003 r1, FTC-N001 r2, FTC-N002 r1; FTC-N003 is still only proposed in G9.

**Coverage and evidence.** Recheck by finding ID, done by diffing the r2 section against my r1
copy and reading every added line; unchanged decisions were not re-read. Inspection only; R1
evidence reused. Dispositions in [agent-review-findings.md](agent-review-findings.md): F1–F5
fixed, S2 adopted, S1 answered with a measurement commitment.

**Outcome.** PASS for decision revision r2 (G1–G9 and the verification plan as amended). No open
finding. Carried to batch review: FTC-N003 issued in COORDINATION.md before the freeze; the
clicks-index measurements and decision recorded in plan file 04; the suspension statement in the
service documents; the contract test that ties actor-kind enums to the migration; the adoption
guard on the locked enrollment row; the recipient pages for each failure and that none confirms
an uncommitted unsubscribe.

**Process and instruction feedback.** One correction round. Keeping r1 beside a marked r2 made the
recheck a diff rather than a re-read; worth repeating. No new instruction candidate.

## FTC-P04-B1-R1

**Identity.** Batch review `FTC-P04-B1-R1`, 2026-12-09, workflow `implement-opus-reviewed-2_4`,
records [TASK.md](TASK.md) ("Implementation B1"), [REVIEW.md](REVIEW.md); batch B1 = whole phase
(04A+04B+04C). Reviewer Fable 5.2 (`claude-fable-5-2`), effort medium as assigned. Phase `p04`,
worktree `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`;
git base and HEAD `8e73f7f08dc0b7ddfedaa194a41628d0bc29ed3d`, everything uncommitted; phase start
is the accepted p03 tree (digest `24527d86…7634`). Artifact digest
`5d91a7d452d68bedf5e63bd3c1d43a4fa1824c55918cc2d534f222f283787d49`, exclusion
`plan/flexible-tracking-crm/phases`, reproduced by me at the start and after my checks; file list
equals `logs/FTC-P04-B1-R1.snapshot.txt`. The p04 delta is the file-list difference from
`../../p03/docs/logs/FTC-P03-B1-R2.snapshot.txt` (eleven added paths) plus the p04 parts of files
changed in several phases; the snapshot files hold names, not per-file hashes, and there is no
commit boundary, so that second part was identified by reading. Gate decisions r1+r2
(`logs/FTC-P04-G-R1.gate.md`, `logs/FTC-P04-G-R2.gate.md`). Coordination revision 9 (sha256
`8071aca7…`, same at start and end): FTC-I001..I003 r1, FTC-N001 r2, FTC-N002 r1, and FTC-N003 r1
issued before the freeze. Manifest `logs/FTC-P04-B1-R1.evidence.json` validated against the
digest (5 PASS).

**Coverage and evidence.** Read in full: `src/application/crm/outreach.rs` (code),
`src/adapters/crm/outreach.rs`, `prospect_variant` in `enrollments.rs`, the whole `redirect`
function and its link projection, `merchant`/`merchant_any`, `Authorized::require_any`, the
public `recipient` handler, the `html.rs` recipient pages, the `/u/` branches of the HTTP
boundary, the migration's store columns, actor-kind CHECKs, link columns, new indexes and the
token table, the purge entry, FTC-N003 r1, the scanner-index section of plan file 04, the README
unsubscribe paragraph. Checked by search: the reserved-type refusal sites and the `move_stage`
parameter in `activities.rs`. Tests: not read line by line this round — taken from the mapping
and from execution; the mapping's assertions were compared with the code paths they claim to
exercise. Contract: not opened; covered by running the contract tests, including the two new
ones (actor kinds against the migration, `/u` as HTML only).

Executed by me (FTC-I002 environment, 2 MiB stack, per-test databases;
`logs/FTC-P04-B1-R1-reviewer-focused.txt`): `attribution_unsubscribe_` and
`attribution_prospect_` → 16 passed; the affected earlier families (`attribution_redirect`,
`attribution_links`, `attribution_activit`, `attribution_enrollments_`,
`attribution_suppressions_`, `attribution_retention`, `attribution_profiles_lifecycle`) → 55
passed. `contract/test_contracts.py` → 17 OK; `scripts/boundary.py` → passed
(`logs/FTC-P04-B1-R1-reviewer-contract-boundary.txt`). Not executed by me: full suite (A's log:
188 passed, 3 ignored browser tests), clippy, fmt, `verify.sh foundation`. The index measurement
was read, not repeated.

Carried items from the gate:
- Clicks index: measured with and without it at 900,000 clicks; insert cost within run-to-run
  noise, the probe bounded by the profile's link count with the index and growing with the
  store's click rate without it; decision and numbers recorded in plan file 04. Accepted.
- Suspension statement: present in the service README.
- Adoption guard: the enrollment row is locked, the update is conditioned on `ad_id IS NULL`,
  revision +1, audit `enrollment.variant`; another ad is `variant_conflict`.
- Recipient pages: every handler outcome and the boundary's admission and timeout cases return a
  recipient page with the `SafeError` marker; only `Recorded` (after a successful commit) shows
  the confirmation; a commit error shows "not confirmed". One exception disclosed (S1).
- FTC-N003 issued before the freeze; its p06 part follows plan 06 item 3.
Also confirmed by reading: the any-of authenticator fixes the first held scope and
`begin_merchant` re-checks it under the lock; the unsubscribe write re-reads the token under the
tenant lock scoped by company and does not require an enabled store; the setting route refuses
keys and records who acknowledged on the store row with distinct audit actions; `link.clicked`
cannot be declared, recorded through HTTP, or have its channel, direction or properties changed;
the redirect reads the setting inside the locked transaction and stores nothing for a prospect
link while it is off; bot and prefetch clicks get no activity; the activity is written inside a
savepoint and every failure rolls back to it; a suspected click passes `move_stage = false`; no
new log line carries an address, token or property.

**Outcome.** PASS for digest `5d91a7d4…7d49`. No actionable finding. Optional: FTC-P04-B1-S1, S2.
Disclosed gaps, unchanged: three browser tests not run (p06 gate); the stand-ins named in TASK.

**Process and instruction feedback.** Batch reviewable in one pass (about 1,900 new lines plus
hooks). Issuing the notice and saving learnings before the freeze meant the digest held for the
first time in four phases — the candidate instruction from FTC-P01-B1-F1 and FTC-P03-B1-F1 worked
when applied. The test file was not read line by line; the pass on test content rests on the
mapping, on execution, and on the code paths, which later analysis should not read as a uniform
test audit.
