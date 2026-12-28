use super::storage_tests as support;
use crate::application::{
    indexer::{Indexer, IndexerSettings},
    operations::Surface,
};
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

pub(super) async fn trust_source_producer(
    pool: &sqlx::PgPool,
    principal: &crate::application::service::Principal,
    namespace: &str,
    meeting: Uuid,
) {
    let crate::application::service::Principal::Client(client) = principal else {
        panic!("expected a scoped client");
    };
    let inserted = sqlx::query(
        "INSERT INTO meeting_source_producers(tenant_id,namespace_id,credential_id,source_ref)
         SELECT tenant_id,id,$3,$4 FROM namespaces WHERE (tenant_id,external_id)=($1,$2)",
    )
    .bind(client.tenant_id)
    .bind(namespace)
    .bind(client.credential_id)
    .bind(format!("openbots.meeting:{meeting}"))
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(inserted.rows_affected(), 1);
}

#[tokio::test]
async fn meeting_source_erasure_retains_attribution_after_parent_changes() {
    let f = support::fixture().await;
    let issued = f
        .run(
            &f.operator,
            "admin.admin_credentials.issue",
            json!({"scope":"provisioner","label":"Meeting cleanup fixture","expires_at":null}),
        )
        .await
        .unwrap();
    let token = issued["token"].as_str().unwrap();
    let provisioner = f
        .app
        .authenticate(Some(token), Surface::Admin, chrono::Utc::now())
        .await
        .unwrap();
    let tenant = Uuid::new_v4();
    let meeting = Uuid::new_v4();
    f.run(
        &provisioner,
        "admin.tenants.create",
        json!({"external_id":tenant}),
    )
    .await
    .unwrap();
    f.run(
        &provisioner,
        "admin.namespaces.create",
        json!({"tenant":tenant,"namespace":"meetings"}),
    )
    .await
    .unwrap();
    let (_, client) = f.client(&tenant.to_string(), &[("meetings", 9, 9)]).await;
    let raw = format!("openbots.meeting:{meeting}");
    let record = |key| {
        json!({"idempotency_key":key,"expires_at":support::later(),
        "namespace":"meetings","session_id":null,
        "sources":[{"external_ref":raw,"revision":"1","access_level":2,
        "occurred_at":"2026-11-08T10:00:00Z","content":"exclusive meeting probe","expires_at":null}]})
    };
    assert!(
        f.run(&client, "sources.record", record("untrusted"))
            .await
            .is_err()
    );
    trust_source_producer(f.db.pool(), &client, "meetings", meeting).await;
    let (_, other_client) = f.client(&tenant.to_string(), &[("meetings", 9, 9)]).await;
    assert!(
        f.run(
            &other_client,
            "sources.record",
            record("foreign-credential")
        )
        .await
        .is_err()
    );
    let recorded = f
        .run(&client, "sources.record", record("source-owner"))
        .await
        .unwrap();
    let source = &recorded["sources"][0]["source_id"];
    let mut conversion = support::context(json!(9), support::exact(2));
    conversion["sources"] = json!([{"kind":"source","source_id":source,"revision":"1"}]);
    let root = f
        .run(
            &client,
            "observations.save",
            support::save("root", "meetings", conversion, 1),
        )
        .await
        .unwrap();
    let root = support::saved_id(&root);
    let mut parent = root;
    let mut descendants = Vec::new();
    for key in ["copied-child", "copied-grandchild"] {
        let mut conversion = support::context(json!(9), support::exact(2));
        conversion["sources"] =
            json!([{"kind":"observation","observation_id":parent,"revision":1}]);
        let result = f
            .run(
                &client,
                "observations.save",
                support::save(key, "meetings", conversion, 1),
            )
            .await
            .unwrap();
        parent = support::saved_id(&result);
        descendants.push(parent);
    }
    let sibling = f
        .run(
            &client,
            "observations.save",
            support::save(
                "ordinary",
                "meetings",
                support::context(json!(9), support::exact(2)),
                1,
            ),
        )
        .await
        .unwrap();
    let sibling = support::saved_id(&sibling);
    let changed = support::correct(
        "root-update",
        "meetings",
        root,
        1,
        9,
        support::context(json!(9), support::exact(2)),
    );
    f.run(&client, "observations.correct", changed)
        .await
        .unwrap();
    f.run(
        &client,
        "observations.delete",
        support::delete("root-removed", "meetings", root, 9),
    )
    .await
    .unwrap();
    let index = Indexer::new(
        f.app.store().clone(),
        f.app.embeddings().clone(),
        IndexerSettings::default(),
    );
    while index.run_once().await.unwrap().claimed > 0 {}
    let count_parts = |ids: Vec<Uuid>| {
        let pool = f.db.pool();
        async move {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM observation_parts WHERE observation_id=ANY($1)",
            )
            .bind(ids)
            .fetch_one(pool)
            .await
            .unwrap()
        }
    };
    assert!(count_parts(descendants.clone()).await >= 2);
    assert!(count_parts(vec![sibling]).await >= 1);
    let router = support::pg_router(&f);
    let route = "/admin/v1/sources/meeting/erase";
    let (status, ack) = support::http(
        &router,
        route,
        token,
        json!({"tenant":tenant,"meeting":meeting}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{ack}");
    assert_eq!(
        ack,
        json!({"tenant":tenant,"meeting":meeting,"complete":true})
    );
    let (replay_status, replay) = support::http(
        &router,
        route,
        token,
        json!({"tenant":tenant,"meeting":meeting}),
    )
    .await;
    assert_eq!((replay_status, replay), (status, ack));
    assert_eq!(count_parts(descendants.clone()).await, 0);
    assert!(count_parts(vec![sibling]).await >= 1);
    let present: i64 = sqlx::query_scalar("SELECT count(*) FROM observations WHERE id=ANY($1)")
        .bind(descendants)
        .fetch_one(f.db.pool())
        .await
        .unwrap();
    assert_eq!(present, 0);
    assert!(
        f.run(&client, "sources.record", record("late-source"))
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "Runs the real memory HTTP fixture for the host meeting erasure test"]
async fn serve_meeting_erasure_http_fixture() {
    use axum::{Json, routing::post};
    use std::{io::Write, os::unix::fs::OpenOptionsExt, path::PathBuf, time::Duration};

    let f = support::fixture().await;
    let issued = f.run(
        &f.operator,
        "admin.admin_credentials.issue",
        json!({"scope":"provisioner","label":"host erasure integration fixture","expires_at":null}),
    ).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let path = PathBuf::from(std::env::var("MEMORY_ERASURE_FIXTURE").unwrap());
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    writeln!(
        output,
        "{}",
        json!({"base_url":format!("http://{}", listener.local_addr().unwrap()),"token":issued["token"]}),
    ).unwrap();
    drop(output);
    let pool = f.db.pool().clone();
    let router = support::pg_router(&f).route(
        "/__meeting_erasure_fixture",
        post(move |Json(body): Json<serde_json::Value>| {
            let pool = pool.clone();
            async move {
                let tenant: Uuid = sqlx::query_scalar("SELECT id FROM tenants WHERE external_id=$1")
                    .bind(body["tenant"].as_str().unwrap())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                let meeting: Uuid = serde_json::from_value(body["meeting"].clone()).unwrap();
                let namespace = Uuid::new_v4();
                sqlx::query("INSERT INTO namespaces(tenant_id,id,external_id) VALUES($1,$2,'meeting-fixture')")
                    .bind(tenant).bind(namespace).execute(&pool).await.unwrap();
                let observations = sqlx::query(
                    "WITH inserted AS (
                        INSERT INTO observations(tenant_id,namespace_id,id,kind,title,body,access_level,
                            producing_ceiling,watermark_kind,watermark_level,source_max_level,origin,occurred_at)
                        SELECT $1,$2,gen_random_uuid(),'note','Synthetic paging fixture','Synthetic body',0,0,'exact',0,0,
                            'explicit',clock_timestamp() FROM generate_series(1,2201) RETURNING id
                     ) INSERT INTO meeting_observation_sources(tenant_id,observation_id,source_ref)
                       SELECT $1,id,$3 FROM inserted ORDER BY id LIMIT 2200",
                )
                .bind(tenant).bind(namespace).bind(format!("openbots.meeting:{meeting}"))
                .execute(&pool).await.unwrap().rows_affected();
                Json(json!({"observations":observations}))
            }
        }),
    );
    let stopped = path.with_extension("done");
    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            while !stopped.exists() {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .unwrap();
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM observations WHERE title='Synthetic paging fixture'",
    )
    .fetch_one(f.db.pool())
    .await
    .unwrap();
    assert_eq!(remaining, 1);
    let audits: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_events WHERE action='meeting.source_erased' AND outcome='ok'",
    )
    .fetch_one(f.db.pool())
    .await
    .unwrap();
    assert_eq!(audits, 1);
}
