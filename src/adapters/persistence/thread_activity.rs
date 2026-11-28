use std::collections::HashMap;

use uuid::Uuid;

use crate::{
    adapters::persistence::PostgresPersistence,
    app_error::AppResult,
    application::thread_activity::{
        THREAD_RUN_LIMIT, ThreadActivityReader, ThreadRunActivity, ThreadRuns,
    },
    entities::thread_activity::{ThreadActivity, ThreadWorkSummary},
};

/// One run per thread: the newest unfinished one, else the newest of all. A failure is the
/// thread's last word only until a later run answers, so finished runs compete by time alone.
/// Served by `workflow_runs_by_thread`.
pub(crate) const THREAD_ACTIVITY_SQL: &str = r#"
SELECT DISTINCT ON (run.thread_id) run.thread_id, run.id AS run_id, run.state,
       run.waiting_reason
  FROM workflow_runs AS run
 WHERE run.company_id = $1 AND run.thread_id = ANY($2)
 ORDER BY run.thread_id, run.state IN ('succeeded', 'failed', 'cancelled'),
          run.created_at DESC, run.id DESC
"#;

#[derive(sqlx::FromRow)]
struct ThreadActivityRow {
    thread_id: Uuid,
    run_id: Uuid,
    state: String,
    waiting_reason: Option<String>,
}

#[async_trait::async_trait]
impl ThreadActivityReader for PostgresPersistence {
    async fn inspectable_runs(
        &self,
        company: Uuid,
        viewer: Uuid,
        ids: &[Uuid],
    ) -> AppResult<std::collections::HashSet<Uuid>> {
        use crate::application::ports::participant::PrincipalAccessPersistence;
        if ids.len() > crate::application::thread_activity::MAX_THREAD_RUN_LINKS {
            return Err(crate::app_error::AppError::BadRequest(
                "Too many displayed run identities".into(),
            ));
        }
        if ids.is_empty() {
            return Ok(Default::default());
        }
        let Some(access) = self.access_context_for_user(company, viewer).await? else {
            return Ok(Default::default());
        };
        if !access.membership.administers_company() {
            return Ok(Default::default());
        }
        let runs: Vec<(Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT id,channel_id FROM workflow_runs WHERE company_id=$1 AND id=ANY($2)",
        )
        .bind(company)
        .bind(ids)
        .fetch_all(self.pool())
        .await?;
        let source_ids: std::collections::HashSet<_> =
            runs.iter().filter_map(|(_, channel)| *channel).collect();
        let source_ids: Vec<_> = source_ids.into_iter().collect();
        // Reuse the existing domain visibility policy, but read only the producing channels.
        let channels: std::collections::HashSet<_> =
            super::channel::channels_by_ids(self, company, &source_ids)
                .await?
                .into_iter()
                .filter(|channel| channel.viewer_access(access))
                .map(|channel| channel.id)
                .collect();
        Ok(runs
            .into_iter()
            .filter(|(_, channel)| channel.is_none_or(|id| channels.contains(&id)))
            .map(|(id, _)| id)
            .collect())
    }

