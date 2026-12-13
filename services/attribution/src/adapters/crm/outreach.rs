//! Unsubscribe links and their public page, the store's prospect-link setting,
//! prospect links and their clicks (plan 04). Every tenant transaction holds the
//! tenant lock, so the setting, the reserved type and enrollments change serially.
use super::{
    activities::record_core,
    enrollments::{on_suppression, prospect_variant},
    postgres::{SUPPRESSED, audit, d, require, store_scope, suppressed_identifiers},
};
use crate::{
    adapters::{
        identity::tenants::lock_tenant,
        management::{Actor, ActorKind, Authorized},
        postgres::Tx,
        setup::postgres::{SetupPostgres, approved_destination},
    },
    application::{
        crm::{
            Error, Result,
            activities::{
                Activity, Direction, PropertyDecl, PropertyType, RESERVED_TYPE, declaration,
            },
            conflict, invalid,
            outreach::*,
            profiles::ProfileId,
        },
        freshness::Ticket,
        identity::{CompanyId, Failure, Permission},
        setup::{KeyScope, StoreId},
    },
};
use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};
use sqlx::Row;
use std::time::Duration;
use uuid::Uuid;

/// Who may create an unsubscribe link: a key with either scope, or a link manager.
pub const UNSUBSCRIBE_SCOPES: [KeyScope; 2] = [KeyScope::ActivitiesWrite, KeyScope::ProfilesWrite];

fn unsubscribe_value(origin: &url::Url, token: &str) -> Value {
    let url = format!("{}u/{token}", origin.as_str());
    json!({
        "url": url,
        "headers": {
            "List-Unsubscribe": format!("<{url}>"),
            "List-Unsubscribe-Post": ONE_CLICK,
        },
    })
}

/// `POST /v1/unsubscribe-links`: one token per store and address; a repeat returns it.
pub async fn create_unsubscribe_link(
    store: &SetupPostgres,
    p: &Authorized,
    write: UnsubscribeLinkWrite,
    origin: &url::Url,
) -> Result<(bool, Value)> {
    p.require_any(Permission::ManageLinks, &UNSUBSCRIBE_SCOPES)?;
    let w = write.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, w.store_id).await?;
    let found: Option<bool> = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_profile_identifiers i WHERE i.company_id=p.company_id AND i.store_id=p.store_id AND i.profile_id=p.id AND i.kind=$4 AND i.value=$5) FROM attribution_profiles p WHERE p.company_id=$1 AND p.store_id=$2 AND p.id=$3 AND p.erasing_at IS NULL")
        .bind(company.0).bind(scope.0).bind(w.profile_id.0)
        .bind(w.identifier.kind.as_str()).bind(&w.identifier.value)
        .fetch_optional(&mut *tx).await.map_err(d)?;
    match found {
        None => return Err(Failure::NotFound.into()),
        Some(false) => return Err(invalid("identifier_unknown")),
        Some(true) => {}
    }
    // Outreach prepared for the contact is a sign of life (plan 06, G2); a refusal
    // below rolls it back with the rest of the transaction.
    super::postgres::touch(&mut tx, company, scope, w.profile_id.0, None).await?;
    let suppressed =
        suppressed_identifiers(&mut tx, company, scope, std::slice::from_ref(&w.identifier))
            .await?;
    if suppressed.first().copied().unwrap_or(true) {
        return Err(conflict("suppressed"));
    }
    let candidate = oauth2::CsrfToken::new_random_len(32).secret().to_owned();
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO attribution_unsubscribe_tokens(id,company_id,store_id,kind,value,token) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT (company_id,store_id,kind,value) DO NOTHING RETURNING id")
        .bind(Uuid::new_v4()).bind(company.0).bind(scope.0)
        .bind(w.identifier.kind.as_str()).bind(&w.identifier.value).bind(&candidate)
        .fetch_optional(&mut *tx).await.map_err(d)?;
    let token: String = sqlx::query_scalar("SELECT token FROM attribution_unsubscribe_tokens WHERE company_id=$1 AND store_id=$2 AND kind=$3 AND value=$4")
        .bind(company.0).bind(scope.0)
        .bind(w.identifier.kind.as_str()).bind(&w.identifier.value)
        .fetch_one(&mut *tx).await.map_err(d)?;
    tx.commit().await.map_err(d)?;
    Ok((inserted.is_some(), unsubscribe_value(origin, &token)))
}

