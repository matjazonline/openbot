//! Finding 02 #8 and #11: a new connection and its imported operations commit together, and the
//! company's connection cap holds when creators compete for the last slot.
use super::*;
use crate::adapters::persistence::workflow::http::MAX_HTTP_CONNECTIONS_PER_COMPANY;
use crate::application::integrations::spec_import::parse_spec;
use crate::application::workflow::http::{
    HttpConnectionOperations, HttpConnectionWrite, HttpConnections, HttpOrigin,
};
use crate::entities::value_objects::HttpConnectionSlug;
use serde_json::json;

/// A spec whose only operation has a dotted version in its path and no `operationId`.
const DOTTED_SPEC: &str = r#"{
  "openapi": "3.0.3",
  "info": {"title": "Dotted", "version": "1"},
  "servers": [{"url": "https://api.example.com"}],
  "paths": {"/v1.0/users": {"get": {"responses": {"200": {"description": "ok",
    "content": {"application/json": {"schema": {"type": "array", "items": {"type": "object"}}}}}}}}}
}"#;

fn write(slug: &str) -> HttpConnectionWrite {
    HttpConnectionWrite {
        slug: HttpConnectionSlug::parse(slug).unwrap(),
        origin: HttpOrigin::parse("https://api.example.com").unwrap(),
        bearer: true,
    }
}

/// Finding 02 #8: the preview's slug for `GET /v1.0/users` commits. An import refused while it
/// is being stored leaves no connection behind, so retrying with the same slug works.
#[tokio::test]
async fn refused_import_leaves_no_connection_and_dotted_paths_commit() {
    let fixture = Fixture::new().await;
    let p = &fixture.persistence;
    let (company, actor) = (fixture.target.company, fixture.target.actor);
    let preview = parse_spec(
        DOTTED_SPEC.as_bytes(),
        None,
        "https://api.example.com",
        None,
    )
    .unwrap();
    let listed = preview.operations[0].clone();
    assert_eq!(listed.operation_slug, "get_v1.v0_users");

    // Passes every check the preview runs, but its stored snapshot is over 64 KiB, so storing
    // it fails after the connection row was written.
    let mut oversized = listed.clone();
    let filler = "x".repeat(40_000);
    oversized.input_schema = json!({
        "type": "object", "description": filler, "properties": {}, "additionalProperties": false
    });
    oversized.output_schema = json!({"type": "array", "description": filler});
    oversized.validate().expect("passes the preview's checks");
    assert!(
        p.create_http_with_operations(company, actor, write("dotted-api"), &[oversized])
            .await
            .is_err()
    );
    assert!(
        p.list_http(company, actor)
            .await
            .unwrap()
            .iter()
            .all(|connection| connection.slug.as_str() != "dotted-api"),
        "a refused import leaves no connection"
    );

    let created = p
        .create_http_with_operations(company, actor, write("dotted-api"), &[listed])
        .await
        .expect("the same slug is free, and the dotted operation commits");
    let stored = p
        .list_spec_operations(company, actor, created.id)
        .await
        .unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].operation_slug, "get_v1.v0_users");
}

/// Finding 02 #11: with one slot left, two creators queued on the company write lock get exactly
/// one connection between them: the second counts after the first has committed.
#[tokio::test]
async fn the_last_connection_slot_goes_to_one_of_two_competing_creators() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let (company, actor) = (fixture.target.company, fixture.target.actor);
    let unit: Uuid = sqlx::query_scalar("SELECT public.default_unit($1,$2)")
        .bind(actor.user_id())
        .bind(company.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO workflow_http_connections(company_id,id,slug,origin,bearer,unit_id) \
         SELECT $1, gen_random_uuid(), 'filler-' || n, 'https://api.example.com', true, $2 \
           FROM generate_series(1, $3) AS n",
    )
    .bind(company.as_uuid())
    .bind(unit)
    .bind(MAX_HTTP_CONNECTIONS_PER_COMPANY - 1)
    .execute(&pool)
    .await
    .unwrap();

    // Hold the company write lock, so both creators queue behind it.
    let mut gate = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut *gate)
        .await
        .unwrap();
    let creators: Vec<_> = ["slot-a", "slot-b"]
        .into_iter()
        .map(|slug| {
            let persistence = fixture.persistence.clone();
            tokio::spawn(async move {
                persistence
                    .create_http(company, actor, None, write(slug))
                    .await
            })
        })
        .collect();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
              WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        if waiting == 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "both creators must queue on the company write lock"
        );
        tokio::task::yield_now().await;
    }
    gate.commit().await.unwrap();

    let mut results = Vec::new();
    for creator in creators {
        results.push(creator.await.unwrap());
    }
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let refused = results.into_iter().find_map(Result::err).unwrap();
    assert!(
        refused.to_string().contains("at most 256 HTTP connections"),
        "{refused}"
    );
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM workflow_http_connections WHERE company_id=$1")
            .bind(company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, MAX_HTTP_CONNECTIONS_PER_COMPANY);
}

