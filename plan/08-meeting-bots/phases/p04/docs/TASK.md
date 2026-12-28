# MB-P04 • Desk and Room UI, private recorder and uploads, transcript sharing, downloads, deletion and retention

Implement plan/08-meeting-bots with architecture and implementation best practices, only run targeted tests. Workflow implement-astra-reviewed-2-3. Follow ../../../README.md D1–D5, phase 04 original cards and the phase 05 focused matrix. One sequential phase batch. No full suite.

- Records at /home/mh/dev/openbot/plan/08-meeting-bots/phases/p04/docs. Root /root gpt-6.3-astra high per session metadata, /root/author gpt-6.2-sol xhigh and /root/reviewer gpt-6.3-astra high explicitly selected, worker runtime metadata and host compaction threshold unavailable.
- Worktree /home/mh/dev/openbot main, phase start, review base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418. Preserve all earlier uncommitted work, identified in logs/start.txt. Accepted predecessor MB-P03-B1-R3 at 9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d, see plan/08-meeting-bots/phases/p03/docs/HANDOFF.md. Exact exclusions for every snapshot are plan/08-meeting-bots/COORDINATION.md plan/08-meeting-bots/phases/p01/docs plan/08-meeting-bots/phases/p02/docs plan/08-meeting-bots/phases/p03/docs plan/08-meeting-bots/phases/p04/docs plan/08-meeting-bots/phases/p05/docs.
- Authority /home/mh/dev/openbot/plan/08-meeting-bots/COORDINATION.md revision 5. MB-I01 r1, MB-C001 r1 and MB-C002 r1 acknowledged. Apply the p02 capture writer safeguards before any consumer or cleanup work. Pinned at logs/coordination-r5.md.
- Owned scope covers Desk and Room UI, private recorder and uploads, transcript sharing, downloads, deletion and retention. Cargo serialized on shared checkout. Disposable local PostgreSQL prefix mb08_p04_ and ephemeral loopback ports. No commits, deployment, external messages or production resets.
- Implementation, review, verification and acceptance pending. Next action is the author's contract inventory, decisions and verification mapping. Final phase gate includes affected named families, path gates, fresh migration and SQLx preparation on schema or query changes, offline compilation, formatting and whitespace.

## Author decisions, contract impact and verification
### MB-P04-B1-D1 r1 • 04A–B architecture decision

2026-12-27. Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. The starting source matches accepted MB-P03-B1-R3 at `9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d` on `e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418`. P04 owns the native Meetings surface and full erasure. P03 remains the owner of the verified manifest, canonical quiet publication, current protected lineage and accepted-effect verification. P02 remains the owner of source admission, calendar selections and exact sealed capture. Schema changes edit the respective init schema in place.

#### Current authority and the browser

- Use one application read port with scoped lists, individual reads, an exact committed artifact descriptor and a release recheck. Resolve the company from the authenticated Mailbox selection or explicit authenticated API scope. Apply current team membership and level for private requester access and the existing readable Desk/Room policy and applicable exact thread for shared access. Room roster still governs owners. Factor the held target-read predicate out of P03's `meeting_publication_reader` as needed, keeping its publication, binding and generation constraints for workflow and attachment consumers. List filters, aggregate counts and pagination operate after this scope filter. Private sessions appear only to their requester, including in the all-meetings Mailbox view. A private target binds neither a room nor a thread. A shared pending publication can show authorized meeting state. The Ask action requires the committed publication association and a current accessible thread. Deletion management is distinct from content viewing. It applies to the scoped requester under current authority or the company Owner/Root Admin for a shared meeting. Prefer authorized opaque status for a deletion operation. Private administration grants no title, identifier, transcript, state or object access.
- Follow `ui_attachments::download_attachment` through `load_viewable_inbox`, `readable_thread`, exact message and digest selection, and its final `get_thread_message_view`. Before any file I/O, require a visible session and the exact verified object from its current manifest. Read bounded private bytes and verify content type, size and digest through the established storage verifier. Use the same typed canonical JSON for the viewer. Recheck session identity, generation, manifest and exact attempt, current channel/thread/roster/level and HTTP session validity before sending any bytes, headers or loaded turns. This includes failed-audio recovery through the existing requester-only sealed audio service and the ordinary Markdown attachment route. Hidden, revoked, fenced, wrong-company and wrong-object probes use a common 404. Use fixed safe download names, accurate types, attachment disposition, no-store and nosniff. Render escaped timestamped turns and speaker labels. An all-Unattributed capture has an explanation and no speaker column. Search matches only authorized data. Page large output and render only the selected authorized turn window. Any navigation, paging, or search request repeats current authorization.
- Mount the panel in the existing Mailbox shell and its selected Desk/Room views, and use authenticated native meeting detail, recorder, and fragment routes. Run join, leave, cancel, download, share, and calendar actions through their native application owners. Mutations use the browser Origin/CSRF policy and stable action identities where retries create effects. Use the existing row-locked `share_completed` path to retain the higher level, atomically bind one destination, enqueue the same-generation publish job and write a single audit receipt. Show the pending state until canonical ingest commits. A same-target replay converges. A different target fails without a second publication.
- Use the existing PostgreSQL listener, typed Mailbox event fanout and a bounded polling fallback. Emit safe scoped IDs and monotone revisions/wakeups only, never titles, transcript data, calendar references, capabilities or provider handles. On each event, re-read only authorized state and send a content-free reconcile when a previously visible row disappears. No invisible ID, event hint or count leaves the server. Subscribe before the first reconciliation on connect, resume or lag, and close on lost scope/session. Keep the stream owner mounted and place refreshes in a replaceable child. Scope refresh to its current panel and page instance, with latest-intent handling and stale-response rejection after navigation. Reconcile scheduled, waiting, live, recording, transcribing and terminal status. Relative time labels derive from authorized timestamps.
- For calendar choices, obtain the requester's connected Google/Outlook account and current grant identity from the integration owner. Reuse trusted host/window/list and recurrence normalization from the P02 gateway through a bounded read-only browse context. This context requires the same egress and current-account checks and carries no fake job ownership and no dispatch authority. Redact join URLs, descriptions, tokens and provider cursors from the browser projections. Occurrence or series toggles save exact P02 keys and expected account/rule revisions through `CalendarAuthorizations`. A stale, reconnected or revoked grant cannot install a selection. The UI defaults to selected events and only submits the current explicit destination and confirmed consent.
- Use the existing readiness and policy ports to decide live actions, in addition to current settings. Record requires configured STT, supported private writer custody, and the recording and erasure consumers. File instead requires the existing inspection support. Leave and cleanup remain reachable for tracked work while new egress is disabled. Page copy explains the production live-only mode and the recorder's own consent attestation. Validate supported MIME types before microphone permission, allocate the server capture only after consent and permission, start the recorder only after successful admission, and release all tracks on failure or teardown. Keep the recording state, limits and Stop/Cancel visible through capture. Use actual elapsed time and bytes, a bounded serial queue of split chunks with stable number/bytes on retry, explicit upload progress, and the final data event plus exact server acknowledgements before Finish. Cancel/pagehide closes media and releases the wake lock, invalidates late callbacks and uses the existing cancellation/sweep path for server work. Recover permission, limit, interrupted and partial status with truthful feedback. Best-effort wake lock does not decide recording or consent. [MediaRecorder final event](https://developer.mozilla.org/en-US/docs/Web/API/MediaRecorder/stop_event) · [Chunk timing](https://developer.mozilla.org/en-US/docs/Web/API/MediaRecorder/dataavailable_event) · [Wake lock lifecycle](https://developer.mozilla.org/en-US/docs/Web/API/WakeLockSentinel).