/// The company a token belongs to, read without the tenant lock to admit the request.
/// The token is re-read under the lock before anything is written.
pub async fn unsubscribe_scope(store: &SetupPostgres, token: &str) -> Result<CompanyId> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT company_id FROM attribution_unsubscribe_tokens WHERE token=$1",
    )
    .bind(token)
    .fetch_optional(&store.pool)
    .await
    .map_err(d)?
    .map(CompanyId)
    .ok_or(Failure::NotFound.into())
}

/// How a recipient's unsubscribe ended; only `Recorded` may be shown as success.
#[derive(Debug, PartialEq, Eq)]
pub enum Unsubscribed {
    /// Committed: a new entry, or the address was already suppressed.
    Recorded,
    /// Not written: the error says why.
    NotRecorded(Error),
    /// COMMIT was sent and its acknowledgement was lost; a retry is idempotent.
    Unconfirmed,
}

/// `POST /u/{token}`: a do-not-contact entry (`asked`, recipient actor) and, when new,
/// its audit row and stopped enrollments, in one tenant transaction.
pub async fn unsubscribe(
    store: &SetupPostgres,
    company: CompanyId,
    ticket: &Ticket,
    token: &str,
) -> Unsubscribed {
    let tx = match write_unsubscribe(store, company, ticket, token).await {
        Ok(tx) => tx,
        Err(e) => return Unsubscribed::NotRecorded(e),
    };
    // The entry is complete; only the acknowledgement is outstanding.
    match tx.commit().await {
        Ok(()) => Unsubscribed::Recorded,
        Err(_) => {
            tracing::warn!(operation = "unsubscribe", outcome = "commit_uncertain");
            Unsubscribed::Unconfirmed
        }
    }
}

async fn write_unsubscribe(
    store: &SetupPostgres,
    company: CompanyId,
    ticket: &Ticket,
    token: &str,
) -> Result<Tx> {
    let mut tx = store.pool.begin().await.map_err(d)?;
    lock_tenant(&mut tx, company, ticket).await?;
    let row = sqlx::query("SELECT id,store_id,kind,value FROM attribution_unsubscribe_tokens WHERE company_id=$1 AND token=$2")
        .bind(company.0).bind(token)
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let id: Uuid = row.try_get("id").map_err(d)?;
    let scope = StoreId(row.try_get("store_id").map_err(d)?);
    let kind: String = row.try_get("kind").map_err(d)?;
    let value: String = row.try_get("value").map_err(d)?;
    let actor = Actor {
        company,
        kind: ActorKind::Recipient,
        id,
    };
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO attribution_suppressions(id,company_id,store_id,kind,value,reason,actor_kind,actor_id) VALUES($1,$2,$3,$4,$5,'asked',$6,$7) ON CONFLICT (company_id,store_id,kind,value) DO NOTHING RETURNING id")
        .bind(Uuid::new_v4()).bind(company.0).bind(scope.0).bind(&kind).bind(&value)
        .bind(actor.kind.as_str()).bind(actor.id)
        .fetch_optional(&mut *tx).await.map_err(d)?;
    if let Some(entry) = inserted {
        audit(&mut tx, actor, "suppression.create", entry).await?;
        on_suppression(&mut tx, company, scope, &kind, &value).await?;
    }
    Ok(tx)
}

/// The settings route is for a signed-in user only; a key is refused outright.
fn user_only(p: &Authorized, permission: Permission) -> Result<()> {
    if matches!(p, Authorized::Key(_)) {
        return Err(Failure::Forbidden.into());
    }
    require(p, permission, None)
}

