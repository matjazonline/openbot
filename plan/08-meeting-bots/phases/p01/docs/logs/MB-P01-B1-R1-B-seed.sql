-- Synthetic reviewer fixture based on the author's disposable claim case.
PREPARE meeting_receipt_insert (uuid,uuid,text,bytea,uuid,uuid,timestamptz,boolean,text) AS INSERT INTO meeting_webhook_receipts
             (company_id,provider_account_id,event_id,payload_sha256,provider_session_id,
              provider_request_id,event_at,capture_ended,kind,expires_at)
         SELECT settings.company_id,settings.provider_account_id,$3,$4,$5,$6,$7,$8,$9,
            clock_timestamp() + interval '20 minutes'
         FROM company_meeting_settings AS settings WHERE (settings.company_id,settings.provider_account_id)=($1,$2)
         FOR KEY SHARE OF settings
         ON CONFLICT (company_id,provider_account_id,event_id) DO NOTHING RETURNING id;
BEGIN;

INSERT INTO users (id,username,email) VALUES ('00000000-0000-4000-8000-000000000001','meeting-smoke','meeting-smoke@example.test');
INSERT INTO companies(id,user_id,name,slug) VALUES
    ('00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000001','Meeting smoke','meeting-smoke');
INSERT INTO departments (id,company_id,name,slug,is_root,icon,created_by) VALUES
('00000000-0000-4000-8000-000000000008','00000000-0000-4000-8000-000000000002','Meeting smoke','meeting-smoke',
true,'building','{"actor_type":"system","actor_id":null,"actor_name":"System"}');
INSERT INTO principals(id,company_id,kind,user_id,display_label) VALUES
('00000000-0000-4000-8000-000000000009','00000000-0000-4000-8000-000000000002','person',
'00000000-0000-4000-8000-000000000001','Fixture principal');
INSERT INTO department_members(company_id,department_id,principal_id,access_level) VALUES
('00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000008','00000000-0000-4000-8000-000000000009',9);
INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES
('00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000008','00000000-0000-4000-8000-000000000009','owner');
INSERT INTO company_meeting_settings(company_id,provider_account_id,provider_kind,encrypted_provider_api_key,encrypted_webhook_secret,enabled)
    VALUES ('00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000003',
        'recall','ciphertext','ciphertext',true);
INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,meeting_title,consent_confirmed_at,
    consent_confirmed_by_user_id,visibility,access_level,platform,encrypted_join_url,capture_reserved_at)
    VALUES ('00000000-0000-4000-8000-000000000004','00000000-0000-4000-8000-000000000002',
    '00000000-0000-4000-8000-000000000001','remote_bot','scheduled','Fixture',CURRENT_TIMESTAMP,
    '00000000-0000-4000-8000-000000000001','private_requester',1,'zoom','ciphertext',CURRENT_TIMESTAMP);
SELECT set_config('openbot.meeting_audit_actor','00000000-0000-4000-8000-000000000005',true),
       set_config('openbot.meeting_audit_actor_kind','worker',true);
UPDATE meeting_sessions SET status='dispatching',
    provider_account_id='00000000-0000-4000-8000-000000000003',
    provider_request_id='00000000-0000-4000-8000-000000000006',
    provider_dispatched_at=clock_timestamp(), capture_deadline_at=clock_timestamp()+interval '60 seconds'
    WHERE id='00000000-0000-4000-8000-000000000004';
EXECUTE meeting_receipt_insert(
    '00000000-0000-4000-8000-000000000002','00000000-0000-4000-8000-000000000003','fixture-event',
    decode(repeat('00',32),'hex'),'00000000-0000-4000-8000-000000000007',
    '00000000-0000-4000-8000-000000000006',clock_timestamp(),true,'ready');
DO $$
BEGIN
    IF (SELECT count(*) FROM meeting_audit WHERE action = 'meeting.dispatching'
        AND actor_kind = 'worker' AND actor_id = '00000000-0000-4000-8000-000000000005') <> 1
        OR (SELECT count(*) FROM meeting_webhook_receipts WHERE state = 'pending') <> 1 THEN
        RAISE EXCEPTION 'expected production receipt and dispatch audit write';
    END IF;
    BEGIN
        UPDATE meeting_audit SET actor_kind='database', actor_id=NULL;
        RAISE EXCEPTION 'direct audit DML must fail';
    EXCEPTION
        WHEN check_violation THEN NULL;
    END;
    BEGIN
        DELETE FROM companies WHERE id='00000000-0000-4000-8000-000000000002';
        RAISE EXCEPTION 'parent deletion must retain open custody';
    EXCEPTION
        WHEN check_violation THEN NULL;
    END;
END $$;
COMMIT;
