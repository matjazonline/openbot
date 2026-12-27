//! Current reader facts and durable run classification. All state changes use the caller's transaction.
use super::*;
use crate::adapters::persistence::participant::{membership_from_db, reader_level};
use crate::entities::{
    access_level::{
        AccessLevel, ExactnessTarget, HumanInputClass, RunKnowledge, audience_level,
        human_input_exactness,
    },
    participant::PrincipalKind,
};
use std::str::FromStr;

const MAX_READER_FACTS: usize = 64;
#[derive(sqlx::FromRow)]
pub(super) struct ReaderFact {
    pub(super) kind: String,
    pub(super) membership: Option<String>,
    pub(super) access_level: Option<i16>,
    pub(super) is_owner: bool,
}
pub(super) fn reader(company: CompanyId, fact: ReaderFact) -> AppResult<Option<AccessLevel>> {
    let kind =
        PrincipalKind::from_str(&fact.kind).map_err(|e| AppError::Internal(e.to_string()))?;
    let membership = membership_from_db(fact.membership.as_deref())?;
    if fact.is_owner != membership.is_owner() {
        return Err(AppError::Internal(
            "Inconsistent stored reader ownership".into(),
        ));
    }
    match kind {
        PrincipalKind::Agent | PrincipalKind::System => Ok(None),
        PrincipalKind::Standin => {
            let level = match fact.access_level {
                Some(level) => AccessLevel::try_from(level)
                    .map_err(|error| AppError::Internal(error.to_string()))?,
                None => AccessLevel::PUBLIC,
            };
            Ok(Some(level))
        }
        PrincipalKind::Person | PrincipalKind::External => {
            reader_level(company.as_uuid(), membership, fact.access_level).map(Some)
        }
    }
}
/// The human readers' levels; agent and system principals read nothing.
fn human_readers(company: CompanyId, facts: Vec<ReaderFact>) -> AppResult<Vec<AccessLevel>> {
    if facts.len() > MAX_READER_FACTS {
        return Err(AppError::Internal(
            "Too many distinct stored reader facts".into(),
        ));
    }
    let readers = facts
        .into_iter()
        .map(|fact| reader(company, fact))
        .collect::<AppResult<Vec<_>>>()?;
    Ok(readers.into_iter().flatten().collect())
}
pub(super) async fn thread_audience_on(
    db: &mut PgConnection,
    company: CompanyId,
    association: RelatedAssociation,
) -> AppResult<AccessLevel> {
    let RelatedAssociation::Thread { target, thread_id } = association else {
        return Ok(AccessLevel::PUBLIC);
    };
    Ok(audience_level(
        thread_readers_on(db, company, target, thread_id).await?,
    ))
}
/// The distinct human reader levels of one thread.
async fn thread_readers_on(
    db: &mut PgConnection,
    company: CompanyId,
    target: crate::entities::address::AddressTarget,
    thread_id: crate::application::workflow::RelatedThreadId,
) -> AppResult<Vec<AccessLevel>> {
    // One MVCC statement is the audience's freeze point. DISTINCT bounds allocation by
    // finite kind/role/level combinations, rather than the size of a thread's party list.
    // A room's readers are also its current person and stand-in members, who read every room thread
    // whether or not they took part (09R-P04-D1 D1.3); a desk has no roster rows.
    let facts=sqlx::query_as::<_,ReaderFact>(
        "SELECT DISTINCT principal.kind,member.role AS membership,
            CASE WHEN principal.kind='standin' THEN local.access_level::smallint
                 ELSE member.content_access_level::smallint END AS access_level, \
            COALESCE(member.role = 'owner',false) AS is_owner \
         FROM (SELECT party.company_id,party.principal_id,NULL::uuid AS root_membership_id FROM thread_principals AS party \
               WHERE party.company_id=$1 AND party.channel_id IS NOT DISTINCT FROM $2::uuid AND party.thread_id=$3 \
                 AND party.target_principal_id IS NOT DISTINCT FROM $5::uuid \
               UNION ALL \
               SELECT roster.company_id,roster.principal_id,roster.root_membership_id FROM room_members AS roster \
               WHERE roster.company_id=$1 AND roster.channel_id=$2::uuid AND roster.member_kind IN ('person','standin') \
                 AND $5::uuid IS NULL) AS reader \
         JOIN principals AS principal ON (principal.company_id,principal.id)=(reader.company_id,reader.principal_id) \
         JOIN companies AS company ON company.id=reader.company_id \
         LEFT JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true \
         LEFT JOIN LATERAL (
            SELECT LEAST(local.access_level, sandbox.access_level_ceiling) AS access_level
            FROM sandbox_standins AS seat
            JOIN sandbox_companies AS sandbox ON sandbox.company_id=seat.company_id
            JOIN departments AS root ON root.company_id=seat.company_id AND root.is_root
            JOIN department_members AS local ON local.company_id=seat.company_id
                AND local.department_id=root.id AND local.principal_id=seat.principal_id
            WHERE seat.company_id=principal.company_id AND seat.principal_id=principal.id
              AND local.access_level IS NOT NULL
              AND (reader.root_membership_id IS NULL OR reader.root_membership_id=local.id)
         ) AS local ON principal.kind='standin'
         LIMIT $4")
        .bind(company.as_uuid()).bind(target.desk_id()).bind(thread_id.as_uuid()).bind((MAX_READER_FACTS+1) as i64).bind(target.principal_id().map(|id| id.as_uuid()))
        .fetch_all(db).await?;
    human_readers(company, facts)
}
pub(crate) async fn actor_level_on(
    db: &mut PgConnection,
    company: CompanyId,
    actor: Option<Uuid>,
) -> AppResult<AccessLevel> {
    let Some(actor) = actor else {
        return Ok(AccessLevel::PUBLIC);
    };
    let fact=sqlx::query_as::<_,ReaderFact>(
        "SELECT principal.kind,member.role AS membership,member.content_access_level::smallint AS access_level, \
            COALESCE(member.role = 'owner',false) AS is_owner \
         FROM membership_of($2, $1) AS member JOIN companies AS company ON company.id=member.company_id \
         JOIN principals AS principal ON (principal.company_id,principal.user_id)=(member.company_id,member.user_id) \
         WHERE member.company_id=$1 AND member.user_id=$2")
        .bind(company.as_uuid()).bind(actor).fetch_optional(db).await?;
    match fact {
        Some(fact) => reader(company, fact)?
            .ok_or_else(|| AppError::Internal("A workflow actor is not a person".into())),
        None => Ok(AccessLevel::PUBLIC),
    }
}
pub(super) fn stored_levels(ceiling: i16, content: i16) -> AppResult<RunKnowledge> {
    let ceiling = AccessLevel::try_from(ceiling).map_err(|e| AppError::Internal(e.into()))?;
    let content = AccessLevel::try_from(content).map_err(|e| AppError::Internal(e.into()))?;
    RunKnowledge::new(ceiling, content).map_err(|e| AppError::Internal(e.into()))
}
/// A new root run's levels and whether its level is exact (phase 05 E3). Manual input is
/// conversational; schedule params are authored configuration; a trigger message is exact
/// only when an agent or system wrote it under an exact run.
pub(super) struct AdmittedKnowledge {
    pub levels: RunKnowledge,
    pub exact: bool,
}

#[derive(sqlx::FromRow)]
struct TriggerStamp {
    access_level: i16,
    role: String,
    content_exact: Option<bool>,
    relay_sender: Option<Uuid>,
    relay_sender_ceiling: Option<i16>,
    relay_allowance: Option<i16>,
}

pub(super) async fn admission_levels_on(
    db: &mut PgConnection,
    command: &PreparedAdmission,
) -> AppResult<AdmittedKnowledge> {
    let company = command.company_id();
    let (levels, exact) = match command.trigger().source() {
        TriggerSource::Manual => (
            RunKnowledge::new(
                actor_level_on(db, company, Some(command.actor().user_id())).await?,
                AccessLevel::PUBLIC,
            ),
            human_input_exactness(HumanInputClass::ConversationalInput, ExactnessTarget::Run),
        ),
        TriggerSource::Schedule { .. }
        | TriggerSource::Webhook { .. }
        | TriggerSource::ChangeWatch { .. } => (
            RunKnowledge::new(
                actor_level_on(db, company, command.binding().run_as().columns().0).await?,
                AccessLevel::PUBLIC,
            ),
            human_input_exactness(HumanInputClass::AuthoredConfiguration, ExactnessTarget::Run),
        ),
        TriggerSource::Message { message_id } => {
            let stamp = sqlx::query_as::<_, TriggerStamp>(
                "SELECT message.access_level::smallint AS access_level, message.role, \
                   message.content_exact, relay.sender_principal_id AS relay_sender, \
                   relay.sender_ceiling::smallint AS relay_sender_ceiling, \
                   relay.allowance::smallint AS relay_allowance \
                 FROM messages AS message \
                 LEFT JOIN message_internal_relays AS relay \
                   ON relay.company_id = message.company_id AND relay.message_id = message.id \
                 WHERE message.company_id=$1 AND message.id=$2",
            )
            .bind(company.as_uuid())
            .bind(message_id.as_uuid())
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(missing)?;
            let content = AccessLevel::try_from(stamp.access_level)
                .map_err(|e| AppError::Internal(e.into()))?;
            let ceiling = if stamp.relay_sender.is_some() {
                match command.association() {
                    RelatedAssociation::Thread { target, thread_id } => {
                        let sender_ceiling = stamp
                            .relay_sender_ceiling
                            .ok_or_else(|| {
                                AppError::Internal("Agent relay missing sender ceiling".into())
                            })
                            .and_then(|value| {
                                AccessLevel::try_from(value)
                                    .map_err(|e| AppError::Internal(e.into()))
                            })?;
                        let allowance = stamp
                            .relay_allowance
                            .map(|value| {
                                AccessLevel::try_from(value)
                                    .map_err(|e| AppError::Internal(e.into()))
                            })
                            .transpose()?
                            .unwrap_or(AccessLevel::PUBLIC);
                        let run_as =
                            actor_level_on(db, company, command.binding().run_as().columns().0)
                                .await?;
                        let readers = thread_readers_on(db, company, target, thread_id).await?;
                        AccessLevel::lowest(
                            [sender_ceiling, allowance, run_as]
                                .into_iter()
                                .chain(readers),
                        )
                    }
                    // Non-thread associations fail closed to PUBLIC, matching `thread_audience_on`.
                    _ => AccessLevel::PUBLIC,
                }
            } else {
                thread_audience_on(db, company, command.association()).await?
            };
            if content > ceiling {
                if stamp.relay_sender.is_some() {
                    return Err(AppError::RequestAboveLevel {
                        content,
                        limit: ceiling,
                    });
                }
                return Err(AppError::KnowledgeTrigger { content, ceiling });
            }
            let exact = stored_message_exactness(&stamp.role, stamp.content_exact)?;
            (RunKnowledge::new(ceiling, content), exact)
        }
        TriggerSource::Child { .. } => {
            return Err(AppError::BadRequest(
                "Child runs inherit their parent's knowledge facts".into(),
            ));
        }
    };
    Ok(AdmittedKnowledge {
        levels: levels.map_err(|e| AppError::Internal(e.into()))?,
        exact,
    })
}

/// A stored message's exactness: human rows carry none and are conversational input; agent
/// and system rows carry the producing run's bit. Any other shape is malformed.
pub(super) fn stored_message_exactness(role: &str, stored: Option<bool>) -> AppResult<bool> {
    let malformed = || AppError::Internal("Malformed stored message exactness".into());
    match (role, stored) {
        ("human", None) => Ok(human_input_exactness(
            HumanInputClass::ConversationalInput,
            ExactnessTarget::Run,
        )),
        ("agent" | "system", Some(exact)) => Ok(exact),
        _ => Err(malformed()),
    }
}

/// Record that the run consumed content its level does not account for. The caller holds the
/// run's live fence/run lock, as for [`raise_content_level_on`]. Exactness is only lowered.
pub(crate) async fn lower_content_exact_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<()> {
    let changed =
        sqlx::query("UPDATE workflow_runs SET content_exact=false WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .execute(db)
            .await?;
    if changed.rows_affected() != 1 {
        return Err(missing());
    }
    Ok(())
}

/// Mark external tool input under the live run lock, before another model turn.
pub(super) async fn mark_learning_external_input_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<()> {
    sqlx::query(
        "UPDATE workflow_runs SET learning_external_input = true WHERE company_id = $1 AND id = $2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .execute(db)
    .await?;
    Ok(())
}

/// Absorb consumed content: raise the level and, when the content was inexact, lower the bit.
pub(crate) async fn absorb_content_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    level: AccessLevel,
    exact: bool,
) -> AppResult<()> {
    raise_content_level_on(db, company, run, level).await?;
    if !exact {
        lower_content_exact_on(db, company, run).await?;
    }
    Ok(())
}

/// The run's current destination audience (E3): a thread's lowest human reader, otherwise
/// the run actor's clearance. One helper for every memory read and save.
pub(crate) async fn destination_level_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<AccessLevel> {
    #[derive(sqlx::FromRow)]
    struct Destination {
        actor_id: Option<Uuid>,
        channel_id: Option<Uuid>,
        principal_id: Option<Uuid>,
        thread_id: Option<Uuid>,
    }
    let destination = sqlx::query_as::<_, Destination>(
        "SELECT actor_id, channel_id, principal_id, thread_id FROM workflow_runs WHERE company_id=$1 AND id=$2",
    ).bind(company.as_uuid()).bind(run.as_uuid()).fetch_optional(&mut *db).await?.ok_or_else(missing)?;
    let association = association::association_from_columns(association::AssociationColumns {
        channel_id: destination.channel_id,
        principal_id: destination.principal_id,
        thread_id: destination.thread_id,
    })?;
    match association {
        RelatedAssociation::Thread { target, thread_id } => {
            thread_destination_level_on(db, company, run, target, thread_id).await
        }
        _ => run_seat_level_on(db, company, run, destination.actor_id).await,
    }
}

pub(super) async fn run_seat_level_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    user: Option<Uuid>,
) -> AppResult<AccessLevel> {
    if let Some(user) = user {
        return actor_level_on(db, company, Some(user)).await;
    }
    Ok(sandbox_run::current_seat_on(db, company, run).await?.1)
}

/// The current destination level for a run attached to a thread: a channel-call child, an
/// agent-relay run, or a static child of either keeps its admitted ceiling on an agent-only
/// thread while still being bounded by any lower human reader on that thread. Any other thread
/// is its lowest human reader.
pub(super) async fn thread_destination_level_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    target: crate::entities::address::AddressTarget,
    thread_id: crate::application::workflow::RelatedThreadId,
) -> AppResult<AccessLevel> {
    let readers = thread_readers_on(db, company, target, thread_id).await?;
    match agent_request_ceiling_on(db, company, run).await? {
        Some(ceiling) => Ok(AccessLevel::lowest(readers.into_iter().chain([ceiling]))),
        None => Ok(audience_level(readers)),
    }
}

