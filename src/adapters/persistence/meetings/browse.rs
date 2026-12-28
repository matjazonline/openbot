use async_trait::async_trait;
use sqlx::{PgConnection, types::Json};
use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::AppResult,
    application::meetings::{
        browse::{
            MEETINGS_PAGE, MeetingBrowserStore, MeetingControls, MeetingDestination,
            MeetingPagePosition, MeetingPanel, MeetingPanelScope, MeetingRow, TranscriptRead,
        },
        dispatch::{MeetingActor, MeetingReadiness},
        ports::MeetingProviderKind,
        transcript::{ExportDescriptor, ExportKind},
        transcription::ExportEntry,
    },
    entities::{meeting::ScopedMeeting, value_objects::ObjectKey},
};

use super::admission::hidden;

pub(crate) struct PostgresMeetingBrowser {
    pub persistence: PostgresPersistence,
    pub readiness: MeetingReadiness,
}

const ROW: &str = "session.id,session.meeting_title AS title,session.source,session.status,
    session.visibility,session.access_level,session.channel_id,publication.thread_id,
    session.scheduled_start_at,session.capture_deadline_at,session.capture_reserved_at AS active_since,session.updated_at,
    session.requested_by_user_id=$2 AS can_control,
    (session.requested_by_user_id=$2 OR (session.visibility='channel_shared'
      AND member.role IN ('owner','admin'))) AS can_delete,
    (session.requested_by_user_id=$2 AND session.source='in_person' AND session.status='failed'
      AND session.failure_reason IS DISTINCT FROM 'capture_integrity_failed'
      AND session.terminal_at+make_interval(days=>settings.transcript_retention_days)>clock_timestamp()
      AND NOT EXISTS (SELECT 1 FROM meeting_capture_retirement AS retirement
        WHERE (retirement.company_id,retirement.meeting_session_id)=(session.company_id,session.id))
      AND EXISTS (SELECT 1 FROM meeting_recordings AS capture
        WHERE (capture.company_id,capture.meeting_session_id)=(session.company_id,session.id)
          AND capture.sealed_at IS NOT NULL)) AS can_recover_audio";

const FROM: &str = "FROM meeting_sessions AS session
    JOIN LATERAL membership_of($2,session.company_id) AS member ON true
    JOIN company_meeting_settings AS settings ON settings.company_id=session.company_id
    LEFT JOIN meeting_publications AS publication
      ON (publication.company_id,publication.meeting_session_id,publication.generation)=
        (session.company_id,session.id,session.generation)
      AND meeting_publication_reader(session.company_id,session.id,session.generation,$2)
    WHERE session.company_id=$1 AND session.deletion_requested_at IS NULL
      AND meeting_session_reader($1,session.id,$2)";

#[derive(sqlx::FromRow)]
struct ExportRow {
    generation: i64,
    manifest: Uuid,
    attempt: Uuid,
    object_key: String,
    content_type: String,
    byte_len: i64,
    sha256: Vec<u8>,
}

impl PostgresMeetingBrowser {
    async fn controls(
        &self,
        db: &mut PgConnection,
        scope: MeetingPanelScope,
    ) -> AppResult<MeetingControls> {
        let row: Option<(bool, bool, Option<String>)> = sqlx::query_as(
            "SELECT COALESCE(settings.enabled AND settings.remote_enabled,false),
                     COALESCE(settings.enabled AND settings.in_person_enabled,false),
                     settings.provider_kind
             FROM membership_of($2,$1) AS member
             LEFT JOIN company_meeting_settings AS settings ON settings.company_id=member.company_id
             WHERE $3::uuid IS NULL OR meeting_target_reader($1,$3,0::smallint,$2)",
        )
        .bind(scope.actor.company.as_uuid())
        .bind(scope.actor.user)
        .bind(scope.channel)
        .fetch_optional(&mut *db)
        .await?;
        let (remote, in_person, provider) = row.ok_or_else(hidden)?;
        let cleanup =
            super::admission::cleanup_ready_on(db, scope.actor.company.as_uuid(), self.readiness)
                .await?;
        let record = in_person && self.readiness.recording_consumer && cleanup;
        Ok(MeetingControls {
            remote: remote
                && cleanup
                && self.readiness.remote_consumer
                && provider
                    .as_deref()
                    .and_then(MeetingProviderKind::from_code)
                    .is_some_and(|kind| self.readiness.provider(kind)),
            record,
            inspect_file: record && self.readiness.file_inspection,
        })
    }
}

