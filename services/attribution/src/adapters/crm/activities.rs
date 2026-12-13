//! Activity types and activities. Every transaction holds the tenant lock via
//! `Authorized::begin`, so a type change and an activity write of that type are
//! serialized, and competing deliveries of one `activity_key` store one row.
use super::postgres::{SUPPRESSED, audit, d, open, read_filter, require, seal, store_scope};
use crate::{
    adapters::{
        management::{Actor, Authorized},
        postgres::Tx,
        setup::postgres::SetupPostgres,
    },
    application::{
        crm::{Result, activities::*, conflict, invalid, profiles::limit},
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

const TYPE_PROJECTION: &str = "SELECT jsonb_build_object('id',t.id,'store_id',t.store_id,'name',t.name,'channel',t.channel,'direction',t.direction,'properties',t.properties,'stage',t.stage,'enabled',t.enabled,'revision',t.revision,'created_at',t.created_at,'updated_at',t.updated_at) FROM attribution_activity_types t";
const ACTIVITY_PROJECTION: &str = "SELECT jsonb_build_object('id',a.id,'store_id',a.store_id,'profile_id',a.profile_id,'type',a.type_name,'type_revision',a.type_revision,'channel',a.channel,'direction',a.direction,'occurred_at',a.occurred_at,'received_at',a.received_at,'campaign_id',a.campaign_id,'campaign_name',a.campaign_name,'ad_id',a.ad_id,'ad_name',a.ad_name,'properties',a.properties,'actor_kind',a.actor_kind,'activity_key',a.activity_key,'suppressed_at_write',a.suppressed_at_write) FROM attribution_activities a";

fn digest(value: &Value) -> String {
    Sha256::digest(value.to_string().as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

async fn type_value(
    tx: &mut Tx,
    company: CompanyId,
    store: Option<StoreId>,
    id: Uuid,
) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "{TYPE_PROJECTION} WHERE t.company_id=$1 AND t.id=$2 AND ($3::uuid IS NULL OR t.store_id=$3)"
    ))
    .bind(company.0)
    .bind(id)
    .bind(store.map(|s| s.0))
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(Failure::NotFound.into())
}

fn stored_declaration(value: Value) -> Result<Vec<PropertyDecl>> {
    serde_json::from_value(value).map_err(|_| Failure::Unavailable.into())
}

/// Creates a type, or returns an existing one with an identical normalized
/// definition (natural retry). A different definition under the name is 409.
pub async fn create_type(
    store: &SetupPostgres,
    p: &Authorized,
    write: TypeWrite,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::DefinitionsWrite))?;
    let supplied = write.store_id;
    let w = write.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, supplied).await?;
    let existing = sqlx::query("SELECT id,channel,direction,properties,stage FROM attribution_activity_types WHERE company_id=$1 AND store_id=$2 AND name=$3")
        .bind(company.0).bind(scope.0).bind(&w.name)
        .fetch_optional(&mut *tx).await.map_err(d)?;
    if let Some(row) = existing {
        let same = row.try_get::<String, _>("channel").map_err(d)? == w.channel
            && row.try_get::<String, _>("direction").map_err(d)? == w.direction.as_str()
            && row.try_get::<Option<String>, _>("stage").map_err(d)? == w.stage
            && stored_declaration(row.try_get("properties").map_err(d)?)? == w.properties;
        if !same {
            return Err(conflict("type_exists"));
        }
        let value =
            type_value(&mut tx, company, Some(scope), row.try_get("id").map_err(d)?).await?;
        tx.commit().await.map_err(d)?;
        return Ok((false, value));
    }
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO attribution_activity_types(id,company_id,store_id,name,channel,direction,properties,stage) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(id).bind(company.0).bind(scope.0).bind(&w.name).bind(&w.channel).bind(w.direction.as_str())
        .bind(serde_json::to_value(&w.properties).map_err(|_| Failure::Unavailable)?).bind(&w.stage)
        .execute(&mut *tx).await.map_err(d)?;
    audit(&mut tx, p.actor(), "activity_type.create", id).await?;
    let value = type_value(&mut tx, company, Some(scope), id).await?;
    tx.commit().await.map_err(d)?;
    Ok((true, value))
}

