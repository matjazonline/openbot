//! Activity analytics and campaign flow (plan 05B). One statement per request,
//! with the reports' two-second deadline (gate G7).
//!
//! Statements are composed from `&'static str` fragments. A fragment that reads a
//! table starts with `SELECT`, so `scripts/boundary.py` scans it; a fragment that
//! starts otherwise reads only this statement's own CTEs. Every measure aggregates
//! the filtered activities on its own and measures meet only by group key, so a
//! profile with many activities cannot multiply another measure (05B.6).
use super::{
    postgres::{d, open, read_filter, require, seal, store_scope},
    segments::{Compiled, compile, deadline, rule_in, timed},
};
use crate::{
    adapters::{
        management::Authorized,
        postgres::Tx,
        setup::postgres::{SetupPostgres, enabled_store},
    },
    application::{
        crm::{
            Result, invalid,
            reports::{Analytics, Flow, Grouping, MAX_EXPORT_ROWS, flow_order},
        },
        identity::{CompanyId, Failure, Permission},
        setup::{KeyScope, StoreId},
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use sqlx::Row;
use std::collections::BTreeMap;
use uuid::Uuid;

const WITH: &str = "WITH RECURSIVE ";
const SEGMENT_OPEN: &str = "seg AS MATERIALIZED (";
const SEGMENT: &str = "SELECT p.id FROM attribution_profiles p WHERE p.company_id=$1 AND p.store_id=$2 AND p.erasing_at IS NULL AND ";
const SEGMENT_CLOSE: &str = "), ";
const IN_SEGMENT_A: &str = " AND a.profile_id IN (SELECT id FROM seg)";
const IN_SEGMENT_E: &str = " AND e.profile_id IN (SELECT id FROM seg)";

// Activity analytics. $1 company, $2 store, $3 start, $4 end, $5 time zone,
// $6 type, $7 channel, $8 direction, $9 campaign, $10 variant, $11 rate numerator,
// $12 rate denominator, $13 funnel types, $14 cursor key, $15 limit; a segment
// rule's own parameters start at $16.
// Gate B1 r3 (G7 measurement): `base` and `keyed` are inlined rather than
// materialized, so the planner reads activities directly (in parallel) instead of
// spilling the whole interval to disk first; with a funnel the interval is read twice.
const BASE_OPEN: &str = "base AS NOT MATERIALIZED (";
// A scanner-suspected click is one without `scanner_suspected=false` (FTC-N003).
// RA1: the variant is the profile's enrollment in the filtered campaign.
const BASE: &str = "SELECT a.profile_id,a.type_name,a.channel,a.direction,a.occurred_at,a.campaign_id,a.suppressed_at_write,(a.type_name='link.clicked' AND a.properties->>'scanner_suspected' IS DISTINCT FROM 'false') AS suspected,e.ad_id AS variant FROM attribution_activities a LEFT JOIN attribution_enrollments e ON e.company_id=$1 AND e.store_id=$2 AND e.campaign_id=$9::uuid AND e.campaign_id=a.campaign_id AND e.profile_id=a.profile_id WHERE a.company_id=$1 AND a.store_id=$2 AND a.occurred_at>=$3 AND a.occurred_at<$4 AND ($6::text IS NULL OR a.type_name=$6) AND ($7::text IS NULL OR a.channel=$7) AND ($8::text IS NULL OR a.direction=$8) AND ($9::uuid IS NULL OR a.campaign_id=$9) AND ($10::uuid IS NULL OR e.ad_id=$10)";
const KEYED_OPEN: &str = "), keyed AS NOT MATERIALIZED (SELECT *,";
const KEY_NONE: &str = "''::text AS k";
const KEY_DAY: &str = "to_char(occurred_at AT TIME ZONE $5,'YYYY-MM-DD') AS k";
const KEY_TYPE: &str = "type_name AS k";
const KEY_CHANNEL: &str = "channel AS k";
const KEY_CAMPAIGN: &str = "COALESCE(campaign_id::text,'') AS k";
const KEY_VARIANT: &str = "COALESCE(variant::text,'') AS k";
const KEYED_CLOSE: &str = " FROM base)";
// RA5: suppressed outbound activities were sent, so they count and are also shown
// apart; suspected clicks were most likely not a person, so they are only shown apart.
// Counts are taken in two levels, per key and profile and then per key, so every
// grouping aggregates in parallel (a distinct count cannot), and the rate is taken
// in the same pass.
const PER: &str = ", per AS (SELECT k,profile_id,count(*) FILTER (WHERE NOT suspected) AS a,count(*) FILTER (WHERE direction='outbound' AND suppressed_at_write) AS so,count(*) FILTER (WHERE suspected) AS sc";
const RATE_PER: &str = ",bool_or(type_name=$11 AND NOT suspected) AS rn,bool_or(type_name=$12 AND NOT suspected) AS rd";
const COUNTS: &str = " FROM keyed GROUP BY k,profile_id), counts AS (SELECT k,sum(a)::bigint AS activities,count(*) FILTER (WHERE a>0) AS profiles,sum(so)::bigint AS suppressed_outbound,sum(sc)::bigint AS suspected_clicks";
const RATE: &str = ",count(*) FILTER (WHERE rn) AS num,count(*) FILTER (WHERE rd) AS den";
const NO_RATE: &str = ",NULL::bigint AS num,NULL::bigint AS den";
const COUNTS_CLOSE: &str = " FROM per GROUP BY k)";
// RA2: step n counts a profile that reached step n-1 and whose first step-n
// activity is at or after its first step-(n-1) activity.
const FUNNEL: &str = ", firsts AS (SELECT k,profile_id,type_name,min(occurred_at) AS t FROM keyed WHERE NOT suspected AND type_name=ANY($13::text[]) GROUP BY k,profile_id,type_name), \
reach(k,profile_id,n,t) AS (SELECT k,profile_id,1,t FROM firsts WHERE type_name=($13::text[])[1] UNION ALL SELECT r.k,r.profile_id,r.n+1,f.t FROM reach r JOIN firsts f ON f.k=r.k AND f.profile_id=r.profile_id AND f.type_name=($13::text[])[r.n+1] AND f.t>=r.t WHERE r.n<cardinality($13::text[])), \
reached AS (SELECT k,n,count(*) AS c FROM reach GROUP BY k,n)";
// The page reads `counts` once, so it stays inlined (and parallel); a funnel's steps
// are read per page row from `reached`, with zero for a step nobody reached.
const PAGE: &str =
    " (SELECT c.k,c.activities,c.profiles,c.suppressed_outbound,c.suspected_clicks,c.num,c.den,";
const STEPS: &str = "(SELECT jsonb_agg(jsonb_build_object('type',s.type_name,'profiles',COALESCE(x.c,0)) ORDER BY s.n) FROM unnest($13::text[]) WITH ORDINALITY s(type_name,n) LEFT JOIN reached x ON x.k=c.k AND x.n=s.n) AS steps";
const NO_STEPS: &str = "NULL::jsonb AS steps";
const PAGE_CLOSE: &str = " FROM counts c WHERE ($14::text IS NULL OR c.k COLLATE \"C\">$14) ORDER BY c.k COLLATE \"C\" LIMIT $15)";

// Campaign flow. $1 company, $2 store, $3 campaign, $4 start, $5 end, $6 variant;
// a segment rule's own parameters start at $7.
const COHORT_OPEN: &str = "cohort AS MATERIALIZED (";
const COHORT: &str = "SELECT e.id,e.stage FROM attribution_enrollments e WHERE e.company_id=$1 AND e.store_id=$2 AND e.campaign_id=$3 AND e.entered_at>=$4 AND e.entered_at<$5 AND ($6::uuid IS NULL OR e.ad_id=$6)";
const HISTORY_OPEN: &str = "), hist AS MATERIALIZED (";
// FTC-N002: the flow reads the same retained history that "ever entered" uses.
const HISTORY: &str = "SELECT h.enrollment_id,h.to_stage,h.changed_at,lead(h.changed_at) OVER w AS ended_at,lag(h.to_stage) OVER w AS prev FROM attribution_enrollment_stage_changes h WHERE h.company_id=$1 AND h.store_id=$2";
const HISTORY_CLOSE: &str = " AND h.campaign_id=$3 AND h.enrollment_id IN (SELECT id FROM cohort) WINDOW w AS (PARTITION BY h.enrollment_id ORDER BY h.seq))";
// A stay starts at a history row with a stage and ends at the next row, or is
// still waiting. RA3: a move counts distinct enrollments.
const FLOW: &str = ", stays AS (SELECT enrollment_id,to_stage AS stage,(extract(epoch FROM COALESCE(ended_at,statement_timestamp())-changed_at)/86400.0)::float8 AS days,ended_at IS NOT NULL AS ended FROM hist WHERE to_stage IS NOT NULL), \
stats AS (SELECT stage,count(DISTINCT enrollment_id) AS entered,percentile_cont(0.5) WITHIN GROUP (ORDER BY days) FILTER (WHERE ended) AS ended_median,percentile_cont(0.5) WITHIN GROUP (ORDER BY days) FILTER (WHERE NOT ended) AS waiting_median FROM stays GROUP BY stage), \
now_at AS (SELECT stage,count(*) AS n FROM cohort WHERE stage IS NOT NULL GROUP BY stage), \
moves AS (SELECT prev AS from_stage,to_stage,count(DISTINCT enrollment_id) AS n FROM hist WHERE prev IS NOT NULL AND to_stage IS NOT NULL AND prev<>to_stage GROUP BY prev,to_stage) \
(SELECT jsonb_build_object('cohort',(SELECT count(*) FROM cohort),\
'no_stage',(SELECT count(*) FROM cohort c WHERE NOT EXISTS(SELECT 1 FROM hist h WHERE h.enrollment_id=c.id AND h.to_stage IS NOT NULL)),\
'stats',COALESCE((SELECT jsonb_agg(jsonb_build_object('stage',stage,'entered',entered,'ended',ended_median,'waiting',waiting_median)) FROM stats),'[]'::jsonb),\
'now',COALESCE((SELECT jsonb_object_agg(stage,n) FROM now_at),'{}'::jsonb),\
'moves',COALESCE((SELECT jsonb_agg(jsonb_build_object('from',from_stage,'to',to_stage,'enrollments',n)) FROM moves),'[]'::jsonb)))";

#[cfg(test)]
const FRAGMENTS: [&str; 39] = [
    WITH,
    SEGMENT_OPEN,
    SEGMENT,
    SEGMENT_CLOSE,
    IN_SEGMENT_A,
    IN_SEGMENT_E,
    BASE_OPEN,
    BASE,
    KEYED_OPEN,
    KEY_NONE,
    KEY_DAY,
    KEY_TYPE,
    KEY_CHANNEL,
    KEY_CAMPAIGN,
    KEY_VARIANT,
    KEYED_CLOSE,
    PER,
    RATE_PER,
    COUNTS,
    RATE,
    NO_RATE,
    COUNTS_CLOSE,
    STAGE_COUNTS,
    MEMBERS_OPEN,
    MEMBERS,
    MEMBERS_CLOSE,
    FUNNEL,
    STEPS,
    NO_STEPS,
    PAGE_CLOSE,
    PAGE,
    COHORT_OPEN,
    COHORT,
    HISTORY_OPEN,
    HISTORY,
    HISTORY_CLOSE,
    FLOW,
    CAMPAIGN,
    CAMPAIGN_REF,
];

const CAMPAIGN: &str = "SELECT store_id,stages,final_stages FROM attribution_campaigns WHERE company_id=$1 AND id=$2 AND ($3::uuid IS NULL OR store_id=$3)";
const CAMPAIGN_REF: &str = "SELECT EXISTS(SELECT 1 FROM attribution_campaigns WHERE company_id=$1 AND store_id=$2 AND id=$3)";
const AD_REF: &str = "SELECT EXISTS(SELECT 1 FROM attribution_ads WHERE company_id=$1 AND store_id=$2 AND campaign_id=$3 AND id=$4)";

/// Segment CTE text, when a segment filter is given.
fn segment_cte(sql: &mut String, compiled: &Option<Compiled>) {
    if let Some(c) = compiled {
        sql.push_str(SEGMENT_OPEN);
        sql.push_str(SEGMENT);
        sql.push_str(&c.sql);
        sql.push_str(SEGMENT_CLOSE);
    }
}

/// The analytics statement for `f`; a segment's own parameters start at $16.
pub(crate) fn analytics_sql(f: &Analytics, compiled: &Option<Compiled>) -> String {
    let mut sql = String::from(WITH);
    segment_cte(&mut sql, compiled);
    sql.push_str(BASE_OPEN);
    sql.push_str(BASE);
    if compiled.is_some() {
        sql.push_str(IN_SEGMENT_A);
    }
    sql.push_str(KEYED_OPEN);
    sql.push_str(match f.group_by {
        None => KEY_NONE,
        Some(Grouping::Day) => KEY_DAY,
        Some(Grouping::Type) => KEY_TYPE,
        Some(Grouping::Channel) => KEY_CHANNEL,
        Some(Grouping::Campaign) => KEY_CAMPAIGN,
        Some(Grouping::Variant) => KEY_VARIANT,
    });
    sql.push_str(KEYED_CLOSE);
    sql.push_str(PER);
    if f.rate.is_some() {
        sql.push_str(RATE_PER);
    }
    sql.push_str(COUNTS);
    sql.push_str(if f.rate.is_some() { RATE } else { NO_RATE });
    sql.push_str(COUNTS_CLOSE);
    if f.funnel.is_some() {
        sql.push_str(FUNNEL);
    }
    sql.push_str(PAGE);
    sql.push_str(if f.funnel.is_some() { STEPS } else { NO_STEPS });
    sql.push_str(PAGE_CLOSE);
    sql
}

/// The flow statement; a segment's own parameters start at $7.
pub(crate) fn flow_sql(compiled: &Option<Compiled>) -> String {
    let mut sql = String::from(WITH);
    segment_cte(&mut sql, compiled);
    sql.push_str(COHORT_OPEN);
    sql.push_str(COHORT);
    if compiled.is_some() {
        sql.push_str(IN_SEGMENT_E);
    }
    sql.push_str(HISTORY_OPEN);
    sql.push_str(HISTORY);
    sql.push_str(HISTORY_CLOSE);
    sql.push_str(FLOW);
    sql
}

async fn check_campaign(
    tx: &mut Tx,
    company: CompanyId,
    store: StoreId,
    campaign: Uuid,
    ad: Option<Uuid>,
) -> Result<()> {
    let known: bool = sqlx::query_scalar(CAMPAIGN_REF)
        .bind(company.0)
        .bind(store.0)
        .bind(campaign)
        .fetch_one(&mut **tx)
        .await
        .map_err(d)?;
    if !known {
        return Err(invalid("campaign_invalid"));
    }
    if let Some(ad) = ad {
        let known: bool = sqlx::query_scalar(AD_REF)
            .bind(company.0)
            .bind(store.0)
            .bind(campaign)
            .bind(ad)
            .fetch_one(&mut **tx)
            .await
            .map_err(d)?;
        if !known {
            return Err(invalid("ad_invalid"));
        }
    }
    Ok(())
}

#[derive(Serialize, Deserialize, PartialEq)]
struct AnalyticsCursor {
    company: CompanyId,
    filters: String,
    after: String,
}

/// One group of the activity analytics answer.
#[derive(Clone, Debug, Serialize)]
pub struct Group {
    pub group: Option<String>,
    pub activities: i64,
    pub profiles: i64,
    pub suppressed_outbound: i64,
    pub suspected_clicks: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<Rate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub funnel: Option<Vec<Step>>,
}
#[derive(Clone, Debug, Serialize)]
pub struct Rate {
    pub numerator_profiles: i64,
    pub denominator_profiles: i64,
    /// Null when no profile had the denominator type: never a meaningful-looking zero.
    pub period_rate: Option<f64>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    #[serde(rename = "type")]
    pub type_name: String,
    pub profiles: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    #[serde(flatten)]
    pub query: Analytics,
    pub store_id: StoreId,
    pub groups: Vec<Group>,
    pub next_cursor: Option<String>,
}

pub async fn activity_analytics(
    store: &SetupPostgres,
    p: &Authorized,
    mut f: Analytics,
    export: bool,
) -> Result<Report> {
    require(p, Permission::Read, Some(KeyScope::AnalyticsRead))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let scope = store_scope(&mut tx, p, f.store_id).await?;
    f.store_id = Some(scope);
    if let Some(campaign) = f.campaign_id {
        check_campaign(&mut tx, company, scope, campaign, f.ad_id).await?;
    }
    let compiled = match f.segment_id {
        Some(id) => Some(compile(&rule_in(&mut tx, company, scope, id).await?, 16)),
        None => None,
    };
    let filters = {
        let bytes = serde_json::to_vec(&(scope.0, &f)).map_err(|_| Failure::Unavailable)?;
        Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    };
    let after = open(
        store,
        "activity-analytics-cursor",
        f.cursor.as_deref(),
        |c: &AnalyticsCursor| c.company == company && c.filters == filters,
    )?
    .map(|c| c.after);
    let limit = if export {
        MAX_EXPORT_ROWS
    } else {
        usize::from(f.limit)
    };
    let sql = analytics_sql(&f, &compiled);
    let (numerator, denominator) = f.rate.clone().map(|r| (r.numerator, r.denominator)).unzip();
    let mut query = sqlx::query(&sql)
        .bind(company.0)
        .bind(scope.0)
        .bind(f.interval.start)
        .bind(f.interval.end)
        .bind(&f.interval.timezone)
        .bind(&f.type_name)
        .bind(&f.channel)
        .bind(f.direction.map(|d| d.as_str()))
        .bind(f.campaign_id)
        .bind(f.ad_id)
        .bind(numerator)
        .bind(denominator)
        .bind(f.funnel.clone().unwrap_or_default())
        .bind(after)
        .bind((limit + 1) as i64);
    if let Some(c) = &compiled {
        for value in &c.binds {
            query = query.bind(value);
        }
    }
    let rows = query.fetch_all(&mut *tx).await.map_err(timed)?;
    tx.commit().await.map_err(d)?;
    let mut groups = Vec::with_capacity(rows.len());
    let mut keys = Vec::with_capacity(rows.len());
    for row in rows {
        let k: String = row.try_get("k").map_err(d)?;
        let rate = match f.rate {
            None => None,
            Some(_) => {
                let num: i64 = row
                    .try_get::<Option<i64>, _>("num")
                    .map_err(d)?
                    .unwrap_or(0);
                let den: i64 = row
                    .try_get::<Option<i64>, _>("den")
                    .map_err(d)?
                    .unwrap_or(0);
                Some(Rate {
                    numerator_profiles: num,
                    denominator_profiles: den,
                    period_rate: (den > 0).then(|| num as f64 / den as f64),
                })
            }
        };
        let funnel = match row.try_get::<Option<Value>, _>("steps").map_err(d)? {
            Some(steps) => Some(serde_json::from_value(steps).map_err(|_| Failure::Unavailable)?),
            None => None,
        };
        groups.push(Group {
            group: (!k.is_empty()).then(|| k.clone()),
            activities: row.try_get("activities").map_err(d)?,
            profiles: row.try_get("profiles").map_err(d)?,
            suppressed_outbound: row.try_get("suppressed_outbound").map_err(d)?,
            suspected_clicks: row.try_get("suspected_clicks").map_err(d)?,
            rate,
            funnel,
        });
        keys.push(k);
    }
    let next_cursor = if groups.len() > limit {
        if export {
            return Err(invalid("export_too_large"));
        }
        groups.pop();
        keys.pop();
        let after = keys.last().ok_or(Failure::Unavailable)?.clone();
        Some(seal(
            store,
            "activity-analytics-cursor",
            &AnalyticsCursor {
                company,
                filters,
                after,
            },
        )?)
    } else {
        None
    };
    Ok(Report {
        query: f,
        store_id: scope,
        groups,
        next_cursor,
    })
}

fn csv_text(value: &str) -> String {
    crate::adapters::analytics::export::text(value)
}

/// The same rows as CSV (05B.7). Text cells are quoted and formula prefixes
/// neutralized; numbers are plain.
pub fn csv(report: &Report) -> String {
    let steps = report.query.funnel.as_ref().map_or(0, Vec::len);
    let mut header = vec![
        "group_by",
        "group",
        "activities",
        "profiles",
        "suppressed_outbound",
        "suspected_clicks",
        "rate_numerator_type",
        "rate_denominator_type",
        "numerator_profiles",
        "denominator_profiles",
        "period_rate",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    for i in 1..=steps {
        header.push(format!("funnel_{i}_type"));
        header.push(format!("funnel_{i}_profiles"));
    }
    let mut out = header.join(",");
    out.push_str("\r\n");
    let group_by = report.query.group_by.map_or("overview", Grouping::as_str);
    for g in &report.groups {
        let mut cells = vec![
            csv_text(group_by),
            csv_text(g.group.as_deref().unwrap_or("")),
            g.activities.to_string(),
            g.profiles.to_string(),
            g.suppressed_outbound.to_string(),
            g.suspected_clicks.to_string(),
        ];
        match (&report.query.rate, &g.rate) {
            (Some(types), Some(r)) => {
                cells.push(csv_text(&types.numerator));
                cells.push(csv_text(&types.denominator));
                cells.push(r.numerator_profiles.to_string());
                cells.push(r.denominator_profiles.to_string());
                cells.push(r.period_rate.map(|v| v.to_string()).unwrap_or_default());
            }
            _ => cells.extend(std::iter::repeat_n(String::new(), 5)),
        }
        for step in g.funnel.iter().flatten() {
            cells.push(csv_text(&step.type_name));
            cells.push(step.profiles.to_string());
        }
        out.push_str(&cells.join(","));
        out.push_str("\r\n");
    }
    out
}

#[derive(Deserialize)]
struct FlowRow {
    cohort: i64,
    no_stage: i64,
    stats: Vec<StageStats>,
    now: BTreeMap<String, i64>,
    moves: Vec<Move>,
}
#[derive(Deserialize)]
struct StageStats {
    stage: String,
    entered: i64,
    ended: Option<f64>,
    waiting: Option<f64>,
}
#[derive(Deserialize)]
struct Move {
    from: String,
    to: String,
    enrollments: i64,
}

/// The campaign's store, stages and final stages, after the checks every campaign
/// report makes: the caller's store scope, an enabled store for users, and the variant.
async fn campaign_in(
    tx: &mut Tx,
    p: &Authorized,
    campaign: Uuid,
    ad: Option<Uuid>,
) -> Result<(StoreId, Vec<String>, Vec<String>)> {
    let company = p.company();
    let row = sqlx::query(CAMPAIGN)
        .bind(company.0)
        .bind(campaign)
        .bind(read_filter(p, None)?.map(|s| s.0))
        .fetch_optional(&mut **tx)
        .await
        .map_err(d)?
        .ok_or(Failure::NotFound)?;
    let scope = StoreId(row.try_get("store_id").map_err(d)?);
    if let Authorized::User(_) = p {
        enabled_store(tx, company, scope).await?;
    }
    check_campaign(tx, company, scope, campaign, ad).await?;
    Ok((
        scope,
        row.try_get("stages").map_err(d)?,
        row.try_get("final_stages").map_err(d)?,
    ))
}

pub async fn flow(store: &SetupPostgres, p: &Authorized, campaign: Uuid, f: Flow) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::AnalyticsRead))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let (scope, stages, finals) = campaign_in(&mut tx, p, campaign, f.ad_id).await?;
    let compiled = match f.segment_id {
        Some(id) => Some(compile(&rule_in(&mut tx, company, scope, id).await?, 7)),
        None => None,
    };
    let sql = flow_sql(&compiled);
    let mut query = sqlx::query_scalar(&sql)
        .bind(company.0)
        .bind(scope.0)
        .bind(campaign)
        .bind(f.interval.start)
        .bind(f.interval.end)
        .bind(f.ad_id);
    if let Some(c) = &compiled {
        for value in &c.binds {
            query = query.bind(value);
        }
    }
    let value: Value = query.fetch_one(&mut *tx).await.map_err(timed)?;
    tx.commit().await.map_err(d)?;
    let r: FlowRow = serde_json::from_value(value).map_err(|_| Failure::Unavailable)?;
    let stats: BTreeMap<&str, &StageStats> =
        r.stats.iter().map(|s| (s.stage.as_str(), s)).collect();
    let seen: Vec<String> = r
        .stats
        .iter()
        .map(|s| s.stage.clone())
        .chain(r.now.keys().cloned())
        .chain(r.moves.iter().flat_map(|m| [m.from.clone(), m.to.clone()]))
        .collect();
    let (order, truncated) = flow_order(&stages, &finals, &seen);
    let position: BTreeMap<&str, usize> = order
        .iter()
        .enumerate()
        .map(|(i, o)| (o.0.as_str(), i))
        .collect();
    let entered = |stage: &str| stats.get(stage).map_or(0, |s| s.entered);
    let stage_values: Vec<Value> = order
        .iter()
        .map(|(stage, listed, is_final)| {
            let s = stats.get(stage.as_str());
            json!({
                "stage": stage,
                "listed": listed,
                "final": is_final,
                "entered": entered(stage),
                "now": r.now.get(stage).copied().unwrap_or(0),
                "median_days_ended": s.and_then(|s| s.ended),
                "median_days_waiting": s.and_then(|s| s.waiting),
            })
        })
        .collect();
    let mut moves: Vec<&Move> = r
        .moves
        .iter()
        .filter(|m| position.contains_key(m.from.as_str()) && position.contains_key(m.to.as_str()))
        .collect();
    moves.sort_by_key(|m| (position[m.from.as_str()], position[m.to.as_str()]));
    let move_values: Vec<Value> = moves
        .iter()
        .map(|m| {
            let base = entered(&m.from);
            json!({
                "from": m.from,
                "to": m.to,
                "enrollments": m.enrollments,
                "share": (base > 0).then(|| m.enrollments as f64 / base as f64),
            })
        })
        .collect();
    let mut out = Map::new();
    out.insert("campaign_id".into(), json!(campaign));
    out.insert("store_id".into(), json!(scope));
    out.insert("start".into(), json!(f.interval.start));
    out.insert("end".into(), json!(f.interval.end));
    out.insert("timezone".into(), json!(f.interval.timezone));
    out.insert("ad_id".into(), json!(f.ad_id));
    out.insert("segment_id".into(), json!(f.segment_id));
    out.insert("cohort".into(), json!(r.cohort));
    out.insert("no_stage".into(), json!(r.no_stage));
    out.insert("stages".into(), Value::Array(stage_values));
    out.insert("moves".into(), Value::Array(move_values));
    out.insert("unlisted_truncated".into(), json!(truncated));
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribution_activity_analytics_fragments_that_read_tables_are_guard_visible() {
        for fragment in FRAGMENTS.iter().chain([&AD_REF]) {
            if fragment.contains("attribution_") {
                assert!(fragment.starts_with("SELECT "), "{fragment}");
                assert!(fragment.contains("company_id=$1"), "{fragment}");
            } else {
                assert!(
                    !fragment.trim_start().starts_with("SELECT"),
                    "{fragment} would be scanned without owning its CTEs"
                );
            }
        }
    }
}

