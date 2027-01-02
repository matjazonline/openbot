CREATE TABLE a3_r51_lane_samples (
    endpoint text NOT NULL,
    credential bytea NOT NULL,
    charged bigint NOT NULL,
    worker_held bigint NOT NULL,
    request_held bigint NOT NULL,
    worker_rows bigint NOT NULL,
    logical_owners bigint NOT NULL,
    request_keys bigint NOT NULL
);

CREATE FUNCTION a3_r51_capture_lane(seen_endpoint text, seen_credential bytea) RETURNS void
LANGUAGE sql AS $$
    WITH stamp AS MATERIALIZED (SELECT statement_timestamp() AS checked),
    worker AS MATERIALIZED (
        SELECT q.ticket,q.joint_order,q.authority_size,q.authority_used,q.turn_expires_at
        FROM workflow_mcp_review_tickets q
        WHERE q.deadline>(SELECT checked FROM stamp)
    ),
    requests AS MATERIALIZED (
        SELECT r.company_id,r.id,r.turn_expires_at
        FROM workflow_mcp_protected_requests r
        WHERE r.deadline>(SELECT checked FROM stamp)
    )
    INSERT INTO a3_r51_lane_samples
    SELECT seen_endpoint,seen_credential,
        (SELECT count(*) FROM workflow_mcp_review_debits d
         WHERE (d.endpoint,d.credential)=(seen_endpoint,seen_credential)
           AND d.retain_until>(SELECT checked FROM stamp)),
        (SELECT coalesce(sum(q.authority_size-q.authority_used),0) FROM workflow_mcp_review_tickets q
         WHERE (q.endpoint,q.credential)=(seen_endpoint,seen_credential)
           AND q.turn_expires_at>(SELECT checked FROM stamp)),
        (SELECT count(*) FROM workflow_mcp_protected_request_uses u
         JOIN requests r ON (u.company_id,u.request_id)=(r.company_id,r.id)
         WHERE (u.endpoint,u.credential)=(seen_endpoint,seen_credential) AND u.charged_debit IS NULL
           AND r.turn_expires_at>(SELECT checked FROM stamp)),
        (SELECT count(*) FROM worker),
        (SELECT count(DISTINCT coalesce(joint_order,ticket)) FROM worker) + (SELECT count(*) FROM requests),
        (SELECT count(*) FROM workflow_mcp_protected_request_keys k
         JOIN requests r ON (k.company_id,k.request_id)=(r.company_id,r.id));
$$;

CREATE FUNCTION a3_r51_capture_worker_or_debit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM a3_r51_capture_lane(NEW.endpoint,NEW.credential);
    RETURN NULL;
END $$;

CREATE FUNCTION a3_r51_capture_request() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM a3_r51_capture_lane(k.endpoint,k.credential)
    FROM workflow_mcp_protected_request_keys k
    WHERE (k.company_id,k.request_id)=(NEW.company_id,NEW.id);
    RETURN NULL;
END $$;

-- Audit the final transaction state once held seats become funded positions.
-- An immediate debit trigger would count a still-unlinked request use twice.
CREATE CONSTRAINT TRIGGER a3_r51_worker_grant AFTER UPDATE ON workflow_mcp_review_tickets
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
WHEN (OLD.turn_id IS NULL AND NEW.turn_id IS NOT NULL)
EXECUTE FUNCTION a3_r51_capture_worker_or_debit();

CREATE CONSTRAINT TRIGGER a3_r51_physical_queue AFTER INSERT ON workflow_mcp_review_tickets
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
EXECUTE FUNCTION a3_r51_capture_worker_or_debit();

CREATE CONSTRAINT TRIGGER a3_r51_request_grant AFTER UPDATE ON workflow_mcp_protected_requests
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
WHEN (OLD.generation IS NULL AND NEW.generation IS NOT NULL)
EXECUTE FUNCTION a3_r51_capture_request();

CREATE CONSTRAINT TRIGGER a3_r51_paid_debit AFTER INSERT ON workflow_mcp_review_debits
DEFERRABLE INITIALLY DEFERRED FOR EACH ROW
EXECUTE FUNCTION a3_r51_capture_worker_or_debit();
