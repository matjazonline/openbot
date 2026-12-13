//! Customer-record SQL and transactions. Every statement repeats the company and
//! store predicate; every transaction holds the tenant lock via `Authorized::begin`.
use crate::{
    adapters::{
        management::{Actor, Authorized},
        postgres::{Tx, failure as db},
        setup::postgres::{SetupPostgres, enabled_store},
    },
    application::{
        crm::{Error, Result, conflict, invalid, profiles::*},
        identity::{CompanyId, Failure, Permission},
        setup::{KeyScope, StoreId},
    },
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use sqlx::Row;
use uuid::Uuid;

pub const MAX_PROFILE_IDENTIFIERS: i64 = 32;

/// `p` is a profile row alias. A profile is suppressed when an entry names one of
/// its identifiers exactly, or names the domain of one of its email addresses.
pub const SUPPRESSED: &str = "EXISTS(SELECT 1 FROM attribution_profile_identifiers si JOIN attribution_suppressions ss ON ss.company_id=si.company_id AND ss.store_id=si.store_id AND ((ss.kind=si.kind AND ss.value=si.value) OR (ss.kind='domain' AND si.kind='email' AND ss.value=si.email_domain)) WHERE si.company_id=p.company_id AND si.store_id=p.store_id AND si.profile_id=p.id)";

/// Records a sign of life (plan 06, G2): `active_at` never moves back.
pub async fn touch(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    profile: Uuid,
    at: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<()> {
    sqlx::query("UPDATE attribution_profiles SET active_at=greatest(active_at,COALESCE($4,clock_timestamp())) WHERE company_id=$1 AND store_id=$2 AND id=$3")
        .bind(company.0)
        .bind(store.0)
        .bind(profile)
        .bind(at)
        .execute(&mut **tx)
        .await
        .map_err(d)?;
    Ok(())
}

/// The store of a reachable profile, optionally locking its row; absent or erasing is
/// not found. The one by-id check of plan 06 G4 for routes without their own lookup.
pub async fn reachable(
    tx: &mut Tx,
    company: CompanyId,
    store: Option<StoreId>,
    profile: Uuid,
    lock: bool,
) -> Result<StoreId> {
    let sql = if lock {
        "SELECT p.store_id FROM attribution_profiles p WHERE p.company_id=$1 AND p.id=$2 AND ($3::uuid IS NULL OR p.store_id=$3) AND p.erasing_at IS NULL FOR UPDATE"
    } else {
        "SELECT p.store_id FROM attribution_profiles p WHERE p.company_id=$1 AND p.id=$2 AND ($3::uuid IS NULL OR p.store_id=$3) AND p.erasing_at IS NULL"
    };
    let store: Option<Uuid> = sqlx::query_scalar(sql)
        .bind(company.0)
        .bind(profile)
        .bind(store.map(|s| s.0))
        .fetch_optional(&mut **tx)
        .await
        .map_err(d)?;
    store.map(StoreId).ok_or(Error::Failure(Failure::NotFound))
}

pub(crate) fn projection() -> String {
    format!(
        "SELECT jsonb_build_object('id',p.id,'store_id',p.store_id,'kind',p.kind,'display_name',p.display_name,'organization_id',p.organization_id,'attributes',p.attributes,'revision',p.revision,'created_at',p.created_at,'updated_at',p.updated_at,\
        'identifiers',COALESCE((SELECT jsonb_agg(jsonb_build_object('kind',i.kind,'value',i.value) ORDER BY i.kind,i.value) FROM attribution_profile_identifiers i WHERE i.company_id=p.company_id AND i.store_id=p.store_id AND i.profile_id=p.id),'[]'::jsonb),\
        'tags',COALESCE((SELECT jsonb_agg(t.tag ORDER BY t.tag) FROM attribution_profile_tags t WHERE t.company_id=p.company_id AND t.store_id=p.store_id AND t.profile_id=p.id),'[]'::jsonb),\
        'contact_status',CASE WHEN {SUPPRESSED} THEN 'suppressed' ELSE 'allowed' END) FROM attribution_profiles p"
    )
}

pub(crate) fn d(error: sqlx::Error) -> Error {
    Error::Failure(db(error))
}

/// Writes need the user permission or the key scope named by the route.
pub fn require(p: &Authorized, permission: Permission, scope: Option<KeyScope>) -> Result<()> {
    match (p, scope) {
        (Authorized::Key(_), None) => Err(Failure::Forbidden.into()),
        (_, Some(scope)) => Ok(p.require(permission, scope)?),
        (Authorized::User(_), None) => Ok(p.require(permission, KeyScope::ProfilesRead)?),
    }
}

/// The store a request acts in. A key acts in its own store (a different submitted
/// store is not found); a user names it, and it must exist in the company and be enabled.
pub async fn store_scope(
    tx: &mut Tx,
    p: &Authorized,
    supplied: Option<StoreId>,
) -> Result<StoreId> {
    let store = match p.filter(supplied)? {
        Some(store) => store,
        None => return Err(invalid("store_required")),
    };
    enabled_store(tx, p.company(), store).await?;
    Ok(store)
}

/// The scope a read is limited to: a key's own store, or a user's optional filter.
pub(crate) fn read_filter(p: &Authorized, supplied: Option<StoreId>) -> Result<Option<StoreId>> {
    Ok(p.filter(supplied)?)
}

pub async fn audit(tx: &mut Tx, actor: Actor, action: &str, resource: Uuid) -> Result<()> {
    sqlx::query("INSERT INTO attribution_audit(id,company_id,actor_kind,actor_id,action,resource_id) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(Uuid::new_v4())
        .bind(actor.company.0)
        .bind(actor.kind.as_str())
        .bind(actor.id)
        .bind(action)
        .bind(resource)
        .execute(&mut **tx)
        .await
        .map_err(d)?;
    Ok(())
}

pub async fn profile_value(
    tx: &mut Tx,
    company: CompanyId,
    store: Option<StoreId>,
    id: Uuid,
) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "{} WHERE p.company_id=$1 AND p.id=$2 AND ($3::uuid IS NULL OR p.store_id=$3) AND p.erasing_at IS NULL",
        projection()
    ))
    .bind(company.0)
    .bind(id)
    .bind(store.map(|s| s.0))
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(Error::Failure(Failure::NotFound))
}

