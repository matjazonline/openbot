//! Managed cleanup uses the existing administrator's ownership boundary. It does
//! not issue runtime grants or make expired content visible to model clients.
use super::*;

impl PgStore {
    pub(super) async fn list_subject_once(
        &self,
        actor: Actor,
        request: &SubjectListRequest,
    ) -> TxResult<SubjectPage> {
        let mut tx = self.begin().await?;
        lock_actor(&mut tx, actor).await?;
        let tenant = lock_tenant(&mut tx, actor, &request.tenant, TenantLock::Share).await?;
        let namespace = sqlx::query_scalar!(
            "SELECT id FROM namespaces WHERE tenant_id=$1 AND external_id=$2 FOR SHARE",
            tenant.id,
            request.namespace
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| TxError::Service(ServiceError::not_found()))?;
        let limit = i64::from(request.limit) + 1;
        let rows = sqlx::query!(
            "SELECT id,revision,access_level::smallint AS access_level FROM observations
            WHERE tenant_id=$1 AND namespace_id=$2 AND subject=$3 AND ($4::uuid IS NULL OR id>$4)
            ORDER BY id LIMIT $5",
            tenant.id,
            namespace,
            request.subject,
            request.after,
            limit
        )
        .fetch_all(&mut *tx)
        .await?;
        let more = rows.len() > usize::from(request.limit);
        let mut items = Vec::new();
        for row in rows.into_iter().take(usize::from(request.limit)) {
            items.push(SubjectObservation {
                observation_id: row.id,
                revision: row.revision,
                access_level: level(row.access_level)?
                    .ok_or_else(|| stored("Subject observation level is missing"))?,
            });
        }
        let next_after = if more {
            items.last().map(|item| item.observation_id)
        } else {
            None
        };
        tx.commit().await?;
        Ok(SubjectPage { items, next_after })
    }

    pub(super) async fn delete_subject_once(
        &self,
        actor: Actor,
        request: &SubjectDeleteRequest,
    ) -> TxResult<SubjectDeleted> {
        let mut tx = self.begin().await?;
        lock_actor(&mut tx, actor).await?;
        let tenant = lock_tenant(&mut tx, actor, &request.tenant, TenantLock::Share).await?;
        // Saves hold SHARE on this exact namespace. No delete can cross an
        // admitted save or another purger, and no lock is acquired in reverse order.
        let namespace = sqlx::query_scalar!(
            "SELECT id FROM namespaces WHERE tenant_id=$1 AND external_id=$2 FOR NO KEY UPDATE",
            tenant.id,
            request.namespace
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| TxError::Service(ServiceError::not_found()))?;
        let mut deleted = sqlx::query_scalar!(
            "DELETE FROM observations WHERE tenant_id=$1 AND namespace_id=$2
            AND subject=$3 AND id=ANY($4) RETURNING id",
            tenant.id,
            namespace,
            request.subject,
            &request.observation_ids
        )
        .fetch_all(&mut *tx)
        .await?;
        deleted.sort_unstable();
        audit(
            &mut tx,
            Some(tenant.id),
            actor,
            "observation.subject_delete",
            "namespace",
            &request.namespace,
            "ok",
            serde_json::json!({"subject":request.subject,"deleted":deleted.len()}),
        )
        .await?;
        tx.commit().await?;
        Ok(SubjectDeleted { deleted })
    }
}