#### Erasure operation and cleanup custody

- Add an application deletion service and persistence port over D5. Under existing account/company authority and target gate ordering, lock the exact session, check current deletion authority, use `fence_meeting_deletion_on`, freeze one stable deletion operation and persist the full obligation set in the same commit. Capture original authority identifiers and shared/private scope needed for authorized replay independently of the scrubbed session fields. No content survives in the receipt. An initial or replayed authorized request returns the same opaque operation, reporting pending until the final transaction. Existing readers and writers reject the new generation immediately. Complete cancellation for old-generation dispatch not transmitted, inspections, capture, media, publish, and old local purge/recovery claims. An escaped provider dispatch remains in its exact old-generation reconciliation path. Preserve old execution receipts, keys, writer obligations and encrypted capabilities needed for the new generation. Schedule provider leave then purge with the new generation and reuse the stable provider account/request/handle to reconcile an armed dispatch. An ambiguous lookup or timeout keeps the obligation visible and pending. Only known noncreation or the existing exact, authoritative provider closure and purge facts settle it. A late observation may contribute cleanup identity and exit proof only. Reuse the documented contracts for Recall and the self-hosted worker in `phases/p01/docs/logs/MB-P01-B1-D1-r1.md`. Supersede stale provider cleanup claims only in the same commit that preserves their exact current-generation obligations. Keep an armed dispatch recoverable until its matching provider evidence settles it.
- Use the existing job identity and lease owner/execution/database expiry rules for the finalizer and independent provider, private storage, derivative and memory obligations. Job/action and per-object receipts retain their logical identity on retry. Centralize storage erasure across capture and export attempts for the fenced generation while retaining the existing un-fenced routine cleanup owners. P02 `RecordingWorker` claim presently excludes fenced sessions, and P03 `MeetingExportCleanupWorker` does not purge a committed export. Do not expect either predicate to cover full erase spontaneously. The new erase path inventories verified, reserved, orphaned, superseded and winning writes from every generation. Reuse private exact resumable completion/cancellation and their encrypted context helpers. A writer with no installed/usable capability must have conclusive noncreation under the install-before-write protocol. A remote writer with an installed or uncertain capability remains unresolved until exact terminal proof. Honor bounded late install/write windows and lease loss. Recheck barrier state after outside I/O. Group by physical key only after every attempt on it is terminal. Delete private objects in bounded pages, record adapter-confirmed absence under the live execution, and replay missing acknowledgements on the same key. An absent key while a writer is unresolved is never evidence. Keep capability/key rows and provider credentials until accounted for, including pending and failed work. Skip completed obligations on retry.
- Retention uses current company policy from terminal time, including failed recordings, plus a bounded overdue-active sweep using the existing capture/dispatch/recording deadlines and actual active-state transitions. Scan deadline and ID keysets, lock/recheck due values before fencing, and use the exact same operation under contention from manual and automated deletion. A busy/failed page cannot starve the next eligible work. Teardown must stage cleanup in a committed, authorized step before attempting removal of the last parent. Record teardown admission barrier(s) so new sessions cannot keep an accepted company/account delete alive. A company delete schedules all its meetings, and an account delete schedules owned-company meetings and its requested/consented meetings in other companies, even if it lost membership later. Keep the established account/company ordered locks and the DB parent, session and provider account removal guards. Preserve credentials and memory lifecycle state until cleanup is ready. Both ordinary deletion paths and privacy-mediated account teardown must respect this staging. Expose pending without listing another user's private sessions. Repeating the original owner/authorized account deletion advances or completes that existing removal. A workspace with no obligations can use the normal immediate path.
- Use explicit per-obligation phase, bounded retry/backoff and poisoned-page retirement. Expired final claims settle to an observable unresolved state. Keep safe reason codes with attempt/execution information. Supply a deployment-operator redrive command through the same persistence owner, accepting an exact company/operation and current failed obligation, recording a new retry budget without a new logical effect. Redrive only unfinished failed work, rejects live, complete and foreign operations, and remains callable without changing capture settings. Tenant-facing operation status exposes only its authorized safe progress. Use the init schema transition guard to require all obligations conclusively settled before the final `Deleted` write. Finalization scrubs private attributes, recording metadata, all object/manifest and attempt rows and obsolete schedule/provider metadata, preserves only the minimal durable receipt and existing constrained effect evidence, and writes one `meeting.deleted` through the D4 transition audit trigger. Add a cleanup readiness signal and compose the worker alongside existing meeting workers through setup, main's supervised start, shared stop and bounded join. Cancellation reaches external I/O, leaves recoverable claims, and starts no further storage, memory or provider work. Existing production policy is live-only. Forbid new effects on deny/lookup error, while cleanup of already tracked effects uses its narrow maintenance authority.

#### Controlled derivatives and memory boundary

