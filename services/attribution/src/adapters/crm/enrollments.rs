//! Campaign stage lists, enrollments, stage movement and stage history (plan 03).
//! Every transaction holds the tenant lock (`Authorized::begin`, or the maintenance
//! batch's own lock), and stage decisions also lock the enrollment row. A change
//! writes history only when the locked row's old stage differs from the new one.
use super::postgres::{
    SUPPRESSED, audit, d, open, read_filter, require, seal, store_scope, suppressed_identifiers,
};
use crate::{
    adapters::{
        management::{Actor, Authorized},
        postgres::Tx,
        setup::postgres::SetupPostgres,
    },
    application::{
        crm::{
            Error, Result, conflict,
            enrollments::*,
            invalid,
            profiles::{Identifier, limit, token},
        },
        identity::{CompanyId, Failure, Permission},
        setup::{KeyScope, StoreId},
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, QueryBuilder, Row};
use uuid::Uuid;

const ENROLLMENT_SELECT: &str = "SELECT jsonb_build_object('id',e.id,'store_id',e.store_id,'campaign_id',e.campaign_id,'profile_id',e.profile_id,'ad_id',e.ad_id,'stage',e.stage,'final',(e.stage='stopped' OR e.stage=ANY(c.final_stages)) IS TRUE,'stage_changed_at',e.stage_changed_at,'entered_at',e.entered_at,'revision',e.revision,'actor_kind',e.actor_kind)";
const ENROLLMENT_FROM: &str = " FROM attribution_enrollments e JOIN attribution_campaigns c ON c.company_id=e.company_id AND c.store_id=e.store_id AND c.id=e.campaign_id";
const STAGES_PROJECTION: &str = "SELECT jsonb_build_object('campaign_id',c.id,'store_id',c.store_id,'stages',to_jsonb(c.stages),'final_stages',to_jsonb(c.final_stages),'revision',c.stages_revision) FROM attribution_campaigns c";
const HISTORY_PROJECTION: &str = "SELECT jsonb_build_object('seq',h.seq,'from_stage',h.from_stage,'to_stage',h.to_stage,'changed_at',h.changed_at,'cause',h.cause,'activity_id',h.activity_id,'actor_kind',h.actor_kind) FROM attribution_enrollment_stage_changes h";

fn digest(value: &Value) -> String {
    Sha256::digest(value.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Clone, Copy)]
enum Cause {
    Enrollment {
        actor: Actor,
        activity: Option<Uuid>,
    },
    Activity(Uuid),
    Manual(Actor),
}

#[allow(clippy::too_many_arguments)]
async fn history(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    enrollment: Uuid,
    campaign: Uuid,
    profile: Uuid,
    from: Option<&str>,
    to: Option<&str>,
    cause: Cause,
) -> Result<()> {
    let (name, activity, actor) = match cause {
        Cause::Enrollment { actor, activity } => ("enrollment", activity, Some(actor)),
        Cause::Activity(activity) => ("activity", Some(activity), None),
        Cause::Manual(actor) => ("manual", None, Some(actor)),
    };
    sqlx::query("INSERT INTO attribution_enrollment_stage_changes(company_id,store_id,enrollment_id,campaign_id,profile_id,from_stage,to_stage,cause,activity_id,actor_kind,actor_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
        .bind(company.0).bind(store.0).bind(enrollment).bind(campaign).bind(profile)
        .bind(from).bind(to).bind(name).bind(activity)
        .bind(actor.map(|a| a.kind.as_str())).bind(actor.map(|a| a.id))
        .execute(&mut **tx).await.map_err(d)?;
    if let Some(stage) = to {
        sqlx::query("INSERT INTO attribution_enrollment_stages_entered(company_id,store_id,campaign_id,enrollment_id,stage,entered_at) SELECT company_id,store_id,campaign_id,id,$3,entered_at FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND id=$4 ON CONFLICT DO NOTHING")
            .bind(company.0).bind(store.0).bind(stage).bind(enrollment)
            .execute(&mut **tx).await.map_err(d)?;
    }
    Ok(())
}

struct Campaign {
    stages: Vec<String>,
    final_stages: Vec<String>,
}

/// The campaign in the store, optionally locked. Absent → `missing`.
async fn campaign(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    id: Uuid,
    lock: bool,
    missing: Error,
) -> Result<Campaign> {
    let sql = format!(
        "SELECT stages,final_stages FROM attribution_campaigns WHERE company_id=$1 AND store_id=$2 AND id=$3{}",
        if lock { " FOR UPDATE" } else { "" }
    );
    let row = sqlx::query(&sql)
        .bind(company.0)
        .bind(store.0)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(d)?
        .ok_or(missing)?;
    Ok(Campaign {
        stages: row.try_get("stages").map_err(d)?,
        final_stages: row.try_get("final_stages").map_err(d)?,
    })
}

// ---- Stage lists -------------------------------------------------------------

/// The campaign's store as the caller may see it; another store's campaign is not found.
async fn campaign_store(tx: &mut Tx, p: &Authorized, id: Uuid) -> Result<StoreId> {
    let store: Uuid = sqlx::query_scalar("SELECT store_id FROM attribution_campaigns WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3)")
        .bind(p.company().0).bind(id).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut **tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    Ok(StoreId(store))
}

async fn stages_value(tx: &mut Tx, company: CompanyId, id: Uuid) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "{STAGES_PROJECTION} WHERE c.company_id=$1 AND c.id=$2"
    ))
    .bind(company.0)
    .bind(id)
    .fetch_one(&mut **tx)
    .await
    .map_err(d)
}