impl PgStore {
    pub(super) async fn erase_meeting_once(
        &self,
        actor: Actor,
        request: &EraseMeetingRequest,
    ) -> TxResult<EraseMeetingReceipt> {
        let mut tx = self.begin().await?;
        lock_actor(&mut tx, actor).await?;
        // Service writers, settlement and the index owner first acquire tenant share.
        let tenant = lock_tenant(
            &mut tx,
            actor,
            &request.tenant.to_string(),
            TenantLock::NoKeyUpdate,
        )
        .await?;
        let source = format!("openbots.meeting:{}", request.meeting);
        let already_done: bool = sqlx::query_scalar(
            "INSERT INTO meeting_source_tombstones(tenant_id,source_ref) VALUES($1,$2)
             ON CONFLICT(tenant_id,source_ref) DO UPDATE SET source_ref=excluded.source_ref
             RETURNING finished_at IS NOT NULL",
        )
        .bind(tenant.id)
        .bind(&source)
        .fetch_one(&mut *tx)
        .await?;
        if already_done {
            tx.commit().await?;
            return Ok(EraseMeetingReceipt {
                tenant: request.tenant,
                meeting: request.meeting,
                complete: true,
            });
        }
        let operations: Vec<Uuid> = sqlx::query_scalar(
            "SELECT DISTINCT operation.id FROM generation_operations AS operation
             JOIN generation_operation_sources AS input
                ON (input.tenant_id,input.operation_id)=(operation.tenant_id,operation.id)
             JOIN sources AS source ON (source.tenant_id,source.id)=(input.tenant_id,input.source_id)
             WHERE operation.tenant_id=$1 AND source.external_ref=$2 AND operation.finished_at IS NULL
             ORDER BY operation.id LIMIT 30",
        )
        .bind(tenant.id).bind(&source).fetch_all(&mut *tx).await?;
        for operation in operations {
            cancel_operations(
                &mut tx,
                tenant.id,
                CancelScope::Operation(operation),
                "meeting_erased",
            )
            .await?;
        }
        sqlx::query(
            "DELETE FROM observations AS observation USING (
                 SELECT observation_id FROM meeting_observation_sources
                 WHERE (tenant_id,source_ref)=($1,$2) ORDER BY observation_id LIMIT 100
             ) AS target WHERE (observation.tenant_id,observation.id)=($1,target.observation_id)",
        )
        .bind(tenant.id)
        .bind(&source)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "WITH finished AS (
                 SELECT DISTINCT operation.id FROM generation_operations AS operation
                 JOIN generation_operation_sources AS input
                   ON (input.tenant_id,input.operation_id)=(operation.tenant_id,operation.id)
                 JOIN sources AS source ON (source.tenant_id,source.id)=(input.tenant_id,input.source_id)
                 WHERE operation.tenant_id=$1 AND source.external_ref=$2
                   AND operation.finished_at IS NOT NULL AND operation.request IS NOT NULL
                 ORDER BY operation.id LIMIT 100
             ) UPDATE generation_operations AS operation SET request=NULL,inputs_nulled_at=clock_timestamp()
               FROM finished WHERE (operation.tenant_id,operation.id)=($1,finished.id)",
        )
        .bind(tenant.id).bind(&source).execute(&mut *tx).await?;
        sqlx::query(
            "WITH completed AS (
                 SELECT input.operation_id,input.source_id FROM generation_operation_sources AS input
                 JOIN sources AS source ON (source.tenant_id,source.id)=(input.tenant_id,input.source_id)
                 JOIN generation_operations AS operation
                   ON (operation.tenant_id,operation.id)=(input.tenant_id,input.operation_id)
                 WHERE input.tenant_id=$1 AND source.external_ref=$2
                   AND operation.finished_at IS NOT NULL AND operation.request IS NULL
                 ORDER BY input.operation_id,input.source_id LIMIT 100
             ) DELETE FROM generation_operation_sources AS input USING completed
                WHERE (input.tenant_id,input.operation_id,input.source_id)=($1,completed.operation_id,completed.source_id)",
        )
        .bind(tenant.id).bind(&source).execute(&mut *tx).await?;
        sqlx::query(
            "WITH removable AS (
                 SELECT id FROM sources AS source WHERE (source.tenant_id,source.external_ref)=($1,$2)
                  AND NOT EXISTS(SELECT 1 FROM generation_operation_sources AS input
                    WHERE (input.tenant_id,input.source_id)=(source.tenant_id,source.id))
                  AND NOT EXISTS(SELECT 1 FROM observation_links AS link
                    WHERE (link.tenant_id,link.source_id)=(source.tenant_id,source.id))
                 ORDER BY id LIMIT 100
             ) DELETE FROM sources AS source USING removable WHERE (source.tenant_id,source.id)=($1,removable.id)",
        )
        .bind(tenant.id).bind(&source).execute(&mut *tx).await?;
        let complete = sqlx::query(
            "UPDATE meeting_source_tombstones SET finished_at=clock_timestamp()
             WHERE (tenant_id,source_ref)=($1,$2) AND finished_at IS NULL
               AND NOT EXISTS(SELECT 1 FROM sources WHERE (tenant_id,external_ref)=($1,$2))
               AND NOT EXISTS(SELECT 1 FROM meeting_observation_sources WHERE (tenant_id,source_ref)=($1,$2))",
        )
        .bind(tenant.id).bind(&source).execute(&mut *tx).await?.rows_affected() != 0;
        if complete {
            audit(
                &mut tx,
                Some(tenant.id),
                actor,
                "meeting.source_erased",
                "source",
                &source,
                "ok",
                serde_json::json!({}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(EraseMeetingReceipt {
            tenant: request.tenant,
            meeting: request.meeting,
            complete,
        })
    }
}