/// Locks the profile row for the rest of the transaction.
pub struct Locked {
    pub id: Uuid,
    pub store: StoreId,
    pub kind: String,
    pub revision: i64,
    pub attributes: Map<String, Value>,
}
pub async fn lock_profile(
    tx: &mut Tx,
    company: CompanyId,
    store: Option<StoreId>,
    id: Uuid,
) -> Result<Locked> {
    let row = sqlx::query("SELECT id,store_id,kind,revision,attributes FROM attribution_profiles WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3) AND erasing_at IS NULL FOR UPDATE")
        .bind(company.0)
        .bind(id)
        .bind(store.map(|s| s.0))
        .fetch_optional(&mut **tx)
        .await
        .map_err(d)?
        .ok_or(Error::Failure(Failure::NotFound))?;
    let attributes: Value = row.try_get("attributes").map_err(d)?;
    Ok(Locked {
        id: row.try_get("id").map_err(d)?,
        store: StoreId(row.try_get("store_id").map_err(d)?),
        kind: row.try_get("kind").map_err(d)?,
        revision: row.try_get("revision").map_err(d)?,
        attributes: match attributes {
            Value::Object(map) => map,
            _ => return Err(Failure::Unavailable.into()),
        },
    })
}

/// Measured exactly as the table CHECK measures it.
async fn attributes_fit(tx: &mut Tx, attributes: &Map<String, Value>) -> Result<()> {
    let fits: bool = sqlx::query_scalar("SELECT octet_length(($1::jsonb)::text) <= $2")
        .bind(Value::Object(attributes.clone()))
        .bind(MAX_ATTRIBUTE_BYTES)
        .fetch_one(&mut **tx)
        .await
        .map_err(d)?;
    if fits {
        Ok(())
    } else {
        Err(invalid("attributes_too_large"))
    }
}

async fn organization(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    id: ProfileId,
) -> Result<()> {
    let kind: Option<String> = sqlx::query_scalar(
        "SELECT kind FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND id=$3 AND erasing_at IS NULL",
    )
    .bind(company.0)
    .bind(store.0)
    .bind(id.0)
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?;
    if kind.as_deref() == Some("organization") {
        Ok(())
    } else {
        Err(invalid("organization_invalid"))
    }
}

fn split(identifiers: &[Identifier]) -> (Vec<&'static str>, Vec<String>) {
    identifiers
        .iter()
        .map(|i| (i.kind.as_str(), i.value.clone()))
        .unzip()
}

