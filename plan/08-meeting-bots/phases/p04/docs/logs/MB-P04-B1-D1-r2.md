### MB-P04-B1-D1 r2 • AR1 corrections F01–F06

2026-12-27. Coordination r5 and MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. This
addendum refines r1. The source remains at accepted MB-P03-B1-R3
`9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d`.

#### F01 • Calendar and manual replay after a deletion

Under the existing company settings admission lock, assign each admitted calendar occurrence a
server-only, domain-separated keyed digest of the company, requester, stable connected provider
identity, canonical calendar scope and P02 normalized occurrence key. The stable provider
identity comes from the integration owner's authenticated external identity. It survives refresh,
rule replacement and authorization revisions for the same provider account. Normalize path
aliases for the same calendar scope. Use the event identity for a standalone event, or series
identity and original start for a recurring occurrence, independent of the currently observed start
or instance ID. Keep the company digest key protected by the existing credential envelope, with
key material surviving rewrapping and calendar connection changes. Store the digest at initial
admission, so deletion does not need a fresh provider lookup or a live grant.

In the same settings/session-locked fence transaction, persist the exact digest as a suppression
receipt, mark the existing occurrence ineligible and invalidate its schedule proof. Retain the
receipt across rule removal and reconstructing the same rule, and scrub the local occurrence and
session scheduling metadata at erasure. Bounded scan commit, targeted cancellation/replanning,
calendar prejoin preparation and final dispatch arming check that same receipt under the existing
settings/session/lease guards. A stale scan must recheck the fence and eligible revision before
mutating either row. Only a successful scoped session write can advance its occurrence
eligibility. Only the exact prior armed request can reconcile after the fence. Manual admission
keeps the existing scoped operation-key and request-digest receipt. A fenced/deleted receipt
answers the common hidden result before mismatch or status disclosure and never creates another
session, including a retry with altered input under that same key.

Replay a held selected scan and prejoin across erasure using the native calendar worker. Complete
a new scan after erasure, then repeat it with a moved occurrence carrying its original identity
and a reconfigured rule for the same account. Assert no replacement session, eligible row,
cleartext scheduling metadata or dispatch request, and let an adjacent occurrence schedule and
dispatch. Replay the original scoped manual join and recording keys after erasure, and exercise an
independent valid key and unrelated caller in the same fixture.

#### F02 • Durable provenance at the real memory service

Use a memory-service-owned, immutable attribution relation from each materialized observation and
accepted generation input to the exact tenant-scoped protected source identity. The relation
carries an opaque identity, not source text. `sources.record` and generation acceptance bind a
trusted meeting source reference under the service tenant authority. At observation save and
correction, union direct protected references and the transitive attribution already attached to
each referenced exact parent revision under the existing write locks. Tag every generation output
with all protected sources supplied to that generation, including mixed-source requests whose
model cites only a sibling source. Corrections can add attribution and cannot remove it.
Parent removal, link replacement, source retention and expired payloads cannot remove a surviving
descendant's attribution. Replaying a save/correction or restoring a generation cannot substitute
a different attribution. Assign these facts synchronously in the transaction that creates an
input or materialized copy. Retain exact attribution witnesses until the corresponding copy is
removed, without relying on replaceable `observation_links` for later traversal.

Serialize attribution installation and the first exact-source tombstone against the same
tenant-owned write guard. Reads of saved or indexed content and late generation/index settlement
respect the tombstone. Stop pending generations, finish in-flight accounting using their existing
cancellation owner, scrub or remove source input, generated material and the transitively
attributed observations and parts in bounded pages, and acknowledge only when the exact tenant
and source inventory is empty of controlled payload. Concurrent correction, re-index, generation
and retry cannot materialize an attributed copy afterward. Production host meeting capture and
memory save remain disabled for protected lineage. Use only the scoped control-plane request and
exact terminal acknowledgement from r1.

Seed actual service writes and indexing for a source, its corrected parent, an earlier child and
grandchild, and a mixed-source generation. Delete the parent through the real service before
erasing the source. Hold late generation or indexing settlement across the tombstone, and lose and
replay an acknowledgement from the same real service. Search/fetch and persisted content/parts
must show that every attributed copy and input is gone, including surviving second-generation
descendants of the removed parent. An unrelated source's raw bytes and its indexed, recallable
observations remain. Wrong tenant/source, an unsettled generation and a mismatched reply cannot
produce the host's erased acknowledgement.

