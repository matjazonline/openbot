//! Profile erasure and export (plan 06, 06A): the erasure request, the maintenance
//! steps that finish it, idle marking, and the bounded personal-data export.
use super::postgres::{add_suppression, audit, d, profile_value, read_filter, release, require};
use super::segments::{deadline, timed};
use crate::{
    adapters::{
        management::{Actor, ActorKind, Authorized},
        postgres::Tx,
        setup::postgres::SetupPostgres,
    },
    application::{
        crm::{Result, invalid},
        identity::{CompanyId, Failure, Permission},
        setup::StoreId,
    },
};
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

/// Export bounds (G9): rows of each kind, and stored JSON text plus a fixed charge
/// per row for its other columns.
pub const EXPORT_MAX_ACTIVITIES: i64 = 10_000;
pub const EXPORT_MAX_HISTORY: i64 = 10_000;
pub const EXPORT_MAX_BYTES: i64 = 8 * 1024 * 1024;
pub const EXPORT_ROW_BYTES: i64 = 512;

/// `DELETE /v1/profiles/{id}` (G3). The profile is unreachable when this commits;
/// maintenance removes the rest. A repeat answers the same state with no entries.
pub async fn erase(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    suppress_identifiers: bool,
) -> Result<Value> {
    require(p, Permission::ManageIntegrations, None)?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let row = sqlx::query("SELECT store_id,erasing_at IS NOT NULL AS erasing FROM attribution_profiles WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3) FOR UPDATE")
        .bind(company.0)
        .bind(id)
        .bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut *tx)
        .await
        .map_err(timed)?
        .ok_or(Failure::NotFound)?;
    let scope = StoreId(row.try_get("store_id").map_err(timed)?);
    let mut added = 0_i64;
    if !row.try_get::<bool, _>("erasing").map_err(timed)? {
        let actor = p.actor();
        if suppress_identifiers {
            let identifiers: Vec<(String, String)> = sqlx::query_as("SELECT kind,value FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 ORDER BY kind,value")
                .bind(company.0).bind(scope.0).bind(id)
                .fetch_all(&mut *tx).await.map_err(timed)?;
            for (kind, value) in identifiers {
                if add_suppression(&mut tx, actor, scope, &kind, &value, "asked")
                    .await?
                    .is_some()
                {
                    added += 1;
                }
            }
        }
        release(&mut tx, company, scope, id).await?;
        sqlx::query("UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE company_id=$1 AND store_id=$2 AND id=$3")
            .bind(company.0).bind(scope.0).bind(id)
            .execute(&mut *tx).await.map_err(timed)?;
        // The flag is in the action; identifier values are not recorded.
        let action = if suppress_identifiers {
            "profile.erase.suppress"
        } else {
            "profile.erase"
        };
        audit(&mut tx, actor, action, id).await?;
        sqlx::query("UPDATE attribution_tenants SET maintenance_due_at=clock_timestamp() WHERE company_id=$1")
            .bind(company.0)
            .execute(&mut *tx).await.map_err(timed)?;
    }
    let mut value: Value = sqlx::query_scalar("SELECT jsonb_build_object('id',id,'store_id',store_id,'state','erasing','erasing_at',erasing_at) FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND id=$3")
        .bind(company.0).bind(scope.0).bind(id)
        .fetch_one(&mut *tx).await.map_err(timed)?;
    value["suppressions_added"] = json!(added);
    tx.commit().await.map_err(timed)?;
    tracing::info!(operation = "profile_erase", suppressions_added = added);
    Ok(value)
}