- Use P03 `workflow_run_meetings` plus its inherited root and exact producer-message seals as the deletion inventory. Retain the tombstone/lineage edge so replays and descendant admissions continue to fail closed. Use the thread owner to redact canonical content and attachments and render `[Meeting transcript deleted]` through the ordinary thread view. Redact derived message/interaction content in that lineage, previews, search, transcript/agent exchange chunks, workflow step/input/output/checkpoint/decision/comment/notification data and queued deliveries. The initial inventory binds `messages` and `message_delivery_parts` through canonical association and `workflow_message_producer_seals`, native agent output and frozen preparation through `agent_history_exchanges`' existing payload-expiry transition, and run-level state through `workflow_runs`, `workflow_executions`, `workflow_waits`, `workflow_decisions` and `workflow_decision_comments`. Inspect action intent operations, receipt results and delivery parts for carried payload while retaining each dispatch/evidence linkage and exact verifier input required for late accepted truth. State that improves reproducibility but carries no copied meeting data may retain its identity or shape. Audit these owners' ordinary read and replay projections as well as native meeting surfaces. Use the workflow owner's cancellation/receipt routes to terminate dependent pending effects and parked waits, including later readers and native children reached through the exact lineage. Prevent fresh state or derivative creation under the fence. Existing protected read, issue, release, retry and dispatch predicates remain effective through the tombstone. Cleanup provisions a constrained redaction transition under exact company/run/message and fenced source ownership. Preserve opaque dedupe and attribution IDs, non-content effect evidence, digests and association integrity. Use the minimal receipt projection required for authorized late accepted-effect reconciliation, without resetting dispatch identity or permitting delivery. Existing external copies cannot be recalled. Detach scrubbed publication references to artifact content only after erasure, preserving the opaque canonical message and admission receipts. The UI and operator notes distinguish controlled erasure, tracked provider purge, prior downloads, independently delivered mail and endpoint retention.
- In the host, retain P03's `enqueue_save_on`/`freeze_save_on`, automatic capture and native history reuse guards for protected lineage, including ordinary later readers and children. Meeting-derived writes remain disabled. The memory service has `sources.record`, exact observation delete, and namespace and exact subject deletion. Its retention worker removes source rows through namespace teardown or age. Those paths do not tombstone a single source and all of its dependents. Add a narrow authenticated, tenant-owned **meeting source erasure** operation and its exact acknowledgement, using a reserved opaque source reference formed from trusted company and meeting IDs. Use the existing MemoryServiceHttp admin control plane and check ownership of the exact bound service tenant before inspecting or writing any evidence. The acknowledgement binds the exact service tenant and source identity, a terminal disposition and no user content. Verify that same identity before host settlement. A bound memory tenant has a durable obligation keyed by that identity before host cleanup. Never use namespace purge as a substitute. Start with a real service-side tombstone, preventing new source writes, new observations referencing it, and settlement of affected queued or late generation results. Identify source revisions, generation operations/retained inputs and materialized observations and descendants by exact reference and service provenance edges. Stop owned pending generation and use its cancellation/final settlement owner for dispatched work and usage. Remove copied content, chunks/parts and search projections under the tombstone, preserving reference-safe minimal operation evidence and unrelated sources/data. Use bounded pages and returning exact, idempotent terminal acknowledgement only after the control plane has verified logical erase and physical removal of the tracked internal content. Preserve compatible bookkeeping where it contains no meeting payload. Serialize accept/settle, source record, semantic index and tombstone under the service's existing tenant/namespace ownership order or an equivalent shared exact-source guard. Source identity is reserved to the trusted integration and does not come from user prompt text. A lost or ambiguous reply, disabled-but-provisioned tenant, unreachable service or replaced binding with outstanding inventory keeps the host operation unresolved. For a company which has never had a provisioned memory binding or recorded possible write, prove that disposition under the same lock as provisioning/capture. Verify it by inspecting the producer paths and a native ordinary-memory and prohibited-meeting-write control. Use a real isolated memory service plus its PostgreSQL schema to exercise persisted exact source and indexed descendants, late settlement, response loss, individual ack and sibling preservation. No fake memory acknowledgement substitutes for this proof.

#### Contract and verification mapping

| Criterion | Production paths and controls | Required witness |
| --- | --- | --- |
| 04A current authority, MB-C002 | Mailbox/Desk/Room native pages, meeting JSON/list/detail, SSE, private audio and transcript downloads, ordinary attachment and workflow readers | Private peer and global/admin/company admin cannot see title, count, event or object metadata. Shared allowed readers get exact bytes. Wrong valid company/target/thread, low level, roster loss and expired browser session have indistinguishable hidden reads. Hold bytes across live revocation/deletion. No body, attachment headers or stale turn HTML leaves. Verify ordinary Markdown digest and no leak in history. |
| 04A publication and consent | Native authenticated form routes, P02 join/calendar/record controls, P03 publish worker, current thread consumer | CSRF, explicit visibility, stale target and connection revision controls. Independent simultaneous same/different shares yield one destination, one message, one binding admission per selection and one audit, with native pending/live UI. Both calendars' real gateway mapper selects a single occurrence, series and exception. Deny/error egress with no new provider call. |
| 04A live mounted UX | `dump_meetings_browser_fixtures` and `scripts/tests/meetings-browser.mjs`, registered in both check scripts. Real native Mailbox with Desk/Room and recorder shells, existing bundled styles/scripts and fixture-backed HTTP | Both themes and keyboard controls, readable labels, exact pending state, visible recording and caps, joins, permission denial, failed start, chunk split/retry ordering, final data and ack before Finish, file path, duplicate clicks, cancel/navigation, wake-lock denial/release, revoked session, reconnect with intervening updates and stale read versus next navigation. Doubles stand in only for browser devices/specific remote replies. Retain actual fixture and Chromium execution. |
| 04B scope, MB-C001 | Native DELETE, reaper, composed workers, existing provider and storage drivers/ports, final guard | For scheduled, dispatching/ambiguous, waiting/in-call remote and recording, transcribing, failed and complete local, observe immediate hiding then definitive exact cleanup and one audit. Compete manual/reaper and provider/erase. Hold real upload/export attempt through cancellation with a late success and an initially absent key. Kill an eraser after confirmed DELETE before DB ack. Resume, and verify all keys/attempts gone, no second external create or false completion and siblings intact. |
| 04B durability and parent retention | Native company/account/privacy removal, reaper, erase lanes, PostgreSQL transition guards, authorized redrive and process shutdown | Provider timeout, wrong/absent memory ack, inaccessible custody, full poisoned page, expired final lease and stopped in-flight work leave properly scoped retryable/failed work, no Deleted audit. Redrive only the interrupted unit. Account/company/provider secret removal and new capture refused where obligations remain. Successful cleanup allows original parent deletion. Current-policy terminal cutoffs and overdue active sweep progress without stale policies or starvation. |
| 04B controlled copies, MB-C002 | Real canonical thread attachment, native workflow checkpoints/decisions/queued transport, memory host and isolated service routes | Read/deletion races leave zero protected output, original message tombstone and receipt retained, unrelated workflow/data survives, no send replay, confirmed earlier effect recorded by exact existing evidence path. Memory exact deletion independently proves true ack after removal, stale completion and unrelated observations/index survive. |
| Affected paths and gates | `ui_meetings_authorization_`, `meeting_deletion_cascade_`, relevant P02 capture/calendar and P03 publication/media/late-receipt regressions, knowledge body/attachment guard regressions, memory service targeted tests and browser journey | Fresh disposable host and service schemas, affected dynamic SQL and SQLx all-target metadata, offline all-target compile, format, whitespace, source modules and applicable transport, integration and memory service contract gates. MB-I01 r1 limits execution to focused checks. No live provider or active sandbox result inferred from stand-ins. |