/// Releases a profile's identifiers (plan 06, G3 step 3 and G6 step 1): its
/// unsubscribe tokens go unless their identifier is suppressed (exactly, or by domain
/// for an email), then its identifiers and tags. Returns the rows removed.
pub async fn release(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    profile: Uuid,
) -> Result<i64> {
    let tokens = sqlx::query("DELETE FROM attribution_unsubscribe_tokens t USING attribution_profile_identifiers i WHERE i.company_id=$1 AND i.store_id=$2 AND i.profile_id=$3 AND t.company_id=i.company_id AND t.store_id=i.store_id AND t.kind=i.kind AND t.value=i.value AND NOT EXISTS(SELECT 1 FROM attribution_suppressions s WHERE s.company_id=i.company_id AND s.store_id=i.store_id AND ((s.kind=i.kind AND s.value=i.value) OR (s.kind='domain' AND i.kind='email' AND s.value=i.email_domain)))")
        .bind(company.0).bind(store.0).bind(profile)
        .execute(&mut **tx).await.map_err(d)?.rows_affected();
    let identifiers = sqlx::query("DELETE FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND profile_id=$3")
        .bind(company.0).bind(store.0).bind(profile)
        .execute(&mut **tx).await.map_err(d)?.rows_affected();
    let tags = sqlx::query("DELETE FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND profile_id=$3")
        .bind(company.0).bind(store.0).bind(profile)
        .execute(&mut **tx).await.map_err(d)?.rows_affected();
    Ok((tokens + identifiers + tags) as i64)
}

/// The distinct existing owners of the given identifiers. An owner marked idle by
/// maintenance keeps its identifiers until the next batch releases them; resolve
/// releases them itself first, so the contact resolves to a new profile (G4).
pub async fn lookup(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    identifiers: &[Identifier],
) -> Result<Vec<Uuid>> {
    let (kinds, values) = split(identifiers);
    let owners: Vec<(Uuid, bool)> = sqlx::query_as("SELECT DISTINCT i.profile_id,p.erasing_at IS NOT NULL FROM attribution_profile_identifiers i JOIN unnest($3::text[],$4::text[]) AS q(kind,value) ON q.kind=i.kind AND q.value=i.value JOIN attribution_profiles p ON p.company_id=i.company_id AND p.store_id=i.store_id AND p.id=i.profile_id WHERE i.company_id=$1 AND i.store_id=$2 ORDER BY i.profile_id")
        .bind(company.0)
        .bind(store.0)
        .bind(&kinds)
        .bind(&values)
        .fetch_all(&mut **tx)
        .await
        .map_err(d)?;
    let mut reachable = Vec::with_capacity(owners.len());
    for (owner, erasing) in owners {
        if erasing {
            release(tx, company, store, owner).await?;
        } else {
            reachable.push(owner);
        }
    }
    Ok(reachable)
}

pub enum Applied {
    Done {
        id: Uuid,
        created: bool,
        changed: bool,
    },
    /// An identifier insert lost to a writer that committed after `lookup`.
    Lost,
}

async fn insert_identifier(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    profile: Uuid,
    identifier: &Identifier,
) -> Result<bool> {
    let inserted: Option<i32> = sqlx::query_scalar("INSERT INTO attribution_profile_identifiers(company_id,store_id,profile_id,kind,value) VALUES($1,$2,$3,$4,$5) ON CONFLICT (company_id,store_id,kind,value) DO NOTHING RETURNING 1")
        .bind(company.0)
        .bind(store.0)
        .bind(profile)
        .bind(identifier.kind.as_str())
        .bind(&identifier.value)
        .fetch_optional(&mut **tx)
        .await
        .map_err(d)?;
    if inserted.is_some() {
        // Inside the resolve savepoint: a later lost insert rolls this back too.
        super::enrollments::on_identifier(tx, company, store, profile, identifier).await?;
    }
    Ok(inserted.is_some())
}