pub async fn read_stages(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::DefinitionsWrite))?;
    let mut tx = p.begin(store).await?;
    campaign_store(&mut tx, p, id).await?;
    let value = stages_value(&mut tx, p.company(), id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

/// Replaces the stage list. An identical list is returned unchanged whatever the
/// revision (natural retry); otherwise a stale revision is 409. Dropping a stage an
/// enrollment currently holds is 409 `stage_in_use`.
pub async fn put_stages(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    write: StagesWrite,
) -> Result<Value> {
    require(p, Permission::ManageLinks, Some(KeyScope::DefinitionsWrite))?;
    let (revision, list) = write.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = campaign_store(&mut tx, p, id).await?;
    let current = campaign(&mut tx, company, scope, id, true, Failure::NotFound.into()).await?;
    if current.stages == list.stages && current.final_stages == list.final_stages {
        let value = stages_value(&mut tx, company, id).await?;
        tx.commit().await.map_err(d)?;
        return Ok(value);
    }
    let stored: i64 = sqlx::query_scalar(
        "SELECT stages_revision FROM attribution_campaigns WHERE company_id=$1 AND id=$2",
    )
    .bind(company.0)
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .map_err(d)?;
    if stored != revision {
        return Err(conflict("stale_revision"));
    }
    let removed: Vec<&String> = current
        .stages
        .iter()
        .filter(|s| !list.stages.contains(s))
        .collect();
    for stage in removed {
        let held: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND stage=$4)")
            .bind(company.0).bind(scope.0).bind(id).bind(stage)
            .fetch_one(&mut *tx).await.map_err(d)?;
        if held {
            return Err(conflict("stage_in_use"));
        }
    }
    sqlx::query("UPDATE attribution_campaigns SET stages=$3,final_stages=$4,stages_revision=stages_revision+1 WHERE company_id=$1 AND id=$2")
        .bind(company.0).bind(id).bind(&list.stages).bind(&list.final_stages)
        .execute(&mut *tx).await.map_err(d)?;
    audit(&mut tx, p.actor(), "campaign.stages", id).await?;
    let value = stages_value(&mut tx, company, id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

// ---- Enrollment ----------------------------------------------------------------

async fn enrollment_value(
    tx: &mut Tx,
    company: CompanyId,
    store: Option<StoreId>,
    id: Uuid,
) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "{ENROLLMENT_SELECT}{ENROLLMENT_FROM} WHERE e.company_id=$1 AND e.id=$2 AND ($3::uuid IS NULL OR e.store_id=$3)"
    ))
    .bind(company.0)
    .bind(id)
    .bind(store.map(|s| s.0))
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(Failure::NotFound.into())
}