/// One profile's stored data (G9), read in one bounded transaction and returned for
/// the caller to send after commit.
pub async fn export(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::ManageIntegrations, None)?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let scope =
        super::postgres::reachable(&mut tx, company, read_filter(p, None)?, id, false).await?;
    let size = sqlx::query(EXPORT_SIZE)
        .bind(company.0)
        .bind(scope.0)
        .bind(id)
        .bind(EXPORT_ROW_BYTES)
        .fetch_one(&mut *tx)
        .await
        .map_err(timed)?;
    let activities: i64 = size.try_get("activities").map_err(timed)?;
    let history: i64 = size.try_get("history").map_err(timed)?;
    let bytes: i64 = size.try_get("bytes").map_err(timed)?;
    if activities > EXPORT_MAX_ACTIVITIES
        || history > EXPORT_MAX_HISTORY
        || bytes > EXPORT_MAX_BYTES
    {
        tracing::info!(
            operation = "profile_export",
            outcome = "too_large",
            activities,
            history,
            bytes
        );
        return Err(invalid("export_too_large"));
    }
    let profile = profile_value(&mut tx, company, Some(scope), id).await?;
    let mut document: Value = sqlx::query_scalar(EXPORT_DOCUMENT)
        .bind(company.0)
        .bind(scope.0)
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .map_err(timed)?;
    document["profile"] = profile;
    audit(&mut tx, p.actor(), "profile.export", id).await?;
    tx.commit().await.map_err(timed)?;
    tracing::info!(
        operation = "profile_export",
        outcome = "exported",
        activities,
        history,
        bytes
    );
    Ok(document)
}

/// Counted before anything is read (G9): JSON text as stored plus `$4` bytes per row.
const EXPORT_SIZE: &str = "WITH e AS (SELECT id FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND profile_id=$3), \
    a AS (SELECT count(*) AS n,COALESCE(sum(octet_length(properties::text)),0) AS b FROM attribution_activities WHERE company_id=$1 AND store_id=$2 AND profile_id=$3), \
    h AS (SELECT count(*) AS n FROM attribution_enrollment_stage_changes x JOIN e ON x.enrollment_id=e.id WHERE x.company_id=$1 AND x.store_id=$2), \
    o AS (SELECT (SELECT count(*) FROM e)+(SELECT count(*) FROM attribution_links WHERE company_id=$1 AND store_id=$2 AND profile_id=$3)+(SELECT count(*) FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND profile_id=$3)+(SELECT count(*) FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND profile_id=$3)+1 AS n) \
    SELECT a.n AS activities,h.n AS history,(a.b+(SELECT octet_length(attributes::text) FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND id=$3)+$4*(a.n+h.n+o.n))::int8 AS bytes FROM a,h,o";

/// Everything stored about the person except what the contract lists as omitted:
/// unsubscribe tokens, audit rows, anonymous clicks and orders, other profiles.
const EXPORT_DOCUMENT: &str = "SELECT jsonb_build_object('format','attribution.profile-export.v1','exported_at',clock_timestamp(), \
    'suppressions',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',s.id,'kind',s.kind,'value',s.value,'reason',s.reason,'created_at',s.created_at) ORDER BY s.created_at,s.id) FROM attribution_suppressions s WHERE s.company_id=$1 AND s.store_id=$2 AND EXISTS(SELECT 1 FROM attribution_profile_identifiers i WHERE i.company_id=s.company_id AND i.store_id=s.store_id AND i.profile_id=$3 AND ((s.kind=i.kind AND s.value=i.value) OR (s.kind='domain' AND i.kind='email' AND s.value=i.email_domain)))),'[]'::jsonb), \
    'enrollments',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',e.id,'campaign_id',e.campaign_id,'campaign_name',c.name,'ad_id',e.ad_id,'stage',e.stage,'stage_changed_at',e.stage_changed_at,'entered_at',e.entered_at, \
        'history',COALESCE((SELECT jsonb_agg(jsonb_build_object('from_stage',x.from_stage,'to_stage',x.to_stage,'changed_at',x.changed_at,'cause',x.cause,'activity_id',x.activity_id) ORDER BY x.seq) FROM attribution_enrollment_stage_changes x WHERE x.company_id=e.company_id AND x.store_id=e.store_id AND x.enrollment_id=e.id),'[]'::jsonb)) ORDER BY e.entered_at,e.id) \
        FROM attribution_enrollments e JOIN attribution_campaigns c ON c.company_id=e.company_id AND c.store_id=e.store_id AND c.id=e.campaign_id WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=$3),'[]'::jsonb), \
    'activities',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',a.id,'type',a.type_name,'channel',a.channel,'direction',a.direction,'occurred_at',a.occurred_at,'received_at',a.received_at,'campaign_id',a.campaign_id,'campaign_name',a.campaign_name,'ad_id',a.ad_id,'ad_name',a.ad_name,'properties',a.properties,'suppressed_at_write',a.suppressed_at_write) ORDER BY a.occurred_at,a.id) FROM attribution_activities a WHERE a.company_id=$1 AND a.store_id=$2 AND a.profile_id=$3),'[]'::jsonb), \
    'prospect_links',COALESCE((SELECT jsonb_agg(jsonb_build_object('id',l.id,'ad_id',l.ad_id,'created_at',l.created_at) ORDER BY l.created_at,l.id) FROM attribution_links l WHERE l.company_id=$1 AND l.store_id=$2 AND l.profile_id=$3),'[]'::jsonb))";

