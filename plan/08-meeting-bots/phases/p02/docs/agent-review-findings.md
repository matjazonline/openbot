# MB-P02 independent findings

## MB-P02-B1-F01

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 architecture · [MB-P02-B1-AR1](agent-review-notes.md#mb-p02-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P02-B1-D1 r1](logs/MB-P02-B1-D1-r1.md) lines 9, 32, 46.

**High · actionable privacy conflict.** The proposed independent inspection base URL allows the entire verified recording to go to a second service. HTTPS, pinning and policy approval still allow a different recipient. README lines 185–188, 03C lines 187–188 and 05 lines 85–88 restrict audio egress to the configured STT endpoint. 02C still requires duration enforcement. Bind file inspection to that same approved STT destination and supported profile, fail closed for file mode without that capability, and map a mismatched inspection destination to zero audio egress plus successful duration enforcement at the supported destination.

Instruction lesson — check proposed third-party data flows against the original privacy invariant.

- 2026-12-27 open against r1.
- 2026-12-27 fixed at architecture level in [D1 r2](logs/MB-P02-B1-D1-r2.md), rechecked in [MB-P02-B1-AR2](agent-review-notes.md#mb-p02-b1-ar2). Lines 6 and 16 require a single approved STT client and pinned destination through 03C, positive capability proof, and zero audio on mismatch or policy denial.

## MB-P02-B1-F02

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 architecture · [MB-P02-B1-AR1](agent-review-notes.md#mb-p02-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P02-B1-D1 r1](logs/MB-P02-B1-D1-r1.md) lines 10, 13, 42.

**High · actionable reservation and recovery gap.** Refusal is described for still-unarmed work and lost replies retain quota. There is no exact settlement contract for a definitive provider rejection or a final local check that prevents transmission after arming. P01 src/adapters/persistence/meetings/transitions.rs:89–103,136–174,328–369 claims Scheduled, arms Dispatching with a poll and treats expiry as unknown. Missing handles retry in jobs.rs:174–184,408–410. Using that path for known non-creation can strand capacity and leave cleanup waiting for a handle that cannot arrive. 02A lines 57–64 requires release once on definitive refusal. Pin the evidence and execution authority for settlement through cancellation or disable races. Prove no orphan obligation, release exactly once and no second send on definitive rejection or proven unsent work. Contrast with ambiguous transmission retaining reconciliation and quota.

Instruction lesson — trace all outcomes after the durable boundary through the inherited state machine.

- 2026-12-27 open against r1.
- 2026-12-27 fixed at architecture level in [D1 r2](logs/MB-P02-B1-D1-r2.md), rechecked in [MB-P02-B1-AR2](agent-review-notes.md#mb-p02-b1-ar2). Lines 7–8 and 17 identify exact pre-transport and authenticated rejection evidence, atomically settle the original live execution and obligations, and preserve unknown outcomes under conflicts or stale proof. Tests distinguish disable and cancel races from ambiguous transmission.

## MB-P02-B1-F03

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 architecture · [MB-P02-B1-AR1](agent-review-notes.md#mb-p02-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P02-B1-D1 r1](logs/MB-P02-B1-D1-r1.md) lines 21–23, 44.

**Medium · actionable schedule identity gap.** A completed 24-hour scan may omit a selected occurrence moved to tomorrow beyond the window. Its previous scheduled start still lies inside that scan. The proposal leaves “final absence decisions” unresolved and makes terminal cancellation irreversible. Neither provider's bounded view proves cancellation from this omission. 02B lines 110–125 requires the moved occurrence to update the original session. Specify the distinction between absent and explicitly cancelled, and prove a complete scan with an out-of-window move and subsequent re-entry preserves identity and consent, fences the old dispatch and authorizes only the revised instant. Retain the interrupted-page and explicit cancellation tests.

Instruction lesson — include the edge of the observation window in reconciliation proofs.

- 2026-12-27 open against r1.
- 2026-12-27 fixed at architecture level in [D1 r2](logs/MB-P02-B1-D1-r2.md), rechecked in [MB-P02-B1-AR2](agent-review-notes.md#mb-p02-b1-ar2). Lines 9 and 18 retain and park an omitted occurrence, fence old work and revalidate the same session on re-entry. Both provider fixtures distinguish omission from authenticated cancellation.

## MB-P02-B1-F04

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 architecture · [MB-P02-B1-AR1](agent-review-notes.md#mb-p02-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P02-B1-D1 r1](logs/MB-P02-B1-D1-r1.md) lines 11–12, 41, 56.

**High · actionable secret custody gap.** Encrypting the confirmation alone leaves the original command body unaccounted for. src/adapters/http/routes/ui.rs:1095–1129,1255–1303 can redisplay text on error and pass it into canonical ingress with reply delivery. rooms_api.rs:297–308 accepts the raw post. External src/application/transport/inbox.rs:228–242 retains exact inbound payloads. A command containing a passcode can escape through ordinary history, redisplay or downstream delivery even when the confirmation card is clean. Define where recognized commands diverge from ordinary posting, including errors and retries, how mandatory existing exact ingress custody is preserved and bounded, and how pending encrypted references participate in rotation and expiry. 02A lines 45–50 and src/AGENTS.md:249–272 require custody. Verify a canary URL through the actual Mailbox, Room and linked paths including replay and rejection, checking new message, delivery, response, audit, log and job surfaces and rotation of a pending confirmation.

Instruction lesson — follow sensitive input before the service boundary and across credential lifecycle.

- 2026-12-27 open against r1.
- 2026-12-27 fixed at architecture level in [D1 r2](logs/MB-P02-B1-D1-r2.md), rechecked in [MB-P02-B1-AR2](agent-review-notes.md#mb-p02-b1-ar2). Lines 10–11 and 19 isolate browser and linked commands before ordinary delivery, preserve the existing bounded exact inbound envelope, and cover pending ciphertext rotation, expiry, retry and refusal with canary assertions.

## MB-P02-B1-F05

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 architecture · [MB-P02-B1-AR1](agent-review-notes.md#mb-p02-b1-ar1) · [Task](TASK.md) · [Review](REVIEW.md) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · [MB-P02-B1-D1 r1](logs/MB-P02-B1-D1-r1.md) lines 8–13, 41.

**High · actionable mutation authority gap.** The proposed remote leave and cancel path requires current actor and target access but omits requester equality. A current Desk or Room peer with posting rights passes those checks. 04A lines 53–59 reserves these operations to the current requester with permitted scope and applicable state. Specify this restriction at the public service and locked mutation boundary and distinguish authorized system shutdown or disable. Prove a peer and non-requesting administrator cannot cancel or force leave, including no state, reservation or provider change, while the requester and legitimate system cleanup still work.

Instruction lesson — apply later UI authority requirements at the earlier API ownership decision.

- 2026-12-27 open against r1.
- 2026-12-27 fixed at architecture level in [D1 r2](logs/MB-P02-B1-D1-r2.md), rechecked in [MB-P02-B1-AR2](agent-review-notes.md#mb-p02-b1-ar2). Lines 12 and 20 require requester equality at both service and locked mutation, including replays. The mapped peer and admin denials distinguish a separate authorized system drain.

## MB-P02-B1-F06

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable cleanup failure.** A healthy cancellation stops after 128 keys. src/adapters/persistence/meetings/recording.rs:497–505,532–561,666–687,717–732 selects eight distinct keys per claim, increments attempts on every page, and marks pending work failed after 16 claims. The worker in src/application/meetings/in_person.rs:411–425 successfully deleting every selected key still exhausts this budget. 02C allows 4096 chunks. The [SQL replay](logs/MB-P02-B1-R1-review.sql) with 129 distinct settled keys and successful simulated deletes returned [failed, 16 attempts, 1 remaining](logs/MB-P02-B1-R1-review.txt). Separate forward progress from failed attempts and prove actual cancel plus repeated worker claims drain more than 128 keys, with no chunks left, even across intermittent errors.

Instruction lesson — Count full legal input size against each page and retry budget.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. recording.rs:680–720,923–942 now resets failure count on page progress. phase_two_tests.rs:1132–1191 drives 129 uploads, two transient delete errors, more than 16 claims, zero keys, unpurged attempts or chunks, and completed cleanup.

## MB-P02-B1-F07

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable writer custody and recovery failure.** src/application/meetings/in_person.rs:217–243 drops the verify future on timeout or a lost fence. A refusal at line 218 before entering storage leaves a reserved attempt with no acknowledgement. A lost write acknowledgement does too. src/adapters/persistence/meetings/recording.rs:267–325 points the same sequence at a fresh attempt, but only the acknowledged attempt is settled at 329–341. The old attempt remains reserved. Lines 501–505 exclude the entire shared key from cleanup when any attempt is unsettled. Lines 629–640 discard an expired chunk pointer without a recovery operation for the writer. Thus a repair can seal, yet a later cancel cannot even try deleting that key. Distinguish proven unsent attempts from unresolved remote writes. Give ambiguous writers a durable, fenced reconciliation and redrive path, preserving a winning reference and preventing late resurrection. Exercise both a pre-store fence and a lost acknowledgement with identical retry, then cancellation and a blocked late completion. Verify the actual key inventory, ledger and cleanup state. Expiry alone cannot prove quiescence. 02C steps 2–3 and D1 r1 lines 29–31 apply.

Instruction lesson — Trace each admitted attempt through recovery, including a branch that never entered the remote operation.

- 2026-12-27 open against R1.
- 2026-12-27 [AR3 design disposition](#mb-p02-b1-f07-follow-up-after-r1). Implementation remains open.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved for D1 r3 implementation. recording.rs:321–425,589–659,731–764,830–842 and application/meetings/in_person.rs:249–296,469–498 require installation on the live attempt before media send, retain ambiguous intent and protect verified keys during repair. phase_two_tests.rs:1195–1352 covers refusal, rotation, lost acknowledgement, identical retry, blocked writer cancellation and purge. storage/gcs.rs:270–423,652–702 scopes create-only resumable operations and tests URI rejection and terminal HTTP handling. Adapter initiation and media request assertion gap tracked under F17.

## MB-P02-B1-F08

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable capture seal and receipt gap.** src/adapters/persistence/meetings/recording.rs:140–164,206–231 records sealed_at, duration, mutable counters and status. It freezes no ordered references or digest commitment and a retry returns the then-current status. The init transition guard at lines 25770–25788 checks the chunks once. The [review probe](logs/MB-P02-B1-R1-review.sql) [successfully altered the chunk digest of a sealed transcribing session](logs/MB-P02-B1-R1-review.txt). 02C step 3 and exit, D1 r1 lines 30 and 55 require an immutable ordered verified handoff and original receipt. Enforce immutable capture facts and exact attempt references while in use, distinguish capture from later publication, and preserve a stable finish result. Prove refusal of post-seal replacement, deletion, reordering and edited proof or counters before authorized cleanup, plus repeat finish after inspection and later state advance.

Instruction lesson — Check the consumer's persisted input after the transition, beyond the initial transition guard.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. recording.rs:170–215,490–539, migration lines 25563–25645,25865–25890 and phase_two_tests.rs:598–665 bind ordered content and preserve the original finish receipt after advancement. Seven sealed-state mutations refused in [SQL probes](logs/MB-P02-B1-R2-sql-probes.txt).

## MB-P02-B1-F09

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable disable and cleanup race.** src/adapters/persistence/meetings/admission.rs:824–837 only updates settings and disables rules. The only active drain at dispatch.rs:57–95,255–259 selects one session based on the current disable flags. Disable followed by immediate re-enable before the next worker iteration leaves an old manual schedule eligible, an in-call bot live and recording uploads authorized again. No durable drain or revocation survives the second settings write. 02A step 4, D1 r2 lines 12 and 20 require an authorized committed disable to close existing capture. Persist the fence and drain obligation across reactivation. Replay both PUTs before worker progress for queued, armed, in-call and recording sessions. Assert no stale create or upload and appropriate cleanup, preserving quota until exit. The test at phase_two_tests.rs:849–871 calls leave first and cannot distinguish this bug.

Instruction lesson — Exercise the disabled transition independently and across a second valid settings write.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). High, still open. Epoch checks now gate arm, ordinary drain and uploads. But receipts.rs:259–284 and jobs.rs:430–459 both settle observations via transitions.rs:431–511 where closing at 274–276 ignores the source epoch. Disable then re-enable with an old in-call session. If a valid Ready with confirmed capture end and policy allow beats dispatch.rs:57–95 drain, the stale session becomes transcribing with pending retrieve_transcript. [Independent SQL replay](logs/MB-P02-B1-R2-review.sql) and [output](logs/MB-P02-B1-R2-review.txt) show epoch 1 against 2 and candidates falling from 1 to 0. phase_two_tests.rs:1452–1511 drains first. Fence stale epochs at observation settlement, keep handle and cleanup obligations and release quota on confirmed exit. Replay signed callback and poll before drain with a healthy control and no stale retrieval.
- 2026-12-27 [MB-P02-B1-R3](agent-review-notes.md#mb-p02-b1-r3) · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab · [Replay](logs/MB-P02-B1-R3-targeted-exact.txt). Resolved. receipts.rs:217–292 and jobs.rs:223–246,444–485 lock the active settings epoch before session settlement. transitions.rs:276–281,440–487 cancels stale active sessions before transcript scheduling while retaining handle custody and confirmed exit. phase_two_tests.rs:2041–2127 drives signed ingress and provider polls before drain against both epochs, verifies exact request, handle, quota release, purge and retrieval. [Independent lock replay](logs/MB-P02-B1-R3-review.txt) confirms serialization in both orders.

## MB-P02-B1-F10

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable provider custody failure.** The settings path in src/adapters/persistence/meetings/admission.rs:807–823 blocks a provider kind change with live references. credentials.rs:193–238 permits any same-kind replacement key and webhook secret while retaining the existing account UUID. The init guard at 25877–25893 detects only a changed UUID or kind. A second account at the same provider now supplies credentials for the first account's pending lookup, callback and cleanup. The original secrets are gone. Preserve prior scoped custody or require evidence that a rotation keeps the account identity, failing closed when obligations would lose their owner. Exercise the real settings endpoint with a live handle and uncertain request, distinct same-kind accounts, legitimate rotation and callback plus cleanup under the correct identity. 01B scoped handle, 02A entry and D1 r1 lines 9,13,53 apply.

Instruction lesson — A credential slot ID alone cannot prove that new external credentials still identify its account.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. credentials.rs:206–310 checks matching external key material under custody or requires no undeleted bound references for actual replacement. phase_two_tests.rs:1432–1534 verifies refusal leaves revision unchanged and original callback and cleanup token usable.

## MB-P02-B1-F11

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable revoked consent replay.** src/adapters/persistence/meetings/calendar.rs:228–263 treats a configuration matching expected_revision + 1 as an idempotent retry even when the row is disabled. Lines 339–357 increment revision on revoke while preserving the previous configuration. A same-configuration edit prepared at r1 and delivered after a revoke to r2 matches that retry branch, rewrites consent_confirmed_at and calls the grant path. Lines 461–481 and integrations/grants.rs:468–498 can re-enable the revoked grant and rule. Distinguish a matching in-progress confirmation from a later revocation, disable or failed operation. A stale input must not renew consent or reactivate scans. Reproduce reordered owner requests through configuration and revocation, assert no new consent or grant and no subsequent provider request, and preserve legitimate lost-response replay. 02B steps 1,3,4 apply.

Instruction lesson — A higher revision with identical payload does not identify which operation produced it.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. calendar.rs:228–264,343–354 and admission.rs:848–851 invalidate the stored configuration revision on revoke or disable. calendar_tests.rs:584–605,737–772 cover valid replay, stale conflict and explicit renewal.

## MB-P02-B1-F12

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable calendar selection loss.** src/adapters/persistence/meetings/calendar.rs:264–278,485–495 parks every scheduled occurrence on an edit. On the next full scan upsert_schedule at 852–881 terminally cancels a still-qualified occurrence solely because its revision differs. Later scans return early for terminal rows and the primary key remains occupied. Adding event B to a selected-only rule that already selected A therefore silently loses A. Preserve the still-selected occurrence under the current confirmed revision, scope and permission checks while fencing stale leases. Keep actual cancellation distinct. Test both providers through a selection addition and an exclusion, then prove one dispatch of each authorized occurrence only. 02B selection, stable identity and stale-work rules apply.

Instruction lesson — Check a retained selection as well as added and removed entries on edits.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. calendar.rs:896–945 preserves a still-selected scoped occurrence at the new revision while fencing the previous lease and parking removed selections. calendar_tests.rs:715–800 exercises retained and excluded selections and a competing reschedule for both providers.

## MB-P02-B1-F13

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable calendar egress policy omission.** src/application/meetings/calendar_sync.rs:374–438 asks only for MeetingEffect::Calendar. src/adapters/persistence/meetings/calendar.rs:621–680,701–740,918–923 creates or rearms durable dispatch work without checking MeetingEffect::Dispatch. A company permitting calendar reads while denying dispatch, or returning a lookup error for dispatch, acquires a live dispatch intent. A later allowed worker can spend it. README D4 requires policy at enqueue and before the effect. Apply both checks to the respective effects including prejoin changes, while allowing authenticated cancellations and cleanup. Verify denied and failed dispatch policy during successful calendar scans through composition, asserting no new or rearmed bot intent, then separately exercise a final denial.

Instruction lesson — Exercise differing policy results for adjacent effects.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. calendar.rs:667–688,770–791 checks policy at discovery and prejoin while retaining cancellation. calendar_tests.rs:684–714 denies and fails policy with neither work creation nor rearm.

## MB-P02-B1-F14

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable thread classification gap.** src/adapters/persistence/meetings/admission.rs:153–171 derives a minimum from thread conversation content during proposal. Lines 173–230 check only the supplied level against actor clearance and the existence of the exact thread. Direct manual and recording starts at 553–584 bypass the derived level. Confirmation at 596–652 and dispatch.rs:112,327 reuse the stored level even if the target has become more restricted. This allows a permitted channel member to target a now-restricted thread using a public level, contrary to README D2 and D1 r1 line 8. Enforce current thread visibility and content restrictions throughout, rejecting stale confirmation rather than silently changing the consented level. Test a valid channel peer lacking thread clearance, an understated direct level and a classification increase before confirmation or dispatch. Assert no new session, send or publication below the restriction.

Instruction lesson — Use the same authority invariants on the direct API, pending confirmation and delayed worker.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. admission.rs:178–192,239–252 rechecks the thread maximum under lock. http/routes/ui_direct_tests.rs meeting_manual_dispatch_mailbox_and_room_command_canary_avoids_canonical_posts checks stale and understated targets, revoked user and failed task without provider work.

## MB-P02-B1-F15

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**Medium · actionable declared upload bound.** src/adapters/http/routes/meetings.rs:198–232 applies to_bytes to the stream after authorization without checking the declared Content-Length. A declared oversize request can enter body collection and wait up to 30 seconds. 02C step 1 and D1 r1 line 45 require rejection of oversized declarations as well as streamed excess. Check the header before polling and retain the independent stream bound. Verify an authorized oversized declaration with a panic-on-poll body plus exact-limit and excess chunked streams.

Instruction lesson — Use separate probes for declared and observed size.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. http/routes/meetings.rs:211–226 and phase_two_tests.rs:380–457 exercise authorized oversized Content-Length with a panic-on-poll body, streamed cap plus one and exact cap.

## MB-P02-B1-F16

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable worker recovery and fairness gap.** src/application/meetings/mod.rs:27–48 has no step deadline. Calendar sync at calendar_sync.rs:374–385 times only scan, leaving finish_scan outside the timeout and loss monitor. src/adapters/persistence/meetings/calendar.rs:636–680 holds settings, rule and authority locks through per-event work. Expired claims increment attempts without a cap at 550–564 and eligibility is limited only on explicit settlement at 749–759. Similar abandoned inspection claims at recording.rs:666–687 can enter storage and send again after the retry window because attempts and finish time are checked only after work at 858–869. A blocked or repeatedly expired execution can starve another tenant or exceed the bounded effect budget. Apply deadlines and retry exhaustion to claim recovery and settlement, before external entry. Preserve cleanup and release unarmed local slots when exhausting. Verify expired claims, lock contention, poison work followed by a healthy tenant, and no inspection request past budget. README D1, D3 and D1 r1 lines 22,33,42 apply.

Instruction lesson — Measure deadline coverage over the whole claimed operation, including failure to reach settlement.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). High, still open. Deadlines, inspection admission and scan retirement improved. calendar.rs:558–568,797–815 disable the rule after expired or failed final scan without retiring eligible scheduled occurrences. transitions.rs:89–109 keeps leasing their dispatch jobs. calendar.rs:985–1005,112–115 hides disabled rules. application/meetings/calendar_sync.rs:463–468 fails before comparing expiry and application/meetings/dispatch.rs:481–492 propagates the error without disposition. [Independent SQL replay](logs/MB-P02-B1-R2-review.sql) and [output](logs/MB-P02-B1-R2-review.txt) show the same disabled-rule job claimed twice after simulated expiry. calendar_tests.rs:652–704 has no existing schedule for the poison rule. Fence or retire dependent work on both exhaustion paths and handle stale prejoin claims. Replay due work, advance clock, prove no repeated lease and healthy tenant progress, then explicitly reconfirm.
- 2026-12-27 [MB-P02-B1-R3](agent-review-notes.md#mb-p02-b1-r3) · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab · [Replay](logs/MB-P02-B1-R3-targeted-exact.txt). Resolved. calendar.rs:494–510,556–596,736–742,819–841 parks dependent occurrences and drops stale dispatch leases on both expiry and final failure. transitions.rs:97–101 gates claims during delayed retirement and application/meetings/calendar_sync.rs:463–469 maps hidden stale prejoin to expiry. calendar_tests.rs:805–985 verifies blocked retirement, healthy tenant, both exhaustion paths, stale lease, two due attempts, same session after renewed confirmation and provider creation. [Independent claim replay](logs/MB-P02-B1-R3-review.txt) admitted the manual control and made zero claims on the exhausted calendar work.

## MB-P02-B1-F17

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable 02C verification gap.** The [exact replay](logs/MB-P02-B1-R1-targeted-exact.txt) includes only two new recording tests. src/adapters/persistence/meetings/phase_two_tests.rs:311–400 exercises one non-requester, a buffered oversize upload and sequential same-byte replay plus finish. Lines 403–517 exercise successful file proof. Lines 39–89 supply readiness independently of actual STT configuration. Missing required 02C and F01 distinctions include missing consent, disabled and unconfigured starts, mixed manual/recording last slot, count and byte and duration boundaries, gap and invalid container, post-finish upload, competing equal and unequal sequence writes, lost acknowledgement, finish versus cancel, usable partial mic, empty and incomplete files, and inspection mismatches or policy failure with zero inappropriate egress. Add focused production-path tests for these cases, observe object counts, reservation and job dispositions, and retain P03C's later send check separately. The [manifest](logs/MB-P02-B1-R1.evidence.json) acknowledges only part of this gap.

Instruction lesson — Named test families do not replace a criterion-by-criterion check.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). High, still open. Mixed quota, write races, finish versus cancellation and sweeps have coverage. phase_two_tests.rs:1714–1730,1798–1829 always supplies 60,001 ms against a 60-second limit for both digest and duration mismatches, so removing digest verification would still pass. Use a valid-duration bad digest with 59,999/60,000/60,001 controls. Lines 60–85,1573–1585 tie STT readiness to storage, so isolate absent STT with available storage. 02C lines 192–195,201–209 still need cumulative byte and count cap minus one, cap and cap plus one, mic after server deadline, unsupported or misadvertised capability with zero audio. D1 r3 item 4 also calls for guarded adapter request method and path. storage/gcs.rs:652–702 exercises parsing and terminal HTTP helpers separately. Assert create-only initiation and exact scoped media send at the HTTP boundary.
- 2026-12-27 [MB-P02-B1-R3](agent-review-notes.md#mb-p02-b1-r3) · 03371f90e0e1bed241fa489c3086c0e6f7f818ecc982fb3c253e8787cd52d4ab · [Replay](logs/MB-P02-B1-R3-targeted-exact.txt). Resolved. phase_two_tests.rs:1733–1876 isolates bad digest at 59,999 ms, accepts matching digest there and at 60,000, and rejects 60,001 with purge. Lines 2130–2219 keep storage available while withholding STT and check missing, unsupported and wrong-version duration probes with no audio. Lines 2242–2404 exercise full cumulative bytes, seeded verified prefix plus final count requests and an unpolled replay body after server deadline. storage/gcs.rs:680–779 asserts the private create-only POST, exact PUT location and media, no authorization header on the PUT, scope denial and wrong-origin refusal through a test-only loopback transport.

## MB-P02-B1-F18

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable 02B verification gap.** src/adapters/persistence/meetings/calendar_tests.rs:253–447 exercises a single sequential scan and dispatch driver per provider. The full omission and later revised observation are useful. It never revokes between poll and claim, races rescheduling against two dispatchers, completes a successful multi-page cycle, or demonstrates a stale grant, wrong host/account/calendar, denied policy or refresh at native execution. The Graph cursor and DST decoder tests cannot establish those outcomes. The Outlook manifest diff adds path policies and a bundle but no registered meeting operation input contracts. Complete the operation and scope contract in the manifest or document and verify its equivalent guarded native validation. Add focused tests for the original 02B exit and 05 matrix, including private and declined events, real revocation and renewal, exact joined IDs and competing claims plus negative authority cases. Inspect current grant and request counts. The [manifest](logs/MB-P02-B1-R1.evidence.json) lacks these dispositions.

Instruction lesson — Verify both providers through the shared gateway across changed authorization, beyond parser tests.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. Outlook has dedicated manifest operations. calendar_tests.rs:494–800 covers both providers through registry, grant refresh and denials, policy, cancellation, private and declined filtering, pagination, edit, revoke and renewal, competing stale reschedule and one joined identity. R1 interrupted scan and DST coverage retained.

## MB-P02-B1-F19

2026-12-27 · implement-astra-reviewed-2-3 · p02 B1 implementation · [MB-P02-B1-R1](agent-review-notes.md#mb-p02-b1-r1) · [Task and checks](TASK.md) · [Review](REVIEW.md) · [Evidence](logs/MB-P02-B1-R1.evidence.json) · B /root/reviewer (gpt-6.3-astra/high requested, runtime detail unavailable here) · /home/mh/dev/openbot · e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538.

**High · actionable 02A and shared contract verification gap.** The [replay](logs/MB-P02-B1-R1-targeted-exact.txt) confirms a same-source competition, peer/admin denial and definitive rejection. src/adapters/persistence/meetings/phase_two_tests.rs:518–602 proposes directly to private scope, rotates first and races two API consumers. The Mailbox and Room test stops at sanitized proposals and the signed Slack test at a frozen reply. They do not consume the actual linked or browser confirmation through the protected form. Demonstrate bare paste, wrong actor or target, revoked permission, wrong origin, changed-key conflict, stale settings, non-admin and wrong company refusal, and actual protected browser and linked proposal-to-consent replay with no duplicate bot. Exercise confirmation rotation against consume, plus Teams and WhatsApp changed branches with redaction on rejection. Include legitimate provider success then leave and confirmed quota release through the public and worker composition. The [evidence](logs/MB-P02-B1-R1.evidence.json) leaves shared variants and F05 incomplete. 02A entry and exit, r1 lines 41–42 and r2 lines 19–20 apply.

Instruction lesson — Carry the exact proposal through its actual confirmation path across the changed transports.

- 2026-12-27 open against R1.
- 2026-12-27 [MB-P02-B1-R2](agent-review-notes.md#mb-p02-b1-r2) · 26e85eeeefd7ae93c6c60acf1ee0d4594878168152cd8f3825934a86a6d9d6ae · [Replay](logs/MB-P02-B1-R2-targeted-exact.txt). Resolved. Mailbox and Room browser proposal and POST replay cover origin, revoked membership, wrong principal or target and plain paste in http/routes/ui_direct_tests.rs. persistence/transport/cross_transport_tests.rs checks signed Slack proposal and Teams and WhatsApp refusals. phase_two_tests.rs:669–778,1369 onward,1930 onward exercises rotation against confirmation, administrative refusal, disable and requester leave through quota release on confirmed exit.

### MB-P02-B1-F07 follow-up after R1

- 2026-12-27 · [MB-P02-B1-AR3](agent-review-notes.md#mb-p02-b1-ar3) accepted [D1 r3](logs/MB-P02-B1-D1-r3.md) at the architecture level for [F07](#mb-p02-b1-f07). The decision separates metadata-only initialization, exact durable capability installation and media transfer. Remote terminal evidence, protected winning keys and retained uncertain attempts address the recovery failure in the proposed design. [Protocol evidence](logs/MB-P02-B1-AR3-evidence.md). **F07 remains open at implementation level** against R1 e53f7180b86949cf48cc27cdce2a7059f8f8a5457c1174952c2abcdccaf9d538 until the production storage and worker regressions pass.
