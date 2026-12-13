\set ON_ERROR_STOP on
-- G7 generated volume. Company c1; stores 51 and 52 hold the same shape.
INSERT INTO attribution_tenants(company_id,version,state,changed_at) VALUES('00000000-0000-0000-0000-0000000000c1',1,'active',now());
INSERT INTO attribution_stores(id,company_id,name,timezone) VALUES
 ('00000000-0000-0000-0000-000000000051','00000000-0000-0000-0000-0000000000c1','S1','UTC'),
 ('00000000-0000-0000-0000-000000000052','00000000-0000-0000-0000-0000000000c1','S2','UTC');
CREATE TEMP TABLE st(store uuid, k int);
INSERT INTO st VALUES('00000000-0000-0000-0000-000000000051',1),('00000000-0000-0000-0000-000000000052',2);
-- 10 types per store.
INSERT INTO attribution_activity_types(id,company_id,store_id,name,channel,direction)
SELECT gen_random_uuid(),'00000000-0000-0000-0000-0000000000c1',st.store,t.name,t.channel,t.direction FROM st CROSS JOIN (VALUES
 ('email.sent','email','outbound'),('email.replied','email','inbound'),('meeting.booked','calendar','inbound'),('link.clicked','email','inbound'),
 ('call.made','phone','outbound'),('call.received','phone','inbound'),('note.added','crm','internal'),('demo.held','calendar','inbound'),
 ('quote.sent','email','outbound'),('order.won','crm','internal')) t(name,channel,direction);
-- 100,000 profiles per store, with fixed-index ids.
CREATE TEMP TABLE gp AS SELECT st.store, st.k, i, (lpad(to_hex(st.k),8,'0')||'-0000-4000-8000-'||lpad(to_hex(i),12,'0'))::uuid AS id
  FROM st CROSS JOIN generate_series(1,100000) i;
-- Scramble id order relative to i: ids sort by i here, so use md5 instead.
UPDATE gp SET id = (substr(md5(k::text||':'||i),1,8)||'-'||substr(md5(k::text||':'||i),9,4)||'-4'||substr(md5(k::text||':'||i),14,3)||'-8'||substr(md5(k::text||':'||i),18,3)||'-'||substr(md5(k::text||':'||i),21,12))::uuid;
CREATE INDEX ON gp(store,i);
INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,attributes)
SELECT id,'00000000-0000-0000-0000-0000000000c1',store,'person','P'||i,
  jsonb_strip_nulls(jsonb_build_object('s10','v'||(i%10),'uniq','u'||i,'n1',i%1000,'n2',(i*7919)%100000,'flag',(i%2=0),
    'arr',(SELECT jsonb_agg('a'||((i+j*7)%20)) FROM generate_series(1,1+i%3) j),
    'sparse1',CASE WHEN i%10=0 THEN 'x'||i END,'sparse2',CASE WHEN i%10=5 THEN i END))
FROM gp;
INSERT INTO attribution_profile_tags(company_id,store_id,profile_id,tag)
SELECT '00000000-0000-0000-0000-0000000000c1',store,id,'t'||((i+j*13)%50) FROM gp CROSS JOIN generate_series(1,3) j WHERE j<=i%4;
-- 50 campaigns per store, 2 ads each.
CREATE TEMP TABLE gc AS SELECT st.store, st.k, c, gen_random_uuid() AS id, gen_random_uuid() AS ad1, gen_random_uuid() AS ad2 FROM st CROSS JOIN generate_series(0,49) c;
UPDATE gc SET id='00000000-0000-0000-0000-0000000000a1' WHERE k=1 AND c=0;
INSERT INTO attribution_campaigns(id,company_id,store_id,name,stages,final_stages)
SELECT id,'00000000-0000-0000-0000-0000000000c1',store,'C'||c,ARRAY['s1','s2','s3','s4','s5','gone'],ARRAY['s5'] FROM gc;
INSERT INTO attribution_ads(id,company_id,store_id,campaign_id,name)
SELECT a,'00000000-0000-0000-0000-0000000000c1',store,id,'A' FROM gc CROSS JOIN LATERAL (VALUES(ad1),(ad2)) v(a);
-- 300,000 enrollments per store: 3 per profile, 6,000 per campaign, entries over 90 days.
CREATE TEMP TABLE ge AS SELECT gp.store, gp.i, gp.id AS profile, gc.id AS campaign, CASE WHEN gp.i%2=0 THEN gc.ad1 ELSE gc.ad2 END AS ad,
  gen_random_uuid() AS id, now()-((gp.i*37+j*11)%(90*24))*interval '1 hour' AS entered, 's'||(1+(gp.i+j)%5) AS stage
  FROM gp CROSS JOIN generate_series(0,2) j JOIN gc ON gc.store=gp.store AND gc.c=(gp.i+j*17)%50;