// Page-only reads for the campaign pages (gate B2 H1, F2, F3).
// Stage counts: $1 company, $2 store, $3 campaign.
const STAGE_COUNTS: &str = "SELECT e.stage,count(*) AS n FROM attribution_enrollments e WHERE e.company_id=$1 AND e.store_id=$2 AND e.campaign_id=$3 GROUP BY e.stage";
// Flow members: the flow's cohort ($1 company, $2 store, $3 campaign, $4 start, $5 end,
// $6 variant) in one stage now ($7 true) or ever ($7 false, the entered-stages table,
// FTC-N002), after the cursor ($9 entered_at, $10 id), $11 rows; a segment rule's
// own parameters start at $12.
const MEMBERS_OPEN: &str = "members AS (";
const MEMBERS: &str = "SELECT e.id,e.profile_id,e.ad_id,e.stage,e.entered_at FROM attribution_enrollments e WHERE e.company_id=$1 AND e.store_id=$2 AND e.campaign_id=$3 AND e.entered_at>=$4 AND e.entered_at<$5 AND ($6::uuid IS NULL OR e.ad_id=$6) AND ($9::timestamptz IS NULL OR (e.entered_at,e.id)<($9,$10::uuid)) AND CASE WHEN $7 THEN e.stage IS NOT DISTINCT FROM $8 ELSE EXISTS(SELECT 1 FROM attribution_enrollment_stages_entered x WHERE x.company_id=$1 AND x.store_id=$2 AND x.campaign_id=$3 AND x.enrollment_id=e.id AND x.stage=$8) END";
const MEMBERS_CLOSE: &str = ") SELECT id,profile_id,ad_id,stage,entered_at FROM members ORDER BY entered_at DESC,id DESC LIMIT $11";
const MEMBERS_PAGE: i64 = 50;