Source tracing includes the accepted P03 snapshots and the named read, mutation, lease, post-read, worker, teardown, workflow and remote-memory owners. The actual contract inventory, tests, environments and dispositions will be updated for implementation review. This gate holds the source at the accepted predecessor.

MB-P04-B1-D1 r1 pinned for AR1 review. Awaiting independent design gate. Coordination r5 and starting digest unchanged.

MB-P04-B1-AR1 requires changes for F01–F06 at design level. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r5 unchanged.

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

MB-P04-B1-D1 r2 pinned for AR2 review of F01–F06. Coordination r5 and starting digest unchanged.

MB-P04-B1-AR2 passed D1 r2 and closed F01–F06 at design level. Next action is implementation and verification of 04A–B. Coordination r5 and starting digest unchanged.

### Author implementation checkpoint • 2026-12-27

Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 govern this work. D1 r1 and r2
remain the accepted design. The host implementation review is pending final targeted execution.

| Criterion | Executed behavior | Evidence and scope |
| --- | --- | --- |
| 04A and F05 | Authenticated PostgreSQL-backed download withheld bytes and attachment headers when DELETE revoked a private requester during a held object read. An administrator could neither see the private resource nor touch storage. | Host pilot PASS on the earlier compiled source. [Three native tests](logs/author-host-pilot.txt). |
| 04A and F04 | Chromium mounted native Desk and Room pages under production CSP, released devices at the time and byte limits during held uploads, sent the final contiguous sequence, refused denied permission, released late permission across navigation and kept the latest authorized panel. The separate native Room Mailbox fixture loaded the scoped HTMX fragment in the active column. | Browser pilot PASS with HTTP and device doubles. The browser served authenticated route exports. [Core browser cases](logs/author-browser-pilot.txt), [Room Mailbox](logs/author-mailbox-pilot.txt), [light mobile](logs/meetings-mobile-light-preliminary.png), [dark mobile](logs/meetings-mobile-dark-preliminary.png). |
| 04A join and calendar | Duplicate join click emitted one request. A retry reused its operation ID and a changed target required fresh consent and a new ID. Calendar form submitted a selected series, the exact occurrence exclusion, current rule and account revisions and an existing off-page selection. | Mounted native form pilot PASS with controlled HTTP replies. [Join](logs/author-join-pilot.txt), [calendar](logs/author-calendar-pilot.txt). |
| 04B and MB-C001 | Native DELETE competed with an identical request, replayed one operation and scrubbed the exact private objects and rows. The worker fenced a live upload, refused replay of the admission key and preserved a sibling capture. | Host pilot PASS on the earlier compiled source. [Three native tests](logs/author-host-pilot.txt). |
| 04B and F02 | Real standalone memory service and disposable PostgreSQL 18 with vector erased indexed descendants after correction and parent deletion. A mixed-source generation attributed even the output that cited only the ordinary sibling. A second generation remained pending while its provider call was outstanding, then canceled and released the terminal acknowledgement. Ordinary input, fetch, recall and indexing controls passed. | Current service SQLx preparation PASS and 9 focused tests PASS. [Migration](logs/author-memory-migration.txt), [SQLx](logs/author-memory-sqlx.txt), [focused checks](logs/author-memory-focused.txt). |

The first service contract check found stale OpenAPI metadata. Regeneration through the service's
contract test passed, then the focused checks passed. The browser harness first encountered an
ambiguous consent selector and duplicated fake response completion. Corrected harness checks passed.
Current host compilation, the remaining native and browser tests and the implementation evidence
manifest are pending. [Initial service check](logs/author-memory-contract-first-check.txt),
[initial browser diagnostics](logs/author-browser-first-failures.txt).

### Author derivative retirement probe • 2026-12-27

The current init migration was applied to a fresh PostgreSQL 18.6 database. An isolated copy of
the earlier native CRM/mail sample was used to replay the current SQL updates. Setup supplied
the new producer fields that the earlier sample could not write, set an exact synthetic erasure
lease, and used a rollback-only transaction. The 20 retained update/delete statements and the
immediate thread title update passed together after all deferred constraints were forced. A
broader tenant-table scan found canaries only in the independently configured CRM operation and
binding and in the pre-existing recipient identity. It found no remaining message association to
that identity, raw dispatch policy, replay bytes, draft title, transcript, or outbound body.
Missing erasure scope, checkpoint restore, mutation of retired metadata, new checkpoint payload
and expired agent exchange restore were rejected. The SQL probe uses the real migration and
production statements. Native producers and the evidence commands remain part of the current
compiled host run. [Scoped derivative probe](logs/author-derivative-retirement-sql.txt),
[392 server preparations](logs/author-derivative-server-prepare.txt).

The probe initially exposed trigger and value-shape conflicts that were corrected before the
current build. Submitted decisions keep empty feedback and data within their original submission
shape. Dispatches keep identity and delivery status while replayable body and policy are erased.
Checkpoint expiry keeps exact owner and exchange links under one-way guarded retirement. The
workflow message writer records who opened a new thread so DELETE removes that title under its
fence and preserves existing destination threads. Workflow delivery keys retain deterministic
purpose, source and destination deduplication through the original tuple's digest.

Ordinary workflow retention now keeps the fixture's exact meeting witness while its source is
present. A scoped database probe compared the prior and current retirement predicate on the
same otherwise-eligible, aged workflow tree. The old predicate admitted deletion, the updated
predicate held the tree, and eligibility returned after a simulated terminal meeting erasure.
The fixture used isolated SQL setup and ran the exact shared eligibility query.
[Workflow retirement witness](logs/author-workflow-retention-witness.txt).

### Author native host and browser verification checkpoint • 2026-12-27