INSERT INTO attribution_enrollments(id,company_id,store_id,campaign_id,profile_id,ad_id,stage,entered_at,stage_changed_at,actor_kind,actor_id)
SELECT id,'00000000-0000-0000-0000-0000000000c1',store,campaign,profile,ad,stage,entered,entered+interval '2 days','merchant',gen_random_uuid() FROM ge;
INSERT INTO attribution_enrollment_stage_changes(company_id,store_id,enrollment_id,campaign_id,profile_id,from_stage,to_stage,changed_at,cause,actor_kind,actor_id)
SELECT '00000000-0000-0000-0000-0000000000c1',store,id,campaign,profile,f,t,entered+d*interval '1 day',CASE WHEN d=0 THEN 'enrollment' ELSE 'manual' END,'merchant',gen_random_uuid()
FROM ge CROSS JOIN LATERAL (VALUES(0,NULL,NULL),(1,NULL,'s1'),(2,'s1',ge.stage)) v(d,f,t) ORDER BY id,d;
INSERT INTO attribution_enrollment_stages_entered(company_id,store_id,campaign_id,enrollment_id,stage,entered_at)
SELECT DISTINCT '00000000-0000-0000-0000-0000000000c1'::uuid,store,campaign,id,s,entered FROM ge CROSS JOIN LATERAL (VALUES('s1'),(ge.stage)) v(s);
-- 1,000,000 activities per store over 90 days; half name a campaign of the profile;
-- link.clicked is a tenth of activities and a tenth of those are scanner-suspected.
INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,campaign_id,campaign_name,properties,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write)
SELECT gen_random_uuid(),'00000000-0000-0000-0000-0000000000c1',gp.store,gp.id,t.id,t.name,1,t.channel,t.direction,
  now()-(n%(90*24*60))*interval '1 minute',
  CASE WHEN n%2=0 THEN gc.id END, CASE WHEN n%2=0 THEN 'C' END,
  CASE WHEN t.name='link.clicked' THEN jsonb_build_object('scanner_suspected',(n/10)%10=0,'scanner_rule',1) ELSE '{}'::jsonb END,
  'merchant',gen_random_uuid(),'g:'||n,decode(repeat('00',32),'hex'),n%1000=0
FROM st CROSS JOIN generate_series(1,1000000) n
JOIN gp ON gp.store=st.store AND gp.i=1+(n::bigint*7919)%100000
JOIN gc ON gc.store=st.store AND gc.c=(gp.i+(n%3)*17)%50
JOIN attribution_activity_types t ON t.company_id='00000000-0000-0000-0000-0000000000c1' AND t.store_id=st.store AND t.name=(ARRAY['email.sent','email.replied','meeting.booked','link.clicked','call.made','call.received','note.added','demo.held','quote.sent','order.won'])[1+n%10];
VACUUM ANALYZE;
SELECT 'profiles',count(*) FROM attribution_profiles UNION ALL SELECT 'tags',count(*) FROM attribution_profile_tags
UNION ALL SELECT 'activities',count(*) FROM attribution_activities UNION ALL SELECT 'enrollments',count(*) FROM attribution_enrollments
UNION ALL SELECT 'history',count(*) FROM attribution_enrollment_stage_changes UNION ALL SELECT 'cohort a1',count(*) FROM attribution_enrollments WHERE campaign_id='00000000-0000-0000-0000-0000000000a1';