/// The production variant assignment: the campaign's enabled ads in id order,
/// indexed by `pick`. `random` is a parameter so a seeded sample can run through it.
pub async fn assign_variant(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    campaign: Uuid,
    random: u128,
) -> Result<Option<Uuid>> {
    let ads: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM attribution_ads WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND enabled ORDER BY id")
        .bind(company.0).bind(store.0).bind(campaign)
        .fetch_all(&mut **tx).await.map_err(d)?;
    Ok(pick(ads.len(), random).map(|i| ads[i]))
}

/// Inserts an enrollment (at `stopped` when the profile is suppressed) with its
/// creation history row. The caller has checked campaign, profile and ad. Returns
/// the id and stage, and whether this call created it.
#[allow(clippy::too_many_arguments)]
async fn create(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    campaign: Uuid,
    profile: Uuid,
    ad: Option<Uuid>,
    suppressed: bool,
    actor: Actor,
    activity: Option<Uuid>,
) -> Result<(bool, Uuid, Option<String>)> {
    let stage = suppressed.then(|| STOPPED.to_owned());
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO attribution_enrollments(id,company_id,store_id,campaign_id,profile_id,ad_id,stage,actor_kind,actor_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT (company_id,store_id,campaign_id,profile_id) DO NOTHING RETURNING id")
        .bind(Uuid::new_v4()).bind(company.0).bind(store.0).bind(campaign).bind(profile)
        .bind(ad).bind(&stage).bind(actor.kind.as_str()).bind(actor.id)
        .fetch_optional(&mut **tx).await.map_err(d)?;
    match inserted {
        Some(id) => {
            // Enrolling the contact is a sign of life (plan 06, G2). An enrollment made
            // by an activity counts at the activity's own time, already recorded.
            if activity.is_none() {
                super::postgres::touch(tx, company, store, profile, None).await?;
            }
            let cause = Cause::Enrollment { actor, activity };
            history(
                tx,
                company,
                store,
                id,
                campaign,
                profile,
                None,
                stage.as_deref(),
                cause,
            )
            .await?;
            Ok((true, id, stage))
        }
        None => {
            // Unreachable while the tenant lock serializes writers.
            tracing::error!("attribution enrollment raced under the tenant lock");
            Err(Failure::Unavailable.into())
        }
    }
}

/// Idempotent on (campaign, profile): an existing enrollment is returned unchanged.
pub async fn enroll(
    store: &SetupPostgres,
    p: &Authorized,
    write: EnrollmentWrite,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))?;
    let variant = write.variant()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, write.store_id).await?;
    campaign(
        &mut tx,
        company,
        scope,
        write.campaign_id,
        false,
        invalid("campaign_invalid"),
    )
    .await?;
    let suppressed: bool = sqlx::query_scalar(&format!(
        "SELECT {SUPPRESSED} FROM attribution_profiles p WHERE p.company_id=$1 AND p.store_id=$2 AND p.id=$3 AND p.erasing_at IS NULL"
    ))
    .bind(company.0).bind(scope.0).bind(write.profile_id.0)
    .fetch_optional(&mut *tx).await.map_err(d)?
    .ok_or(Failure::NotFound)?;
    let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND profile_id=$4")
        .bind(company.0).bind(scope.0).bind(write.campaign_id).bind(write.profile_id.0)
        .fetch_optional(&mut *tx).await.map_err(d)?;
    if let Some(id) = existing {
        let value = enrollment_value(&mut tx, company, Some(scope), id).await?;
        tx.commit().await.map_err(d)?;
        return Ok((false, value));
    }
    let ad = match variant {
        Variant::None => None,
        Variant::Assign => {
            assign_variant(
                &mut tx,
                company,
                scope,
                write.campaign_id,
                Uuid::new_v4().as_u128(),
            )
            .await?
        }
        Variant::Named(ad) => {
            // A disabled ad is withdrawn from new sends, so it cannot be named.
            let enabled: bool = sqlx::query_scalar("SELECT enabled FROM attribution_ads WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND id=$4")
                .bind(company.0).bind(scope.0).bind(write.campaign_id).bind(ad)
                .fetch_optional(&mut *tx).await.map_err(d)?
                .unwrap_or(false);
            if !enabled {
                return Err(invalid("ad_invalid"));
            }
            Some(ad)
        }
    };
    let (_, id, _) = create(
        &mut tx,
        company,
        scope,
        write.campaign_id,
        write.profile_id.0,
        ad,
        suppressed,
        p.actor(),
        None,
    )
    .await?;
    let value = enrollment_value(&mut tx, company, Some(scope), id).await?;
    tx.commit().await.map_err(d)?;
    Ok((true, value))
}