The complete host compile passed. The first 04A–B native run passed seven of nine tests.
The CRM sample reached native erasure and evidence reconciliation before its new SQL assertion
failed to parse. The provider test found that an unqualified reference in the cleanup insert
matched unrelated earlier jobs and suppressed leave and purge. The first adjacent run passed
98 of 101 tests. Its three failures all observed the same missing cleanup obligations, including
the pre-existing company/user teardown custody case. Qualified PostgreSQL references now select
each requested action independently, and the sample assertion groups its JSONB operations
explicitly. A direct SQL reproduction distinguished the old skip from current leave and purge
creation, kept the old completed purge, and inserted one replacement for a cancelled leave.
The corrected native host replay is underway.
[First native run](logs/author-host-targeted-first-run.txt),
[adjacent run](logs/author-host-adjacent-first-run.txt),
[provider SQL replay](logs/author-provider-cleanup-query-probe.txt).

Both native fixture producers and all 12 Chromium cases passed. The theme test uses the
browser's media preference and checks the actual computed color scheme on the native pages.
The 410 by 900 viewport screenshots were inspected in both themes. Browser routes and app
assets came from authenticated native fixture exporters. Device capture, permissions, SSE updates
and external/API replies use controlled local doubles, with native route authority exercised
separately by database-backed tests.
[Fixture producers](logs/author-browser-fixtures.txt), [Chromium checks](logs/author-browser-targeted.txt),
[light](logs/meetings-mobile-light.png), [dark](logs/meetings-mobile-dark.png).

### Author current acceptance mapping

| Criterion | Current production path and decisive assertion | Evidence |
| --- | --- | --- |
| 04A private visibility and F05 | The private detail and export routes deny an administrator before any object access. The requester can see the authorized, escaped transcript. When deletion overtakes a held Markdown read, the response carries neither bytes nor attachment headers. A shared administrator without Room view authority can request erasure while exports stay hidden. | PASS, current host. Exact test names for both authority cases in [targeted checks](logs/author-host-targeted.txt). |
| 04A mounted usability and F04 | Both native theme styles are computed at a 410-pixel viewport. The same browser checks the full Mailbox HTMX mount, one current SSE subscription, reordered responses, escaped content, duplicate join intent, counted microphone and wake-lock release, time and byte limits during held PUTs, final acknowledgements, unsupported MIME, file ingestion, and late permission after navigation. | PASS, two fixture producers and 12 Chromium cases. [Browser fixtures](logs/author-browser-fixtures.txt), [checks](logs/author-browser-targeted.txt). |
| 04A share | Two native share service calls compete. The fixture accepts exactly one target and one publication job, rejects a second destination and higher level, and the same recorded publication survives a failed workflow admission and publisher retry. | PASS, prior host snapshot with identical share and publication inputs. [Adjacent run](logs/author-host-adjacent-first-run.txt), `meeting_workflow_handoff_share_replay_frozen_selection_and_real_context_reads`. |
| 04B and MB-C001 | Two native DELETE requests return one pending receipt and immediately hide the viewer. The worker clears private storage, chunks and manifests, records one deletion, and replays the receipt. An armed writer stays tracked until late bytes settle and are purged; a separate capture remains intact. Failed and transcribing sessions immediately deny audio and cannot publish or call STT after deletion. | PASS, current host. [Deletion cases](logs/author-host-targeted.txt). |
| 04B reaper and F01 | Two reapers and native DELETE compete for one overdue capture, producing one generation increment, erasure receipt and audit. Held occurrence scans for both calendar providers receive a moved version after a scoped deletion. A newer rule revision keeps that occurrence suppressed and admits the different sibling. The exact reaper query skips the older locked company. | PASS, current host and [parent lock probe](logs/author-reaper-parent-lock.txt). |
| 04B and F02 | The real memory admin handler and PostgreSQL delete attributed indexed descendants after correction and parent deletion, hold while a provider call is in flight, remove all outputs of a mixed generation, and preserve independently sourced siblings. The exact service acknowledgement replays, and a late source write fails. The host implementation requires matching tenant, source, and provisioner before settlement. | PASS for the standalone handler and database behavior. [Memory checks](logs/author-memory-focused.txt). |
| F03 and MB-C002 | The literal live sample drives native DELETE independently after accepted CRM and mail requests. The current evidence commands use verifier fingerprints and preserve one acceptance without recovering a result, continuing the workflow, or repeating a provider call. The native test checks the original decision, dispatch, delivery/part, thread, agent history and checkpoint payload tables for canaries. SQL probes also distinguish restored payload attempts and an aged run with a live meeting witness. | PASS, current host and [direct scrub](logs/author-derivative-retirement-sql.txt), [retention](logs/author-workflow-retention-witness.txt). |
| F06 and parent custody | Native DELETE stages provider leave and purge. Acknowledged leave without confirmed departure keeps the only slot occupied. Confirmed departure frees it while purge retries. Exact failed-job redrive settles the retained operation, rejects the other UUID and preserves the new recording. Existing ambiguous outcomes, late signals, poisoned receipt, provider timeout and user/company teardown cases passed again. | PASS, 25 current host cases in total plus [parent teardown](logs/author-host-parent-teardown.txt). |

The local provider peers, mock microphone, MIME support, application SSE fixture and private
object-store double exercise boundary behavior without using an external meeting or real device.
The standalone memory HTTP handler ran with the real service application and PostgreSQL. A
cross-process host-to-memory journey with a lost reply and replaced binding was not exercised.
The calendar test held the scan while invoking the native deletion store. A held prejoin and
a grant revoked mid-browse are still open. The browser test covered reversed response order.
It did not hold an event before subscription or replay a revoked target through the form.
The native export test exercised withheld bytes and escaping. It did not compare both authorized
download formats to their stored digests, exercise later-page search, or cover each foreign
account, operation, and Room mutation case. The F03 tests did not hold a normal verifier
across deletion or replay a late event/child result while scrubbing. A source-recorded purge
was reused by the exact SQL probe. The native provider test covered ambiguous leave and failed purge. Native deletion with an
already-settled purge and the full disabled-cleanup admission matrix still need execution.

The corrected host build and primary cases passed on the same binary as the company/account
teardown replay. The current init migration was applied to a fresh PostgreSQL 18.6 database.
Final SQLx, offline and module verification is running. [Host build](logs/author-host-build-final.txt),
[host migration](logs/author-host-migration-final.txt).

### Author contract impact for R1

