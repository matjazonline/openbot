//! Authoring of channel binding subscriptions for `meeting.completed`.
use super::*;
use crate::adapters::persistence::channel_gate::{
    ChannelGateAccess, ChannelGateKey, acquire_channel_gate_on,
};
use crate::adapters::persistence::company_invite::authority::{
    self as company_level_authority, TeamScope,
};

impl PostgresPersistence {
    pub async fn meeting_trigger_configuration(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        binding: WorkflowBindingId,
    ) -> AppResult<(i64, bool)> {
        let mut tx = self.pool.begin().await?;
        let state = binding_rows::read_binding(&mut tx, company, binding)
            .await?
            .ok_or_else(missing)?;
        management::authorize_association_on(&mut tx, company, actor, state.association).await?;
        let value=sqlx::query_as("SELECT revision,enabled FROM workflow_meeting_triggers WHERE (company_id,binding_id)=($1,$2)")
            .bind(company.as_uuid()).bind(binding.as_uuid()).fetch_optional(&mut *tx).await?.unwrap_or((0,false));
        tx.commit().await?;
        Ok(value)
    }

    pub async fn set_meeting_trigger(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        binding: WorkflowBindingId,
        expected: i64,
        enabled: bool,
    ) -> AppResult<(i64, bool)> {
        let scope = TeamScope {
            company_id: company.as_uuid(),
            actor_id: actor.user_id(),
        };
        let mut tx = company_level_authority::start(&self.pool, scope, None).await?;
        let state = binding_rows::read_binding(&mut tx, company, binding)
            .await?
            .ok_or_else(missing)?;
        let channel = state
            .association
            .target()
            .and_then(|target| target.desk_id())
            .ok_or_else(|| {
                AppError::BadRequest(
                    "A meeting trigger requires a Desk or Room workflow binding".into(),
                )
            })?;
        acquire_channel_gate_on(
            &mut tx,
            ChannelGateKey::new(company.as_uuid(), channel),
            ChannelGateAccess::ChangeSettings,
        )
        .await?;
        let current = binding_rows::read_binding(&mut tx, company, binding)
            .await?
            .ok_or_else(missing)?;
        if state.association != current.association {
            return Err(AppError::Conflict(
                "Meeting binding association changed".into(),
            ));
        }
        let state = current;
        management::authorize_association_on(&mut tx, company, actor, state.association).await?;
        if enabled {
            state.configuration.bundle().compiled().validate_input(&serde_json::json!({"meeting_session_id":Uuid::nil(),"publication_generation":1}))
                .map_err(|_|AppError::BadRequest("Binding input schema does not accept a meeting publication reference".into()))?;
            let count:i64=sqlx::query_scalar("SELECT count(*) FROM workflow_meeting_triggers AS trigger
                JOIN workflow_bindings AS binding ON (binding.company_id,binding.id)=(trigger.company_id,trigger.binding_id)
                WHERE (binding.company_id,binding.channel_id)=($1,$2) AND binding.id<>$3 AND trigger.enabled")
                .bind(company.as_uuid()).bind(channel).bind(binding.as_uuid()).fetch_one(&mut *tx).await?;
            if count >= 8 {
                return Err(AppError::Conflict(
                    "This channel already has eight meeting workflow bindings".into(),
                ));
            }
        }
        let actual: Option<(i64, bool)> = sqlx::query_as(
            "SELECT revision,enabled FROM workflow_meeting_triggers
            WHERE (company_id,binding_id)=($1,$2) FOR UPDATE",
        )
        .bind(company.as_uuid())
        .bind(binding.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        let actual = actual.unwrap_or((0, false));
        if actual.0 != expected {
            return Err(AppError::Conflict(
                "Meeting trigger configuration changed".into(),
            ));
        }
        if actual.1 == enabled {
            tx.commit().await?;
            return Ok(actual);
        }
        let updated=sqlx::query_as("INSERT INTO workflow_meeting_triggers AS trigger(company_id,binding_id,revision,enabled)
            VALUES($1,$2,1,$3) ON CONFLICT(company_id,binding_id) DO UPDATE SET revision=trigger.revision+1,enabled=EXCLUDED.enabled
            RETURNING revision,enabled")
            .bind(company.as_uuid()).bind(binding.as_uuid()).bind(enabled).fetch_one(&mut *tx).await?;
        tx.commit().await?;
        Ok(updated)
    }
}

#[async_trait]
impl crate::application::workflow::meeting_context::MeetingContextStore for PostgresPersistence {
    async fn prepare_meeting_context(
        &self,
        claim: &crate::application::workflow::lease::ClaimedWorkflow,
    ) -> AppResult<crate::application::workflow::meeting_context::MeetingContext> {
        use crate::application::{
            meetings::{
                transcript::{ExportDescriptor, ExportKind},
                transcription::ExportEntry,
            },
            workflow::meeting_context::MeetingContext,
        };
        let mut tx = self.pool.begin().await?;
        let scope = claim.fence.scope;
        if !lease::lock_fence(&mut tx, claim.fence, std::time::Duration::from_secs(5)).await?
            || lease::live_window(&mut tx, claim.fence, tokio::time::Instant::now())
                .await?
                .is_none()
        {
            return Err(missing());
        }
        #[derive(sqlx::FromRow)]
        struct Row {
            session: Uuid,
            message: Uuid,
            meeting_title: String,
            summary: serde_json::Value,
            digest: Vec<u8>,
            object_id: Uuid,
            object_key: String,
            byte_len: i64,
            sha256: Vec<u8>,
        }
        let row:Row=sqlx::query_as("SELECT publication.meeting_session_id AS session,publication.message_id AS message,
            session.meeting_title,manifest.summary,attachment.sha256 AS digest,object.id AS object_id,object.object_key,object.byte_len,object.sha256
          FROM workflow_runs AS run JOIN workflow_admissions AS admission ON (admission.company_id,admission.run_id)=(run.company_id,run.id)
          JOIN workflow_run_meetings AS reference ON (reference.company_id,reference.run_id)=(run.company_id,run.id)
          JOIN meeting_publications AS publication ON (publication.company_id,publication.meeting_session_id,publication.generation)=
              (reference.company_id,reference.meeting_session_id,reference.publication_generation)
          JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=(publication.company_id,publication.meeting_session_id,publication.generation)
          JOIN meeting_manifests AS manifest ON (manifest.company_id,manifest.meeting_session_id,manifest.id)=(publication.company_id,publication.meeting_session_id,publication.manifest_id)
          JOIN meeting_objects AS attachment ON (attachment.company_id,attachment.meeting_session_id,attachment.id)=
               (publication.company_id,publication.meeting_session_id,publication.attachment_attempt_id)
          JOIN meeting_manifest_entries AS entry ON (entry.company_id,entry.meeting_session_id,entry.manifest_id)=(manifest.company_id,manifest.meeting_session_id,manifest.id)
          JOIN meeting_objects AS object ON (object.company_id,object.meeting_session_id,object.id)=(entry.company_id,entry.meeting_session_id,entry.object_attempt_id)
          WHERE (run.company_id,run.id)=($1,$2) AND substring(admission.source_key from 4)::jsonb=jsonb_build_array('meeting.completed',session.id,session.generation,publication.message_id)
            AND (run.channel_id,run.thread_id)=(publication.channel_id,publication.thread_id)
            AND reference.publication_run_id=run.id
            AND entry.kind='transcript_json' AND object.kind=entry.kind AND object.state='verified' AND object.write_settled_at IS NOT NULL
            AND attachment.state='verified' AND meeting_publication_reader(publication.company_id,publication.meeting_session_id,publication.generation,run.actor_id)")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).fetch_optional(&mut *tx).await?.ok_or_else(missing)?;
        let summary = serde_json::from_value(row.summary).map_err(|_| invalid())?;
        let entry = ExportEntry {
            id: row.object_id,
            key: crate::entities::value_objects::ObjectKey::new(row.object_key),
            settled: true,
            upload: None,
            descriptor: ExportDescriptor {
                kind: ExportKind::Json,
                mime: "application/json".into(),
                size: row.byte_len.try_into().map_err(|_| invalid())?,
                digest: row.sha256.try_into().map_err(|_| invalid())?,
            },
        };
        let result = MeetingContext {
            session: row.session,
            message: row.message,
            title: row.meeting_title,
            summary,
            transcript: entry,
            attachment_sha256: row
                .digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        };
        tx.commit().await?;
        Ok(result)
    }

    async fn confirm_meeting_context(
        &self,
        claim: &crate::application::workflow::lease::ClaimedWorkflow,
        session: Uuid,
    ) -> AppResult<()> {
        let mut tx = self.pool.begin().await?;
        let scope = claim.fence.scope;
        if !lease::lock_fence(&mut tx, claim.fence, std::time::Duration::from_secs(5)).await?
            || lease::live_window(&mut tx, claim.fence, tokio::time::Instant::now())
                .await?
                .is_none()
        {
            return Err(missing());
        }
        let live:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_run_meetings AS reference JOIN workflow_runs AS run
            ON (run.company_id,run.id)=(reference.company_id,reference.run_id)
            WHERE (run.company_id,run.id,reference.meeting_session_id)=($1,$2,$3)
              AND meeting_publication_reader(reference.company_id,reference.meeting_session_id,reference.publication_generation,run.actor_id))")
            .bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(session).fetch_one(&mut *tx).await?;
        if !live {
            return Err(missing());
        }
        tx.commit().await?;
        Ok(())
    }
}