/// The enrollment a prospect link for `ad` needs (plan 04, G6): created with `ad` as
/// its variant when absent; one without a variant adopts `ad` (revision +1, audit);
/// one with another variant is refused so the A/B comparison stays clean. The caller
/// holds the tenant lock and has refused a suppressed profile.
#[allow(clippy::too_many_arguments)]
pub async fn prospect_variant(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    campaign: Uuid,
    profile: Uuid,
    ad: Uuid,
    actor: Actor,
) -> Result<()> {
    let locked = sqlx::query("SELECT id,ad_id FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND profile_id=$4 FOR UPDATE")
        .bind(company.0).bind(store.0).bind(campaign).bind(profile)
        .fetch_optional(&mut **tx).await.map_err(d)?;
    let Some(row) = locked else {
        create(
            tx,
            company,
            store,
            campaign,
            profile,
            Some(ad),
            false,
            actor,
            None,
        )
        .await?;
        return Ok(());
    };
    let id: Uuid = row.try_get("id").map_err(d)?;
    match row.try_get::<Option<Uuid>, _>("ad_id").map_err(d)? {
        Some(current) if current == ad => Ok(()),
        Some(_) => Err(conflict("variant_conflict")),
        None => {
            let adopted = sqlx::query("UPDATE attribution_enrollments SET ad_id=$3,revision=revision+1 WHERE company_id=$1 AND id=$2 AND ad_id IS NULL")
                .bind(company.0).bind(id).bind(ad)
                .execute(&mut **tx).await.map_err(d)?
                .rows_affected();
            if adopted != 1 {
                // Unreachable: the row is locked and was read without a variant.
                return Err(Failure::Unavailable.into());
            }
            audit(tx, actor, "enrollment.variant", id).await
        }
    }
}

/// Stage movement by a newly stored activity (G6). Called by `record_core` when the
/// activity names a campaign and its type carries a stage. Forward only, by list
/// position; never out of a final stage; never into `stopped` (it cannot be listed).
#[allow(clippy::too_many_arguments)]
pub async fn advance(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    actor: Actor,
    campaign_id: Uuid,
    profile: Uuid,
    stage: &str,
    activity: Uuid,
    suppressed: bool,
) -> Result<()> {
    let c = campaign(
        tx,
        company,
        store,
        campaign_id,
        false,
        invalid("campaign_invalid"),
    )
    .await?;
    if !c.stages.iter().any(|s| s == stage) {
        return Ok(());
    }
    let locked = sqlx::query("SELECT id,stage FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND profile_id=$4 FOR UPDATE")
        .bind(company.0).bind(store.0).bind(campaign_id).bind(profile)
        .fetch_optional(&mut **tx).await.map_err(d)?;
    let (id, current) = match locked {
        Some(row) => (
            row.try_get::<Uuid, _>("id").map_err(d)?,
            row.try_get::<Option<String>, _>("stage").map_err(d)?,
        ),
        None => {
            let (_, id, stage) = create(
                tx,
                company,
                store,
                campaign_id,
                profile,
                None,
                suppressed,
                actor,
                Some(activity),
            )
            .await?;
            (id, stage)
        }
    };
    if !advances(&c.stages, &c.final_stages, current.as_deref(), stage) {
        return Ok(());
    }
    sqlx::query("UPDATE attribution_enrollments SET stage=$3,stage_changed_at=clock_timestamp(),revision=revision+1 WHERE company_id=$1 AND id=$2")
        .bind(company.0).bind(id).bind(stage)
        .execute(&mut **tx).await.map_err(d)?;
    history(
        tx,
        company,
        store,
        id,
        campaign_id,
        profile,
        current.as_deref(),
        Some(stage),
        Cause::Activity(activity),
    )
    .await
}