/// Current enrollments of a campaign per stage, in the flow's stage order, plus
/// enrollments with no stage.
pub async fn stage_counts(store: &SetupPostgres, p: &Authorized, campaign: Uuid) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::AnalyticsRead))?;
    let company = p.company();
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let (scope, stages, finals) = campaign_in(&mut tx, p, campaign, None).await?;
    let rows = sqlx::query(STAGE_COUNTS)
        .bind(company.0)
        .bind(scope.0)
        .bind(campaign)
        .fetch_all(&mut *tx)
        .await
        .map_err(timed)?;
    tx.commit().await.map_err(d)?;
    let mut counts = BTreeMap::new();
    let mut no_stage = 0i64;
    for row in rows {
        let n: i64 = row.try_get("n").map_err(d)?;
        match row.try_get::<Option<String>, _>("stage").map_err(d)? {
            Some(stage) => {
                counts.insert(stage, n);
            }
            None => no_stage = n,
        }
    }
    let seen: Vec<String> = counts.keys().cloned().collect();
    let (order, truncated) = flow_order(&stages, &finals, &seen);
    let items: Vec<Value> = order
        .iter()
        .map(|(stage, listed, is_final)| {
            json!({"stage": stage, "listed": listed, "final": is_final,
                "enrollments": counts.get(stage).copied().unwrap_or(0)})
        })
        .collect();
    Ok(
        json!({"campaign_id": campaign, "store_id": scope, "stages": items,
        "no_stage": no_stage, "unlisted_truncated": truncated}),
    )
}