/// Applies a resolve against owners read by `lookup`. The unique constraint is the
/// arbiter: an insert that returns nothing means a competitor owns the identifier.
pub async fn apply(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    request: &ResolveRequest,
    owners: &[Uuid],
) -> Result<Applied> {
    match owners {
        [] => {
            let kind = request.kind.ok_or(invalid("kind_required"))?;
            if let Some(org) = request.organization_id {
                organization(tx, company, store, org).await?;
            }
            let attributes = request.attributes.clone().unwrap_or_default();
            attributes_fit(tx, &attributes).await?;
            if request.identifiers.len() as i64 > MAX_PROFILE_IDENTIFIERS {
                return Err(conflict("identifier_limit"));
            }
            let name = match &request.display_name {
                Some(name) => name.clone(),
                None => default_display_name(&request.identifiers[0]),
            };
            let id = Uuid::new_v4();
            sqlx::query("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,organization_id,attributes) VALUES($1,$2,$3,$4,$5,$6,$7)")
                .bind(id)
                .bind(company.0)
                .bind(store.0)
                .bind(kind.as_str())
                .bind(display_name(&name)?)
                .bind(request.organization_id.map(|o| o.0))
                .bind(Value::Object(attributes))
                .execute(&mut **tx)
                .await
                .map_err(d)?;
            for identifier in &request.identifiers {
                if !insert_identifier(tx, company, store, id, identifier).await? {
                    return Ok(Applied::Lost);
                }
            }
            Ok(Applied::Done {
                id,
                created: true,
                changed: true,
            })
        }
        [owner] => {
            let (kinds, values) = split(&request.identifiers);
            let owned: Vec<(String, String)> = sqlx::query_as("SELECT kind,value FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 AND (kind,value) IN (SELECT * FROM unnest($4::text[],$5::text[]))")
                .bind(company.0)
                .bind(store.0)
                .bind(owner)
                .bind(&kinds)
                .bind(&values)
                .fetch_all(&mut **tx)
                .await
                .map_err(d)?;
            let missing: Vec<&Identifier> = request
                .identifiers
                .iter()
                .filter(|i| {
                    !owned
                        .iter()
                        .any(|(k, v)| k == i.kind.as_str() && *v == i.value)
                })
                .collect();
            if missing.is_empty() {
                // A pure match changes nothing but the last sign of life (plan 06, G2).
                touch(tx, company, store, *owner, None).await?;
                return Ok(Applied::Done {
                    id: *owner,
                    created: false,
                    changed: false,
                });
            }
            sqlx::query("SELECT 1 FROM attribution_profiles WHERE company_id=$1 AND store_id=$2 AND id=$3 AND erasing_at IS NULL FOR UPDATE")
                .bind(company.0)
                .bind(store.0)
                .bind(owner)
                .execute(&mut **tx)
                .await
                .map_err(d)?;
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM attribution_profile_identifiers WHERE company_id=$1 AND store_id=$2 AND profile_id=$3")
                .bind(company.0)
                .bind(store.0)
                .bind(owner)
                .fetch_one(&mut **tx)
                .await
                .map_err(d)?;
            if count + missing.len() as i64 > MAX_PROFILE_IDENTIFIERS {
                return Err(conflict("identifier_limit"));
            }
            for identifier in missing {
                if !insert_identifier(tx, company, store, *owner, identifier).await? {
                    return Ok(Applied::Lost);
                }
            }
            sqlx::query("UPDATE attribution_profiles SET updated_at=clock_timestamp(),active_at=greatest(active_at,clock_timestamp()) WHERE company_id=$1 AND store_id=$2 AND id=$3")
                .bind(company.0)
                .bind(store.0)
                .bind(owner)
                .execute(&mut **tx)
                .await
                .map_err(d)?;
            Ok(Applied::Done {
                id: *owner,
                created: false,
                changed: true,
            })
        }
        many => Err(Error::IdentifierConflict(many.to_vec())),
    }
}

/// Lookup then apply inside a savepoint; a lost insert rolls the attempt back and
/// re-reads once. `between` runs after each lookup (a test seam; production no-op).
pub async fn resolve_core(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    request: &ResolveRequest,
    mut between: impl AsyncFnMut(),
) -> Result<(Uuid, bool, bool)> {
    for _ in 0..2 {
        sqlx::query("SAVEPOINT crm_resolve")
            .execute(&mut **tx)
            .await
            .map_err(d)?;
        let owners = lookup(tx, company, store, &request.identifiers).await?;
        between().await;
        match apply(tx, company, store, request, &owners).await {
            Ok(Applied::Done {
                id,
                created,
                changed,
            }) => {
                sqlx::query("RELEASE SAVEPOINT crm_resolve")
                    .execute(&mut **tx)
                    .await
                    .map_err(d)?;
                return Ok((id, created, changed));
            }
            Ok(Applied::Lost) => {
                sqlx::query("ROLLBACK TO SAVEPOINT crm_resolve")
                    .execute(&mut **tx)
                    .await
                    .map_err(d)?;
            }
            Err(error) => return Err(error),
        }
    }
    tracing::warn!(operation = "profile_resolve", outcome = "lost_twice");
    Err(Failure::Unavailable.into())
}