async fn setting_value(tx: &mut Tx, company: CompanyId, id: Uuid, lock: bool) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "SELECT jsonb_build_object('store_id',id,'enabled',prospect_links,'acknowledged_by',prospect_links_acknowledged_by,'acknowledged_at',prospect_links_acknowledged_at) FROM attribution_stores WHERE company_id=$1 AND id=$2{}",
        if lock { " FOR UPDATE" } else { "" }
    ))
    .bind(company.0)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(Failure::NotFound.into())
}

/// `GET /v1/stores/{id}/prospect-links`.
pub async fn read_setting(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    user_only(p, Permission::Read)?;
    let mut tx = p.begin(store).await?;
    let value = setting_value(&mut tx, p.company(), id, false).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

/// The reserved type the service writes for prospect clicks.
fn reserved_declaration() -> Result<Vec<PropertyDecl>> {
    let decl = |name: &str, kind| PropertyDecl {
        name: name.into(),
        kind,
        required: true,
        max_length: None,
    };
    declaration(vec![
        decl("link_id", PropertyType::String),
        decl("scanner_suspected", PropertyType::Boolean),
        decl("scanner_rule", PropertyType::Number),
    ])
}

/// `PUT /v1/stores/{id}/prospect-links`. An unchanged state writes nothing. Enabling
/// records the acknowledging user and creates the reserved type once.
pub async fn put_setting(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    write: ProspectSettingWrite,
) -> Result<Value> {
    user_only(p, Permission::ManageIntegrations)?;
    let enabled = write.normalize()?;
    let company = p.company();
    let actor = p.actor();
    let mut tx = p.begin(store).await?;
    let current = setting_value(&mut tx, company, id, true).await?;
    if current["enabled"].as_bool() == Some(enabled) {
        tx.commit().await.map_err(d)?;
        return Ok(current);
    }
    if enabled {
        sqlx::query("UPDATE attribution_stores SET prospect_links=true,prospect_links_acknowledged_by=$3,prospect_links_acknowledged_at=clock_timestamp() WHERE company_id=$1 AND id=$2")
            .bind(company.0).bind(id).bind(actor.id)
            .execute(&mut *tx).await.map_err(d)?;
        let properties =
            serde_json::to_value(reserved_declaration()?).map_err(|_| Failure::Unavailable)?;
        sqlx::query("INSERT INTO attribution_activity_types(id,company_id,store_id,name,channel,direction,properties,stage) VALUES($1,$2,$3,$4,'link',$5,$6,NULL) ON CONFLICT (company_id,store_id,name) DO NOTHING")
            .bind(Uuid::new_v4()).bind(company.0).bind(id).bind(RESERVED_TYPE)
            .bind(Direction::Inbound.as_str()).bind(properties)
            .execute(&mut *tx).await.map_err(d)?;
        audit(&mut tx, actor, "store.prospect_links_on", id).await?;
    } else {
        sqlx::query(
            "UPDATE attribution_stores SET prospect_links=false WHERE company_id=$1 AND id=$2",
        )
        .bind(company.0)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(d)?;
        audit(&mut tx, actor, "store.prospect_links_off", id).await?;
    }
    let value = setting_value(&mut tx, company, id, false).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

const PROSPECT_LINK_FIELDS: &str =
    "id,store_id,ad_id,code,destination,placement,revision,enabled,profile_id";

async fn link_value(tx: &mut Tx, company: CompanyId, store: StoreId, id: Uuid) -> Result<Value> {
    sqlx::query_scalar(&format!("SELECT to_jsonb(r) FROM (SELECT {PROSPECT_LINK_FIELDS} FROM attribution_links WHERE company_id=$1 AND store_id=$2 AND id=$3) r"))
        .bind(company.0).bind(store.0).bind(id)
        .fetch_optional(&mut **tx).await.map_err(d)?
        .ok_or(Failure::Unavailable.into())
}

/// `POST /v1/prospect-links`. The checks run in the order the contract lists them.
pub async fn create_prospect_link(
    store: &SetupPostgres,
    p: &Authorized,
    write: ProspectLinkWrite,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::LinksWrite))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, write.store_id).await?;
    let on: bool = sqlx::query_scalar(
        "SELECT prospect_links FROM attribution_stores WHERE company_id=$1 AND id=$2",
    )
    .bind(company.0)
    .bind(scope.0)
    .fetch_one(&mut *tx)
    .await
    .map_err(d)?;
    if !on {
        return Err(conflict("prospect_links_off"));
    }
    let profile = sqlx::query(&format!(
        "SELECT p.kind,{SUPPRESSED} AS suppressed FROM attribution_profiles p WHERE p.company_id=$1 AND p.store_id=$2 AND p.id=$3 AND p.erasing_at IS NULL"
    ))
    .bind(company.0).bind(scope.0).bind(write.profile_id.0)
    .fetch_optional(&mut *tx).await.map_err(d)?
    .ok_or(Failure::NotFound)?;
    if profile.try_get::<String, _>("kind").map_err(d)? != "organization" {
        return Err(invalid("profile_kind_invalid"));
    }
    if profile.try_get::<bool, _>("suppressed").map_err(d)? {
        return Err(conflict("suppressed"));
    }
    super::postgres::touch(&mut tx, company, scope, write.profile_id.0, None).await?;
    let ad = sqlx::query("SELECT a.campaign_id,a.enabled AND c.enabled AS enabled FROM attribution_ads a JOIN attribution_campaigns c ON (c.company_id,c.store_id,c.id)=(a.company_id,a.store_id,a.campaign_id) WHERE a.company_id=$1 AND a.store_id=$2 AND a.id=$3")
        .bind(company.0).bind(scope.0).bind(write.ad_id)
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(invalid("ad_invalid"))?;
    if !ad.try_get::<bool, _>("enabled").map_err(d)? {
        return Err(conflict("ad_disabled"));
    }
    let campaign: Uuid = ad.try_get("campaign_id").map_err(d)?;
    let (destination, placement) = write.normalize(scope)?;
    approved_destination(&mut tx, company, scope, &destination).await?;
    let existing: Option<Uuid> = sqlx::query_scalar("SELECT id FROM attribution_links WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 AND ad_id=$4 AND destination=$5 ORDER BY created_at,id LIMIT 1")
        .bind(company.0).bind(scope.0).bind(write.profile_id.0).bind(write.ad_id).bind(&destination)
        .fetch_optional(&mut *tx).await.map_err(d)?;
    if let Some(id) = existing {
        let value = link_value(&mut tx, company, scope, id).await?;
        tx.commit().await.map_err(d)?;
        return Ok((false, value));
    }
    let actor = p.actor();
    prospect_variant(
        &mut tx,
        company,
        scope,
        campaign,
        write.profile_id.0,
        write.ad_id,
        actor,
    )
    .await?;
    let id = Uuid::new_v4();
    let code = oauth2::CsrfToken::new_random_len(18).secret().to_owned();
    sqlx::query("INSERT INTO attribution_links(id,company_id,store_id,ad_id,code,destination,placement,profile_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
        .bind(id).bind(company.0).bind(scope.0).bind(write.ad_id).bind(code)
        .bind(&destination).bind(&placement).bind(write.profile_id.0)
        .execute(&mut *tx).await.map_err(d)?;
    audit(&mut tx, actor, "link.create", id).await?;
    let value = link_value(&mut tx, company, scope, id).await?;
    tx.commit().await.map_err(d)?;
    Ok((true, value))
}

