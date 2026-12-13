//! Saved segments (plan 05A): storage, reference checks, and evaluation on demand.
//!
//! A validated rule compiles to one boolean SQL expression over `p`
//! (`attribution_profiles`). The only SQL text is the `&'static str` fragments
//! below; every caller value — keys, tags, type names, values, ids, stages and
//! numbers — is a bound text parameter cast inside the fragment. Each fragment
//! that reads a table starts with `SELECT`, so `scripts/boundary.py` scans it, and
//! repeats the company (`$1`) and store (`$2`) predicate itself.
use super::postgres::{
    SUPPRESSED, audit, d, open, projection, read_filter, require, seal, store_scope,
};
use crate::{
    adapters::{
        management::Authorized,
        postgres::Tx,
        setup::postgres::{SetupPostgres, enabled_store},
    },
    application::{
        crm::{Error, Result, Status, conflict, invalid, profiles::limit, segments::*},
        identity::{CompanyId, Failure, Permission},
        setup::{KeyScope, StoreId},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

// Composition. Compiler-owned text: no caller value is ever part of it.
const AND: &str = " AND ";
const OR: &str = " OR ";
const OPEN: &str = "(";
const CLOSE: &str = ")";
const NOT_OPEN: &str = "NOT (";
const EXISTS_OPEN: &str = "EXISTS(";
const COALESCE_OPEN: &str = "COALESCE(";
const COALESCE_CLOSE: &str = ",false)";
const NOT: &str = "NOT ";

// Attribute leaves (05A.4, gate G2 table). Every operator but `exists` checks the
// stored type first; a different type, an array or a missing key is false.
const ATTR_EXISTS: &str = "jsonb_exists(p.attributes,$?)";
const ATTR_EQ: &str = "jsonb_typeof(p.attributes->$?) IN ('string','number','boolean') AND (p.attributes->$?)=$?::jsonb";
const ATTR_NEQ: &str =
    "jsonb_typeof(p.attributes->$?)=jsonb_typeof($?::jsonb) AND (p.attributes->$?)<>$?::jsonb";
const ATTR_LT: &str = "CASE jsonb_typeof(p.attributes->$?) WHEN 'number' THEN (p.attributes->$?)::numeric<$?::numeric ELSE false END";
const ATTR_LTE: &str = "CASE jsonb_typeof(p.attributes->$?) WHEN 'number' THEN (p.attributes->$?)::numeric<=$?::numeric ELSE false END";
const ATTR_GT: &str = "CASE jsonb_typeof(p.attributes->$?) WHEN 'number' THEN (p.attributes->$?)::numeric>$?::numeric ELSE false END";
const ATTR_GTE: &str = "CASE jsonb_typeof(p.attributes->$?) WHEN 'number' THEN (p.attributes->$?)::numeric>=$?::numeric ELSE false END";
const ATTR_IN: &str = "jsonb_typeof(p.attributes->$?) IN ('string','number','boolean') AND $?::jsonb @> jsonb_build_array(p.attributes->$?)";
const ATTR_CONTAINS: &str = "CASE jsonb_typeof(p.attributes->$?) WHEN 'string' THEN strpos(p.attributes->>$?,$?)>0 WHEN 'array' THEN (p.attributes->$?) @> jsonb_build_array($?::text) ELSE false END";

const KIND: &str = "p.kind=$?";
const TAG: &str = "SELECT 1 FROM attribution_profile_tags t WHERE t.company_id=$1 AND t.store_id=$2 AND t.profile_id=p.id AND t.tag=$?";
// The profiles with at least `min_count` such activities are selected once through
// the type-and-time index, rather than probed per profile (gate B1 r3, S1). A
// `link.clicked` counts only when it is not suspected of being a mail scanner (FTC-N003).
const ACTIVITY_OPEN: &str = "p.id IN (";
const ACTIVITY_HEAD: &str = "SELECT a.profile_id FROM attribution_activities a WHERE a.company_id=$1 AND a.store_id=$2 AND a.type_name=$? AND (a.type_name<>'link.clicked' OR a.properties->>'scanner_suspected'='false')";
const ACTIVITY_WITHIN: &str = " AND a.occurred_at>=now()-make_interval(days=>$?::int)";
const ACTIVITY_CAMPAIGN: &str = " AND a.campaign_id=$?::uuid";
const ACTIVITY_TAIL: &str = " GROUP BY a.profile_id HAVING count(*)>=$?::int)";
const ENROLLMENT: &str = "SELECT 1 FROM attribution_enrollments e WHERE e.company_id=$1 AND e.store_id=$2 AND e.profile_id=p.id AND e.campaign_id=$?::uuid";
const ENROLLMENT_STAGE: &str = " AND e.stage=$?";
const ENROLLMENT_AD: &str = " AND e.ad_id=$?::uuid";

/// Every fragment, for the test that table-reading fragments are guard-visible.
#[cfg(test)]
const FRAGMENTS: [&str; 27] = [
    AND,
    OR,
    OPEN,
    CLOSE,
    NOT_OPEN,
    EXISTS_OPEN,
    COALESCE_OPEN,
    COALESCE_CLOSE,
    NOT,
    ATTR_EXISTS,
    ATTR_EQ,
    ATTR_NEQ,
    ATTR_LT,
    ATTR_LTE,
    ATTR_GT,
    ATTR_GTE,
    ATTR_IN,
    ATTR_CONTAINS,
    KIND,
    TAG,
    ACTIVITY_OPEN,
    ACTIVITY_HEAD,
    ACTIVITY_WITHIN,
    ACTIVITY_CAMPAIGN,
    ACTIVITY_TAIL,
    ENROLLMENT,
    ENROLLMENT_STAGE,
];

/// A compiled rule: SQL over `p` whose own parameters start at `first`, and their
/// text values in order. `$1` and `$2` are always the host's company and store.
pub struct Compiled {
    pub sql: String,
    pub binds: Vec<String>,
}

struct Compiler {
    sql: String,
    binds: Vec<String>,
    next: usize,
}
impl Compiler {
    fn lit(&mut self, fragment: &'static str) {
        self.sql.push_str(fragment);
    }
    /// Appends `fragment`, numbering each `$?` and binding the matching value.
    fn frag(&mut self, fragment: &'static str, values: &[&str]) {
        let parts: Vec<&str> = fragment.split("$?").collect();
        assert_eq!(parts.len(), values.len() + 1, "fragment arity");
        for (i, part) in parts.iter().enumerate() {
            self.sql.push_str(part);
            if let Some(value) = values.get(i) {
                self.sql.push_str(&format!("${}", self.next));
                self.next += 1;
                self.binds.push((*value).to_owned());
            }
        }
    }
    fn rule(&mut self, rule: &Rule) {
        match rule {
            Rule::All(children) | Rule::Any(children) => {
                let joint = if matches!(rule, Rule::All(_)) {
                    AND
                } else {
                    OR
                };
                self.lit(OPEN);
                for (i, child) in children.iter().enumerate() {
                    if i > 0 {
                        self.lit(joint);
                    }
                    self.rule(child);
                }
                self.lit(CLOSE);
            }
            Rule::Not(child) => {
                self.lit(NOT_OPEN);
                self.rule(child);
                self.lit(CLOSE);
            }
            Rule::Attribute(leaf) => self.attribute(leaf),
            Rule::Tag(tag) => {
                self.lit(EXISTS_OPEN);
                self.frag(TAG, &[tag]);
                self.lit(CLOSE);
            }
            Rule::Kind(kind) => self.frag(KIND, &[kind.as_str()]),
            Rule::ContactStatus(status) => {
                self.lit(OPEN);
                if *status == ContactStatus::Allowed {
                    self.lit(NOT);
                }
                self.lit(SUPPRESSED);
                self.lit(CLOSE);
            }
            Rule::Activity(leaf) => {
                self.lit(ACTIVITY_OPEN);
                self.frag(ACTIVITY_HEAD, &[&leaf.type_name]);
                if let Some(days) = leaf.within_days {
                    self.frag(ACTIVITY_WITHIN, &[&days.to_string()]);
                }
                if let Some(campaign) = leaf.campaign_id {
                    self.frag(ACTIVITY_CAMPAIGN, &[&campaign.to_string()]);
                }
                self.frag(ACTIVITY_TAIL, &[&leaf.min_count.to_string()]);
            }
            Rule::Enrollment(leaf) => {
                self.lit(EXISTS_OPEN);
                self.frag(ENROLLMENT, &[&leaf.campaign_id.to_string()]);
                if let Some(stage) = &leaf.stage {
                    self.frag(ENROLLMENT_STAGE, &[stage]);
                }
                if let Some(ad) = leaf.ad_id {
                    self.frag(ENROLLMENT_AD, &[&ad.to_string()]);
                }
                self.lit(CLOSE);
            }
        }
    }
    fn attribute(&mut self, leaf: &AttributeLeaf) {
        let key = leaf.key.as_str();
        let value = leaf
            .value
            .as_ref()
            .map(Value::to_string)
            .unwrap_or_default();
        let number = || match &leaf.value {
            Some(Value::Number(n)) => n.to_string(),
            _ => unreachable!("validated: ordering operands are numbers"),
        };
        self.lit(COALESCE_OPEN);
        match leaf.op {
            Op::Exists => self.frag(ATTR_EXISTS, &[key]),
            Op::Eq => self.frag(ATTR_EQ, &[key, key, &value]),
            Op::Neq => self.frag(ATTR_NEQ, &[key, &value, key, &value]),
            Op::Lt => self.frag(ATTR_LT, &[key, key, &number()]),
            Op::Lte => self.frag(ATTR_LTE, &[key, key, &number()]),
            Op::Gt => self.frag(ATTR_GT, &[key, key, &number()]),
            Op::Gte => self.frag(ATTR_GTE, &[key, key, &number()]),
            Op::In => self.frag(ATTR_IN, &[key, &value, key]),
            Op::Contains => {
                let text = leaf
                    .value
                    .as_ref()
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                self.frag(ATTR_CONTAINS, &[key, key, text, key, text]);
            }
        }
        self.lit(COALESCE_CLOSE);
    }
}

pub fn compile(rule: &Rule, first: usize) -> Compiled {
    let mut c = Compiler {
        sql: String::new(),
        binds: Vec::new(),
        next: first,
    };
    c.rule(rule);
    Compiled {
        sql: c.sql,
        binds: c.binds,
    }
}

/// Bounds a report statement like the existing reports (REPORTING.md).
pub(crate) async fn deadline(tx: &mut Tx) -> Result<()> {
    sqlx::query("SET LOCAL statement_timeout='2s'")
        .execute(&mut **tx)
        .await
        .map_err(d)?;
    Ok(())
}

/// A statement that reached the deadline is refused as a whole (gate G7): the
/// transaction rolls back and the tenant lock is released.
pub(crate) fn timed(error: sqlx::Error) -> Error {
    let canceled = error
        .as_database_error()
        .and_then(|e| e.code())
        .is_some_and(|code| code == "57014");
    if canceled {
        Error::Rejected {
            status: Status::Unavailable,
            code: "query_timeout",
        }
    } else {
        d(error)
    }
}

const SEGMENT_PROJECTION: &str = "SELECT jsonb_build_object('id',s.id,'store_id',s.store_id,'name',s.name,'rule',s.rule,'revision',s.revision,'created_at',s.created_at,'updated_at',s.updated_at) FROM attribution_segments s";

async fn segment_value(tx: &mut Tx, company: CompanyId, id: Uuid) -> Result<Value> {
    sqlx::query_scalar(&format!(
        "{SEGMENT_PROJECTION} WHERE s.company_id=$1 AND s.id=$2"
    ))
    .bind(company.0)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(Error::Failure(Failure::NotFound))
}

/// Campaigns, ads, stages and types named by a rule must exist in its store.
/// Tags are free text: a tag nobody carries matches nothing.
async fn check_references(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    rule: &Rule,
) -> Result<()> {
    for leaf in rule.leaves() {
        match leaf {
            Rule::Activity(a) => {
                let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_activity_types WHERE company_id=$1 AND store_id=$2 AND name=$3)")
                    .bind(company.0).bind(store.0).bind(&a.type_name)
                    .fetch_one(&mut **tx).await.map_err(d)?;
                if !known {
                    return Err(invalid("type_unknown"));
                }
                if let Some(campaign) = a.campaign_id {
                    campaign_stages(tx, company, store, campaign).await?;
                }
            }
            Rule::Enrollment(e) => {
                let stages = campaign_stages(tx, company, store, e.campaign_id).await?;
                if let Some(stage) = &e.stage
                    && stage != "stopped"
                    && !stages.contains(stage)
                {
                    return Err(invalid("stage_invalid"));
                }
                if let Some(ad) = e.ad_id {
                    let known: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_ads WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND id=$4)")
                        .bind(company.0).bind(store.0).bind(e.campaign_id).bind(ad)
                        .fetch_one(&mut **tx).await.map_err(d)?;
                    if !known {
                        return Err(invalid("ad_invalid"));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

async fn campaign_stages(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    campaign: Uuid,
) -> Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT stages FROM attribution_campaigns WHERE company_id=$1 AND store_id=$2 AND id=$3",
    )
    .bind(company.0)
    .bind(store.0)
    .bind(campaign)
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(invalid("campaign_invalid"))
}

fn stored_rule(value: Value) -> Result<Rule> {
    serde_json::from_value(value).map_err(|_| Error::Failure(Failure::Unavailable))
}

pub async fn create(
    store: &SetupPostgres,
    p: &Authorized,
    write: SegmentWrite,
) -> Result<(bool, Value)> {
    require(p, Permission::ManageLinks, Some(KeyScope::DefinitionsWrite))?;
    let supplied = write.store_id;
    let w = write.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, supplied).await?;
    let existing = sqlx::query(
        "SELECT id,rule FROM attribution_segments WHERE company_id=$1 AND store_id=$2 AND name=$3",
    )
    .bind(company.0)
    .bind(scope.0)
    .bind(&w.name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(d)?;
    if let Some(row) = existing {
        if stored_rule(row.try_get("rule").map_err(d)?)? != w.rule {
            return Err(conflict("segment_exists"));
        }
        let value = segment_value(&mut tx, company, row.try_get("id").map_err(d)?).await?;
        tx.commit().await.map_err(d)?;
        return Ok((false, value));
    }
    check_references(&mut tx, company, scope, &w.rule).await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO attribution_segments(id,company_id,store_id,name,rule) VALUES($1,$2,$3,$4,$5)",
    )
    .bind(id)
    .bind(company.0)
    .bind(scope.0)
    .bind(&w.name)
    .bind(serde_json::to_value(&w.rule).map_err(|_| Failure::Unavailable)?)
    .execute(&mut *tx)
    .await
    .map_err(d)?;
    audit(&mut tx, p.actor(), "segment.create", id).await?;
    let value = segment_value(&mut tx, company, id).await?;
    tx.commit().await.map_err(d)?;
    Ok((true, value))
}

pub async fn update(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    update: SegmentUpdate,
) -> Result<Value> {
    require(p, Permission::ManageLinks, Some(KeyScope::DefinitionsWrite))?;
    let u = update.normalize()?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let row = sqlx::query("SELECT store_id,name,rule,revision FROM attribution_segments WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3) FOR UPDATE")
        .bind(company.0).bind(id).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut *tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let scope = StoreId(row.try_get("store_id").map_err(d)?);
    if let Authorized::User(_) = p {
        enabled_store(&mut tx, company, scope).await?;
    }
    let current_name: String = row.try_get("name").map_err(d)?;
    let current_rule = stored_rule(row.try_get("rule").map_err(d)?)?;
    let name = u.name.unwrap_or_else(|| current_name.clone());
    let rule = u.rule.unwrap_or_else(|| current_rule.clone());
    if name == current_name && rule == current_rule {
        let value = segment_value(&mut tx, company, id).await?;
        tx.commit().await.map_err(d)?;
        return Ok(value);
    }
    if row.try_get::<i64, _>("revision").map_err(d)? != u.revision {
        return Err(conflict("stale_revision"));
    }
    if name != current_name {
        let taken: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM attribution_segments WHERE company_id=$1 AND store_id=$2 AND name=$3)")
            .bind(company.0).bind(scope.0).bind(&name)
            .fetch_one(&mut *tx).await.map_err(d)?;
        if taken {
            return Err(conflict("segment_exists"));
        }
    }
    if rule != current_rule {
        check_references(&mut tx, company, scope, &rule).await?;
    }
    sqlx::query("UPDATE attribution_segments SET name=$3,rule=$4,revision=revision+1,updated_at=clock_timestamp() WHERE company_id=$1 AND id=$2")
        .bind(company.0).bind(id).bind(&name)
        .bind(serde_json::to_value(&rule).map_err(|_| Failure::Unavailable)?)
        .execute(&mut *tx).await.map_err(d)?;
    audit(&mut tx, p.actor(), "segment.update", id).await?;
    let value = segment_value(&mut tx, company, id).await?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

pub async fn read(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let value: Value = sqlx::query_scalar(&format!(
        "{SEGMENT_PROJECTION} WHERE s.company_id=$1 AND s.id=$2 AND ($3::uuid IS NULL OR s.store_id=$3)"
    ))
    .bind(company.0)
    .bind(id)
    .bind(read_filter(p, None)?.map(|s| s.0))
    .fetch_optional(&mut *tx)
    .await
    .map_err(d)?
    .ok_or(Failure::NotFound)?;
    tx.commit().await.map_err(d)?;
    Ok(value)
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SegmentQuery {
    pub store_id: Option<StoreId>,
    pub limit: Option<u16>,
    pub cursor: Option<String>,
}

#[derive(Serialize, Deserialize, PartialEq)]
struct ListCursor {
    company: CompanyId,
    store: StoreId,
    after: String,
}

pub async fn list(store: &SetupPostgres, p: &Authorized, q: SegmentQuery) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    let scope = store_scope(&mut tx, p, q.store_id).await?;
    let after = open(
        store,
        "segment-list-cursor",
        q.cursor.as_deref(),
        |c: &ListCursor| c.company == company && c.store == scope,
    )?
    .map_or(String::new(), |c| c.after);
    let mut items: Vec<Value> = sqlx::query_scalar(&format!(
        "{SEGMENT_PROJECTION} WHERE s.company_id=$1 AND s.store_id=$2 AND s.name>$3 ORDER BY s.name LIMIT $4"
    ))
    .bind(company.0)
    .bind(scope.0)
    .bind(&after)
    .bind(limit + 1)
    .fetch_all(&mut *tx)
    .await
    .map_err(d)?;
    tx.commit().await.map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let after = items
            .last()
            .and_then(|v| v["name"].as_str())
            .ok_or(Failure::Unavailable)?;
        Some(seal(
            store,
            "segment-list-cursor",
            &ListCursor {
                company,
                store: scope,
                after: after.into(),
            },
        )?)
    } else {
        None
    };
    Ok(json!({"items": items, "next_cursor": next}))
}

/// The rule of a segment in `store`, for analytics and flow filters. Another
/// company's or store's segment is refused as an invalid reference.
pub(crate) async fn rule_in(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    id: Uuid,
) -> Result<Rule> {
    let value: Value = sqlx::query_scalar(
        "SELECT rule FROM attribution_segments WHERE company_id=$1 AND store_id=$2 AND id=$3",
    )
    .bind(company.0)
    .bind(store.0)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(d)?
    .ok_or(invalid("segment_invalid"))?;
    stored_rule(value)
}

/// Loads a segment for evaluation: its store, revision and rule.
async fn load(tx: &mut Tx, p: &Authorized, id: Uuid) -> Result<(StoreId, i64, Rule)> {
    let company = p.company();
    let row = sqlx::query("SELECT store_id,revision,rule FROM attribution_segments WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3)")
        .bind(company.0).bind(id).bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut **tx).await.map_err(d)?
        .ok_or(Failure::NotFound)?;
    let scope = StoreId(row.try_get("store_id").map_err(d)?);
    if let Authorized::User(_) = p {
        enabled_store(tx, company, scope).await?;
    }
    Ok((
        scope,
        row.try_get("revision").map_err(d)?,
        stored_rule(row.try_get("rule").map_err(d)?)?,
    ))
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageQuery {
    pub limit: Option<u16>,
    pub cursor: Option<String>,
}

/// Bound to the segment and its revision: a changed rule invalidates the cursor.
#[derive(Serialize, Deserialize, PartialEq)]
struct ProfilesCursor {
    company: CompanyId,
    segment: Uuid,
    revision: i64,
    after: Uuid,
}

const COUNT_HEAD: &str = "SELECT count(*) FROM attribution_profiles p WHERE p.company_id=$1 AND p.store_id=$2 AND p.erasing_at IS NULL AND ";

pub async fn profiles(
    store: &SetupPostgres,
    p: &Authorized,
    id: Uuid,
    q: PageQuery,
) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let limit = limit(q.limit, q.cursor.as_deref())?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let (scope, revision, rule) = load(&mut tx, p, id).await?;
    let after = open(
        store,
        "segment-cursor",
        q.cursor.as_deref(),
        |c: &ProfilesCursor| c.company == company && c.segment == id && c.revision == revision,
    )?
    .map_or(Uuid::nil(), |c| c.after);
    let compiled = compile(&rule, 5);
    let sql = format!(
        "{} WHERE p.company_id=$1 AND p.store_id=$2 AND p.id>$3 AND p.erasing_at IS NULL AND {} ORDER BY p.id LIMIT $4",
        projection(),
        compiled.sql
    );
    let mut query = sqlx::query_scalar(&sql)
        .bind(company.0)
        .bind(scope.0)
        .bind(after)
        .bind(limit + 1);
    for value in &compiled.binds {
        query = query.bind(value);
    }
    let mut items: Vec<Value> = query.fetch_all(&mut *tx).await.map_err(timed)?;
    tx.commit().await.map_err(d)?;
    let next = if items.len() as i64 > limit {
        items.pop();
        let after = serde_json::from_value(items.last().ok_or(Failure::Unavailable)?["id"].clone())
            .map_err(|_| Failure::Unavailable)?;
        Some(seal(
            store,
            "segment-cursor",
            &ProfilesCursor {
                company,
                segment: id,
                revision,
                after,
            },
        )?)
    } else {
        None
    };
    Ok(json!({"items": items, "next_cursor": next}))
}

pub async fn count(store: &SetupPostgres, p: &Authorized, id: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::ProfilesRead))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let (scope, revision, rule) = load(&mut tx, p, id).await?;
    let compiled = compile(&rule, 3);
    let sql = format!("{COUNT_HEAD}{}", compiled.sql);
    let mut query = sqlx::query_scalar(&sql).bind(company.0).bind(scope.0);
    for value in &compiled.binds {
        query = query.bind(value);
    }
    let count: i64 = query.fetch_one(&mut *tx).await.map_err(timed)?;
    tx.commit().await.map_err(d)?;
    Ok(json!({"count": count, "revision": revision}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribution_segments_fragments_that_read_tables_are_guard_visible() {
        // scripts/boundary.py checks Rust string literals that begin with a SQL
        // verb. A fragment naming a table must therefore begin with SELECT.
        let all = FRAGMENTS.iter().chain([&ENROLLMENT_AD, &COUNT_HEAD]);
        for fragment in all {
            if fragment.contains("attribution_") {
                assert!(fragment.starts_with("SELECT "), "{fragment}");
                assert!(
                    fragment.contains(".company_id=$1") && fragment.contains(".store_id=$2"),
                    "{fragment} repeats the tenant scope"
                );
            }
        }
        assert!(SUPPRESSED.contains("si.company_id=p.company_id AND si.store_id=p.store_id"));
    }

    #[test]
    fn attribution_segments_compiled_sql_carries_no_caller_text() {
        let long = "x".repeat(2000);
        // `$?x` also proves values are never rescanned for placeholders.
        let hostile: Vec<&str> = vec![
            "'; DROP TABLE attribution_profiles; --",
            "/* x */",
            "a\"b",
            "$?x",
            &long,
        ];
        let mut leaves = Vec::new();
        for (i, h) in hostile.iter().enumerate() {
            let key = format!("k{i}");
            leaves.push(json!({"attribute": {"key": key, "op": "eq", "value": h}}));
            leaves.push(json!({"attribute": {"key": key, "op": "contains", "value": h}}));
            leaves.push(json!({"attribute": {"key": key, "op": "in", "value": [h, 1]}}));
        }
        leaves.push(json!({"tag": "x--y"}));
        leaves.push(json!({"activity": {"type": "e.sent", "min_count": 3, "within_days": 7, "campaign_id": Uuid::nil()}}));
        leaves.push(json!({"enrollment": {"campaign_id": Uuid::nil(), "stage": "s1", "ad_id": Uuid::nil()}}));
        leaves.push(json!({"not": {"contact_status": "allowed"}}));
        let rule: Rule = serde_json::from_value(json!({"any": leaves})).unwrap();
        let compiled = compile(&rule, 5);
        for h in &hostile {
            assert!(!compiled.sql.contains(h), "{h} leaked into SQL");
            assert!(compiled.binds.iter().any(|b| b.contains(h)), "{h} is bound");
        }
        assert!(!compiled.sql.contains("x--y") && !compiled.sql.contains("e.sent"));
        // Placeholders are numbered from `first`, one per bind, in order.
        let numbers: Vec<usize> = compiled
            .sql
            .match_indices('$')
            .filter_map(|(i, _)| {
                let digits: String = compiled.sql[i + 1..]
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                digits.parse().ok()
            })
            .filter(|n| *n >= 5)
            .collect();
        assert_eq!(numbers, (5..5 + compiled.binds.len()).collect::<Vec<_>>());
        assert!(!compiled.sql.contains("$?"));
    }
}