pub async fn resolve(
    store: &SetupPostgres,
    p: &Authorized,
    request: ResolveRequest,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))?;
    let request = request.normalize()?;
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, request.store_id).await?;
    let (id, created, changed) =
        resolve_core(&mut tx, p.company(), scope, &request, async || {}).await?;
    if changed {
        audit(
            &mut tx,
            p.actor(),
            if created {
                "profile.create"
            } else {
                "profile.identify"
            },
            id,
        )
        .await?;
    }
    let value = profile_value(&mut tx, p.company(), Some(scope), id).await?;
    tx.commit().await.map_err(d)?;
    Ok((created, value))
}

pub async fn read(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let mut tx = p.begin(store).await?;
    let value = profile_value(&mut tx, p.company(), read_filter(p, None)?, id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

pub async fn update(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    update: ProfileUpdate,
) -> Result<Value> {
    require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))?;
    let update = update.normalize()?;
    let mut tx = p.begin(store).await?;
    let company = p.company();
    let locked = lock_profile(&mut tx, company, read_filter(p, None)?, id).await?;
    if locked.revision != update.revision {
        return Err(conflict("stale_revision"));
    }
    let attributes = match &update.attributes {
        Some(patch) => {
            let merged = merge_attributes(&locked.attributes, patch)?;
            attributes_fit(&mut tx, &merged).await?;
            Some(Value::Object(merged))
        }
        None => None,
    };
    if let Some(org) = &update.organization_id {
        if locked.kind != "person" {
            return Err(invalid("organization_invalid"));
        }
        if let Some(org) = org {
            if org.0 == locked.id {
                return Err(invalid("organization_invalid"));
            }
            organization(&mut tx, company, locked.store, *org).await?;
        }
    }
    let changed = sqlx::query("UPDATE attribution_profiles SET display_name=COALESCE($4,display_name),attributes=COALESCE($5,attributes),organization_id=CASE WHEN $6 THEN $7 ELSE organization_id END,revision=revision+1,updated_at=clock_timestamp(),active_at=greatest(active_at,clock_timestamp()) WHERE company_id=$1 AND store_id=$2 AND id=$3 AND revision=$8 AND revision<9223372036854775807")
        .bind(company.0)
        .bind(locked.store.0)
        .bind(id)
        .bind(&update.display_name)
        .bind(attributes)
        .bind(update.organization_id.is_some())
        .bind(update.organization_id.flatten().map(|o| o.0))
        .bind(update.revision)
        .execute(&mut *tx)
        .await
        .map_err(d)?
        .rows_affected();
    if changed != 1 {
        return Err(conflict("stale_revision"));
    }
    audit(&mut tx, p.actor(), "profile.update", id).await?;
    let value = profile_value(&mut tx, company, Some(locked.store), id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

pub async fn set_tag(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    raw: &str,
    present: bool,
) -> Result<()> {
    require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))?;
    let tag = tag(raw)?;
    let mut tx = p.begin(store).await?;
    let company = p.company();
    let locked = lock_profile(&mut tx, company, read_filter(p, None)?, id).await?;
    let changed = if present {
        let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 AND tag=$4)")
            .bind(company.0).bind(locked.store.0).bind(id).bind(&tag)
            .fetch_one(&mut *tx).await.map_err(d)?;
        if exists {
            false
        } else {
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND profile_id=$3")
                .bind(company.0).bind(locked.store.0).bind(id)
                .fetch_one(&mut *tx).await.map_err(d)?;
            if count >= MAX_TAGS {
                return Err(conflict("tag_limit"));
            }
            sqlx::query("INSERT INTO attribution_profile_tags(company_id,store_id,profile_id,tag) VALUES($1,$2,$3,$4)")
                .bind(company.0).bind(locked.store.0).bind(id).bind(&tag)
                .execute(&mut *tx).await.map_err(d)?;
            true
        }
    } else {
        sqlx::query("DELETE FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND profile_id=$3 AND tag=$4")
            .bind(company.0).bind(locked.store.0).bind(id).bind(&tag)
            .execute(&mut *tx).await.map_err(d)?
            .rows_affected()
            == 1
    };
    if changed {
        sqlx::query("UPDATE attribution_profiles SET updated_at=clock_timestamp(),active_at=greatest(active_at,clock_timestamp()) WHERE company_id=$1 AND store_id=$2 AND id=$3")
            .bind(company.0).bind(locked.store.0).bind(id)
            .execute(&mut *tx).await.map_err(d)?;
        audit(
            &mut tx,
            p.actor(),
            if present {
                "profile.tag"
            } else {
                "profile.untag"
            },
            id,
        )
        .await?;
    }
    tx.commit().await.map_err(d)?;
    Ok(())
}

