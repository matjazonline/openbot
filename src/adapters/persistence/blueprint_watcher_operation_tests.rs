//! `blueprint_watcher_operation_` (finding 03 #10, D11 r2): Blueprint refuses a trigger
//! specification the worker could not run, at its path, and an apply that starts a watcher checks
//! the watcher's operation after the plan's last step, so operations the same document creates
//! count. Resuming a watcher from the authoring page checks it the same way.

use super::blueprint_apply::{blueprints, planned_apply, team};
use super::blueprint_carried::{indented, schedulable};
use super::*;
use crate::adapters::persistence::blueprint_test_support::http_operations_yaml;
use crate::application::blueprint::Encoding;
use crate::application::ports::blueprint::ApplyRefusal;
use crate::application::workflow::triggers_admin::{
    ExternalTriggersAdminStore, TriggerAuthoringScope,
};
use crate::domain::workflow::ChangeWatcherId;
use crate::use_cases::agent::SpamScanning;

const WATCHER: &str = "deal-watch";

/// A unit whose document creates `crm` with `list_deals` (reads) and `create_deal` (writes), and
/// a desk binding whose watcher polls `operation`.
fn document(proc_id: Uuid, operation: &str, enabled: bool) -> String {
    format!(
        "format_version: 1\nunit:\n  slug: team\n{ops}  procedures:\n    - id: {proc_id}\n      \
         title: WatchedProc\n      source: |\n{proc}  desks:\n    - slug: team-help\n      \
         name: Team help\n      bindings:\n        - procedure: {{id: {proc_id}}}\n          \
         watchers:\n            - slug: {WATCHER}\n              source_kind: http_operation\n              \
         connection_slug: crm\n              operation_name: {operation}\n              \
         timezone: UTC\n              check_interval_seconds: 600\n              \
         diff_mode: whole_snapshot_hash\n              enabled: {enabled}\n",
        ops = http_operations_yaml("crm", &[("list_deals", "GET"), ("create_deal", "POST")]),
        proc = indented(&schedulable(proc_id, "Handled."), 8),
    )
}

async fn watcher(f: &Departments) -> Option<(Uuid, String, String)> {
    sqlx::query_as(
        "SELECT id, status, operation_name FROM workflow_change_watchers \
         WHERE company_id = $1 AND slug = $2",
    )
    .bind(f.company)
    .bind(WATCHER)
    .fetch_optional(f.pool())
    .await
    .unwrap()
}

async fn rows(f: &Departments, table: &str) -> i64 {
    sqlx::query_scalar(&format!(
        "SELECT COUNT(*) FROM {table} WHERE company_id = $1"
    ))
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap()
}

/// The apply was refused because the watcher cannot start.
fn assert_cannot_start(
    outcome: AppResult<Result<crate::application::ports::blueprint::Application, ApplyRefusal>>,
) {
    match outcome {
        Ok(Err(ApplyRefusal::Operation {
            error: AppError::BadRequest(message),
            ..
        })) => assert!(
            message.contains(&format!("Change-watcher `{WATCHER}` cannot start")),
            "{message}"
        ),
        other => panic!("expected the watcher's start to be refused, got {other:?}"),
    }
}

async fn preview_text(f: &Departments, team_id: DepartmentId, source: &str) -> String {
    let preview = blueprints(f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            team_id,
            source.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new());
    serde_json::to_string(&preview.operations).unwrap()
}

/// The position (D11 r2): the operation exists only because an earlier step of the same plan
/// creates it, and the watcher still starts.
#[tokio::test]
async fn blueprint_watcher_operation_from_the_same_document_starts_the_watcher() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    let source = document(proc_id, "list_deals", true);
    assert_eq!(rows(&f, "workflow_http_operations").await, 0);
    assert!(
        preview_text(&f, team_id, &source)
            .await
            .contains("Applying checks that `crm`.`list_deals` is a read-only operation")
    );
    planned_apply(&f, f.owner, team_id, &source, "create")
        .await
        .unwrap()
        .unwrap();
    let (_, status, _) = watcher(&f).await.unwrap();
    assert_eq!(status, "active");
}

/// Created enabled on a write: refused, and none of the plan is kept. Created disabled, the
/// same document applies; enabling it afterwards is refused and leaves it paused.
#[tokio::test]
async fn blueprint_watcher_operation_that_writes_is_refused_on_create_and_enable() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();

    assert_cannot_start(
        planned_apply(
            &f,
            f.owner,
            team_id,
            &document(proc_id, "create_deal", true),
            "create-enabled",
        )
        .await,
    );
    assert!(watcher(&f).await.is_none());
    assert_eq!(rows(&f, "workflow_http_connections").await, 0);
    assert_eq!(rows(&f, "workflow_http_operations").await, 0);

    planned_apply(
        &f,
        f.owner,
        team_id,
        &document(proc_id, "create_deal", false),
        "create-disabled",
    )
    .await
    .unwrap()
    .unwrap();
    let (_, status, _) = watcher(&f).await.unwrap();
    assert_eq!(status, "paused");

    assert_cannot_start(
        planned_apply(
            &f,
            f.owner,
            team_id,
            &document(proc_id, "create_deal", true),
            "enable",
        )
        .await,
    );
    let (_, status, _) = watcher(&f).await.unwrap();
    assert_eq!(status, "paused");
}

