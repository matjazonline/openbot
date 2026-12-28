### MB-P05-B1-D1 r4 • Redrive follows current cleanup ownership

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
amends the eligibility and custody transfer in [D1 r3](MB-P05-B1-D1-r3.md)
for F12. Source remains at R1
`4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496`.

The retained operator reset enforces current worker eligibility in addition to
D1 r3's scope and existing failed state. Share the effective recording cleanup
predicate across claim, liveness and reset. Detached-writer fencing is eligible
only while the in-person meeting is recording, transcribing, completed or
failed. Chunk purge is eligible on completed or cancelled recordings, or on a
failed recording with recorded retirement or a due current retention deadline.
Re-evaluate that policy at reset time under the session lock. Refuse a provider
purge while departure is unresolved by the same predicate the lifecycle owner
uses. Restore departure first. The ordinary export retirement, source,
generation and deletion-fence guards still apply. The selected owner can claim
a successful reset when it polls, subject to authorization and policy changes
after the reset. A reset reports scheduling, never completion.

Native recording cancellation transfers every unresolved chunk and writer to
existing purge ownership. In the cancellation transaction retire the superseded
`fence_capture_uploads` row whether it is pending, leased or failed. Clear its
failure marker and lease as it leaves the operational failure inventory. A
settled fence retains its terminal history. Leave the existing physical object
and writer records for purge. The purge owner confirms writer settlement before
object removal as before. Deletion continues to coordinate equivalent cleanup
through the existing durable erasure receipt and provider jobs.

Drive a real detached writer to a failed fence while the recording is live.
Hold each first operation on an independent connection, then run both orders.
Cancellation first transfers custody and makes a late exact reset refuse. A
reset first schedules the fence, then cancellation retires the scheduled row
and transfers custody. In both paths prove the original purge owner resumes
without a wakeup, observes writer settlement before key removal, removes only
that recording's custody, and leaves zero failed or pending fence duplicates.
Add controls for a failed chunk purge with a future retention deadline and for
purge blocked by outstanding outbound departure. Release them through current
policy and successful original departure, then verify the exact reset is
claimable and identities and settled work are preserved. Run the existing
recording cleanup, deletion and provider lifecycle regressions with the new
operator cases to retain both pre-fence and receipt-scoped guarantees.