/// A manual stage change (G7): any declared stage, `stopped` or none, in any
/// direction. Equal to the current stage → unchanged, checked before the revision.
/// While the profile is suppressed only `stopped` or a final stage may be set.
pub async fn update(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    write: EnrollmentUpdate,
) -> Result<Value> {
    require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))?;
    let (revision, stage) = write.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let row = sqlx::query(&format!("SELECT e.store_id,e.campaign_id,e.profile_id,e.stage,e.revision,c.stages,c.final_stages,(SELECT {SUPPRESSED} FROM attribution_profiles p WHERE p.company_id=e.company_id AND p.store_id=e.store_id AND p.id=e.profile_id) AS suppressed FROM attribution_enrollments e JOIN attribution_campaigns c ON c.company_id=e.company_id AND c.store_id=e.store_id AND c.id=e.campaign_id WHERE e.company_id=$1 AND e.id=$2 AND ($3::uuid IS NULL OR e.store_id=$3) AND EXISTS(SELECT 1 FROM attribution_profiles r WHERE r.company_id=e.company_id AND r.store_id=e.store_id AND r.id=e.profile_id AND r.erasing_at IS NULL) FOR UPDATE OF e"))
        .bind(company.0).bind(id).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let scope = StoreId(row.try_get("store_id").map_err(d)?);
    let stages: Vec<String> = row.try_get("stages").map_err(d)?;
    let final_stages: Vec<String> = row.try_get("final_stages").map_err(d)?;
    if let Some(s) = &stage
        && s != STOPPED
        && !stages.contains(s)
    {
        return Err(invalid("stage_invalid"));
    }
    let current: Option<String> = row.try_get("stage").map_err(d)?;
    if current == stage {
        let value = enrollment_value(&mut tx, company, Some(scope), id).await?;
        tx.commit().await.map_err(d)?;
        return Ok(value);
    }
    if row.try_get::<i64, _>("revision").map_err(d)? != revision {
        return Err(conflict("stale_revision"));
    }
    if row.try_get::<bool, _>("suppressed").map_err(d)?
        && !is_final(stage.as_deref(), &final_stages)
    {
        return Err(conflict("profile_suppressed"));
    }
    sqlx::query("UPDATE attribution_enrollments SET stage=$3,stage_changed_at=clock_timestamp(),revision=revision+1 WHERE company_id=$1 AND id=$2")
        .bind(company.0).bind(id).bind(&stage)
        .execute(&mut *tx).await.map_err(d)?;
    let actor = p.actor();
    history(
        &mut tx,
        company,
        scope,
        id,
        row.try_get("campaign_id").map_err(d)?,
        row.try_get("profile_id").map_err(d)?,
        current.as_deref(),
        stage.as_deref(),
        Cause::Manual(actor),
    )
    .await?;
    audit(&mut tx, actor, "enrollment.stage", id).await?;
    let profile: Uuid = row.try_get("profile_id").map_err(d)?;
    super::postgres::touch(&mut tx, company, scope, profile, None).await?;
    let value = enrollment_value(&mut tx, company, Some(scope), id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

// ---- Do-not-contact stopping (G8) ------------------------------------------------

/// Stops the non-final enrollments of `profiles`, one history row each. The old
/// stage comes from the locked row; enrollments already final are not touched.
pub async fn stop_profiles(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    profiles: &[Uuid],
) -> Result<u64> {
    if profiles.is_empty() {
        return Ok(0);
    }
    let stopped = sqlx::query(
        "WITH target AS (
            SELECT e.id,e.stage FROM attribution_enrollments e JOIN attribution_campaigns c ON c.company_id=e.company_id AND c.store_id=e.store_id AND c.id=e.campaign_id
            WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=ANY($3)
              AND (e.stage IS NULL OR (e.stage<>'stopped' AND NOT e.stage=ANY(c.final_stages)))
            FOR UPDATE OF e
        ), moved AS (
            UPDATE attribution_enrollments e SET stage='stopped',stage_changed_at=clock_timestamp(),revision=e.revision+1
            FROM target t WHERE e.company_id=$1 AND e.store_id=$2 AND e.id=t.id
            RETURNING e.id,e.campaign_id,e.profile_id,e.entered_at,t.stage AS from_stage
        ), entered AS (
            INSERT INTO attribution_enrollment_stages_entered(company_id,store_id,campaign_id,enrollment_id,stage,entered_at)
            SELECT $1,$2,campaign_id,id,'stopped',entered_at FROM moved ON CONFLICT DO NOTHING
        ) INSERT INTO attribution_enrollment_stage_changes(company_id,store_id,enrollment_id,campaign_id,profile_id,from_stage,to_stage,cause)
          SELECT $1,$2,id,campaign_id,profile_id,from_stage,'stopped','suppression' FROM moved",
    )
    .bind(company.0)
    .bind(store.0)
    .bind(profiles)
    .execute(&mut **tx)
    .await
    .map_err(d)?
    .rows_affected();
    Ok(stopped)
}