    async fn thread_runs(
        &self,
        company_id: Uuid,
        thread_id: Uuid,
        viewer: Uuid,
    ) -> AppResult<ThreadRuns> {
        let mut rows = sqlx::query_as::<_, OpenThreadRunRow>(OPEN_THREAD_RUNS_SQL)
            .bind(company_id)
            .bind(thread_id)
            .bind((THREAD_RUN_LIMIT + 1) as i64)
            .fetch_all(self.pool())
            .await?;
        let has_more = rows.len() > THREAD_RUN_LIMIT;
        rows.truncate(THREAD_RUN_LIMIT);
        let items: Vec<ThreadRunActivity> = rows
            .into_iter()
            .map(|row| {
                let activity = ThreadActivity::from_run(&row.state, row.waiting_reason.as_deref())
                    .ok_or_else(|| {
                        crate::app_error::AppError::Internal("Invalid open-thread run state".into())
                    })?;
                Ok(ThreadRunActivity {
                    run_id: row.run_id,
                    title: row.title,
                    activity,
                })
            })
            .collect::<AppResult<_>>()?;
        let message_runs = self
            .visible_message_runs(company_id, thread_id, viewer)
            .await?;
        let ids: Vec<Uuid> = items
            .iter()
            .map(|row| row.run_id)
            .chain(
                message_runs
                    .iter()
                    .flat_map(|row| row.run_ids.iter().copied()),
            )
            .collect();
        let mut inspectable = self.inspectable_runs(company_id, viewer, &ids).await?;
        let (response_ids, responses_truncated) =
            super::workflow::channel_reply_views::thread_runs(self, company_id, thread_id).await?;
        // The independent response strip has its own bounded eligibility batch; retain the
        // existing message-attribution cap rather than increasing it to fit more work.
        inspectable.extend(
            self.inspectable_runs(company_id, viewer, &response_ids)
                .await?,
        );
        let response_outcomes = super::workflow::channel_reply_views::read(
            self,
            crate::domain::workflow::CompanyId::new(company_id),
            crate::application::workflow::WorkflowActor::authenticated(viewer)?,
            &response_ids,
        )
        .await?;
        Ok(ThreadRuns {
            inspectable,
            items,
            has_more,
            message_runs,
            response_outcomes,
            responses_truncated,
        })
    }

    async fn thread_activity(
        &self,
        company_id: Uuid,
        thread_ids: &[Uuid],
    ) -> AppResult<HashMap<Uuid, ThreadWorkSummary>> {
        if thread_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows = sqlx::query_as::<_, ThreadActivityRow>(THREAD_ACTIVITY_SQL)
            .bind(company_id)
            .bind(thread_ids)
            .fetch_all(self.pool())
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| {
                (
                    row.thread_id,
                    ThreadWorkSummary {
                        run_id: row.run_id,
                        activity: ThreadActivity::from_run(
                            &row.state,
                            row.waiting_reason.as_deref(),
                        ),
                    },
                )
            })
            .collect())
    }
}

// Existing workflow_runs_by_thread narrows the history before this bounded read. Immutable
// version titles describe what ran, even if the draft is renamed later.
pub(crate) const OPEN_THREAD_RUNS_SQL: &str = r#"
SELECT run.id AS run_id, version.title, run.state, run.waiting_reason
FROM workflow_runs AS run
JOIN workflow_versions AS version ON (version.company_id, version.id) = (run.company_id, run.version_id)
WHERE run.company_id = $1 AND run.thread_id = $2
  AND run.state IN ('queued', 'running', 'waiting', 'failed')
ORDER BY run.created_at DESC, run.id DESC LIMIT $3
"#;

#[derive(sqlx::FromRow)]
struct OpenThreadRunRow {
    run_id: Uuid,
    title: String,
    state: String,
    waiting_reason: Option<String>,
}

impl PostgresPersistence {
    /// The run attribution of the thread's window, with no runs on a message the viewer may not
    /// read: the same projection the page render applies (`project_message`), so a live update
    /// cannot re-add run links to a restricted bubble (09R-P05-D1 r4 S1.6). The authority read
    /// follows the payload read.
    async fn visible_message_runs(
        &self,
        company: Uuid,
        thread: Uuid,
        viewer: Uuid,
    ) -> AppResult<Vec<crate::application::thread_activity::MessageRuns>> {
        use crate::application::ports::participant::PrincipalAccessPersistence;
        let (mut runs, stamps) = message_runs(self.pool(), company, thread).await?;
        let level = self.access_context_for_user(company, viewer).await?.map_or(
            crate::entities::access_level::AccessLevel::PUBLIC,
            |context| context.access_level,
        );
        without_unreadable_runs(&mut runs, &stamps, level)?;
        Ok(runs)
    }
}

/// Clear the runs of every message stamped above `level`.
fn without_unreadable_runs(
    runs: &mut [crate::application::thread_activity::MessageRuns],
    stamps: &MessageStamps,
    level: crate::entities::access_level::AccessLevel,
) -> AppResult<()> {
    for message in runs {
        let stamp = stamps.get(&message.canonical_id).copied().ok_or_else(|| {
            crate::app_error::AppError::Internal("A run attribution has no message".into())
        })?;
        if !crate::entities::access_level::visible_to(level, stamp) {
            message.run_ids.clear();
        }
    }
    Ok(())
}