// ---- Maintenance (G6, G7) ----------------------------------------------------------

/// Charges `rows` to the batch budget; a step never runs with nothing left.
fn charge(remaining: &mut i64, rows: u64) {
    *remaining = (*remaining - rows as i64).max(0);
}

/// One bounded statement of an erasure step: `$1` company, `$2` store, `$3` profile,
/// `$4` the rows left. Returns whether the step is finished (fewer rows than asked).
async fn step(
    tx: &mut Tx,
    sql: &str,
    store: StoreId,
    company: CompanyId,
    profile: Uuid,
    remaining: &mut i64,
) -> Result<bool> {
    let limit = *remaining;
    let rows = sqlx::query(sql)
        .bind(company.0)
        .bind(store.0)
        .bind(profile)
        .bind(limit)
        .execute(&mut **tx)
        .await
        .map_err(d)?
        .rows_affected();
    charge(remaining, rows);
    Ok((rows as i64) < limit)
}

/// The erasure steps in foreign-key order (G6). Every statement is idempotent, so a
/// batch that ends (budget, deadline, failure) resumes at the first step with work.
const ERASE_STEPS: [&str; 10] = [
    // 1. release: tokens not kept by a do-not-contact entry, then identifiers, tags.
    "DELETE FROM attribution_unsubscribe_tokens WHERE ctid IN (SELECT t.ctid FROM attribution_unsubscribe_tokens t JOIN attribution_profile_identifiers i ON i.company_id=t.company_id AND i.store_id=t.store_id AND i.kind=t.kind AND i.value=t.value WHERE i.company_id=$1 AND i.store_id=$2 AND i.profile_id=$3 AND NOT EXISTS(SELECT 1 FROM attribution_suppressions s WHERE s.company_id=i.company_id AND s.store_id=i.store_id AND ((s.kind=i.kind AND s.value=i.value) OR (s.kind='domain' AND i.kind='email' AND s.value=i.email_domain))) LIMIT $4)",
    "DELETE FROM attribution_profile_identifiers WHERE ctid IN (SELECT ctid FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4)",
    "DELETE FROM attribution_profile_tags WHERE ctid IN (SELECT ctid FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4)",
    // 2-4. entered rows, history, enrollments.
    "DELETE FROM attribution_enrollment_stages_entered WHERE ctid IN (SELECT x.ctid FROM attribution_enrollment_stages_entered x JOIN attribution_enrollments e ON e.company_id=x.company_id AND e.store_id=x.store_id AND e.id=x.enrollment_id WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=$3 LIMIT $4)",
    "DELETE FROM attribution_enrollment_stage_changes WHERE ctid IN (SELECT x.ctid FROM attribution_enrollment_stage_changes x JOIN attribution_enrollments e ON e.company_id=x.company_id AND e.store_id=x.store_id AND e.id=x.enrollment_id WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=$3 LIMIT $4)",
    "DELETE FROM attribution_enrollments WHERE ctid IN (SELECT ctid FROM attribution_enrollments WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4)",
    // 5. activities (timeline index).
    "DELETE FROM attribution_activities WHERE ctid IN (SELECT ctid FROM attribution_activities WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4)",
    // 6. prospect links become ordinary links of their ad.
    "UPDATE attribution_links SET profile_id=NULL,revision=revision+1 WHERE ctid IN (SELECT ctid FROM attribution_links WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 LIMIT $4)",
    // 7. members of an erased organization.
    "UPDATE attribution_profiles SET organization_id=NULL,revision=revision+1,updated_at=clock_timestamp() WHERE ctid IN (SELECT ctid FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND organization_id=$3 LIMIT $4)",
    // 8. the profile row, once nothing references it.
    "DELETE FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND id=$3 AND erasing_at IS NOT NULL AND $4>0",
];