#### F03 • Controlled payload and acceptance proof

Before purging operation arguments, freeze a restricted non-content reconciliation subject keyed
by company, run, execution, invocation, original argument and operation digests, exact dispatch
marker and remote entry or delivery ID. Its evidence tuple includes the frozen verifier
registration and version, provider and resource binding identity, stable operation key and known
opaque receipt/message ID, observation timing/revision and coverage digest. Bind the actual
outbound request fingerprint at the producer before network entry. For the CRM case it commits to
method, normalized destination and canonical transmitted body. For reviewed mail it commits to
the exact message ID, normalized envelope/recipient digest and rendered message digest used by the
delivery driver. Preserve fingerprints and scoped opaque identifiers, excluding raw path
arguments, recipient addresses, subjects and body from the post-erasure payload. Preserve the
ordinary provider receipt, ownership and current effect-management checks that do not grant run
content access. A receipt that carries customer content retains only the constrained safe evidence
projection under the erase transition.

The action reconciliation snapshot and settlement owners use this typed evidence-only subject
when meeting custody is fenced. Restoration of FrozenAction and resend/continuation are confined
to the existing live-authority path. A registered verifier supporting the erased subject
authenticates independent provider acceptance and matches the original frozen fingerprints and
IDs. It submits a content-free acceptance witness. If the verifier needs erased arguments or the
evidence lacks the exact fingerprint, retain an unresolved effect fact without fabricating a
receipt or rehydrating payload. Erasure of controlled copies can finish with the historical fact
that an external effect is uncertain. New externally initiated requests and continuation stay
blocked, irrespective of how that uncertainty is settled. A normal verifier started before
erasure may have copied arguments. Under the run/dispatch lock its old snapshot cannot commit
copied output across the custody revision. It may settle only a currently matching safe witness
through the erased-subject path. The post-erasure path records acceptance once without recovered
result data, action reopening or an extra provider call.

Extend the r1 inventory to `workflow_wait_events.payload` and associated correlation selectors,
`workflow_channel_call_results.result`, and the ordinary event, child result, call/hand-off,
decision, checkpoint, mail-part, inspection and restoration paths that consume them. Use exact
lineage, existing cancellation owners and guarded one-way payload retirement. A disclosed
channel-call result and consumed event retain their link and minimum dedupe witness with a
scrubbed payload, and replay checks the erasure witness before returning any result. Preserve
ordinary unrelated waits and call results. Track distinct canary content in each persisted
projection, including immutable operation/result/delivery rows, and assert absence after erasure
at SQL and native restore/inspection/delivery boundaries. Race pending verifier and late child/event
results against scrub. For separately accepted-before-ack CRM and mail, use the actual native
evidence commands and registered fingerprint verifiers against the retained test provider
acceptances after deletion. Assert one historical acceptance each, no retained body, no second
call and no runnable continuation. Include a verifier requiring the erased operation, a
nonmatching proof and a separate unaffected run/effect as controls.

#### F04 • Native recorder limits and browser restoration

Use the server deadline and byte/chunk caps to arm local monotonic timers and an ingest byte
counter. Crossing either cap promptly stops MediaRecorder and releases every track, even while a
previous PUT or permission callback is still pending. Recheck elapsed time and capture identity
when the browser resumes or delivers a slice late. An upload stalled at the cap cannot extend
device capture. Accept the final data event only from that stopped recorder and within remaining
byte and sequence capacity. If a browser blob would cross a cap, discard the overflowing slice
rather than invent a complete container. Bound final-drain time. Complete only a contiguous server
acknowledged capture. A lost tail, failed transfer or delayed final event uses the existing
verified-prefix partial/sweep owner or cancellation when there is no usable verified prefix.
The server keeps its independent hard limits. Stop, cancel, failed start, revoked permission,
navigation and stale asynchronous grants stop/release the tracks and lock, and invalidate late
browser responses before they can start a different capture or submit Finish. A file-only action
validates the file and uses the upload/inspection path with no microphone permission request.

Read the currently rendered visibility, exact target and consent directly at submission. Use
`autocomplete="off"` on the visibility control. On pageshow or fragment replacement, restore
the option list and its own UI from the live control, default safely if the old target is now
invalid, and clear consent for a new or restored attempt. Use the native form's explicit submitted
destination rather than cached data attributes. Keep a stable operation ID only for a retry of the
same accepted command and guard duplicate submits while busy. A change of intent requires fresh
confirmation. Exercise both automatic limits on mounted pages in both themes with counted live
tracks, a delayed/stalled PUT and late final blob, unsupported MIME, file-without-microphone,
permission resolving after navigation, duplicate submits and a renamed or revoked target. Assert
exact request bodies, order, reuse or rotation of the operation ID, visible stop/partial/progress
and release counts. Exercise a real event between render and subscriber installation and two
reads completing in opposite request order on the same panel. The page reconciles current
authorized state and keeps the final choice and stream owner.