/// Cursors are sealed, bound to the company, the route and the exact filters.
pub(crate) fn seal<T: Serialize>(
    store: &SetupPostgres,
    purpose: &'static str,
    cursor: &T,
) -> Result<String> {
    let bytes = serde_json::to_vec(cursor).map_err(|_| Failure::Unavailable)?;
    Ok(URL_SAFE_NO_PAD.encode(store.cipher.seal(purpose, Uuid::nil(), &bytes)?))
}
pub(crate) fn open<T: DeserializeOwned + PartialEq>(
    store: &SetupPostgres,
    purpose: &'static str,
    raw: Option<&str>,
    expected: impl Fn(&T) -> bool,
) -> Result<Option<T>> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let bytes = URL_SAFE_NO_PAD
        .decode(raw)
        .map_err(|_| invalid("cursor_invalid"))?;
    let bytes = store
        .cipher
        .open(purpose, Uuid::nil(), &bytes)
        .map_err(|_| invalid("cursor_invalid"))?;
    let cursor: T = serde_json::from_slice(&bytes).map_err(|_| invalid("cursor_invalid"))?;
    if !expected(&cursor) {
        return Err(invalid("cursor_invalid"));
    }
    Ok(Some(cursor))
}

#[derive(Serialize, Deserialize, PartialEq)]
struct ProfileCursor {
    company: CompanyId,
    /// SHA-256 of the exact filters: an identifier (254 bytes) and a tag sealed
    /// verbatim could exceed the 512-character cursor bound.
    filters: String,
    after: Uuid,
}

fn filter_digest(
    store: Option<StoreId>,
    kind: Option<ProfileKind>,
    tag: &Option<String>,
    identifier: &Option<Identifier>,
) -> Result<String> {
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(&(
        store.map(|s| s.0),
        kind.map(ProfileKind::as_str),
        tag,
        identifier.as_ref().map(|i| (i.kind.as_str(), &i.value)),
    ))
    .map_err(|_| Failure::Unavailable)?;
    Ok(Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

pub async fn list(store: &SetupPostgres, p: &Authorized, q: ProfileQuery) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let filter = read_filter(p, q.store_id)?;
    let tag = q.tag.as_deref().map(tag).transpose()?;
    let identifier = match (q.identifier_kind, q.identifier.as_deref()) {
        (None, None) => None,
        (Some(kind), Some(value)) => Some(Identifier {
            kind,
            value: normalize(kind, value)?,
        }),
        _ => return Err(invalid("identifier_invalid")),
    };
    let company = p.company();
    let mut probe = ProfileCursor {
        company,
        filters: filter_digest(filter, q.kind, &tag, &identifier)?,
        after: Uuid::nil(),
    };
    let after = open(
        store,
        "profile-cursor",
        q.cursor.as_deref(),
        |c: &ProfileCursor| c.company == probe.company && c.filters == probe.filters,
    )?
    .map_or(Uuid::nil(), |c| c.after);
    let mut tx = p.begin(store).await?;
    if let (Some(store_id), Authorized::User(_)) = (filter, p) {
        enabled_store(&mut tx, company, store_id).await?;
    }
    let mut items: Vec<Value> = sqlx::query_scalar(&format!(
        "{} WHERE p.company_id=$1 AND p.id>$2 AND p.erasing_at IS NULL AND ($3::uuid IS NULL OR p.store_id=$3) AND ($4::text IS NULL OR p.kind=$4) \
        AND ($5::text IS NULL OR EXISTS(SELECT 1 FROM attribution_profile_tags t WHERE t.company_id=p.company_id AND t.store_id=p.store_id AND t.profile_id=p.id AND t.tag=$5)) \
        AND ($6::text IS NULL OR EXISTS(SELECT 1 FROM attribution_profile_identifiers i WHERE i.company_id=p.company_id AND i.store_id=p.store_id AND i.profile_id=p.id AND i.kind=$6 AND i.value=$7)) \
        ORDER BY p.id LIMIT $8",
        projection()
    ))
    .bind(company.0)
    .bind(after)
    .bind(filter.map(|s| s.0))
    .bind(q.kind.map(ProfileKind::as_str))
    .bind(&tag)
    .bind(identifier.as_ref().map(|i| i.kind.as_str()))
    .bind(identifier.as_ref().map(|i| i.value.clone()))
    .bind(limit + 1)
    .fetch_all(&mut *tx)
    .await
    .map_err(d)?;
    tx.commit().await.map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        probe.after =
            serde_json::from_value(items.last().ok_or(Failure::Unavailable)?["id"].clone())
                .map_err(|_| Failure::Unavailable)?;
        Some(seal(store, "profile-cursor", &probe)?)
    } else {
        None
    };
    Ok(json!({"items": items, "next_cursor": next}))
}