/// Erases marked profiles, oldest mark first, within the budget. Returns whether
/// erasure work is still pending after this batch.
pub async fn erase_marked(tx: &mut Tx, company: CompanyId, remaining: &mut i64) -> Result<bool> {
    loop {
        let next: Option<(Uuid, Uuid)> = sqlx::query_as("SELECT id,store_id FROM attribution_profiles WHERE company_id=$1 AND erasing_at IS NOT NULL ORDER BY erasing_at,id LIMIT 1")
            .bind(company.0)
            .fetch_optional(&mut **tx).await.map_err(d)?;
        let Some((profile, store)) = next else {
            return Ok(false);
        };
        if *remaining == 0 {
            return Ok(true);
        }
        let before = *remaining;
        let (last, steps) = ERASE_STEPS.split_last().expect("erasure has steps");
        for sql in steps {
            if !step(tx, sql, StoreId(store), company, profile, remaining).await? || *remaining == 0
            {
                return Ok(true);
            }
        }
        // Every child row is gone: deleting the row finishes this profile, and the
        // loop then asks whether another one is waiting.
        step(tx, last, StoreId(store), company, profile, remaining).await?;
        if *remaining == before {
            // The row was selected as erasing and nothing changed: never spin on it.
            tracing::error!(operation = "profile_erasure", outcome = "no_progress");
            return Err(Failure::Unavailable.into());
        }
    }
}

/// Marks profiles idle past `days` for erasure (G7), through the idle index, each
/// with a `profile.erase.idle` audit row by the service.
pub async fn mark_idle(
    tx: &mut Tx,
    company: CompanyId,
    days: u32,
    remaining: &mut i64,
) -> Result<()> {
    if *remaining == 0 {
        return Ok(());
    }
    let marked: Vec<Uuid> = sqlx::query_scalar("UPDATE attribution_profiles SET erasing_at=clock_timestamp() WHERE company_id=$1 AND id IN (SELECT id FROM attribution_profiles WHERE company_id=$1 AND erasing_at IS NULL AND active_at<transaction_timestamp()-make_interval(days=>$2) ORDER BY active_at,id LIMIT $3 FOR UPDATE) RETURNING id")
        .bind(company.0).bind(days as i32).bind(*remaining)
        .fetch_all(&mut **tx).await.map_err(d)?;
    charge(remaining, marked.len() as u64);
    for id in &marked {
        let actor = Actor {
            company,
            kind: ActorKind::Service,
            id: *id,
        };
        audit(tx, actor, "profile.erase.idle", *id).await?;
    }
    if !marked.is_empty() {
        tracing::info!(operation = "profile_idle", marked = marked.len());
    }
    Ok(())
}