| Changed contract | Producers and affected consumers | Verification scope |
| --- | --- | --- |
| Authorized live workspace and exports | Desk and Room routes, inline Mailbox, recorder admission, calendar drawers, detail and export routes share company and current target scope. Native list and export recheck the session after data reads. SSE subscribers receive invalidations through the company-scoped event stream. | Native authority tests, ordinary attachment/upload guard regressions, and native browser fixture tests. |
| Deletion fence and durable receipts | Manual DELETE, overdue/retention claims, company and user deletion, provider workers, object writer owner, and operator redrive share the same operation and custody inventory. Provider dispatch, departure and purge retain exact reservation and job identities across the fence generation. | Native duplicate DELETE, current writer race, reaper contention, provider leave/purge, exact failed redrive, late signals, and parent teardown. |
| Calendar suppression receipt | Exact owned calendar identity derives the scoped mark. Bounded scan commit, scheduled dispatch, wizard calendar selection, and key custody honor it. The original intent, current revision and distinct occurrences remain comparable across provider updates. | Held scans on both provider adapters, same original identity after an edit, unrelated sibling, and prior scoped selection and prejoin tests. |
| Retired workflow payload and evidence | Protected runs, descendants, canonical message seals, newly created thread titles, immutable checkpoints, scheduled waits, dispatches, egress receipts and delivery parts share exact retirement scope. Reconciliation, checkpoint restore, ordinary inspections, logical history, dedupe, and workflow retention consume those shapes. | Literal native CRM and mail workflow, distinct canary queries, PostgreSQL guard probes, ordinary receipt and checkpoint controls, and retained eligibility cases. |
| Memory tombstone and acknowledgement | The trusted host provisioner, exact tenant/source acknowledgement, source writes, label/observation provenance, materialized descendants, pending generation settlement and semantic indexing consume the same source identity. | Real service handler and PostgreSQL vector proofs, host contract inspection and unchanged native ordinary-memory capture. |

SQLx preparation on fresh PostgreSQL 18.6 passed with host macro cache contents identical.
All 392 discovered fixed SQL statements prepared on PostgreSQL. Offline all-target compilation,
module discovery (8 tests), formatting and whitespace, CSS, transport and its regression,
integration and documentation, workflow sample, and the standalone memory boundary passed.
The latest graph contains 51,376 nodes, 82,532 edges and 3,065 files. The full suite was excluded
under MB-I01 r1. The acceptance mapping retains the observed failures, their successful native
replays, and open verification cases.
[SQLx](logs/author-host-sqlx-final.txt), [offline](logs/author-host-offline-final.txt),
[modules](logs/author-source-modules-final.txt), [path gates](logs/author-path-gates.txt),
[graph](logs/author-graft.txt).

### Author R1 freeze

Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. The phase starting commit, review
base commit and current HEAD are each `e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418`.
The accepted P03 worktree digest was
`9f1cbabceaa6fac2dbccea044d0efe5ff85ed1028dbe8df580f0325d3a82c17d`.
The R1 snapshot covers the accumulated phase source changes on main. The author compared the
current delta with the preserved accepted P03 source copy. Exclusions are
`plan/08-meeting-bots/COORDINATION.md` and `plan/08-meeting-bots/phases/p01/docs`,
`plan/08-meeting-bots/phases/p02/docs`, `plan/08-meeting-bots/phases/p03/docs`,
`plan/08-meeting-bots/phases/p04/docs`, and `plan/08-meeting-bots/phases/p05/docs`.
The candidate is frozen for independent review.
[Snapshot](logs/MB-P04-B1-R1.snapshot.txt), [evidence](logs/MB-P04-B1-R1.evidence.json),
[evidence check](logs/MB-P04-B1-R1.evidence-check.txt).

R1 digest `ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b`.

MB-P04-B1-R1 frozen at ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b. Initial HEAD and exclusions unchanged, coordination r5 matched. Evidence and assertion mapping in TASK and logs/MB-P04-B1-R1.evidence.json. 25 targeted host checks and one teardown replay, 8 source module, 9 memory and 12 Chromium checks passed. Pending independent review of 04A–B and evidence gaps.

MB-P04-B1-R1 requires changes for F07–F19. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r5 unchanged.
### MB-P04-B1-D1 r3 • Exact provider calendar aliases

2026-12-27. Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. This
addendum narrows the provider operation needed for F14. Other D1 r1–2 decisions
retain their accepted scope. The R1 source digest was
`ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b`.

Before saving a rule that supplies a named calendar, use the authenticated
connection's read-only primary-calendar metadata endpoint to obtain its provider
ID. Google Calendar uses `GET /calendar/v3/calendars/primary?fields=id`. Outlook
uses `GET /v1.0/me/calendar?$select=id`. Only the bounded ID leaves the gateway
adapter. Preserve the OAuth account and authorization revision, owner, current
target authority, and configuration revision through save, including a final check
after the provider response. A matching provider ID uses the same canonical rule
scope and event paths as `primary`. Distinct named IDs retain their separate
scopes. Missing, invalid, stale or revoked metadata cannot install a named rule.

The existing Microsoft delegated `Calendars.Read` grant covers the ID lookup.
Google's current event-only scope does not authorize metadata. Add Google's narrow
`calendar.calendars.readonly` scope to the existing calendar integration
capability. Restrict its use to the exact primary ID metadata GET with a fixed
origin, path and field projection. Update OAuth and deployment documentation.
Event reads keep their existing scope, and there is no calendar write operation.
The existing provider account proof and canonical rule scope feed the unchanged
HMAC domain and occurrence suppression owner. A persisted `primary` rule and its
erasure need no added provider request. Schema remains reset-only.

