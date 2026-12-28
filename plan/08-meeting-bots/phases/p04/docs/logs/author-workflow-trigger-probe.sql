BEGIN;
CREATE TEMP TABLE execution_probe (LIKE public.workflow_executions INCLUDING DEFAULTS);
CREATE TRIGGER execution_probe_guard BEFORE UPDATE ON execution_probe FOR EACH ROW
    EXECUTE FUNCTION public.preserve_workflow_execution_facts();
INSERT INTO execution_probe(company_id,run_id,id,step_id,activation)
VALUES ('b7400000-0000-0000-0000-000000000001','b7400000-0000-0000-0000-000000000002',
        'b7400000-0000-0000-0000-000000000003','read',1);
UPDATE execution_probe SET frozen_inputs='{"ordinary":"loaded"}',activated_at=clock_timestamp();
UPDATE execution_probe SET committed_output='{"ordinary":"kept"}',completed_at=clock_timestamp();
DO $$
BEGIN
    BEGIN
        UPDATE execution_probe SET frozen_inputs='{}',committed_output='{}';
        RAISE EXCEPTION 'ordinary frozen inputs should remain immutable';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE 'ordinary activation and completion passed. Unowned erasure failed closed.';
    END;
END $$;
CREATE TEMP TABLE call_result_probe (LIKE public.workflow_channel_call_results INCLUDING DEFAULTS);
CREATE TRIGGER call_result_probe_guard BEFORE UPDATE ON call_result_probe FOR EACH ROW
    EXECUTE FUNCTION public.guard_workflow_channel_call_result();
INSERT INTO call_result_probe(company_id,run_id,execution_id,call_id,closure,result,content_level,content_exact)
VALUES ('b7400000-0000-0000-0000-000000000001','b7400000-0000-0000-0000-000000000002',
        'b7400000-0000-0000-0000-000000000003','b7400000-0000-0000-0000-000000000004','error','{"error":"sealed"}',0,true);
DO $$
BEGIN
    BEGIN
        UPDATE call_result_probe SET result='{"error":"meeting_erased"}';
        RAISE EXCEPTION 'ordinary channel result should remain immutable';
    EXCEPTION WHEN check_violation THEN
        RAISE NOTICE 'channel call trigger executed. Unowned erasure failed closed.';
    END;
END $$;
ROLLBACK;