pub async fn read_type(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::DefinitionsWrite))?;
    let mut tx = p.begin(store).await?;
    let value = type_value(&mut tx, p.company(), read_filter(p, None)?, id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TypeQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub store_id: Option<StoreId>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TypeCursor {
    company: CompanyId,
    store: StoreId,
    after: String,
}

pub async fn list_types(store: &SetupPostgres, p: &Authorized, q: TypeQuery) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::DefinitionsWrite))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, q.store_id).await?;
    let after = open(
        store,
        "type-cursor",
        q.cursor.as_deref(),
        |c: &TypeCursor| c.company == company && c.store == scope,
    )?
    .map_or(String::new(), |c| c.after);
    let mut items: Vec<Value> = sqlx::query_scalar(&format!(
        "{TYPE_PROJECTION} WHERE t.company_id=$1 AND t.store_id=$2 AND t.name>$3 ORDER BY t.name LIMIT $4"
    ))
    .bind(company.0).bind(scope.0).bind(&after).bind(limit + 1)
    .fetch_all(&mut *tx).await.map_err(d)?;
    tx.commit().await.map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let last = items
            .last()
            .and_then(|v| v["name"].as_str())
            .ok_or(Failure::Unavailable)?;
        Some(seal(
            store,
            "type-cursor",
            &TypeCursor {
                company,
                store: scope,
                after: last.to_owned(),
            },
        )?)
    } else {
        None
    };
    Ok(json!({"items": items, "next_cursor": next}))
}

/// Optimistic by revision. Removing a property or changing its type is refused
/// while any activity of the type exists; the check and every activity write of
/// the type run under the same tenant lock.
pub async fn update_type(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    update: TypeUpdate,
) -> Result<Value> {
    require(p, Permission::ManageLinks, Some(KeyScope::DefinitionsWrite))?;
    let u = update.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let row = sqlx::query("SELECT store_id,name,revision,properties FROM attribution_activity_types WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3) FOR UPDATE")
        .bind(company.0).bind(id).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let scope = StoreId(row.try_get("store_id").map_err(d)?);
    let name: String = row.try_get("name").map_err(d)?;
    // The service owns the reserved type's shape; a store may set only its stage and enabled.
    if name == RESERVED_TYPE
        && (u.channel.is_some() || u.direction.is_some() || u.properties.is_some())
    {
        return Err(invalid("type_reserved"));
    }
    if row.try_get::<i64, _>("revision").map_err(d)? != u.revision {
        return Err(conflict("stale_revision"));
    }
    if let Some(new) = &u.properties {
        let old = stored_declaration(row.try_get("properties").map_err(d)?)?;
        if incompatible(&old, new) {
            let used: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_activities WHERE company_id=$1 AND store_id=$2 AND type_name=$3)")
                .bind(company.0).bind(scope.0).bind(&name)
                .fetch_one(&mut *tx).await.map_err(d)?;
            if used {
                return Err(conflict("type_in_use"));
            }
        }
    }
    let properties = u
        .properties
        .as_ref()
        .map(serde_json::to_value)
        .transpose()
        .map_err(|_| Failure::Unavailable)?;
    sqlx::query("UPDATE attribution_activity_types SET channel=COALESCE($4,channel),direction=COALESCE($5,direction),stage=CASE WHEN $6 THEN $7 ELSE stage END,enabled=COALESCE($8,enabled),properties=COALESCE($9,properties),revision=revision+1,updated_at=clock_timestamp() WHERE company_id=$1 AND store_id=$2 AND id=$3 AND revision<9223372036854775807")
        .bind(company.0).bind(scope.0).bind(id)
        .bind(&u.channel).bind(u.direction.map(Direction::as_str))
        .bind(u.stage.is_some()).bind(u.stage.clone().flatten())
        .bind(u.enabled).bind(properties)
        .execute(&mut *tx).await.map_err(d)?;
    audit(&mut tx, p.actor(), "activity_type.update", id).await?;
    let value = type_value(&mut tx, company, Some(scope), id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

pub async fn record(
    store: &SetupPostgres,
    p: &Authorized,
    write: ActivityWrite,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::ActivitiesWrite))?;
    let supplied = write.store_id;
    let activity = write.parse()?;
    // Only the service records the reserved type, from a prospect-link redirect.
    if activity.type_name == RESERVED_TYPE {
        return Err(invalid("type_reserved"));
    }
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, supplied).await?;
    let (created, id) = record_core(
        &mut tx,
        company,
        scope,
        p.actor(),
        &activity,
        store.activity_retention_days,
        true,
    )
    .await?;
    let value = activity_value(&mut tx, company, scope, id).await?;
    tx.commit().await.map_err(d)?;
    Ok((created, value))
}

async fn activity_value(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    id: Uuid,
) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "{ACTIVITY_PROJECTION} WHERE a.company_id=$1 AND a.store_id=$2 AND a.id=$3"
    ))
    .bind(company.0)
    .bind(store.0)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(Failure::Unavailable.into())
}

