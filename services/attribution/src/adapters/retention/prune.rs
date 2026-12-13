use super::*;

// Child tables precede parents: no ON DELETE cascade ever has work to do.
pub(super) const FINANCIAL: [&str; 5] = [
    "attribution_merchant_events",
    "attribution_refund_lines",
    "attribution_refunds",
    "attribution_order_lines",
    "attribution_orders",
];
pub(super) const OTHER: [&str; 23] = [
    "attribution_enrollment_stages_entered",
    "attribution_enrollment_stage_changes",
    "attribution_enrollments",
    "attribution_activities",
    "attribution_checkouts",
    "attribution_observations",
    "attribution_clicks",
    "attribution_links",
    "attribution_ads",
    "attribution_campaigns",
    "attribution_profile_tags",
    "attribution_profile_identifiers",
    "attribution_profiles",
    "attribution_activity_types",
    "attribution_suppressions",
    "attribution_unsubscribe_tokens",
    "attribution_segments",
    "attribution_credentials",
    "attribution_installations",
    "attribution_domains",
    "attribution_management_receipts",
    "attribution_audit",
    "attribution_stores",
];

pub(super) async fn purge(tx: &mut Tx, company: Uuid, remaining: &mut i64) -> Result<bool> {
    for table in FINANCIAL.into_iter().chain(OTHER) {
        // Self-referencing rows go leaf first; the next level appears in a later chunk.
        let predicate = match table {
            "attribution_credentials" => {
                "NOT EXISTS(SELECT 1 FROM attribution_credentials c WHERE c.company_id=t.company_id AND c.rotated_to=t.id)"
            }
            "attribution_profiles" => {
                "NOT EXISTS(SELECT 1 FROM attribution_profiles c WHERE c.company_id=t.company_id AND c.store_id=t.store_id AND c.organization_id=t.id)"
            }
            _ => "true",
        };
        delete(tx, company, table, predicate, remaining).await?;
        // A full chunk must stop before any parent is touched. Rotation chains may
        // expose the next leaf only after this statement: resume the same table.
        if *remaining == 0 {
            return Ok(false);
        }
        let left: bool = sqlx::query_scalar(&format!(
            "SELECT EXISTS(SELECT 1 FROM {table} WHERE company_id=$1)"
        ))
        .bind(company)
        .fetch_one(&mut **tx)
        .await
        .map_err(db)?;
        if left {
            return Ok(false);
        }
    }
    sqlx::query("UPDATE attribution_tenants SET purged_at=clock_timestamp(),display_name=NULL,status_valid_until=NULL,observation_number=0,reconcile_execution=NULL,reconcile_lease_until=NULL,reconcile_failures=0,last_reconcile_failure=NULL WHERE company_id=$1")
        .bind(company).execute(&mut **tx).await.map_err(db)?;
    Ok(true)
}

/// Stage history follows the activity lifetime (FTC-N001). Entered rows of the
/// affected enrollments go when no retained history row still enters their stage
/// (FTC-N002); enrollments and current stages stay. Two statements: a data-modifying
/// CTE's deletions are invisible to its own outer statement.
async fn history(tx: &mut Tx, company: Uuid, days: u32, remaining: &mut i64) -> Result<()> {
    if *remaining == 0 {
        return Ok(());
    }
    let gone: Vec<(Uuid, Uuid, i64)> = sqlx::query_as("WITH gone AS (DELETE FROM attribution_enrollment_stage_changes WHERE ctid IN (SELECT t.ctid FROM attribution_enrollment_stage_changes t WHERE t.company_id=$1 AND t.changed_at<transaction_timestamp()-make_interval(days=>$2) LIMIT $3) RETURNING store_id,enrollment_id) SELECT store_id,enrollment_id,count(*) FROM gone GROUP BY store_id,enrollment_id")
        .bind(company).bind(days as i32).bind(*remaining)
        .fetch_all(&mut **tx).await.map_err(db)?;
    if gone.is_empty() {
        return Ok(());
    }
    let deleted: i64 = gone.iter().map(|g| g.2).sum();
    let (stores, enrollments): (Vec<Uuid>, Vec<Uuid>) = gone.iter().map(|g| (g.0, g.1)).unzip();
    let entered = sqlx::query("DELETE FROM attribution_enrollment_stages_entered x USING unnest($2::uuid[],$3::uuid[]) AS a(store_id,enrollment_id) WHERE x.company_id=$1 AND x.store_id=a.store_id AND x.enrollment_id=a.enrollment_id AND NOT EXISTS(SELECT 1 FROM attribution_enrollment_stage_changes h WHERE h.company_id=x.company_id AND h.store_id=x.store_id AND h.enrollment_id=x.enrollment_id AND h.to_stage=x.stage)")
        .bind(company).bind(&stores).bind(&enrollments)
        .execute(&mut **tx).await.map_err(db)?
        .rows_affected();
    // At most the stages of at most `remaining` enrollments; the budget saturates.
    *remaining = (*remaining - deleted - entered as i64).max(0);
    Ok(())
}

