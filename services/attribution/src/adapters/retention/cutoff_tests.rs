use super::*;
use crate::{adapters::postgres, test_support::Database};

#[tokio::test]
async fn attribution_retention_exact_cutoffs_and_protected_delivery_evidence() {
    let db = Database::new().await;
    postgres::migrate(&db.pool).await.unwrap();
    let company = Uuid::new_v4();
    let mut tx = db.pool.begin().await.unwrap();
    // All clocks and the production cleanup predicate share this transaction's
    // fixed instant. The paired row one microsecond older is the control.
    sqlx::query("INSERT INTO attribution_tenants(company_id,version,state,changed_at) VALUES($1,1,'active',transaction_timestamp())").bind(company).execute(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO attribution_stores(id,company_id,name,timezone) VALUES($1,$1,'Fixture','UTC')",
    )
    .bind(company)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO attribution_domains(id,company_id,store_id,host,challenge) VALUES($1,$1,$1,'shop.example.test',repeat('x',43))").bind(company).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO attribution_installations(id,company_id,store_id,domain_id,name) VALUES($1,$1,$1,$1,'Fixture')").bind(company).execute(&mut *tx).await.unwrap();
    sqlx::query(
        "INSERT INTO attribution_campaigns(id,company_id,store_id,name) VALUES($1,$1,$1,'Fixture')",
    )
    .bind(company)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO attribution_ads(id,company_id,store_id,campaign_id,name) VALUES($1,$1,$1,$1,'Fixture')").bind(company).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO attribution_links(id,company_id,store_id,ad_id,code,destination,placement) VALUES($1,$1,$1,$1,repeat('x',24),'https://shop.example.test/','Fixture')").bind(company).execute(&mut *tx).await.unwrap();
    for n in [0, 1] {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_clicks(id,company_id,store_id,link_id,clicked_at,dimensions,is_bot,is_prefetch,classifier_version) VALUES($1,$2,$2,$2,transaction_timestamp()-interval '38 days'-$3*interval '1 microsecond','{}',false,false,1)").bind(id).bind(company).bind(n).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO attribution_observations(company_id,store_id,installation_id,event_id,kind,link_id,observed_at,received_at,fingerprint,dimensions) VALUES($1,$1,$1,$2,'image_load',$1,transaction_timestamp(),transaction_timestamp()-interval '30 days'-$3*interval '1 microsecond',decode(repeat('00',32),'hex'),'{}')").bind(company).bind(id).bind(n).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO attribution_checkouts(company_id,store_id,checkout_id,fingerprint,order_created_at,reason,policy,received_at) VALUES($1,$1,$2,decode(repeat('00',32),'hex'),'fixture','missing','last-eligible-click-30d-v1',transaction_timestamp()-interval '38 days'-$3*interval '1 microsecond')").bind(company).bind(format!("cutoff-{n}")).bind(n).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO attribution_orders(id,company_id,store_id,external_order_id,received_at) VALUES($1,$2,$2,$3,transaction_timestamp()-interval '400 days'-$4*interval '1 microsecond')").bind(id).bind(company).bind(format!("cutoff-{n}")).bind(n).execute(&mut *tx).await.unwrap();
        // Separate recent parent isolates the event cutoff from financial expiry.
        let parent = Uuid::new_v4();
        sqlx::query("INSERT INTO attribution_orders(id,company_id,store_id,external_order_id) VALUES($1,$2,$2,$3)").bind(parent).bind(company).bind(format!("event-{n}")).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO attribution_merchant_events(id,company_id,store_id,order_id,external_event_id,kind,fingerprint,envelope,occurred_at,received_at,state) VALUES($1,$2,$2,$3,$4,'cancelled',decode(repeat('00',32),'hex'),'{}',transaction_timestamp(),transaction_timestamp()-interval '8 days'-$5*interval '1 microsecond','accepted')").bind(id).bind(company).bind(parent).bind(format!("cutoff-{n}")).bind(n).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO attribution_management_receipts(company_id,principal_kind,principal_id,operation,key,original_time,fingerprint,result,created_at) VALUES($1,'user',$1,'fixture',$2,'fixture',decode(repeat('00',32),'hex'),'{}',transaction_timestamp()-interval '48 hours'-$3*interval '1 microsecond')").bind(company).bind(id).bind(n).execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO attribution_audit(id,company_id,actor_kind,actor_id,action,resource_id,created_at) VALUES($1,$2,'user',$2,'fixture',$1,transaction_timestamp()-interval '90 days'-$3*interval '1 microsecond')").bind(id).bind(company).bind(n).execute(&mut *tx).await.unwrap();
    }
    let mut budget = BATCH_ROWS;
    prune::retained(&mut tx, company, db.config().retention, &mut budget)
        .await
        .unwrap();
    for table in [
        "attribution_clicks",
        "attribution_observations",
        "attribution_checkouts",
        "attribution_merchant_events",
        "attribution_management_receipts",
        "attribution_audit",
    ] {
        let count: i64 = sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            count, 1,
            "{table}: exact boundary retained, older control pruned"
        );
    }
    let orders: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM attribution_orders WHERE external_order_id LIKE 'cutoff-%'",
    )
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(orders, 1);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn attribution_profile_retention_exact_activity_history_and_idle_cutoffs() {
    let db = Database::new().await;
    postgres::migrate(&db.pool).await.unwrap();
    let policy = db.config().retention;
    let (activity_days, idle_days) = (policy.activities as i32, policy.profiles_idle as i32);
    let company = Uuid::new_v4();
    let mut tx = db.pool.begin().await.unwrap();
    // One fixed instant for every clock and predicate; each pair differs by 1 µs.
    let at = |days: &str, n: i32| {
        format!("transaction_timestamp()-make_interval(days=>{days})-{n}*interval '1 microsecond'")
    };
    for sql in [
        "INSERT INTO attribution_tenants(company_id,version,state,changed_at) VALUES($1,1,'active',transaction_timestamp())",
        "INSERT INTO attribution_stores(id,company_id,name,timezone) VALUES($1,$1,'Fixture','UTC')",
        "INSERT INTO attribution_campaigns(id,company_id,store_id,name,stages) VALUES($1,$1,$1,'Fixture',ARRAY['a','b'])",
        "INSERT INTO attribution_activity_types(id,company_id,store_id,name,channel,direction) VALUES($1,$1,$1,'note.added','other','inbound')",
    ] {
        sqlx::query(sql)
            .bind(company)
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let mut profiles = Vec::new();
    for n in [0, 1] {
        let id = Uuid::new_v4();
        sqlx::query(&format!("INSERT INTO attribution_profiles(id,company_id,store_id,kind,display_name,active_at) VALUES($1,$2,$2,'person','P',{})", at("$3", n)))
            .bind(id).bind(company).bind(idle_days).execute(&mut *tx).await.unwrap();
        sqlx::query(&format!("INSERT INTO attribution_activities(id,company_id,store_id,profile_id,type_id,type_name,type_revision,channel,direction,occurred_at,actor_kind,actor_id,activity_key,fingerprint,suppressed_at_write) VALUES($1,$2,$2,$1,$2,'note.added',1,'other','inbound',{},'merchant',$2,'k'||$4,decode(repeat('00',32),'hex'),false)", at("$3", n)))
            .bind(id).bind(company).bind(activity_days).bind(n).execute(&mut *tx).await.unwrap();
        profiles.push(id);
    }
    // One enrollment: created and moved to `a` just past the cutoff, to `b` exactly at it.
    let enrollment = Uuid::new_v4();
    sqlx::query("INSERT INTO attribution_enrollments(id,company_id,store_id,campaign_id,profile_id,stage,actor_kind,actor_id) VALUES($1,$2,$2,$2,$3,'b','merchant',$2)")
        .bind(enrollment).bind(company).bind(profiles[0]).execute(&mut *tx).await.unwrap();
    for (from, to, n) in [
        (None, None, 1),
        (None, Some("a"), 1),
        (Some("a"), Some("b"), 0),
    ] {
        sqlx::query(&format!("INSERT INTO attribution_enrollment_stage_changes(company_id,store_id,enrollment_id,campaign_id,profile_id,from_stage,to_stage,changed_at,cause,actor_kind,actor_id) VALUES($1,$1,$2,$1,$3,$4,$5,{},'manual','user',$1)", at("$6", n)))
            .bind(company).bind(enrollment).bind(profiles[0]).bind(from).bind(to).bind(activity_days)
            .execute(&mut *tx).await.unwrap();
    }
    for stage in ["a", "b"] {
        sqlx::query("INSERT INTO attribution_enrollment_stages_entered(company_id,store_id,campaign_id,enrollment_id,stage,entered_at) VALUES($1,$1,$1,$2,$3,transaction_timestamp())")
            .bind(company).bind(enrollment).bind(stage).execute(&mut *tx).await.unwrap();
    }
    let mut budget = BATCH_ROWS;
    crate::adapters::crm::erasure::mark_idle(
        &mut tx,
        CompanyId(company),
        policy.profiles_idle,
        &mut budget,
    )
    .await
    .unwrap();
    prune::retained(&mut tx, company, policy, &mut budget)
        .await
        .unwrap();
    let erasing: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM attribution_profiles WHERE erasing_at IS NOT NULL")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(
        erasing,
        vec![profiles[1]],
        "idle strictly past the boundary"
    );
    let audit: (String, String, Uuid) =
        sqlx::query_as("SELECT action,actor_kind,actor_id FROM attribution_audit")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(
        audit,
        ("profile.erase.idle".into(), "service".into(), profiles[1])
    );
    let activities: Vec<Uuid> = sqlx::query_scalar("SELECT profile_id FROM attribution_activities")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        activities,
        vec![profiles[0]],
        "activity strictly past the boundary"
    );
    let history: Vec<Option<String>> =
        sqlx::query_scalar("SELECT to_stage FROM attribution_enrollment_stage_changes")
            .fetch_all(&mut *tx)
            .await
            .unwrap();
    assert_eq!(history, vec![Some("b".to_owned())]);
    let entered: Vec<String> = sqlx::query_scalar(
        "SELECT stage FROM attribution_enrollment_stages_entered ORDER BY stage",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        entered,
        vec!["b".to_owned()],
        "entered rows follow history (FTC-N002)"
    );
    let stage: Option<String> = sqlx::query_scalar("SELECT stage FROM attribution_enrollments")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(stage.as_deref(), Some("b"), "the current stage stays");
    // marked 1 + activity 1 + history 2 + entered 1.
    assert_eq!(BATCH_ROWS - budget, 5);
    tx.rollback().await.unwrap();
}

#[tokio::test]
async fn attribution_profile_lifecycle_purge_lists_every_company_table() {
    let db = Database::new().await;
    postgres::migrate(&db.pool).await.unwrap();
    // Every table carrying a company's rows is purged, or is the tenant row itself.
    let tables: Vec<String> = sqlx::query_scalar("SELECT table_name::text FROM information_schema.columns WHERE table_schema=current_schema() AND column_name='company_id' ORDER BY 1")
        .fetch_all(&db.pool)
        .await
        .unwrap();
    let purged: Vec<&str> = prune::FINANCIAL.into_iter().chain(prune::OTHER).collect();
    let missing: Vec<&String> = tables
        .iter()
        .filter(|t| t.as_str() != "attribution_tenants" && !purged.contains(&t.as_str()))
        .collect();
    assert!(missing.is_empty(), "not purged: {missing:?}");
    assert!(tables.len() > 20, "{tables:?}");
}
