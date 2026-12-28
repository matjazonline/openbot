### MB-P05-B1-D1 r1 • Aggregate operations metrics

2026-12-27. Coordination r7, MB-I01 r1 and MB-C001–C003 r1 apply. The
accepted predecessor is MB-P04-B1-R3 at
`95ca32820b6cb6a4b3f41cd881f2c8a84d933aa88598a0409baa25a4c010458f`.
This gate covers the production monitoring and shutdown boundary for card 05B.

Use the existing deployment monitoring service and trace sink for a small
read-only meeting-work snapshot. Give the sampler the same production
persistence and monitoring handles as the application. The serve supervisor
owns its cancellation token and join handle alongside the other meeting
workers. Sample at a fixed cadence with skipped missed ticks and a bounded
database wait and query. Shutdown can drop a sample in progress and joins the
loop. A failed sample records a bounded failure fact and keeps the previous
gauge values. It cannot change admission or progress cleanup. The sampling
loop has no detached work, saved observations, new endpoints or credential
requirements.

PostgreSQL projects aggregate counts for the finite unsettled job states
pending, leased, failed and outcome unknown. Emit all states on each successful
sample including zero, plus the total unsettled depth and accumulated retry
attempts in that inventory. Calculate the oldest outstanding cleanup age with
database time from the creation times of unsettled departure, provider purge,
storage purge, writer fencing, export retirement and erasure jobs and the
request times of unfinished durable erasure receipts. The aggregate intentionally
covers deployment-wide work. It emits only fixed metric and state labels and
numeric values. Company, user, meeting, URL, storage, audio and transcript
identifiers stay out of the projection and traces. This is snapshot telemetry
with no effect ownership, schema change or retained user data.

Exercise the actual production aggregate against seeded native work and
independent tenant activity. Show zeroes on an empty schema, separate counts
for pending, leased, failed and uncertain jobs, retries, and oldest outstanding
cleanup across job and receipt creation order. Settle the older obligation and
verify the age follows the next obligation. Use the existing monitoring adapter
test sink to prove the exact fixed names, dimensions and values. Hold a sample
and cancel under the production supervisor, then verify the sampler has stopped
and existing claim and cleanup recovery remains independent. Cross-check the
documented metric names and actual selection boundaries. Check dynamic SQL on
a fresh init schema, locked and offline compilation, path gates and only
matched targeted families.

The integration scenarios use the existing authorization, workflow, provider,
resumable writer, manifest, and erasure owners. Production setup and lifecycle
tests may extract the established composition seam to exercise actual readiness
and supervised loops with disposable fixtures. These tests and routine wiring
do not expand provider capabilities or change capture contracts. The verified
Google Calendar primary ID metadata scope and exact Outlook path remain part
of production setup and the integrated calendar proof.