pub(super) async fn retained(
    tx: &mut Tx,
    company: Uuid,
    policy: RetentionPolicy,
    remaining: &mut i64,
) -> Result<()> {
    // transaction_timestamp fixes all cutoffs for one batch. Eligibility is strict:
    // a fact exactly at its configured boundary is still retained.
    for (table, predicate) in [
        (
            "attribution_observations",
            format!(
                "t.received_at < transaction_timestamp()-interval '{} days'",
                policy.observations
            ),
        ),
        (
            "attribution_checkouts",
            format!(
                "t.received_at < transaction_timestamp()-interval '{} days' AND NOT EXISTS(SELECT 1 FROM attribution_merchant_events e WHERE e.company_id=t.company_id AND e.store_id=t.store_id AND e.envelope->>'checkout_id'=t.checkout_id AND (e.state IN ('pending','unresolved') OR e.execution IS NOT NULL))",
                policy.clicks
            ),
        ),
        (
            "attribution_clicks",
            format!(
                "t.clicked_at < transaction_timestamp()-interval '{} days' AND NOT EXISTS(SELECT 1 FROM attribution_checkouts c WHERE c.company_id=t.company_id AND c.store_id=t.store_id AND c.click_id=t.id)",
                policy.clicks
            ),
        ),
        (
            "attribution_merchant_events",
            format!(
                "t.received_at < transaction_timestamp()-interval '{} days' AND t.state IN ('accepted','conflict') AND t.execution IS NULL",
                policy.events
            ),
        ),
        (
            "attribution_management_receipts",
            "t.created_at < transaction_timestamp()-interval '48 hours'".to_owned(),
        ),
        (
            "attribution_audit",
            format!(
                "t.created_at < transaction_timestamp()-interval '{} days'",
                policy.audit
            ),
        ),
        (
            "attribution_activities",
            format!(
                "t.occurred_at < transaction_timestamp()-interval '{} days'",
                policy.activities
            ),
        ),
    ] {
        delete(tx, company, table, &predicate, remaining).await?;
    }
    history(tx, company, policy.activities, remaining).await?;
    if *remaining == 0 {
        return Ok(());
    }
    // Retire the whole financial fact before any of its parts disappear. Retain
    // terminal deliveries for their own configured lifetime as well.
    let marked=sqlx::query(r#"UPDATE attribution_orders SET retired_at=clock_timestamp() WHERE id IN (
        SELECT o.id FROM attribution_orders o WHERE o.company_id=$1 AND o.retired_at IS NULL
        AND greatest(o.received_at,o.paid_at)<transaction_timestamp()-make_interval(days=>$2)
        AND NOT EXISTS(SELECT 1 FROM attribution_merchant_events e WHERE e.company_id=o.company_id AND e.order_id=o.id
            AND (e.state IN ('pending','unresolved') OR e.execution IS NOT NULL OR e.received_at>=transaction_timestamp()-make_interval(days=>$3)))
        ORDER BY o.id LIMIT $4 FOR UPDATE
    )"#).bind(company).bind(policy.financial as i32).bind(policy.events as i32).bind(*remaining)
        .execute(&mut **tx).await.map_err(db)?.rows_affected();
    *remaining -= marked as i64;
    for table in FINANCIAL {
        let predicate = if table == "attribution_orders" {
            "t.retired_at IS NOT NULL".to_owned()
        } else {
            "EXISTS(SELECT 1 FROM attribution_orders o WHERE o.company_id=t.company_id AND o.id=t.order_id AND o.retired_at IS NOT NULL)".to_owned()
        };
        delete(tx, company, table, &predicate, remaining).await?;
        if *remaining == 0 {
            return Ok(());
        }
    }
    Ok(())
}