type MessageStamps = HashMap<Uuid, crate::entities::access_level::AccessLevel>;

async fn message_runs(
    pool: &sqlx::PgPool,
    company: Uuid,
    thread: Uuid,
) -> AppResult<(
    Vec<crate::application::thread_activity::MessageRuns>,
    MessageStamps,
)> {
    let messages: Vec<(Uuid, String, i16)> = sqlx::query_as(
        "SELECT association.message_id, message.direction, message.access_level::smallint \
         FROM thread_messages AS association \
         JOIN messages AS message ON (message.company_id,message.id)=(association.company_id,association.message_id) \
         WHERE association.company_id=$1 AND association.thread_id=$2 \
         ORDER BY association.created_at DESC, association.id DESC LIMIT $3")
        .bind(company).bind(thread).bind(crate::entities::message_view::THREAD_HISTORY_LIMIT as i64)
        .fetch_all(pool).await?;
    let mut stamps = MessageStamps::new();
    for (id, _, level) in &messages {
        let level = crate::entities::access_level::AccessLevel::try_from(*level).map_err(|_| {
            crate::app_error::AppError::Internal("Invalid message access level".into())
        })?;
        stamps.insert(*id, level);
    }
    let directions: HashMap<Uuid, _> = messages
        .into_iter()
        .map(|(id, direction, _)| (id, direction))
        .collect();
    let ids: Vec<Uuid> = directions.keys().copied().collect();
    #[derive(sqlx::FromRow)]
    struct Row {
        canonical_id: Uuid,
        run_ids: Vec<Uuid>,
    }
    let rows = sqlx::query_as::<_, Row>(super::thread::THREAD_RUN_LOOKUP_SQL)
        .bind(company)
        .bind(thread)
        .bind(ids)
        .fetch_all(pool)
        .await?;
    let runs = rows
        .into_iter()
        .map(|row| {
            let direction = directions
                .get(&row.canonical_id)
                .expect("lookup uses these message identities")
                .parse()
                .map_err(crate::app_error::AppError::Internal)?;
            Ok(crate::application::thread_activity::MessageRuns {
                canonical_id: row.canonical_id,
                run_ids: row.run_ids,
                direction,
            })
        })
        .collect::<AppResult<_>>()?;
    Ok((runs, stamps))
}

#[cfg(test)]
mod attribution_tests {
    use super::*;
    use crate::application::thread_activity::MessageRuns;
    use crate::entities::access_level::AccessLevel;

    /// 09R-P05-D1 r4 S1.6: the live attribution names no run on a message the viewer may not
    /// read, as the page render does; readable messages keep theirs.
    #[test]
    fn room_stream_attribution_names_no_run_on_a_message_above_the_viewer() {
        let (open, secret) = (Uuid::new_v4(), Uuid::new_v4());
        let run = |id| MessageRuns {
            direction: crate::entities::message::MessageDirection::Outbound,
            canonical_id: id,
            run_ids: vec![Uuid::new_v4()],
        };
        let stamps: MessageStamps = [(open, AccessLevel::PUBLIC), (secret, AccessLevel::L5)].into();
        let mut runs = vec![run(open), run(secret)];
        without_unreadable_runs(&mut runs, &stamps, AccessLevel::L2).unwrap();
        assert_eq!(runs[0].run_ids.len(), 1);
        assert!(runs[1].run_ids.is_empty());
        let mut runs = vec![run(secret)];
        without_unreadable_runs(&mut runs, &stamps, AccessLevel::L5).unwrap();
        assert_eq!(runs[0].run_ids.len(), 1, "an equal level reads it");
        let mut orphan = vec![run(Uuid::new_v4())];
        assert!(without_unreadable_runs(&mut orphan, &stamps, AccessLevel::MAX).is_err());
    }
}