/// A new do-not-contact entry, in its own transaction: profiles holding an equal
/// identifier stop now; a domain entry also queues maintenance for email addresses.
pub async fn on_suppression(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    kind: &str,
    value: &str,
) -> Result<()> {
    let profiles: Vec<Uuid> = sqlx::query_scalar("SELECT profile_id FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND kind=$3 AND value=$4")
        .bind(company.0).bind(store.0).bind(kind).bind(value)
        .fetch_all(&mut **tx).await.map_err(d)?;
    stop_profiles(tx, company, store, &profiles).await?;
    if kind == "domain" {
        sqlx::query("UPDATE attribution_tenants SET maintenance_due_at=clock_timestamp() WHERE company_id=$1")
            .bind(company.0)
            .execute(&mut **tx)
            .await
            .map_err(d)?;
    }
    Ok(())
}

/// An identifier newly attached to a profile (F2): if it is suppressed, exactly or
/// by domain, the profile's open enrollments stop in the same transaction.
pub async fn on_identifier(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    profile: Uuid,
    identifier: &Identifier,
) -> Result<()> {
    let suppressed =
        suppressed_identifiers(tx, company, store, std::slice::from_ref(identifier)).await?;
    if suppressed.first().copied().unwrap_or(false) {
        stop_profiles(tx, company, store, &[profile]).await?;
    }
    Ok(())
}