/// Redefining an active watcher onto a write is refused, and the watcher keeps its source.
#[tokio::test]
async fn blueprint_watcher_operation_redefined_while_active_is_checked() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    planned_apply(
        &f,
        f.owner,
        team_id,
        &document(proc_id, "list_deals", true),
        "create",
    )
    .await
    .unwrap()
    .unwrap();

    let redefined = document(proc_id, "create_deal", true);
    assert!(
        preview_text(&f, team_id, &redefined)
            .await
            .contains("Applying checks that `crm`.`create_deal` is a read-only operation")
    );
    assert_cannot_start(planned_apply(&f, f.owner, team_id, &redefined, "redefine").await);
    let (_, status, operation) = watcher(&f).await.unwrap();
    assert_eq!(
        (status.as_str(), operation.as_str()),
        ("active", "list_deals")
    );
}

/// Resuming from the authoring page checks the operation as creating does: one that came to need
/// approval while the watcher was paused keeps it paused.
#[tokio::test]
async fn blueprint_watcher_operation_resume_refuses_an_operation_that_needs_approval() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    planned_apply(
        &f,
        f.owner,
        team_id,
        &document(proc_id, "list_deals", true),
        "create",
    )
    .await
    .unwrap()
    .unwrap();
    let (id, _, _) = watcher(&f).await.unwrap();
    let desk: Uuid = sqlx::query_scalar(
        "SELECT channel_id FROM workflow_change_watchers WHERE company_id = $1 AND id = $2",
    )
    .bind(f.company)
    .bind(id)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let scope = TriggerAuthoringScope {
        company_id: CompanyId::new(f.company),
        allow_company_wide: false,
        authorized_desk_ids: vec![desk],
    };
    let store = &f.persistence;
    store
        .pause_watcher(&scope, ChangeWatcherId::new(id))
        .await
        .unwrap();
    let approval = |required: bool| {
        sqlx::query(
            "UPDATE workflow_http_operations SET approval_required = $2 \
             WHERE company_id = $1 AND name = 'list_deals'",
        )
        .bind(f.company)
        .bind(required)
        .execute(f.pool())
    };
    approval(true).await.unwrap();

    let refused = store.resume_watcher(&scope, ChangeWatcherId::new(id)).await;
    assert!(
        matches!(refused, Err(AppError::BadRequest(_))),
        "{refused:?}"
    );
    assert_eq!(watcher(&f).await.unwrap().1, "paused");

    approval(false).await.unwrap();
    let resumed = store
        .resume_watcher(&scope, ChangeWatcherId::new(id))
        .await
        .unwrap();
    assert_eq!(resumed.id.as_uuid(), id);
    assert_eq!(watcher(&f).await.unwrap().1, "active");
}

/// The shared validator refuses at preview, naming the field's path in the document.
#[tokio::test]
async fn blueprint_watcher_operation_specs_are_refused_at_their_path() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    let refused_at = async |source: String, path: &str| {
        let result = blueprints(&f, SpamScanning::Available)
            .preview(
                f.owner,
                f.company,
                team_id,
                source.as_bytes(),
                Encoding::Yaml,
            )
            .await;
        match result {
            Err(AppError::BadRequest(message)) => {
                assert!(message.contains(path), "{path} not in {message}")
            }
            other => panic!("expected a refusal at {path}, got {other:?}"),
        }
    };
    // A diff the worker would refuse as configuration: removals tracked across cursor pages.
    refused_at(
        document(proc_id, "list_deals", true).replace(
            "diff_mode: whole_snapshot_hash\n",
            "diff_mode: item_collection\n              diff_config: \
             {track_removals: true, cursor_path: $.next}\n",
        ),
        "desks[0].bindings[0].watchers[0].diff_config",
    )
    .await;
    let webhook = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: HookedProc\n      source: |\n{proc}  desks:\n    - slug: team-help\n      \
         name: Team help\n      bindings:\n        - procedure: {{id: {proc_id}}}\n          \
         webhooks:\n            - slug: stripe-invoices\n              verifier: stripe_v1\n              \
         filter_rules:\n                - {{path: $.type, op: no_such_op, value: x}}\n",
        proc = indented(&schedulable(proc_id, "Handled."), 8),
    );
    refused_at(webhook, "desks[0].bindings[0].webhooks[0].filter_rules").await;
}