#[derive(Serialize, Deserialize, PartialEq)]
struct TagCursor {
    company: CompanyId,
    store: StoreId,
    after: String,
}

pub async fn tags(store: &SetupPostgres, p: &Authorized, q: StoreQuery) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, q.store_id).await?;
    let after = open(store, "tag-cursor", q.cursor.as_deref(), |c: &TagCursor| {
        c.company == company && c.store == scope
    })?
    .map_or(String::new(), |c| c.after);
    let mut rows: Vec<(String, i64)> = sqlx::query_as("SELECT tag,count(*) FROM attribution_profile_tags WHERE company_id=$1 AND store_id=$2 AND tag>$3 GROUP BY tag ORDER BY tag LIMIT $4")
        .bind(company.0)
        .bind(scope.0)
        .bind(&after)
        .bind(limit + 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(d)?;
    tx.commit().await.map_err(d)?;
    let next = if rows.len() as i64 > limit {
        rows.pop();
        Some(seal(
            store,
            "tag-cursor",
            &TagCursor {
                company,
                store: scope,
                after: rows.last().ok_or(Failure::Unavailable)?.0.clone(),
            },
        )?)
    } else {
        None
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(|(tag, profiles)| json!({"tag": tag, "profiles": profiles}))
        .collect();
    Ok(json!({"items": items, "next_cursor": next}))
}

/// Idempotent per identifier. The value is echoed only through the admin list.
pub async fn suppress(
    store: &SetupPostgres,
    p: &Authorized,
    write: SuppressionWrite,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::ProfilesWrite))?;
    let value = normalize(write.kind, &write.value)?;
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, write.store_id).await?;
    let actor = p.actor();
    let inserted = add_suppression(
        &mut tx,
        actor,
        scope,
        write.kind.as_str(),
        &value,
        write.reason.as_str(),
    )
    .await?;
    let row: Value = sqlx::query_scalar("SELECT jsonb_build_object('id',id,'store_id',store_id,'kind',kind,'reason',reason,'created_at',created_at) FROM attribution_suppressions WHERE company_id=$1 AND store_id=$2 AND kind=$3 AND value=$4")
        .bind(actor.company.0)
        .bind(scope.0)
        .bind(write.kind.as_str())
        .bind(&value)
        .fetch_one(&mut *tx)
        .await
        .map_err(d)?;
    tx.commit().await.map_err(d)?;
    Ok((inserted.is_some(), row))
}

/// One do-not-contact entry, the one path for `POST /v1/suppressions` and an erasure
/// with `suppress_identifiers` (plan 06, G3): a domain entry is pending its stops,
/// the insert is audited, and the matching enrollments stop in this transaction. An
/// existing entry is left as it is (`None`).
pub(crate) async fn add_suppression(
    tx: &mut Tx,
    actor: Actor,
    store: StoreId,
    kind: &str,
    value: &str,
    reason: &str,
) -> Result<Option<Uuid>> {
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO attribution_suppressions(id,company_id,store_id,kind,value,reason,actor_kind,actor_id,stop_pending) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$4='domain') ON CONFLICT (company_id,store_id,kind,value) DO NOTHING RETURNING id")
        .bind(Uuid::new_v4())
        .bind(actor.company.0)
        .bind(store.0)
        .bind(kind)
        .bind(value)
        .bind(reason)
        .bind(actor.kind.as_str())
        .bind(actor.id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(d)?;
    if let Some(id) = inserted {
        audit(tx, actor, "suppression.create", id).await?;
        super::enrollments::on_suppression(tx, actor.company, store, kind, value).await?;
    }
    Ok(inserted)
}

