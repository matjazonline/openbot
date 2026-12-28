### MB-P05-B1-D1 r2 • Observable retry decisions and sampler proof

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
addendum replaces the retry projection and completes failure and shutdown
verification in [D1 r1](MB-P05-B1-D1-r1.md). Source remains at the accepted
P04 snapshot, `95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f`.

**F01.** Expose the number of provider lifecycle jobs currently pending a
committed retry decision. The existing provider completion owner marks
`Completion::retry` with a fixed internal reason in the job's existing
`failure_code` column, under the same lease and settlement lock. The
subsequent committed healthy poll, settlement or redrive clears that marker
through its existing transition. The deployment gauge counts pending jobs
with that exact marker in the provider poll, departure and purge actions.
It measures marked retries awaiting their next claim. It is neither a
cumulative count nor a count of retries in all meeting queues. The separate
job-state gauges include unresolved and failed jobs. Claims, including
legitimate repeated tracking polls, add no retry label on their own.

Count independently exhausted storage and memory obligations in a separate
attention gauge with fixed storage and memory dimensions. Use unfinished
erasure receipts and the same purge state, retry cap and due predicate that
renders their attention state. An unresolved writer is still outstanding
storage custody. The independent metrics remain visible even if the
coordinator is pending with its attempt counter reset. The SQL result exposes
aggregate numbers only and changes no retry budgets or effect owners.

Drive two healthy polls through the real lifecycle worker and verify
increasing claims with zero marked retries. Inject a retryable provider
result through the same worker, observe one pending retry, and settle it
with a healthy result. Exercise a failed storage or memory obligation under
the production erasure owner until its independent budget is exhausted and
due. Observe its attention dimension while the coordinator has zero attempts.
Redrive that exact obligation, complete its cleanup and prove the attention
dimension clears. Keep an independent healthy job and an unrelated obligation
as controls. Document the metric boundaries exactly.

**F02.** Use a fixed server-side statement timeout local to the read-only
snapshot transaction, within the sampler's outer database wait deadline.
Test the production snapshot and monitoring loop with a successful nonzero
sample, then hold the real database query behind an independent table lock
until its deadline. Record only the fixed failure signal and preserve the
earlier gauges. Release the lock, change the outstanding work and prove the
next real sample refreshes the values. Exercise idle cancellation between
ticks and active cancellation with the query held. Join both through the
supervised ownership path and check that no new sample is emitted after exit.
The server timeout bounds a query that remains on its connection after the
client stops awaiting it. No snapshot failures mutate capture or erasure work.
