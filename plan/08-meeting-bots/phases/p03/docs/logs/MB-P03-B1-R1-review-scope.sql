BEGIN;
CREATE TABLE public.workflow_runs(company_id uuid,id uuid,actor_id uuid,lineage_root_run_id uuid);
CREATE TABLE public.workflow_run_meetings(company_id uuid,run_id uuid,meeting_session_id uuid,publication_generation bigint);
-- The only publication is inaccessible. Deliberately isolate the production dependency selectors.
CREATE FUNCTION public.meeting_publication_reader(uuid,uuid,bigint,uuid) RETURNS boolean LANGUAGE sql AS 'SELECT false';
CREATE FUNCTION public.meeting_run_has_publication(tenant uuid, run_id uuid)
RETURNS boolean LANGUAGE sql STABLE SET search_path=pg_catalog,public AS $$
    SELECT EXISTS(
        SELECT 1 FROM public.workflow_runs AS run
        JOIN public.workflow_run_meetings AS witness ON witness.company_id=run.company_id
          AND witness.run_id IN (run.id,run.lineage_root_run_id)
        WHERE (run.company_id,run.id)=(tenant,run_id)
    )
$$;

CREATE FUNCTION public.meeting_run_publications_live(tenant uuid, run_id uuid, viewer uuid DEFAULT NULL)
RETURNS boolean LANGUAGE sql STABLE SET search_path=pg_catalog,public AS $$
    SELECT NOT EXISTS(
        SELECT 1 FROM public.workflow_runs AS run
        JOIN public.workflow_run_meetings AS witness ON witness.company_id=run.company_id
          AND witness.run_id IN (run.id,run.lineage_root_run_id)
        WHERE (run.company_id,run.id)=(tenant,run_id)
          AND NOT public.meeting_publication_reader(witness.company_id,witness.meeting_session_id,witness.publication_generation,
                 COALESCE(viewer,run.actor_id))
    )
$$;
SELECT gen_random_uuid() AS tenant,gen_random_uuid() AS affected,gen_random_uuid() AS sibling,gen_random_uuid() AS child \gset
INSERT INTO workflow_runs VALUES(:'tenant',:'affected',gen_random_uuid(),:'affected'),(:'tenant',:'sibling',gen_random_uuid(),:'sibling'),(:'tenant',:'child',gen_random_uuid(),:'affected');
INSERT INTO workflow_run_meetings VALUES(:'tenant',:'affected',gen_random_uuid(),1);
SELECT CASE r.id WHEN :'affected' THEN 'affected' WHEN :'sibling' THEN 'sibling' ELSE 'child' END AS requested,
 meeting_run_has_publication(r.company_id,r.id) AS has_publication, meeting_run_publications_live(r.company_id,r.id) AS is_live
 FROM workflow_runs AS r ORDER BY requested;
ROLLBACK;