/// Plans and applies a Blueprint whose root unit adds one generated operation on a new
/// connection named `connection`.
async fn apply_new_connection(
    persistence: &PostgresPersistence,
    company: crate::domain::workflow::CompanyId,
    actor: crate::application::workflow::WorkflowActor,
    connection: &str,
) -> crate::app_error::AppResult<()> {
    use crate::adapters::persistence::{
        blueprint_apply::PostgresBlueprintApply, test_support::provisioning_templates,
    };
    use crate::application::blueprint::{
        document::HttpConnectionOperationSpec,
        operation::Origin as PlanOrigin,
        parse::{Encoding, parse as parse_blueprint},
        plan::{self, names as plan_names},
    };
    use crate::application::ports::blueprint::{
        ApplyCommand, ApplyOrigin, BlueprintApply, BlueprintReads,
    };
    let (root, root_slug): (Uuid, String) =
        sqlx::query_as("SELECT id, slug FROM departments WHERE company_id = $1 AND is_root = true")
            .bind(company.as_uuid())
            .fetch_one(persistence.pool())
            .await
            .unwrap();
    let root = crate::domain::entities::department::DepartmentId::new(root);
    let generated = parse_spec(
        DOTTED_SPEC.as_bytes(),
        None,
        "https://api.example.com",
        None,
    )
    .unwrap()
    .operations
    .remove(0);
    let op = HttpConnectionOperationSpec::from_generated(
        HttpConnectionSlug::parse(connection).unwrap(),
        "https://api.example.com".into(),
        &generated,
    )
    .unwrap();
    let document =
        json!({"format_version": 1, "unit": {"slug": root_slug, "http_operations": [op]}});
    let blueprint =
        parse_blueprint(&serde_json::to_vec(&document).unwrap(), Encoding::Json).unwrap();
    let templates = provisioning_templates();
    let deployment = templates.blueprint();
    let inputs = persistence
        .plan_inputs(
            company,
            root,
            &plan_names(&blueprint),
            actor.user_id(),
            &deployment,
        )
        .await
        .unwrap();
    let plan = plan::plan(
        &blueprint,
        &inputs,
        &PlanOrigin::Person,
        &deployment.catalogue,
    )
    .unwrap()
    .expect("the plan has no refusals");
    PostgresBlueprintApply::new(persistence.clone(), templates)
        .apply(ApplyCommand {
            company,
            actor,
            target: root,
            blueprint,
            document_digest: plan.document_digest,
            plan_digest: plan.plan_digest,
            key: format!("cap-{}", Uuid::new_v4()),
            spam: crate::use_cases::agent::SpamScanning::Available,
            origin: ApplyOrigin::Person,
        })
        .await?
        .map(|_| ())
        .map_err(|refusal| crate::app_error::AppError::Conflict(format!("{refusal:?}")))
}

/// FC-P02-F8 (finding 02 #11): a Blueprint apply counts against the company's connection cap.
/// With one slot left, an apply and a `create_http` queued on the company write lock get exactly
/// one connection between them. At the cap, a further apply is refused and adds nothing.
#[tokio::test]
async fn a_blueprint_apply_is_held_to_the_connection_cap() {
    let fixture = Fixture::new().await;
    let pool = fixture.persistence.pool().clone();
    let (company, actor) = (fixture.target.company, fixture.target.actor);
    let unit: Uuid = sqlx::query_scalar("SELECT public.default_unit($1,$2)")
        .bind(actor.user_id())
        .bind(company.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO workflow_http_connections(company_id,id,slug,origin,bearer,unit_id) \
         SELECT $1, gen_random_uuid(), 'filler-' || n, 'https://api.example.com', true, $2 \
           FROM generate_series(1, $3) AS n",
    )
    .bind(company.as_uuid())
    .bind(unit)
    .bind(MAX_HTTP_CONNECTIONS_PER_COMPANY - 1)
    .execute(&pool)
    .await
    .unwrap();
    let count = || async {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM workflow_http_connections WHERE company_id=$1",
        )
        .bind(company.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap()
    };

    let mut gate = pool.begin().await.unwrap();
    sqlx::query("SELECT 1 FROM companies WHERE id = $1 FOR NO KEY UPDATE")
        .bind(company.as_uuid())
        .execute(&mut *gate)
        .await
        .unwrap();
    let applying = {
        let persistence = fixture.persistence.clone();
        tokio::spawn(
            async move { apply_new_connection(&persistence, company, actor, "cap-a").await },
        )
    };
    let creating = {
        let persistence = fixture.persistence.clone();
        tokio::spawn(async move {
            persistence
                .create_http(company, actor, None, write("cap-b"))
                .await
                .map(|_| ())
        })
    };
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_stat_activity \
              WHERE datname = current_database() AND wait_event_type = 'Lock'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        if waiting == 2 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the apply and the creator must both queue on the company write lock"
        );
        tokio::task::yield_now().await;
    }
    gate.commit().await.unwrap();
    let results = [applying.await.unwrap(), creating.await.unwrap()];
    assert_eq!(
        results.iter().filter(|result| result.is_ok()).count(),
        1,
        "{results:?}"
    );
    assert_eq!(count().await, MAX_HTTP_CONNECTIONS_PER_COMPANY);

    let refused = apply_new_connection(&fixture.persistence, company, actor, "cap-c")
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("at most 256 HTTP connections"),
        "{refused}"
    );
    assert_eq!(count().await, MAX_HTTP_CONNECTIONS_PER_COMPANY);
}
