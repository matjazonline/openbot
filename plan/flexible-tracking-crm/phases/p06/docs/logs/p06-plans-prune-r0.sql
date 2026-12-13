\timing on
SET statement_timeout='2s';
\echo === A1 activities older than 30 days, 100 rows (existing indexes)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND (t.occurred_at < transaction_timestamp()-interval '30 days') LIMIT 100;
\echo === A2 activities older than 89 days (few eligible)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND (t.occurred_at < transaction_timestamp()-interval '89 days') LIMIT 100;
\echo === A3 activities older than 400 days (none eligible)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND (t.occurred_at < transaction_timestamp()-interval '400 days') LIMIT 100;
\echo === H1 history older than 30 days
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_enrollment_stage_changes t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND (t.changed_at < transaction_timestamp()-interval '30 days') LIMIT 100;
\echo === H3 history older than 400 days (none eligible)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_enrollment_stage_changes t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND (t.changed_at < transaction_timestamp()-interval '400 days') LIMIT 100;