/// The write itself; the caller holds the tenant lock and has refused the reserved
/// type unless it is the service. A stored key with the same fingerprint returns
/// that row before the current type is consulted, so an exact retry succeeds after
/// the type is changed or disabled. `move_stage = false` stores the activity without
/// any stage effect (a scanner-suspected prospect click, plan 04C.5).
pub async fn record_core(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    actor: Actor,
    a: &Activity,
    retention_days: u32,
    move_stage: bool,
) -> Result<(bool, Uuid)> {
    let print = fingerprint(store, a);
    let stored = sqlx::query("SELECT id,fingerprint FROM attribution_activities WHERE company_id=$1 AND store_id=$2 AND activity_key=$3")
        .bind(company.0).bind(store.0).bind(&a.activity_key)
        .fetch_optional(&mut **tx).await.map_err(d)?;
    if let Some(row) = stored {
        return if row.try_get::<Vec<u8>, _>("fingerprint").map_err(d)? == print {
            Ok((false, row.try_get("id").map_err(d)?))
        } else {
            Err(conflict("activity_key_conflict"))
        };
    }
    let suppressed: bool = sqlx::query_scalar(&format!(
        "SELECT {SUPPRESSED} FROM attribution_profiles p WHERE p.company_id=$1 AND p.store_id=$2 AND p.id=$3 AND p.erasing_at IS NULL"
    ))
    .bind(company.0).bind(store.0).bind(a.profile_id.0)
    .fetch_optional(&mut **tx).await.map_err(d)?
    .ok_or(Failure::NotFound)?;
    let kind = sqlx::query("SELECT id,revision,channel,direction,properties,enabled,stage FROM attribution_activity_types WHERE company_id=$1 AND store_id=$2 AND name=$3")
        .bind(company.0).bind(store.0).bind(&a.type_name)
        .fetch_optional(&mut **tx).await.map_err(d)?
        .ok_or(invalid("type_unknown"))?;
    if !kind.try_get::<bool, _>("enabled").map_err(d)? {
        return Err(conflict("type_disabled"));
    }
    let properties = Value::Object(properties(
        &stored_declaration(kind.try_get("properties").map_err(d)?)?,
        &a.properties,
    )?);
    let checks = sqlx::query("SELECT octet_length(($1::jsonb)::text) <= $2 AS fits, $3 <= clock_timestamp() + interval '30 seconds' AND $3 >= clock_timestamp() - make_interval(days => $4) AS timely")
        .bind(&properties).bind(MAX_PROPERTY_BYTES).bind(a.occurred_at).bind(retention_days as i32)
        .fetch_one(&mut **tx).await.map_err(d)?;
    if !checks.try_get::<bool, _>("fits").map_err(d)? {
        return Err(invalid("properties_too_large"));
    }
    if !checks.try_get::<bool, _>("timely").map_err(d)? {
        return Err(invalid("occurred_at_invalid"));
    }
    let campaign_name: Option<String> = match a.campaign_id {
        None => None,
        Some(campaign) => Some(
            sqlx::query_scalar("SELECT name FROM attribution_campaigns WHERE company_id=$1 AND store_id=$2 AND id=$3")
                .bind(company.0).bind(store.0).bind(campaign)
                .fetch_optional(&mut **tx).await.map_err(d)?
                .ok_or(invalid("campaign_invalid"))?,
        ),
    };
    let ad_name: Option<String> = match a.ad_id {
        None => None,
        Some(ad) => Some(
            sqlx::query_scalar("SELECT name FROM attribution_ads WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND id=$4")
                .bind(company.0).bind(store.0).bind(a.campaign_id).bind(ad)
                .fetch_optional(&mut **tx).await.map_err(d)?
                .ok_or(invalid("ad_invalid"))?,
        ),
    };
    let direction: String = kind.try_get("direction").map_err(d)?;
    let id = Uuid::new_v4();
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,campaign_id,campaign_name,ad_id,ad_name,properties,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,$20) ON CONFLICT (company_id,store_id,activity_key) DO NOTHING RETURNING id")
        .bind(id).bind(company.0).bind(store.0).bind(a.profile_id.0)
        .bind(kind.try_get::<Uuid, _>("id").map_err(d)?).bind(&a.type_name)
        .bind(kind.try_get::<i64, _>("revision").map_err(d)?)
        .bind(kind.try_get::<String, _>("channel").map_err(d)?).bind(&direction)
        .bind(a.occurred_at).bind(a.campaign_id).bind(campaign_name).bind(a.ad_id).bind(ad_name)
        .bind(&properties).bind(actor.kind.as_str()).bind(actor.id)
        .bind(&a.activity_key).bind(print.as_slice())
        .bind(direction == Direction::Outbound.as_str() && suppressed)
        .fetch_optional(&mut **tx).await.map_err(d)?;
    match inserted {
        Some(id) => {
            super::postgres::touch(tx, company, store, a.profile_id.0, Some(a.occurred_at)).await?;
            // Stage movement belongs to the newly stored activity only; a replay
            // returned above, so it moves nothing (plan 03, G6).
            let stage: Option<String> = kind.try_get("stage").map_err(d)?;
            if let (true, Some(campaign), Some(stage)) = (move_stage, a.campaign_id, stage) {
                super::enrollments::advance(
                    tx,
                    company,
                    store,
                    actor,
                    campaign,
                    a.profile_id.0,
                    &stage,
                    id,
                    suppressed,
                )
                .await?;
            }
            Ok((true, id))
        }
        None => {
            // Unreachable while the tenant lock serializes writers; a retry replays by key.
            tracing::error!("attribution activity key raced under the tenant lock");
            Err(Failure::Unavailable.into())
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
    pub store_id: Option<StoreId>,
    #[serde(rename = "type")]
    pub type_name: Option<String>,
    pub channel: Option<String>,
    pub campaign_id: Option<Uuid>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub suppressed_at_write: Option<bool>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct ActivityCursor {
    company: CompanyId,
    filters: String,
    at: DateTime<Utc>,
    after: Uuid,
}

/// The store-wide list (`profile = None`) or one profile's timeline, newest first.
async fn list(
    store: &SetupPostgres,
    tx: &mut Tx,
    company: CompanyId,
    scope: StoreId,
    profile: Option<Uuid>,
    q: ActivityQuery,
) -> Result<Value> {
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let type_name = q.type_name.as_deref().map(type_name).transpose()?;
    let channel = q.channel.as_deref().map(channel).transpose()?;
    let time = |v: &Option<String>| -> Result<Option<DateTime<Utc>>> {
        v.as_deref()
            .map(|t| timestamp(t).ok_or(invalid("time_invalid")))
            .transpose()
    };
    let (from, to) = (time(&q.from)?, time(&q.to)?);
    let filters = digest(&json!([
        scope.0,
        profile,
        type_name,
        channel,
        q.campaign_id,
        from,
        to,
        q.suppressed_at_write
    ]));
    let after = open(
        store,
        "activity-cursor",
        q.cursor.as_deref(),
        |c: &ActivityCursor| c.company == company && c.filters == filters,
    )?;
    // Only supplied filters become predicates, so each combination gets a plan
    // that can use the timeline or type-and-time index.
    let mut sql: QueryBuilder<Postgres> = QueryBuilder::new(ACTIVITY_PROJECTION);
    sql.push(" WHERE a.company_id=").push_bind(company.0);
    sql.push(" AND a.store_id=").push_bind(scope.0);
    if let Some(profile) = profile {
        sql.push(" AND a.profile_id=").push_bind(profile);
    }
    if let Some(t) = &type_name {
        sql.push(" AND a.type_name=").push_bind(t.clone());
    }
    if let Some(c) = &channel {
        sql.push(" AND a.channel=").push_bind(c.clone());
    }
    if let Some(c) = q.campaign_id {
        sql.push(" AND a.campaign_id=").push_bind(c);
    }
    if let Some(f) = from {
        sql.push(" AND a.occurred_at>=").push_bind(f);
    }
    if let Some(t) = to {
        sql.push(" AND a.occurred_at<").push_bind(t);
    }
    if let Some(s) = q.suppressed_at_write {
        sql.push(" AND a.suppressed_at_write=").push_bind(s);
    }
    if let Some(c) = &after {
        sql.push(" AND (a.occurred_at,a.id)<(")
            .push_bind(c.at)
            .push(",")
            .push_bind(c.after)
            .push(")");
    }
    sql.push(" ORDER BY a.occurred_at DESC,a.id DESC LIMIT ")
        .push_bind(limit + 1);
    let mut items: Vec<Value> = sql
        .build_query_scalar()
        .fetch_all(&mut **tx)
        .await
        .map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let last = items.last().ok_or(Failure::Unavailable)?;
        let at = last["occurred_at"]
            .as_str()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
            .ok_or(Failure::Unavailable)?;
        let id = last["id"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(Failure::Unavailable)?;
        Some(seal(
            store,
            "activity-cursor",
            &ActivityCursor {
                company,
                filters,
                at: at.with_timezone(&Utc),
                after: id,
            },
        )?)
    } else {
        None
    };
    Ok(json!({"items": items, "next_cursor": next}))
}

pub async fn list_activities(
    store: &SetupPostgres,
    p: &Authorized,
    q: ActivityQuery,
) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, q.store_id).await?;
    let value = list(store, &mut tx, company, scope, None, q).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

pub async fn timeline(
    store: &SetupPostgres,
    p: &Authorized,
    profile: Uuid,
    q: ActivityQuery,
) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    if q.store_id.is_some() {
        return Err(invalid("query_invalid"));
    }
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope: Uuid = sqlx::query_scalar("SELECT store_id FROM attribution_profiles WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3) AND erasing_at IS NULL")
        .bind(company.0).bind(profile).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let value = list(store, &mut tx, company, StoreId(scope), Some(profile), q).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}