/// One maintenance pass over the oldest pending domain entry (G8/F1/F6). Reads at
/// most `remaining` email identifiers after `stop_after`, stops their profiles'
/// open enrollments, and resumes from the last value next time. Identifiers read and
/// enrollments stopped both count against the budget. Returns whether an entry is
/// still pending afterwards. The caller holds the tenant lock.
pub async fn stop_domains(tx: &mut Tx, company: CompanyId, remaining: &mut i64) -> Result<bool> {
    let entry = sqlx::query("SELECT id,store_id,value,stop_after FROM attribution_suppressions WHERE company_id=$1 AND stop_pending ORDER BY created_at,id LIMIT 1 FOR UPDATE")
        .bind(company.0)
        .fetch_optional(&mut **tx).await.map_err(d)?;
    let Some(entry) = entry else {
        return Ok(false);
    };
    if *remaining <= 0 {
        return Ok(true);
    }
    let id: Uuid = entry.try_get("id").map_err(d)?;
    let store = StoreId(entry.try_get("store_id").map_err(d)?);
    let domain: String = entry.try_get("value").map_err(d)?;
    let after: Option<String> = entry.try_get("stop_after").map_err(d)?;
    let budget = *remaining;
    let rows = sqlx::query("SELECT profile_id,value FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND email_domain=$3 AND value>$4 ORDER BY value LIMIT $5")
        .bind(company.0).bind(store.0).bind(&domain).bind(after.unwrap_or_default()).bind(budget)
        .fetch_all(&mut **tx).await.map_err(d)?;
    let examined = rows.len() as i64;
    let mut profiles = Vec::with_capacity(rows.len());
    let mut last = None;
    for row in rows {
        profiles.push(row.try_get::<Uuid, _>("profile_id").map_err(d)?);
        last = Some(row.try_get::<String, _>("value").map_err(d)?);
    }
    let stopped = stop_profiles(tx, company, store, &profiles).await? as i64;
    *remaining = (*remaining - examined - stopped).max(0);
    if examined < budget {
        sqlx::query("UPDATE attribution_suppressions SET stop_pending=false,stop_after=NULL WHERE company_id=$1 AND id=$2")
            .bind(company.0).bind(id).execute(&mut **tx).await.map_err(d)?;
    } else {
        sqlx::query(
            "UPDATE attribution_suppressions SET stop_after=$3 WHERE company_id=$1 AND id=$2",
        )
        .bind(company.0)
        .bind(id)
        .bind(last)
        .execute(&mut **tx)
        .await
        .map_err(d)?;
    }
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_suppressions WHERE company_id=$1 AND stop_pending)")
        .bind(company.0)
        .fetch_one(&mut **tx)
        .await
        .map_err(d)
}

// ---- Reads -----------------------------------------------------------------------

