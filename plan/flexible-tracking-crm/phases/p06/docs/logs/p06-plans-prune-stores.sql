-- Throwaway: company ...c9 with 300 stores, 2,000 activities each (600k), in p05_plans.
\timing on
BEGIN;
INSERT INTO attribution_tenants(company_id,version,state,changed_at) VALUES('00000000-0000-0000-0000-0000000000c9',1,'active',clock_timestamp()) ON CONFLICT DO NOTHING;
INSERT INTO attribution_stores(id,company_id,name,timezone)
  SELECT ('00000000-0000-0000-0009-'||lpad(to_hex(s),12,'0'))::uuid,'00000000-0000-0000-0000-0000000000c9','S'||s,'UTC' FROM generate_series(1,300) s ON CONFLICT DO NOTHING;
INSERT INTO attribution_activity_types(id,company_id,store_id,name,channel,direction)
  SELECT ('00000000-0000-0000-0019-'||lpad(to_hex(s),12,'0'))::uuid,'00000000-0000-0000-0000-0000000000c9',('00000000-0000-0000-0009-'||lpad(to_hex(s),12,'0'))::uuid,'email.sent','email','outbound' FROM generate_series(1,300) s ON CONFLICT DO NOTHING;
INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name)
  SELECT ('00000000-0000-0000-0029-'||lpad(to_hex(s),12,'0'))::uuid,'00000000-0000-0000-0000-0000000000c9',('00000000-0000-0000-0009-'||lpad(to_hex(s),12,'0'))::uuid,'person','P' FROM generate_series(1,300) s ON CONFLICT DO NOTHING;
INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write)
  SELECT gen_random_uuid(),'00000000-0000-0000-0000-0000000000c9',('00000000-0000-0000-0009-'||lpad(to_hex(s),12,'0'))::uuid,('00000000-0000-0000-0029-'||lpad(to_hex(s),12,'0'))::uuid,('00000000-0000-0000-0019-'||lpad(to_hex(s),12,'0'))::uuid,'email.sent',1,'email','outbound',now()-(i::bigint*3888)*interval '1 second','merchant',gen_random_uuid(),'k'||s||'-'||i,'\x0000000000000000000000000000000000000000000000000000000000000000'::bytea,false
  FROM generate_series(1,300) s, generate_series(1,2000) i;
COMMIT;
ANALYZE attribution_activities;
SET statement_timeout='2s';
\echo === S1 300 stores, nothing eligible (older than 400 days)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c9' AND (t.occurred_at < transaction_timestamp()-interval '400 days') LIMIT 100;
\echo --- repeat
EXPLAIN (ANALYZE, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c9' AND (t.occurred_at < transaction_timestamp()-interval '400 days') LIMIT 100;
\echo === S2 300 stores, a few eligible (older than 89 days)
EXPLAIN (ANALYZE, BUFFERS, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c9' AND (t.occurred_at < transaction_timestamp()-interval '89 days') LIMIT 100;
\echo --- repeat
EXPLAIN (ANALYZE, COSTS OFF) SELECT t.ctid FROM attribution_activities t WHERE t.company_id='00000000-0000-0000-0000-0000000000c9' AND (t.occurred_at < transaction_timestamp()-interval '89 days') LIMIT 100;