#[derive(Serialize, Deserialize, PartialEq)]
struct MembersCursor {
    company: CompanyId,
    campaign: Uuid,
    filter: String,
    entered_at: chrono::DateTime<chrono::Utc>,
    id: Uuid,
}

/// The enrollments behind one stage box of the flow: the same cohort, in the stage now
/// or ever (gate B2 F2). Every stage box has both lists, `stopped` included.
pub async fn flow_members(
    store: &SetupPostgres,
    p: &Authorized,
    campaign: Uuid,
    f: Flow,
    stage: &str,
    now: bool,
    cursor: Option<&str>,
) -> Result<Value> {
    require(p, Permission::Read, Some(KeyScope::AnalyticsRead))?;
    let token = stage.len() <= 64
        && stage.starts_with(|c: char| c.is_ascii_lowercase())
        && stage
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if !token {
        return Err(invalid("stage_invalid"));
    }
    let company = p.company();
    let bytes = serde_json::to_vec(&json!([
        f.interval.start,
        f.interval.end,
        f.ad_id,
        f.segment_id,
        stage,
        now
    ]))
    .map_err(|_| Failure::Unavailable)?;
    let filter: String = Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let after = open(store, "flow-members-cursor", cursor, |c: &MembersCursor| {
        c.company == company && c.campaign == campaign && c.filter == filter
    })?;
    let mut tx = p.begin(store).await?;
    deadline(&mut tx).await?;
    let (scope, _, _) = campaign_in(&mut tx, p, campaign, f.ad_id).await?;
    let compiled = match f.segment_id {
        Some(id) => Some(compile(&rule_in(&mut tx, company, scope, id).await?, 12)),
        None => None,
    };
    let mut sql = String::from(WITH);
    segment_cte(&mut sql, &compiled);
    sql.push_str(MEMBERS_OPEN);
    sql.push_str(MEMBERS);
    if compiled.is_some() {
        sql.push_str(IN_SEGMENT_E);
    }
    sql.push_str(MEMBERS_CLOSE);
    let mut query = sqlx::query(&sql)
        .bind(company.0)
        .bind(scope.0)
        .bind(campaign)
        .bind(f.interval.start)
        .bind(f.interval.end)
        .bind(f.ad_id)
        .bind(now)
        .bind(stage)
        .bind(after.as_ref().map(|c| c.entered_at))
        .bind(after.as_ref().map(|c| c.id))
        .bind(MEMBERS_PAGE + 1);
    if let Some(c) = &compiled {
        for value in &c.binds {
            query = query.bind(value);
        }
    }
    let rows = query.fetch_all(&mut *tx).await.map_err(timed)?;
    tx.commit().await.map_err(d)?;
    let mut items = Vec::with_capacity(rows.len());
    let mut last = None;
    for row in rows.iter().take(MEMBERS_PAGE as usize) {
        let id: Uuid = row.try_get("id").map_err(d)?;
        let entered_at: chrono::DateTime<chrono::Utc> = row.try_get("entered_at").map_err(d)?;
        items.push(json!({
            "id": id,
            "profile_id": row.try_get::<Uuid, _>("profile_id").map_err(d)?,
            "ad_id": row.try_get::<Option<Uuid>, _>("ad_id").map_err(d)?,
            "stage": row.try_get::<Option<String>, _>("stage").map_err(d)?,
            "entered_at": entered_at,
        }));
        last = Some((entered_at, id));
    }
    let next = match (rows.len() as i64 > MEMBERS_PAGE, last) {
        (true, Some((entered_at, id))) => Some(seal(
            store,
            "flow-members-cursor",
            &MembersCursor {
                company,
                campaign,
                filter,
                entered_at,
                id,
            },
        )?),
        _ => None,
    };
    Ok(json!({"items": items, "next_cursor": next}))
}