/// Only a signed-in integration administrator lifts an entry. Lifting reopens nothing.
pub async fn unsuppress(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<()> {
    if matches!(p, Authorized::Key(_)) {
        return Err(Failure::Forbidden.into());
    }
    require(p, Permission::ManageIntegrations, None)?;
    let mut tx = p.begin(store).await?;
    let removed = sqlx::query("DELETE FROM attribution_suppressions WHERE company_id=$1 AND id=$2")
        .bind(p.company().0)
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(d)?
        .rows_affected();
    if removed == 1 {
        audit(&mut tx, p.actor(), "suppression.delete", id).await?;
    }
    tx.commit().await.map_err(d)?;
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq)]
struct SuppressionCursor {
    company: CompanyId,
    store: Option<StoreId>,
    after: Uuid,
}

pub async fn suppressions(store: &SetupPostgres, p: &Authorized, q: StoreQuery) -> Result<Value> {
    if matches!(p, Authorized::Key(_)) {
        return Err(Failure::Forbidden.into());
    }
    require(p, Permission::ManageIntegrations, None)?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let company = p.company();
    let filter = q.store_id;
    let after = open(
        store,
        "suppression-cursor",
        q.cursor.as_deref(),
        |c: &SuppressionCursor| c.company == company && c.store == filter,
    )?
    .map_or(Uuid::nil(), |c| c.after);
    let mut tx = p.begin(store).await?;
    if let Some(filter) = filter {
        enabled_store(&mut tx, company, filter).await?;
    }
    let mut items: Vec<Value> = sqlx::query_scalar("SELECT jsonb_build_object('id',id,'store_id',store_id,'kind',kind,'value',value,'reason',reason,'actor_kind',actor_kind,'created_at',created_at) FROM attribution_suppressions WHERE company_id=$1 AND id>$2 AND ($3::uuid IS NULL OR store_id=$3) ORDER BY id LIMIT $4")
        .bind(company.0)
        .bind(after)
        .bind(filter.map(|s| s.0))
        .bind(limit + 1)
        .fetch_all(&mut *tx)
        .await
        .map_err(d)?;
    tx.commit().await.map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let after = serde_json::from_value(items.last().ok_or(Failure::Unavailable)?["id"].clone())
            .map_err(|_| Failure::Unavailable)?;
        Some(seal(
            store,
            "suppression-cursor",
            &SuppressionCursor {
                company,
                store: filter,
                after,
            },
        )?)
    } else {
        None
    };
    Ok(json!({"items": items, "next_cursor": next}))
}

/// Per identifier: suppressed by an exact entry, or by a domain entry for an
/// email's domain. Profiles are never consulted, so existence is not revealed.
pub async fn contactability(
    store: &SetupPostgres,
    p: &Authorized,
    request: ContactabilityRequest,
) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    if request.identifiers.is_empty() || request.identifiers.len() > MAX_CONTACTABILITY_IDENTIFIERS
    {
        return Err(invalid("identifiers_invalid"));
    }
    let identifiers = request
        .identifiers
        .into_iter()
        .map(Identifier::normalized)
        .collect::<Result<Vec<_>>>()?;
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, request.store_id).await?;
    let suppressed = suppressed_identifiers(&mut tx, p.company(), scope, &identifiers).await?;
    tx.commit().await.map_err(d)?;
    let results: Vec<Value> = identifiers
        .iter()
        .zip(suppressed)
        .map(|(i, s)| {
            json!({"kind": i.kind, "value": i.value, "status": if s { "suppressed" } else { "allowed" }})
        })
        .collect();
    Ok(json!({ "results": results }))
}

/// One flag per identifier, in order. Shared with later outbound checks.
pub async fn suppressed_identifiers(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    identifiers: &[Identifier],
) -> Result<Vec<bool>> {
    let (kinds, values) = split(identifiers);
    sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_suppressions s WHERE s.company_id=$1 AND s.store_id=$2 AND ((s.kind=q.kind AND s.value=q.value) OR (q.kind='email' AND s.kind='domain' AND s.value=split_part(q.value,'@',2)))) FROM unnest($3::text[],$4::text[]) WITH ORDINALITY AS q(kind,value,n) ORDER BY q.n")
        .bind(company.0)
        .bind(store.0)
        .bind(&kinds)
        .bind(&values)
        .fetch_all(&mut **tx)
        .await
        .map_err(d)
}
