-- p06 B1 plans on the p05 volume database (company c1: 200,000 profiles, 2,000,000
-- activities, 1,800,000 history rows; company c9: 300 stores, 600,000 activities).
-- Setup applies the B1 columns and indexes to this throwaway database, spreading
-- active_at over 500 days so idle selection has both eligible and ineligible rows.
\timing on
ALTER TABLE attribution_profiles ADD COLUMN IF NOT EXISTS active_at timestamptz NOT NULL DEFAULT clock_timestamp();
ALTER TABLE attribution_profiles ADD COLUMN IF NOT EXISTS erasing_at timestamptz;
UPDATE attribution_profiles SET active_at=clock_timestamp()-(random()*500)*interval '1 day' WHERE active_at>clock_timestamp()-interval '1 hour';
CREATE INDEX IF NOT EXISTS attribution_profiles_erasing ON attribution_profiles(company_id,erasing_at,id) WHERE erasing_at IS NOT NULL;
CREATE INDEX IF NOT EXISTS attribution_profiles_idle ON attribution_profiles(company_id,active_at,id) WHERE erasing_at IS NULL;
CREATE INDEX IF NOT EXISTS attribution_stage_changes_time ON attribution_enrollment_stage_changes(company_id,changed_at);
ANALYZE attribution_profiles; ANALYZE attribution_enrollment_stage_changes;
SET statement_timeout='2s';
\echo === G7a idle marking, 400 days (about a fifth eligible; 100 rows)
BEGIN;
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND id IN (SELECT id FROM attribution_profiles WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND erasing_at IS NULL AND active_at<transaction_timestamp()-make_interval(days=>400) ORDER BY active_at,id LIMIT 100 FOR UPDATE) RETURNING id;
\echo === G6a erasure work list (100 profiles marked above, in this transaction)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT id,store_id FROM attribution_profiles WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND erasing_at IS NOT NULL ORDER BY erasing_at,id LIMIT 1;
ROLLBACK;
\echo === G7b idle marking, 10000 days (none eligible)
BEGIN;
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND id IN (SELECT id FROM attribution_profiles WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND erasing_at IS NULL AND active_at<transaction_timestamp()-make_interval(days=>10000) ORDER BY active_at,id LIMIT 100 FOR UPDATE) RETURNING id;
ROLLBACK;
\echo === G6b erasure steps for the profile with the most activities
SELECT p.id AS profile,p.store_id AS store FROM attribution_profiles p WHERE p.id=(SELECT profile_id FROM attribution_activities WHERE company_id='00000000-0000-0000-0000-0000000000c1' GROUP BY 1 ORDER BY count(*) DESC LIMIT 1) \gset
SELECT (SELECT count(*) FROM attribution_activities WHERE profile_id=:'profile') AS activities,(SELECT count(*) FROM attribution_enrollments WHERE profile_id=:'profile') AS enrollments,(SELECT count(*) FROM attribution_enrollment_stage_changes WHERE profile_id=:'profile') AS history;
BEGIN;
PREPARE tokens AS DELETE FROM attribution_unsubscribe_tokens WHERE ctid IN (SELECT t.ctid FROM attribution_unsubscribe_tokens t JOIN attribution_profile_identifiers i ON i.company_id=t.company_id AND i.store_id=t.store_id AND i.kind=t.kind AND i.value=t.value WHERE i.company_id=$1 AND i.store_id=$2 AND i.profile_id=$3 AND NOT EXISTS(SELECT 1 FROM attribution_suppressions s WHERE s.company_id=i.company_id AND s.store_id=i.store_id AND ((s.kind=i.kind AND s.value=i.value) OR (s.kind='domain' AND i.kind='email' AND s.value=i.email_domain))) LIMIT $4);
PREPARE entered AS DELETE FROM attribution_enrollment_stages_entered WHERE ctid IN (SELECT x.ctid FROM attribution_enrollment_stages_entered x JOIN attribution_enrollments e ON e.company_id=x.company_id AND e.store_id=x.store_id AND e.id=x.enrollment_id WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=$3 LIMIT $4);
PREPARE history AS DELETE FROM attribution_enrollment_stage_changes WHERE ctid IN (SELECT x.ctid FROM attribution_enrollment_stage_changes x JOIN attribution_enrollments e ON e.company_id=x.company_id AND e.store_id=x.store_id AND e.id=x.enrollment_id WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=$3 LIMIT $4);
PREPARE enrollments AS DELETE FROM attribution_enrollments WHERE ctid IN (SELECT ctid FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4);
PREPARE activities AS DELETE FROM attribution_activities WHERE ctid IN (SELECT ctid FROM attribution_activities WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4);
PREPARE links AS UPDATE attribution_links SET profile_id=NULL,revision=revision+1 WHERE ctid IN (SELECT ctid FROM attribution_links WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4);
PREPARE members AS UPDATE attribution_profiles SET organization_id=NULL,revision=revision+1,updated_at=clock_timestamp() WHERE ctid IN (SELECT ctid FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND organization_id=$3 LIMIT $4);
PREPARE profile AS DELETE FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND id=$3 AND erasing_at IS NOT NULL AND $4>0;
UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE id=:'profile';
\echo --- tokens (no tokens in this database: plan on an empty table)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE tokens('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- entered
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE entered('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- history
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE history('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- enrollments (foreign-key checks on history and entered rows)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE enrollments('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- activities
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE activities('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- links (no prospect links in this database: plan on an empty table)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE links('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- members
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE members('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
\echo --- profile row (foreign-key checks on every child table)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE activities('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100000);
\echo --- identifiers and tags (release)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) DELETE FROM attribution_profile_identifiers WHERE ctid IN (SELECT ctid FROM attribution_profile_identifiers WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND store_id=:'store' AND profile_id=:'profile' LIMIT 100);
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) DELETE FROM attribution_profile_tags WHERE ctid IN (SELECT ctid FROM attribution_profile_tags WHERE company_id='00000000-0000-0000-0000-0000000000c1' AND store_id=:'store' AND profile_id=:'profile' LIMIT 100);
\echo --- the row itself
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) EXECUTE profile('00000000-0000-0000-0000-0000000000c1',:'store',:'profile',100);
ROLLBACK;
\echo === G8a history pruning, 30 days (100 eligible), then the entered follow-up
BEGIN;
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) WITH gone AS (DELETE FROM attribution_enrollment_stage_changes WHERE ctid IN (SELECT t.ctid FROM attribution_enrollment_stage_changes t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND t.changed_at<transaction_timestamp()-make_interval(days=>30) LIMIT 100) RETURNING store_id,enrollment_id) SELECT store_id,enrollment_id,count(*) FROM gone GROUP BY store_id,enrollment_id;
ROLLBACK;
\echo === G8b history pruning, 365 days (none eligible; uses attribution_stage_changes_time)
BEGIN;
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) WITH gone AS (DELETE FROM attribution_enrollment_stage_changes WHERE ctid IN (SELECT t.ctid FROM attribution_enrollment_stage_changes t WHERE t.company_id='00000000-0000-0000-0000-0000000000c1' AND t.changed_at<transaction_timestamp()-make_interval(days=>365) LIMIT 100) RETURNING store_id,enrollment_id) SELECT store_id,enrollment_id,count(*) FROM gone GROUP BY store_id,enrollment_id;
ROLLBACK;
\echo === G8c entered follow-up for 100 enrollments
BEGIN;
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) DELETE FROM attribution_enrollment_stages_entered x USING (SELECT store_id,id AS enrollment_id FROM attribution_enrollments WHERE company_id='00000000-0000-0000-0000-0000000000c1' ORDER BY id LIMIT 100) a WHERE x.company_id='00000000-0000-0000-0000-0000000000c1' AND x.store_id=a.store_id AND x.enrollment_id=a.enrollment_id AND NOT EXISTS(SELECT 1 FROM attribution_enrollment_stage_changes h WHERE h.company_id=x.company_id AND h.store_id=x.store_id AND h.enrollment_id=x.enrollment_id AND h.to_stage=x.stage);
ROLLBACK;
