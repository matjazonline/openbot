BEGIN;
CREATE FUNCTION pg_temp.company_with_root(owner_id uuid, chosen_kind text, source_id uuid, chosen_slug text)
RETURNS uuid LANGUAGE plpgsql AS $$
DECLARE tenant uuid := gen_random_uuid(); root_id uuid := gen_random_uuid(); owner_principal uuid := gen_random_uuid();
BEGIN
    INSERT INTO companies (id,user_id,name,slug,kind,source_company_id)
    VALUES (tenant,owner_id,chosen_slug,chosen_slug,chosen_kind,source_id);
    IF chosen_kind <> 'production' THEN
        INSERT INTO sandbox_companies (company_id,kind,source_company_id,created_by_user_id,label,
                                       access_level_ceiling,expires_at,status)
        VALUES (tenant,chosen_kind,source_id,owner_id,chosen_slug,3,
                statement_timestamp() + INTERVAL '30 minutes','creating');
    END IF;
    INSERT INTO departments (id,company_id,name,slug,is_root,icon,created_by)
    VALUES (root_id,tenant,chosen_slug,chosen_slug,true,'building',
            '{"actor_type":"system","actor_id":null,"actor_name":"System"}');
    INSERT INTO principals (id,company_id,kind,user_id,display_label)
    VALUES (owner_principal,tenant,'person',owner_id,'Smoke owner');
    INSERT INTO department_members (company_id,department_id,principal_id,access_level)
    VALUES (tenant,root_id,owner_principal,9);
    INSERT INTO department_roles (company_id,department_id,principal_id,role)
    VALUES (tenant,root_id,owner_principal,'owner');
    RETURN tenant;
END $$;

DO $$
DECLARE owner_id uuid := gen_random_uuid(); foreign_user uuid := gen_random_uuid();
    operator_id uuid := gen_random_uuid(); operator_principal uuid := gen_random_uuid();
    source_id uuid; foreign_id uuid; sandbox_id uuid; attempt_id uuid; root_id uuid;
    source_root uuid; owner_principal uuid; foreign_principal uuid; standin_id uuid := gen_random_uuid();
    sibling_standin uuid := gen_random_uuid(); actual smallint; violated text;
BEGIN
    INSERT INTO users (id,username,email,password_hash) VALUES
        (owner_id,'smoke-owner','smoke-owner@example.test','hash'),
        (foreign_user,'smoke-neutral','smoke-neutral@example.test','hash'),
        (operator_id,'smoke-operator','smoke-operator@example.test','hash');
    source_id := pg_temp.company_with_root(owner_id,'production',NULL,'smoke-source');
    foreign_id := pg_temp.company_with_root(foreign_user,'production',NULL,'smoke-foreign');
    sandbox_id := pg_temp.company_with_root(owner_id,'eval_sandbox',source_id,'sbx-smoke');
    attempt_id := pg_temp.company_with_root(owner_id,'eval_attempt',source_id,'sbx-attempt');
    IF EXISTS (SELECT 1 FROM membership_of(owner_id,sandbox_id)) THEN RAISE EXCEPTION 'creating admission'; END IF;
    UPDATE sandbox_companies SET status='ready' WHERE company_id IN (sandbox_id,attempt_id);
    SELECT content_access_level INTO actual FROM membership_of(owner_id,sandbox_id) WHERE role='owner' AND access_level=9;
    FOR sandbox_id, owner_principal IN SELECT p.company_id, p.id FROM principals AS p JOIN sandbox_companies AS s USING (company_id) WHERE p.user_id=owner_id LOOP
        UPDATE sandbox_companies SET status='deleting' WHERE company_id=sandbox_id AND kind='eval_sandbox';
        RAISE NOTICE 'kind %, membership %, direct view %, direct inbox %, direct participate %, target visibility %',
            (SELECT kind FROM sandbox_companies WHERE company_id=sandbox_id),
            EXISTS (SELECT 1 FROM membership_of(owner_id,sandbox_id)),
            principal_direct_can_view(sandbox_id,owner_principal,owner_principal),
            direct_inbox_can_open(sandbox_id,owner_principal,owner_principal),
            principal_direct_can_participate(sandbox_id,owner_principal,owner_principal,NULL),
            notification_target_can_view(sandbox_id,NULL,owner_principal,NULL,owner_principal);
    END LOOP;
END $$;
SET CONSTRAINTS ALL IMMEDIATE;
ROLLBACK;