pub async fn read(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let mut tx = p.begin(store).await?;
    let value = enrollment_value(&mut tx, p.company(), read_filter(p, None)?, id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub store_id: Option<StoreId>,
    pub campaign_id: Option<Uuid>,
    pub stage: Option<String>,
    pub entered_stage: Option<String>,
    pub ad_id: Option<Uuid>,
    pub profile_id: Option<Uuid>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct EnrollmentCursor {
    company: CompanyId,
    filters: String,
    at: DateTime<Utc>,
    after: Uuid,
}

pub async fn list(store: &SetupPostgres, p: &Authorized, q: EnrollmentQuery) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    for stage in [&q.stage, &q.entered_stage].into_iter().flatten() {
        if !token(stage, 64) {
            return Err(invalid("stage_invalid"));
        }
        // Stage tokens belong to one campaign; without it the filter would walk the store.
        if q.campaign_id.is_none() {
            return Err(invalid("campaign_required"));
        }
    }
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, q.store_id).await?;
    let filters = digest(&json!([
        scope.0,
        q.campaign_id,
        q.stage,
        q.entered_stage,
        q.ad_id,
        q.profile_id
    ]));
    let after = open(
        store,
        "enrollment-cursor",
        q.cursor.as_deref(),
        |c: &EnrollmentCursor| c.company == company && c.filters == filters,
    )?;
    // Only supplied filters become predicates, so each combination can use its index.
    let mut sql: QueryBuilder<Postgres> = QueryBuilder::new(ENROLLMENT_SELECT);
    // `entered_stage` drives from the entered-stages index, whose order (the
    // enrollment's entry time and id) is the list order, so a page reads one page.
    let (at, after_id) = match &q.entered_stage {
        Some(stage) => {
            sql.push(" FROM attribution_enrollment_stages_entered x JOIN attribution_enrollments e ON e.company_id=x.company_id AND e.store_id=x.store_id AND e.id=x.enrollment_id JOIN attribution_campaigns c ON c.company_id=e.company_id AND c.store_id=e.store_id AND c.id=e.campaign_id");
            sql.push(" WHERE x.company_id=").push_bind(company.0);
            sql.push(" AND x.store_id=").push_bind(scope.0);
            sql.push(" AND x.campaign_id=").push_bind(q.campaign_id);
            sql.push(" AND x.stage=").push_bind(stage.clone());
            ("x.entered_at", "x.enrollment_id")
        }
        None => {
            sql.push(ENROLLMENT_FROM);
            sql.push(" WHERE e.company_id=").push_bind(company.0);
            sql.push(" AND e.store_id=").push_bind(scope.0);
            ("e.entered_at", "e.id")
        }
    };
    if let Some(c) = q.campaign_id {
        sql.push(" AND e.campaign_id=").push_bind(c);
    }
    if let Some(s) = &q.stage {
        sql.push(" AND e.stage=").push_bind(s.clone());
    }
    if let Some(a) = q.ad_id {
        sql.push(" AND e.ad_id=").push_bind(a);
    }
    if let Some(profile) = q.profile_id {
        sql.push(" AND e.profile_id=").push_bind(profile);
    }
    if let Some(c) = &after {
        sql.push(format!(" AND ({at},{after_id})<("))
            .push_bind(c.at)
            .push(",")
            .push_bind(c.after)
            .push(")");
    }
    sql.push(format!(" ORDER BY {at} DESC,{after_id} DESC LIMIT "))
        .push_bind(limit + 1);
    let mut items: Vec<Value> = sql
        .build_query_scalar()
        .fetch_all(&mut *tx)
        .await
        .map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let last = items.last().ok_or(Failure::Unavailable)?;
        let at = last["entered_at"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .ok_or(Failure::Unavailable)?;
        let id = last["id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(Failure::Unavailable)?;
        Some(seal(
            store,
            "enrollment-cursor",
            &EnrollmentCursor {
                company,
                filters,
                at: at.with_timezone(&Utc),
                after: id,
            },
        )?)
    } else {
        None
    };
    tx.commit().await.map_err(d)?;
    Ok(json!({"items": items, "next_cursor": next}))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct HistoryCursor {
    company: CompanyId,
    enrollment: Uuid,
    after: i64,
}

/// One enrollment's stage history, oldest first.
pub async fn history_list(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    q: HistoryQuery,
) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope: Uuid = sqlx::query_scalar("SELECT store_id FROM attribution_enrollments WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3)")
        .bind(company.0).bind(id).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let after = open(
        store,
        "history-cursor",
        q.cursor.as_deref(),
        |c: &HistoryCursor| c.company == company && c.enrollment == id,
    )?;
    let mut items: Vec<Value> = sqlx::query_scalar(&format!(
        "{HISTORY_PROJECTION} WHERE h.company_id=$1 AND h.store_id=$2 AND h.enrollment_id=$3 AND h.seq>$4 ORDER BY h.seq LIMIT $5"
    ))
    .bind(company.0)
    .bind(scope)
    .bind(id)
    .bind(after.map_or(0, |c| c.after))
    .bind(limit + 1)
    .fetch_all(&mut *tx)
    .await
    .map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let seq = items
            .last()
            .and_then(|i| i["seq"].as_i64())
            .ok_or(Failure::Unavailable)?;
        Some(seal(
            store,
            "history-cursor",
            &HistoryCursor {
                company,
                enrollment: id,
                after: seq,
            },
        )?)
    } else {
        None
    };
    tx.commit().await.map_err(d)?;
    Ok(json!({"items": items, "next_cursor": next}))
}