#[async_trait]
impl MeetingBrowserStore for PostgresMeetingBrowser {
    async fn panel(
        &self,
        scope: MeetingPanelScope,
        after: Option<MeetingPagePosition>,
    ) -> AppResult<MeetingPanel> {
        let mut connection = self.persistence.pool.acquire().await?;
        let controls = self.controls(&mut connection, scope).await?;
        let mut rows = sqlx::query_scalar::<_, Json<MeetingRow>>(&format!(
            "SELECT to_jsonb(result) FROM (SELECT {ROW} {FROM}
               AND ($3::uuid IS NULL OR session.channel_id=$3)
               AND ($4::timestamptz IS NULL OR (session.updated_at,session.id)<($4,$5))
             ORDER BY session.updated_at DESC,session.id DESC LIMIT $6) AS result"
        ))
        .bind(scope.actor.company.as_uuid())
        .bind(scope.actor.user)
        .bind(scope.channel)
        .bind(after.map(|position| position.updated_at))
        .bind(after.map(|position| position.id))
        .bind(MEETINGS_PAGE + 1)
        .fetch_all(&mut *connection)
        .await?;
        let more = rows.len() > MEETINGS_PAGE as usize;
        rows.truncate(MEETINGS_PAGE as usize);
        Ok(MeetingPanel {
            rows: rows.into_iter().map(|row| row.0).collect(),
            more,
            controls,
        })
    }

    async fn meeting(&self, actor: MeetingActor, meeting: ScopedMeeting) -> AppResult<MeetingRow> {
        if actor.company != meeting.company {
            return Err(hidden());
        }
        sqlx::query_scalar::<_, Json<MeetingRow>>(&format!(
            "SELECT to_jsonb(result) FROM (SELECT {ROW} {FROM} AND session.id=$3) AS result",
        ))
        .bind(actor.company.as_uuid())
        .bind(actor.user)
        .bind(meeting.session.as_uuid())
        .fetch_optional(&self.persistence.pool)
        .await?
        .map(|row| row.0)
        .ok_or_else(hidden)
    }

    async fn destinations(
        &self,
        actor: MeetingActor,
        level: i16,
    ) -> AppResult<Vec<MeetingDestination>> {
        let rows: Vec<Json<MeetingDestination>> = sqlx::query_scalar(
            "SELECT to_jsonb(target) FROM (
               SELECT channel.id,channel.name,channel.kind
               FROM channels AS channel JOIN LATERAL membership_of($2,channel.company_id) AS member ON true
               JOIN users AS person ON person.id=$2
               WHERE channel.company_id=$1 AND meeting_target_reader($1,channel.id,$3,$2)
                 AND ((channel.kind='desk' AND (channel.access_mode='public' OR member.role='owner'))
                   OR EXISTS(SELECT 1 FROM channel_principal_grants AS grant_row
                    WHERE (grant_row.company_id,grant_row.channel_id,grant_row.principal_id)=
                         ($1,channel.id,member.principal_id)
                      AND grant_row.capability='participate'
                      AND (channel.kind<>'room' OR grant_row.provenance='room_membership')
                      AND (grant_row.provenance IN ('room_membership','department_membership') OR person.email_verified_at IS NOT NULL)))
               ORDER BY channel.kind,channel.name,channel.id LIMIT 200
             ) AS target",
        ).bind(actor.company.as_uuid()).bind(actor.user).bind(level)
        .fetch_all(&self.persistence.pool).await?;
        Ok(rows.into_iter().map(|row| row.0).collect())
    }

    async fn transcript(
        &self,
        actor: MeetingActor,
        meeting: ScopedMeeting,
        kind: ExportKind,
    ) -> AppResult<TranscriptRead> {
        if actor.company != meeting.company || kind == ExportKind::Audio {
            return Err(hidden());
        }
        let row: ExportRow = sqlx::query_as(
            "SELECT session.generation,manifest.id AS manifest,object.id AS attempt,
                    object.object_key,object.content_type,object.byte_len,object.sha256
             FROM meeting_sessions AS session
             JOIN meeting_manifests AS manifest
               ON (manifest.company_id,manifest.meeting_session_id,manifest.id,manifest.generation)=
                  (session.company_id,session.id,session.manifest_id,session.generation)
             JOIN meeting_manifest_entries AS entry
               ON (entry.company_id,entry.meeting_session_id,entry.manifest_id)=
                  (manifest.company_id,manifest.meeting_session_id,manifest.id)
             JOIN meeting_objects AS object
               ON (object.company_id,object.meeting_session_id,object.id,object.generation)=
                  (entry.company_id,entry.meeting_session_id,entry.object_attempt_id,session.generation)
             WHERE (session.company_id,session.id)=($1,$2) AND session.status='completed'
               AND manifest.export_state='committed' AND object.state='verified'
               AND object.write_settled_at IS NOT NULL AND object.encrypted_upload_session IS NULL
               AND (entry.kind,object.kind)=($4,$4) AND meeting_session_reader($1,$2,$3)",
        )
        .bind(meeting.company.as_uuid())
        .bind(meeting.session.as_uuid())
        .bind(actor.user)
        .bind(kind.code())
        .fetch_optional(&self.persistence.pool)
        .await?
        .ok_or_else(hidden)?;
        Ok(TranscriptRead {
            generation: row.generation,
            manifest: row.manifest,
            attempt: row.attempt,
            entry: ExportEntry {
                id: row.attempt,
                key: ObjectKey::new(row.object_key),
                descriptor: ExportDescriptor {
                    kind,
                    mime: row.content_type,
                    size: row.byte_len.try_into().map_err(|_| hidden())?,
                    digest: row.sha256.try_into().map_err(|_| hidden())?,
                },
                settled: true,
                upload: None,
            },
        })
    }
}