/// The prospect link a click was stored for.
pub struct ProspectClick {
    pub company: CompanyId,
    pub store: StoreId,
    pub link: Uuid,
    pub profile: Uuid,
    pub campaign: Uuid,
    pub ad: Uuid,
    pub click: Uuid,
    pub clicked_at: DateTime<Utc>,
}

/// The fixed outcome labels of the click activity (plan 04C.4).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ClickActivity {
    Recorded,
    Disabled,
    /// The link's profile is being erased: the click stays anonymous (plan 06, G4).
    Unreachable,
    Failed,
}
impl ClickActivity {
    pub fn label(self) -> &'static str {
        match self {
            Self::Recorded => "activity_recorded",
            Self::Disabled => "activity_disabled",
            Self::Unreachable => "activity_profile_unreachable",
            Self::Failed => "activity_failed",
        }
    }
}

/// Records the `link.clicked` activity inside a savepoint of the redirect
/// transaction. Any failure rolls back to the savepoint, so the click stays and the
/// redirect proceeds; only a failure to roll back is returned as an error.
pub async fn prospect_click(
    tx: &mut Tx,
    c: &ProspectClick,
    retention_days: u32,
) -> std::result::Result<ClickActivity, Failure> {
    let db = |_| Failure::Unavailable;
    sqlx::query("SAVEPOINT prospect_activity")
        .execute(&mut **tx)
        .await
        .map_err(db)?;
    let outcome = match click_activity(tx, c, retention_days).await {
        Ok(()) => ClickActivity::Recorded,
        Err(e) if e == conflict("type_disabled") => ClickActivity::Disabled,
        Err(crate::application::crm::Error::Failure(Failure::NotFound)) => {
            ClickActivity::Unreachable
        }
        Err(_) => ClickActivity::Failed,
    };
    let end = if outcome == ClickActivity::Recorded {
        "RELEASE SAVEPOINT prospect_activity"
    } else {
        "ROLLBACK TO SAVEPOINT prospect_activity"
    };
    sqlx::query(end).execute(&mut **tx).await.map_err(db)?;
    tracing::info!(operation = "prospect_click", outcome = outcome.label());
    Ok(outcome)
}

