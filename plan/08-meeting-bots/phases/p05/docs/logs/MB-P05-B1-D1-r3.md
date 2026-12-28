### MB-P05-B1-D1 r3 • Exact cleanup redrive for a retained meeting

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. This
addendum addresses MB-P05-B1-F03 alongside [r1](MB-P05-B1-D1-r1.md) and
[r2](MB-P05-B1-D1-r2.md). It starts at the frozen R1 source,
`4224c5e7ab441a6b306656134be1aaa9bdb1bb0644e141b93218af53aff5a496`.
The operational requirement in README D3 and card 05B covers cleanup both
before and after a deletion fence.

Add `open_bots meetings redrive-cleanup <COMPANY_UUID> <MEETING_UUID> <JOB_UUID>`
under the existing deployment shell and database credential boundary. Require
all three typed identifiers. The existing receipt-scoped `meetings redrive`
continues to own recovery after a deletion fence. Document how the deployment
operator identifies a failed scoped job and how to select the command.

In one transaction, stabilize the company under the existing custody lock and
lock the exact session with the ordinary scoped `load_session` owner. Require
an extant session with no deletion fence. Update only the given failed job
with the same company, session and current generation. Limit eligible actions
to `leave_provider`, `purge_provider`, `purge_objects`, `fence_capture_uploads`
and `retire_exports`. Provider jobs belong to a remote source. Chunk purge and
capture-writer fence belong to in-person capture. Export retirement serves both
sources. The reset grants a fresh attempt budget and sets the original row due.
Only the existing provider lifecycle, recording cleanup and export retirement
workers can claim or settle that row. Their normal eligibility, leave-before-purge,
lease and effect checks continue to apply. A restored request does not create
an erasure receipt, change a generation, open admission, restart transcription
or publication, alter a retained manifest, or reclaim a settled obligation.
It preserves the original provider request/handle, object/writer inventory and
job identity. No external I/O runs in the operator command.

Use the existing session-before-job order so deletion and redrive serialize.
If redrive wins, the later deletion fence uses its existing local cancellation
and provider custody rules. If deletion wins, the retained path refuses and the
receipt-scoped path is authoritative. Wrong company, session, generation or job,
unsupported actions and non-failed rows return the existing hidden error. Competing
operators can reset an exact job once. A crash before commit leaves it unchanged;
regular polling can recover a committed reset without an in-process wakeup.
There is no new schema or authority surface for companies or ordinary users.

Proof uses the real remote purge and recording cleanup owners to fail the last
eligible retry on existing obligations, refuses the wrong scopes and actions,
then calls the exact operator reset and resumes with a fresh worker. Verify the
same remote request/handle or chunk key, durable settlement, readable identical
transcript, absence of new capture/publication/deletion and rejection of settled
replays. Exercise export retirement and writer fencing with the same exact reset
against their original unresolved inventory, and verify departure preserves its
ordering prerequisite. Lock-based controls cover competing operators and the
existing deletion handoff. Exercise the process CLI parse and dispatch path as
well as its bound store command. Run affected focused families, fresh PostgreSQL
SQLx metadata and exact dynamic SQL checks, and update the operations guide.