#### F05 • Protected mutation and viewer matrix

For DELETE and operation status/replay, assert current authorized requester and shared Owner/Root
Admin success under the deletion policy, with a shared administrator who has authority to erase
and cannot view the transcript or its object metadata. Private peer, owner/admin non-requester,
lost company membership and lost requester level deny before mutation or I/O. Parallel authorized
duplicates return exactly one operation and fence increment. A valid foreign meeting or
operation, an operation substituted across two meetings in the same company, and a lost-scope
retry are all hidden. Compare durable job/generation/audit and storage/provider counts before and
after each refusal. Apply the valid foreign-resource check to join target, recorder start and
status, capture chunks, Finish, Leave/Cancel, share target/thread, calendar account/rule and
selection destination, plus exact download and Ask links. A Desk owner cannot pass a valid Room
ID without current roster access. Calendar browse repeats browser-session and grant authority
after the held external response and selection writes recheck grant, current target scope and
revisions. Disabled recording, absent STT or unavailable erasure hides the Record action and
refuses native admission. Recorder and failed-audio routes are requester-only even for a
co-member or admin capable of unrelated shared erasure.

Exercise actual mounted viewer search over escaped hostile speaker and turn text, a result on a
later authorized page, an all-Unattributed transcript and the native Ask link to the current
authorized thread. Inspect DOM, response bytes, counters and history across private/shared and
roster/level denial. No unauthorized turn or label is merely hidden in markup. Revoke during a
held ordinary route and a direct download before headers, retain exact digest on allowed
downloads, and prove no disclosure from stale navigation/HTMX or live events.

#### F06 • Provider obligation identity and capacity

The generation fence is distinct from remote effect identity. Under the same session and quota
owner used at admission, when marking erasure, inspect exact provider account, stable request,
known handle, confirmed noncreation/exit fields and prior successful leave and purge receipts.
Persist logical provider obligation identity using those values, independent of local generation.
Adopt a matching durable prior success for all later retries and erasure. Keep unsettled calls
owned or recoverable across the fence rather than racing a fresh remote operation. An armed
unknown dispatch holds its slot until confirmed noncreation or the bound bot has definitively
left. A late authenticated handle can resolve identity and feed cleanup, without reopening
capture, transcript work or publication. For a request never armed or a provider-proven
noncreation, release the slot under the fence transaction. With a known bot, only provider
authoritative already-ended status, signed bound exit or a confirmed leave/cancel outcome releases
capture capacity. An HTTP leave acknowledgement alone is not departure proof. Do not equate media
purge with that proof. Preserve credentials and quota hold across timeout or ambiguity. Once
departure is confirmed, release the slot under the database lock while independent provider media
purge can remain pending or failed. A matching purged receipt settles that obligation with no
extra provider call. An uncertain purge retries/redrives only the unfinished exact scope and
remains pending until its established adapter proof. A bounded cleanup readiness failure
prevents remote and in-person activation and new capture at the production admission boundary.
A configured, supervised consumer can still service durable cleanup with capture disabled.

Use native DELETE and provider/erasure workers for scheduled unarmed and armed unknown remote
dispatch, waiting and in-call, transcribing, denied, failed, cancelled and completed with an
already-settled purge. Include a late handle, leave timeout, confirmed departure while purge is
pending, purge timeout and exact redrive. Compete a last-slot admission before and after each
proof, observe only one matching remote effect after a prior durable purge, and retain one final
audit after all obligations. Exercise local recording, inspecting, transcribing, failed,
cancelled and completed with audio retention both enabled and disabled. Preserve the writer
barrier through each cleanup path. Separately test disabled cleanup through both native
activation routes and direct browser/API/chat admission while prior obligations can still drain.

These are planned proofs for `ui_meetings_authorization_`, `meeting_deletion_cascade_`,
the registered mounted browser cases, the real memory-service focused contract and custody tests,
and the affected P02/P03 regressions identified in r1. Source and database shapes are held at the
accepted predecessor pending architecture recheck.