async fn click_activity(tx: &mut Tx, c: &ProspectClick, retention_days: u32) -> Result<()> {
    // Measured from the click's own time: the link's age, and the latest click
    // within the window on another prospect link of the same profile.
    let row = sqlx::query("SELECT extract(epoch FROM $4::timestamptz-l.created_at)::float8 AS since_creation,(SELECT extract(epoch FROM $4::timestamptz-max(k.clicked_at))::float8 FROM attribution_links o JOIN attribution_clicks k ON (k.company_id,k.store_id,k.link_id)=(o.company_id,o.store_id,o.id) WHERE o.company_id=$1 AND o.store_id=$2 AND o.profile_id=$5 AND o.id<>$3 AND k.clicked_at>=$4::timestamptz-make_interval(secs=>$6) AND k.clicked_at<=$4::timestamptz) AS since_sibling FROM attribution_links l WHERE l.company_id=$1 AND l.store_id=$2 AND l.id=$3")
        .bind(c.company.0).bind(c.store.0).bind(c.link).bind(c.clicked_at).bind(c.profile)
        .bind(SCANNER_AFTER_SIBLING.as_secs_f64())
        .fetch_one(&mut **tx).await.map_err(d)?;
    // Clamped here, not with SQL GREATEST: GREATEST(0, NULL) is 0 in PostgreSQL, which
    // would turn "no recent sibling click" into "a sibling click 0 s ago".
    let seconds = |v: f64| Duration::from_secs_f64(v.max(0.0));
    let suspected = scanner_suspected(
        seconds(row.try_get("since_creation").map_err(d)?),
        row.try_get::<Option<f64>, _>("since_sibling")
            .map_err(d)?
            .map(seconds),
    );
    let mut properties = Map::new();
    properties.insert("link_id".into(), json!(c.link.to_string()));
    properties.insert("scanner_suspected".into(), json!(suspected));
    properties.insert("scanner_rule".into(), json!(SCANNER_RULE_VERSION));
    let activity = Activity {
        activity_key: format!("click:{}", c.click),
        profile_id: ProfileId(c.profile),
        type_name: RESERVED_TYPE.into(),
        occurred_at: c.clicked_at,
        campaign_id: Some(c.campaign),
        ad_id: Some(c.ad),
        properties,
    };
    let actor = Actor {
        company: c.company,
        kind: ActorKind::Service,
        id: c.link,
    };
    record_core(
        tx,
        c.company,
        c.store,
        actor,
        &activity,
        retention_days,
        !suspected,
    )
    .await?;
    Ok(())
}