Exercise both native provider gateways with a held prejoin and authenticated ID
metadata, erase an occurrence created under `primary`, and configure the same
occurrence through the provider ID. Assert one suppression, no replacement
meeting or dispatch, and normal admission for a distinct calendar or occurrence.
Race grant loss with the held metadata and prejoin responses, verify refusal
without a persisted replacement, and retain an unrelated authorized rule.
Run integration boundaries, docs checks and the exact native selection tests.
[Google metadata endpoint and scopes](https://developers.google.com/workspace/calendar/api/v3/reference/calendars/get),
[Microsoft default calendar endpoint and scopes](https://learn.microsoft.com/en-us/graph/api/calendar-get?view=graph-rest-1.0).

AR3 reopened for D1 r3 on F14 and stable calendar identity. Coordination r5 unchanged. digest: 14f994b19ed1d292c2c3d061570e68b01e0ba22254742d23075397a04a0af9c1

AR3 passed D1 r3. Resume F07–F19 corrections including F14. Coordination r5 unchanged. digest: 14f994b19ed1d292c2c3d061570e68b01e0ba22254742d23075397a04a0af9c1

### MB-P04-B1-R2 • Author implementation and verification

2026-12-27. Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. Design D1 r1–3 governs the correction. The current report starts from R1 digest `ea4f24c5bd305c506c9882a39607b6a6ae5f1122baca36d518ae24eb0010228b` and preserves its evidence. The r3 authenticated primary-calendar lookup adds Google's calendar metadata scope alongside the event scope. Outlook uses an exact default-calendar endpoint policy and a separate existing descendant policy.

| Finding | Current behavior and decisive evidence |
| --- | --- |
| F07 | Both parent teardown paths install barriers before checking outstanding sessions. The native test starts with a manually fenced capture, checks the peer's admission during a company deletion and a multi-company account deletion, and verifies both pending retries and original parent deletion after cleanup. The empty owned company is included in account removal. |
| F08 | Writer and physical key attempts have independent due times and bounded claims. The test parks a poisoned due capture, keeps an unreadable writer pending, advances keys after an entire eight-key page fails, then reclaims a confirmed-absent key after owner loss and expiry on the last coordinator attempt. Exact redrive rejects unrelated work and resumes only the exhausted obligations. A separate real host-to-service test erases 2,200 attributed observations across healthy partial results and confirms the unrelated observation survives. |
| F09 | Each finalizer transaction retires at most eight workflow runs and persists its exclusive cursor. The native test creates ten real later history readers of one shared transcript, checks remaining content against the committed cursor, refuses an expired claim and resumes through complete erasure while an independent workflow result remains. The same fixture verifies two native share requests yield one publication and audit, with pending UI before the authorized Ask link appears. |
| F10 | Event ingress and retirement share a run lock and the database insert guard. The native child receives an ordinary event before deletion. A second producer reaches the locked ingress while deletion commits and finishes unmatched without storing its canary. The literal follow-up sample holds a real verifier across deletion, exercises raw-free exact recovery afterwards and retains wrong-proof and unsupported-verifier controls. |
| F11–F12 | The reserve/claim/dispatch owner checks the tombstone while holding the tenant lock. The service test includes more than 30 accepted operations and one already claimed outside the first cancellation page, checks no outbound attempt or reserved spend remains, and runs an ordinary generation successfully. Reserved source recording and generation depend on the exact service-controlled tenant, namespace, credential and identity. Ordinary and other credentials are refused and transitive retirement leaves unrelated data. |
| F13 | Effective settings and native capture check required private storage, worker readiness and bound memory custody. The native host tests cover unbound admission, a bound company without its service, disabled activation, a signed Slack command without a usable cleanup binding, and browser confirmation refusing that scope. The executable HTTP fixture verifies unavailable service, wrong scope, provisioner replacement and lost final acknowledgement before exact replay from the original service. |
| F14 | Both actual provider gateways read the fixed primary alias. The native test holds a scan and prejoin across deletion, configures the legitimate alternate spelling, asserts one suppression and verifies an unrelated occurrence still schedules. The separate held-read test revokes each actual provider grant at the browse or primary-ID boundary and confirms no new rule or session persists. |
| F15–F17 | Native calendar results carry current clearance and an optional authorized destination. Mounted cases verify two-account response reversal, fresh consent and preserved elevated settings. Native and mounted list cases keep the older cursor through the first reconciliation, reconnect and access loss. The recorder tests verify distinct acknowledged restart keys and fresh consent, cancellation, navigation during PUT, wake and track cleanup, and a delayed accepted Join response. |
| F18 | Native negative cases use valid foreign sessions and routes, a Room without roster access and current membership or clearance lost after accepted work. Tests compare object reads, job/audit inventory and provider calls and verify authorized Markdown and JSON digests and response headers. A held ordinary Room view is suppressed after roster removal. The native pages and mounted transcript fixtures render hostile content as text and search a turn on a subsequent page. |
| F19 | Native deletion covers unarmed and armed-unknown dispatch, late scoped lookup, waiting and in-call ownership, denied and failed remote captures, cancellation, and a completed meeting with an already settled purge. The targeted recording cases cover live writers, pending inspection, transcribing, cancelled, failed and both completed-audio policies. Assertions include immediate hiding, exact slot release, at most one matching purge, absence of objects, safe replay, and one delete audit. The failed recorder reaper uses its terminal timestamp and the current changed policy. |

The [focused host run](logs/author-r2-host-native-first.txt) passed 54 cases. Its three fixture failures concerned a stale calendar request count, the file inspection's intermediate state and invalid direct membership removal. The [four-case correction replay](logs/author-r2-host-fixture-recheck.txt) passed those three cases and the new protected channel-result case. The channel-call case uses the real call, completed child, continuation and meeting publication. Fixture SQL associates the existing caller with the published transcript, then native DELETE fences it before the native result release. The caller still has a live job claim and the result table stays empty. The standalone service passed 20 selected cases and the [host and service HTTP fixture](logs/author-r2-host-memory.txt) passed with exact scoped acknowledgement. The [native Chromium run](logs/author-r2-browser-native.txt) passed 19 cases on the authenticated fixtures, including revocation of the mocked microphone permission during capture and an authorized fresh restart. The final fixture corrections and late channel case change only test code. Product code, the browser exporter behavior and the host-to-memory receipt case match their executed source. The offline all-targets check also covers the final tests.

| Contract | Impact and verification |
| --- | --- |
| Admission and owner readiness | Desk, Room, chat, confirmation, native settings and new capture use current target authority and the effective cleanup binding. Tests compare refused mutations and network or storage counts, include a real bound tenant and drive earlier work through cleanup. |
| Host and provider cleanup | The init schema holds exact object, writer, provider, derivative and memory receipts. Poisoned or exhausted work exposes scoped redrive, while healthy pages continue and confirmed departure releases capacity. P01/P02 writer and provider controls and the P04 native lifecycle cases run against fresh schema. |
| Workflow custody and accepted facts | Cutoff takes immediate effect before the later bounded derivative scrub. The event and channel-call cases validate the existing source fence in their respective native entry points. The held CRM and mail cases keep bounded historical acceptance evidence under MB-C002. |
| Memory scope | The host calls the authenticated meeting erasure route using its recorded binding. The service commits the tombstone before removing the physical pages and rejects reserved source attribution from ordinary credentials. The held claim, ordinary source, partial inventory and lost-ack variants exercise both owners. |
| Provider aliases and mounted UI | The authenticated metadata path has provider-specific exact methods, destinations and query projections. Kept pagination, browser consent and stale navigation use the mounted native routes in both themes. |

Retained evidence includes [host SQLx preparation](logs/author-r2-host-sqlx.txt), [offline all-target compilation](logs/author-r2-host-offline.txt), [standalone service checks](logs/author-r2-memory-native.txt), [path gates](logs/author-r2-path-gates.txt) and [module discovery](logs/author-r2-source-modules.txt). The service cases use an isolated PostgreSQL with vector, the real service HTTP router and a provisioner issued by that router's application. The dormant fixture setup seeds exact attributed rows and an ordinary sibling. The loopback proxy controls responses while delivering requests to the actual service. Chromium mounts authenticated native fixtures and uses device, specific callback, and SSE doubles. The independent graph and module inventory read current repository inputs. Verification is targeted under MB-I01.

MB-P04-B1-R2 frozen at d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e. Initial HEAD and exclusions unchanged, coordination r5 matched. Evidence and assertion mapping in TASK and logs/MB-P04-B1-R2.evidence.json. 54 focused cases and four correction cases passed, plus 19 browser cases and 20 memory checks. Fresh host and service SQLx and offline compilation passed. Pending independent correction review for F07–F19.

MB-P04-B1-R2 requires changes for F15 and F18. See agent-review-findings.md. Combined correction and recheck pending, no implementation acceptance. Coordination r5 unchanged.

### MB-P04-B1-R3 • Author implementation and verification

2026-12-27. Coordination r5, MB-I01 r1, MB-C001 r1 and MB-C002 r1 apply. D1 r1–3 governs this correction of the two remaining findings from R2 digest `d590ba056bd3cf2ff5e890d4bc466d5a0ebb13e89693379f572b3e426fd13d6e`.

| Finding | Current behavior and decisive evidence |
| --- | --- |
| F15 | Calendar approval takes the destination from the live control at submission while preserving the saved, authorized access level separately. The mounted browser restores Desk to Private without a change event and sends a null channel with level 3 after renewed consent. The reverse restoration sends the Desk ID with level 3. A missing selection clears consent, disables Save and sends no request. Restoring a different account blocks both Save and Revoke until a fresh browse. The earlier mounted delayed-save and unavailable-target cases also pass. |
| F18 | Named-calendar save locks and checks membership, target, settings and scoped rule ownership in the transaction that creates the preview. Save repeats the rule scope and target checks under the final lock and validates the preview and account grant. Foreign IDs return the same hidden response as a foreign account browse. Atomic insert handles simultaneous claims on the globally unique rule ID. The native test uses real accounts and rules in two companies, with two principals in one company, and a valid target in the other company. Named and literal primary saves for each substitution, and native foreign revokes, leave complete grant, preview, rule and selection rows unchanged and issue zero provider requests. Own browse, named edit and revoke succeed. Two concurrent creates with a shared rule ID yield one enabled, granted rule. |
| F18 share | An actual completed private meeting denies three native share requests with the foreign Desk, its exact foreign thread and that foreign thread substituted into a local Desk. The test asserts the same private session target, no publish job or audit change, and no new provider call or storage read. A local Desk request produces the single pending publish job and share audit. |

The browser runs against HTML exported from the authenticated native pages, current JavaScript and controlled calendar, SSE and device responses. The PostgreSQL cases drive authenticated native HTTP, the real credential vault and calendar grant owner, and actual meeting media settlement. Local scripted peers supply every provider and STT response. Media uses the private storage test double. The foreign thread is an exact persisted fixture under a real Desk. The initial browser and integration gate commands failed before execution and passed once the environment variable and interpreter invocation were corrected.

The initial locked offline native run passed 10 of 11 cases. The new share test used a remote transcript shape for the local STT peer and stopped at its completed-session setup assertion. The corrected fixture uses the established plain-text response for local STT. The fresh replay passed all 11 targeted Rust cases after locked offline compilation. All 20 mounted Chromium cases and the independent reviewer probe passed. Fresh-schema SQLx preparation completed with an unchanged cache. The source module gate passed 8 cases reusing the executable that reads the current workspace at runtime. R2 evidence covers the unchanged host cleanup, standalone memory HTTP, workflow and remote teardown paths. Current graph inventory has 51,423 nodes, 82,745 edges and 3,066 files. The two changed dynamic statements prepare successfully on a fresh PostgreSQL 18.6 init schema. Verification was limited to focused cases and affected gates under MB-I01.

- [Chromium replay](logs/author-r3-browser-native.txt) and [independent review probe replay](logs/author-r3-review-calendar-replay.txt)
- [Native targeted replay](logs/author-r3-host-targeted.txt)
- [SQLx preparation](logs/author-r3-sqlx-prepare.txt)
- [Exact dynamic statements](logs/author-r3-server-prepare.txt)
- [Locked offline compilation of affected host targets](logs/author-r3-host-build.txt)
- [Evidence and fixture limits](logs/MB-P04-B1-R3.evidence.json)

MB-P04-B1-R3 is frozen at `95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f` for independent correction review. The base and current HEAD are `e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418`. Coordination r5 and the source snapshot exclusions match R2. The manifest validates both preserved diagnostic failures and the passing replays. [Source snapshot](logs/MB-P04-B1-R3.snapshot.txt), [manifest validation](logs/MB-P04-B1-R3.evidence-check.txt).

MB-P04-B1-R3 frozen at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. Initial HEAD and exclusions unchanged, coordination r5 matched. Evidence and assertion mapping in TASK and logs/MB-P04-B1-R3.evidence.json. 11 targeted host tests, 20 Chromium and the independent Chromium reproduction passed. SQLx cache unchanged, offline test build passed. Pending independent correction review for F15 and F18.

## Accepted in phase p04

MB-P04-B1-R3 passed independent review at 95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f. Root recomputed the snapshot and validated logs/MB-P04-B1-R3.evidence.json with the original exclusions. Coordination r5 and MB-I01 r1 unchanged. See REVIEW.md, agent-review-notes.md and agent-review-findings.md for dispositions. No open findings. 04A–B verified in R2 and R3 including 20 Chromium, 20 memory-service and 11 final focused host checks. F01–F19 closed. MB-C001 r1 and MB-C002 r1 satisfied for writer custody and derivative erasure. Carry Google metadata scope and erasure limitations into p05 operations. MB-C003 r1 for setup and calendar ID lookups in p05.
Next action is p05. No integration, commit, deployment or live provider claim.
