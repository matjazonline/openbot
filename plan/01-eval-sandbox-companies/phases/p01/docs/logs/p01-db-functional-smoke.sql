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
    IF actual IS DISTINCT FROM 3 THEN RAISE EXCEPTION 'owner must be capped to level three'; END IF;
    IF EXISTS (SELECT 1 FROM membership_of(owner_id,attempt_id)) THEN RAISE EXCEPTION 'attempt interactive admission'; END IF;
    BEGIN
        UPDATE sandbox_companies SET expires_at=statement_timestamp()+INTERVAL '8 days' WHERE company_id=sandbox_id;
        RAISE EXCEPTION 'interactive sandbox exceeded its seven-day limit';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_companies_ttl' THEN RAISE; END IF;
    END;
    BEGIN
        UPDATE sandbox_companies SET expires_at=statement_timestamp()+INTERVAL '61 minutes' WHERE company_id=attempt_id;
        RAISE EXCEPTION 'attempt exceeded its one-hour limit';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_companies_ttl' THEN RAISE; END IF;
    END;
    SELECT id INTO root_id FROM departments WHERE company_id=sandbox_id AND is_root;
    SELECT id INTO source_root FROM departments WHERE company_id=source_id AND is_root;
    IF default_unit(owner_id,sandbox_id) IS DISTINCT FROM root_id THEN RAISE EXCEPTION 'sandbox owner default unit'; END IF;
    IF EXISTS (SELECT 1 FROM attribution_company_lifecycles WHERE company_id IN (sandbox_id,attempt_id)) THEN
        RAISE EXCEPTION 'sandbox entered production attribution'; END IF;

    INSERT INTO principals (id,company_id,kind,user_id,display_label) VALUES
        (operator_principal,source_id,'person',operator_id,'Active operator');
    INSERT INTO department_members (company_id,department_id,principal_id,access_level)
    VALUES (source_id,source_root,operator_principal,3);
    INSERT INTO department_roles (company_id,department_id,principal_id,role)
    VALUES (source_id,source_root,operator_principal,'admin');
    IF NOT sandbox_operator_allowed(operator_id,sandbox_id) THEN RAISE EXCEPTION 'eligible admin cannot enter'; END IF;
    DELETE FROM department_roles WHERE company_id=source_id AND principal_id=operator_principal AND role='admin';
    IF sandbox_operator_allowed(operator_id,sandbox_id) THEN RAISE EXCEPTION 'demotion did not revoke eligibility'; END IF;

    SELECT principal_id INTO owner_principal FROM membership_of(owner_id,source_id);
    SELECT principal_id INTO foreign_principal FROM membership_of(foreign_user,foreign_id);
    INSERT INTO principals (id,company_id,kind,display_label) VALUES (standin_id,sandbox_id,'standin','Smoke stand-in');
    BEGIN
        INSERT INTO sandbox_standins (company_id,principal_id,source_company_id,source_principal_id)
        VALUES (sandbox_id,standin_id,source_id,foreign_principal);
        RAISE EXCEPTION 'mapping accepted foreign principal';
    EXCEPTION WHEN foreign_key_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_standins_source_principal_fk' THEN RAISE; END IF;
    END;
    BEGIN
        INSERT INTO sandbox_standins (company_id,principal_id,source_company_id,source_principal_id)
        VALUES (sandbox_id,standin_id,foreign_id,foreign_principal);
        RAISE EXCEPTION 'mapping accepted foreign source';
    EXCEPTION WHEN foreign_key_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_standins_lifecycle_fk' THEN RAISE; END IF;
    END;
    INSERT INTO principals (id,company_id,kind,display_label)
    VALUES (sibling_standin,attempt_id,'standin','Other sandbox stand-in');
    BEGIN
        INSERT INTO sandbox_standins (company_id,principal_id,source_company_id,source_principal_id)
        VALUES (sandbox_id,sibling_standin,source_id,owner_principal);
        RAISE EXCEPTION 'mapping accepted stand-in of another sandbox';
    EXCEPTION WHEN foreign_key_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_standins_principal_fk' THEN RAISE; END IF;
    END;
    INSERT INTO sandbox_standins (company_id,principal_id,source_company_id,source_principal_id)
    VALUES (sandbox_id,standin_id,source_id,owner_principal);
    INSERT INTO department_members (company_id,department_id,principal_id,access_level)
    VALUES (sandbox_id,root_id,standin_id,9);
    INSERT INTO department_roles (company_id,department_id,principal_id,role)
    VALUES (sandbox_id,root_id,standin_id,'admin'), (sandbox_id,root_id,standin_id,'reviewer');
    IF notification_principal_can_view(sandbox_id,NULL,standin_id) THEN RAISE EXCEPTION 'stand-in is a notification target'; END IF;

    BEGIN
        INSERT INTO knowledge_documents (id,company_id,unit_id,name,access_level,content,content_sha256,uploaded_by)
        VALUES (gen_random_uuid(),sandbox_id,root_id,'Smoke',4,'text',sha256(convert_to('text','UTF8')),owner_id);
        RAISE EXCEPTION 'above-ceiling knowledge write succeeded';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_content_ceiling' THEN RAISE; END IF;
    END;
    INSERT INTO knowledge_documents (id,company_id,unit_id,name,access_level,content,content_sha256,uploaded_by)
    VALUES (gen_random_uuid(),sandbox_id,root_id,'Smoke',3,'text',sha256(convert_to('text','UTF8')),owner_id);
    BEGIN
        UPDATE sandbox_companies SET access_level_ceiling=4 WHERE company_id=sandbox_id;
        RAISE EXCEPTION 'published ceiling was mutable';
    EXCEPTION WHEN check_violation THEN
        GET STACKED DIAGNOSTICS violated = CONSTRAINT_NAME;
        IF violated <> 'sandbox_companies_lifecycle_update' THEN RAISE; END IF;
    END;
END $$;
SET CONSTRAINTS ALL IMMEDIATE;
ROLLBACK;