/// The stored ceiling of `run` when it answers an agent — a recorded channel-call child, an
/// agent-relay root, or a static child of either. Stops its ancestor climb at any
/// `workflow_channel_calls` boundary and parses `workflow_admissions.source_key` in Rust via
/// `SourceKey::message` so malformed keys fail closed.
async fn agent_request_ceiling_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<Option<AccessLevel>> {
    #[derive(sqlx::FromRow)]
    struct BoundaryRow {
        ceiling: i16,
        is_call_child: bool,
        root_source_key: Option<String>,
    }
    let rows: Vec<BoundaryRow> = sqlx::query_as(
        "WITH RECURSIVE chain(id, parent, depth) AS ( \
           SELECT run.id, run.parent_run_id, 0 \
           FROM workflow_runs AS run \
           WHERE run.company_id = $1 AND run.id = $2 \
           UNION ALL \
           SELECT parent.id, parent.parent_run_id, chain.depth + 1 \
           FROM workflow_runs AS parent \
           JOIN chain ON parent.company_id = $1 AND parent.id = chain.parent \
           WHERE chain.depth < 64 \
             AND NOT EXISTS ( \
               SELECT 1 FROM workflow_channel_calls AS call \
               WHERE call.company_id = $1 AND call.child_run_id = chain.id \
             ) \
         ) \
         SELECT (SELECT r.knowledge_ceiling::smallint FROM workflow_runs AS r \
                 WHERE r.company_id = $1 AND r.id = $2) AS ceiling, \
           EXISTS ( \
             SELECT 1 FROM workflow_channel_calls AS call \
             WHERE call.company_id = $1 AND call.child_run_id = chain.id \
           ) AS is_call_child, \
           admission.source_key AS root_source_key \
         FROM chain \
         LEFT JOIN workflow_admissions AS admission \
           ON admission.company_id = $1 AND admission.run_id = chain.id \
         WHERE EXISTS ( \
             SELECT 1 FROM workflow_channel_calls AS call \
             WHERE call.company_id = $1 AND call.child_run_id = chain.id \
           ) \
           OR chain.parent IS NULL \
         LIMIT 2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_all(&mut *db)
    .await?;
    let [row] = rows.as_slice() else {
        return Ok(None);
    };
    let ceiling = AccessLevel::try_from(row.ceiling).map_err(|e| AppError::Internal(e.into()))?;
    if row.is_call_child {
        return Ok(Some(ceiling));
    }
    let Some(message_id) = row
        .root_source_key
        .as_deref()
        .and_then(super::admission_binding::SourceKey::message)
    else {
        return Ok(None);
    };
    let agent_relay: bool = sqlx::query_scalar(
        "SELECT EXISTS ( \
           SELECT 1 FROM message_internal_relays \
           WHERE company_id = $1 AND message_id = $2 AND sender_principal_id IS NOT NULL \
         )",
    )
    .bind(company.as_uuid())
    .bind(message_id)
    .fetch_one(db)
    .await?;
    Ok(agent_relay.then_some(ceiling))
}

/// Commit a read's classification with its output. The caller must already hold its live
/// workflow fence/run lock; this is an internal primitive, never a standalone write endpoint.
pub(crate) async fn raise_content_level_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
    level: AccessLevel,
) -> AppResult<()> {
    let changed = sqlx::query(
        "UPDATE workflow_runs SET content_level=GREATEST(content_level,$3::smallint) \
         WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .bind(level.as_i16())
    .execute(db)
    .await?;
    if changed.rows_affected() != 1 {
        return Err(missing());
    }
    Ok(())
}

/// A cached checkpoint can feed the next model without replaying its local tool callback.
/// Its consumed knowledge therefore needs the same current unit owners at the authority prefix.
pub(super) async fn require_consumed_units_on(
    db: &mut PgConnection,
    scope: crate::application::workflow::actions::ActionScope,
    agent: crate::entities::agent_capability::AgentId,
) -> AppResult<()> {
    let consumed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_knowledge_consumptions WHERE company_id=$1 AND run_id=$2 AND execution_id=$3)",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .fetch_one(&mut *db).await?;
    if !consumed {
        return Ok(());
    }
    let units = super::run_scopes::knowledge_units_on(db, scope.company, scope.run, agent)
        .await?
        .map(|units| {
            units
                .into_iter()
                .map(|unit| unit.as_uuid())
                .collect::<Vec<_>>()
        });
    let refusal = crate::application::workflow::knowledge::scope_unavailable();
    let authorized: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM workflow_knowledge_consumptions AS proof
         WHERE proof.company_id=$1 AND proof.run_id=$2 AND proof.execution_id=$3
           AND CASE WHEN $4::uuid[] IS NULL THEN NOT (
               proof.queried_unit_ids='{}'::uuid[] AND proof.source_items='[]'::jsonb
               AND proof.content_level=0 AND proof.result=$5
           ) ELSE proof.queried_unit_ids IS DISTINCT FROM $4 END)",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(units)
    .bind(refusal.result())
    .fetch_one(db)
    .await?;
    if !authorized {
        return Err(AppError::BadRequest("knowledge.scope_unavailable".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fact(kind: &str) -> ReaderFact {
        ReaderFact {
            kind: kind.into(),
            membership: None,
            access_level: None,
            is_owner: false,
        }
    }
    #[test]
    fn knowledge_run_level_reader_facts_exclude_nonreaders_and_reject_malformed_authority() {
        let company = CompanyId::new(Uuid::new_v4());
        assert_eq!(
            human_readers(company, vec![fact("agent"), fact("system")]).unwrap(),
            Vec::<AccessLevel>::new()
        );
        assert_eq!(
            reader(company, fact("external")).unwrap(),
            Some(AccessLevel::PUBLIC)
        );
        assert!(reader(company, fact("unknown")).is_err());
        assert!(
            reader(
                company,
                ReaderFact {
                    membership: Some("owner".into()),
                    access_level: Some(9),
                    ..fact("person")
                }
            )
            .is_err()
        );
        assert!(
            reader(
                company,
                ReaderFact {
                    membership: Some("admin".into()),
                    access_level: None,
                    ..fact("person")
                }
            )
            .is_err()
        );
        assert!(
            reader(
                company,
                ReaderFact {
                    membership: Some("admin".into()),
                    access_level: Some(10),
                    ..fact("person")
                }
            )
            .is_err()
        );
    }
}

/// Test fixtures for exactness (phase 05 E3). Production never raises `content_exact`; most
/// fixtures admit manual runs, which start inexact, so the hook tests first mark a run exact
/// with triggers disabled for that one transaction (the precedent in `child_output_tests`).
#[cfg(test)]
pub(crate) mod exactness_fixture {
    use super::*;
    pub(crate) async fn mark_exact(pool: &sqlx::PgPool, company: CompanyId, run: RunId) {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role = replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        let changed = sqlx::query(
            "UPDATE workflow_runs SET content_exact=true WHERE company_id=$1 AND id=$2",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(changed.rows_affected(), 1);
        tx.commit().await.unwrap();
    }
    pub(crate) async fn exact(pool: &sqlx::PgPool, company: CompanyId, run: RunId) -> bool {
        sqlx::query_scalar("SELECT content_exact FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(company.as_uuid())
            .bind(run.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap()
    }
}
