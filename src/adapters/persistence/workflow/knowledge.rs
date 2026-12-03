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
    // A room's readers are also its current person members, who read every room thread
    // whether or not they took part (09R-P04-D1 D1.3); a desk has no roster rows.
    let facts=sqlx::query_as::<_,ReaderFact>(
        "SELECT DISTINCT principal.kind,member.role AS membership,member.access_level::smallint AS access_level, \
            COALESCE(company.user_id=principal.user_id,false) AS is_owner \
         FROM (SELECT party.company_id,party.principal_id FROM thread_principals AS party \
               WHERE party.company_id=$1 AND party.channel_id IS NOT DISTINCT FROM $2::uuid AND party.thread_id=$3 \
                 AND party.target_principal_id IS NOT DISTINCT FROM $5::uuid \
               UNION ALL \
               SELECT roster.company_id,roster.principal_id FROM room_members AS roster \
               WHERE roster.company_id=$1 AND roster.channel_id=$2::uuid AND roster.member_kind='person' \
                 AND $5::uuid IS NULL) AS reader \
         JOIN principals AS principal ON (principal.company_id,principal.id)=(reader.company_id,reader.principal_id) \
         JOIN companies AS company ON company.id=reader.company_id \
         LEFT JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true \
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
        "SELECT principal.kind,member.role AS membership,member.access_level::smallint AS access_level, \
            company.user_id=member.user_id AS is_owner \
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
        TriggerSource::Schedule { .. } => (
            RunKnowledge::new(
                actor_level_on(db, company, Some(command.binding().run_as().user_id())).await?,
                AccessLevel::PUBLIC,
            ),
            human_input_exactness(HumanInputClass::AuthoredConfiguration, ExactnessTarget::Run),
        ),
        TriggerSource::Message { message_id } => {
            let ceiling = thread_audience_on(db, company, command.association()).await?;
            let stamp = sqlx::query_as::<_, TriggerStamp>(
                "SELECT access_level::smallint AS access_level,role,content_exact FROM messages \
                 WHERE company_id=$1 AND id=$2",
            )
            .bind(company.as_uuid())
            .bind(message_id.as_uuid())
            .fetch_optional(&mut *db)
            .await?
            .ok_or_else(missing)?;
            let content = AccessLevel::try_from(stamp.access_level)
                .map_err(|e| AppError::Internal(e.into()))?;
            if content > ceiling {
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
        actor_id: Uuid,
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
            // A channel call's child answers an agent on a fresh desk thread (AWC-P03 D5):
            // agents do not lower its audience, so its ceiling bounds it unless a human reader
            // on the thread reads lower. Any other thread is its lowest human reader.
            let readers = thread_readers_on(db, company, target, thread_id).await?;
            match call_ceiling_on(db, company, run).await? {
                Some(ceiling) => Ok(AccessLevel::lowest(readers.into_iter().chain([ceiling]))),
                None => Ok(audience_level(readers)),
            }
        }
        _ => actor_level_on(db, company, Some(destination.actor_id)).await,
    }
}

/// The stored ceiling of `run` when it is a recorded channel call's child.
async fn call_ceiling_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<Option<AccessLevel>> {
    let ceiling: Option<i16> = sqlx::query_scalar(
        "SELECT child.knowledge_ceiling::smallint FROM workflow_channel_calls AS call \
         JOIN workflow_runs AS child ON child.company_id=call.company_id AND child.id=call.child_run_id \
         WHERE call.company_id=$1 AND call.child_run_id=$2",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_optional(&mut *db)
    .await?;
    ceiling
        .map(|ceiling| AccessLevel::try_from(ceiling).map_err(|e| AppError::Internal(e.into())))
        .transpose()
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
