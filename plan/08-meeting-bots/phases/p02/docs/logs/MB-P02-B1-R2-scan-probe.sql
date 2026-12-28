BEGIN;
SELECT gen_random_uuid() AS actor,gen_random_uuid() AS poisoned_company,gen_random_uuid() AS healthy_company,
    gen_random_uuid() AS poisoned,gen_random_uuid() AS healthy \gset
INSERT INTO users (id,username,email) VALUES(:'actor','scan_probe','scan_probe@example.test');
INSERT INTO companies(id,user_id,name,slug) VALUES
    (:'poisoned_company',:'actor','Poisoned rule','poisoned-rule'),(:'healthy_company',:'actor','Healthy rule','healthy-rule');
INSERT INTO company_meeting_settings(company_id,enabled,remote_enabled,provider_account_id,provider_kind,encrypted_provider_api_key,encrypted_webhook_secret)
SELECT id,true,true,gen_random_uuid(),'recall','opaque-fixture-key','opaque-fixture-hook'
FROM companies WHERE id IN (:'poisoned_company',:'healthy_company');
INSERT INTO meeting_calendar_rules(id,company_id,user_id,integration_account_id,use_grant_id,account_authorization,grant_revision,
    calendar_provider,calendar_id,access_level,default_visibility,consent_confirmed_at,enabled,attempts,lease_owner,lease_execution,lease_expires_at)
VALUES
    (:'poisoned',:'poisoned_company',:'actor',gen_random_uuid(),gen_random_uuid(),1,1,'google_calendar','primary',0,'private_requester',clock_timestamp(),true,
    8,gen_random_uuid(),gen_random_uuid(),clock_timestamp()-interval '10 seconds'),
    (:'healthy',:'healthy_company',:'actor',gen_random_uuid(),gen_random_uuid(),1,1,'microsoft_outlook','primary',0,'private_requester',clock_timestamp(),true,0,NULL,NULL,NULL);
WITH exhausted AS (
                SELECT rule.id FROM meeting_calendar_rules AS rule
                WHERE rule.enabled AND rule.attempts>=8
                    AND ((rule.lease_execution IS NULL AND rule.next_sync_at<=clock_timestamp())
                        OR rule.lease_expires_at<=clock_timestamp())
                ORDER BY COALESCE(rule.lease_expires_at,rule.next_sync_at),rule.id
                LIMIT 1 FOR UPDATE OF rule SKIP LOCKED
            ), retired AS (
                UPDATE meeting_calendar_rules AS rule SET enabled=false,configuration_revision=NULL,
                    lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
                FROM exhausted WHERE rule.id=exhausted.id
            ), ready AS (
                SELECT rule.id FROM meeting_calendar_rules AS rule
                JOIN company_meeting_settings AS settings ON settings.company_id=rule.company_id
                WHERE rule.enabled AND settings.enabled AND settings.remote_enabled AND rule.attempts<8
                  AND ((rule.lease_execution IS NULL AND rule.next_sync_at<=clock_timestamp())
                    OR rule.lease_expires_at<=clock_timestamp())
                ORDER BY COALESCE(rule.lease_expires_at,rule.next_sync_at),rule.id
                LIMIT 1 FOR UPDATE OF rule SKIP LOCKED
            ) UPDATE meeting_calendar_rules AS rule SET attempts=attempts+1,lease_owner=gen_random_uuid(),
                  lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
              FROM ready WHERE rule.id=ready.id
              RETURNING rule.id,rule.company_id,rule.lease_owner,rule.lease_execution,rule.lease_expires_at,
                        rule.rule_revision,clock_timestamp() AS starts_at
;
SELECT id=:'poisoned' AS poisoned,enabled,attempts,configuration_revision,lease_execution IS NOT NULL AS claimed
    FROM meeting_calendar_rules WHERE id IN (:'poisoned',:'healthy') ORDER BY poisoned DESC;
ROLLBACK;
