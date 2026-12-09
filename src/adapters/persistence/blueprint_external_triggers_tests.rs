//! `blueprint_external_triggers_` (plan/.archive/07-external-event-triggers 01B):
//! verifies secret-free export/import/round-trip of webhook triggers and change-watchers,
//! imported webhooks starting `paused` with `NULL` secrets, updates preserving secrets/status,
//! and cross-binding company-wide slug collision refusal at parse and plan time.

use super::blueprint_apply::{blueprints, planned_apply, ready_model, team};
use super::blueprint_carried::{indented, schedulable};
use super::blueprint_export::address_of;
use super::*;
use crate::adapters::persistence::blueprint_test_support::http_operations_yaml;
use crate::application::blueprint::Encoding;
use crate::application::blueprint::operation::RefusalCode;
use crate::use_cases::agent::SpamScanning;

const PRIMARY_ENVELOPE: &str =
    "enc:v2:1:AAAAAAAAAAAAAAAA:BBBBBBBBBBBBBBBBBBBBBBBB:CCCCCCCCCCCCCCCC:DDDDDDDDDDDDDDDDDDDDDDDD";
const SECONDARY_ENVELOPE: &str =
    "enc:v2:1:EEEEEEEEEEEEEEEE:FFFFFFFFFFFFFFFFFFFFFFFF:GGGGGGGGGGGGGGGG:HHHHHHHHHHHHHHHHHHHHHHHH";
const ORIGINAL_ENDPOINT_KEY: &str = "origEndpointKey0123456789abcdefghijkLMNOPQ";

async fn exported(f: &Departments, unit: DepartmentId) -> String {
    let bytes = super::blueprint_export::export(f, f.owner, unit, Encoding::Yaml)
        .await
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

#[tokio::test]
async fn blueprint_external_triggers_export_import_round_trip_omits_secrets_and_starts_webhooks_paused()
 {
    let Some(first) = Departments::new().await else {
        return;
    };
    let (_, team_a) = team(&first).await;
    let proc_id = Uuid::new_v4();
    // The watcher starts enabled, so its operation is part of the document (finding 03 #10).
    let source = format!(
        "format_version: 1\nunit:\n  slug: team\n{ops}  procedures:\n    - id: {proc_id}\n      \
         title: ExternalTriggerProc\n      source: |\n{proc}  desks:\n    - slug: team-help\n      \
         name: Team help\n      bindings:\n        - procedure: {{id: {proc_id}}}\n          \
         webhooks:\n            - slug: stripe-invoices\n              verifier: stripe_v1\n              \
         filter_rules:\n                - {{path: $.type, op: eq, value: invoice.payment_failed}}\n              \
         input_mapping:\n                invoice_id: $.data.object.id\n              \
         max_runs_per_minute: 45\n          watchers:\n            - slug: hubspot-new-deals\n              \
         source_kind: http_operation\n              connection_slug: hubspot\n              \
         operation_name: list_deals\n              timezone: UTC\n              \
         check_interval_seconds: 600\n              diff_mode: item_collection\n              \
         diff_config:\n                items_path: $.results\n                item_id_path: $.id\n              \
         seed_without_firing: true\n              max_runs_per_poll: 5\n",
        ops = http_operations_yaml("hubspot", &[("list_deals", "GET")]),
        proc = indented(&schedulable(proc_id, "Handled."), 8),
    );
    planned_apply(&first, first.owner, team_a, &source, "create-triggers")
        .await
        .unwrap()
        .unwrap();

    // Immediately re-previewing the same Blueprint must be a 0-op no-op.
    let repreview = blueprints(&first, SpamScanning::Available)
        .preview(
            first.owner,
            first.company,
            team_a,
            source.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(repreview.refusals, Vec::new());
    assert_eq!(repreview.operations.len(), 0, "{:?}", repreview.operations);

    // Newly imported webhook starts paused with NULL secrets and a 43-char random endpoint_key.
    let (wh_id, status, primary, secondary, ep_key): (
        Uuid,
        String,
        Option<String>,
        Option<String>,
        String,
    ) = sqlx::query_as(
        "SELECT id, status, encrypted_primary_secret, encrypted_secondary_secret, endpoint_key \
             FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = 'stripe-invoices'",
    )
    .bind(first.company)
    .fetch_one(first.pool())
    .await
    .unwrap();
    assert_eq!(status, "paused");
    assert_eq!(primary, None);
    assert_eq!(secondary, None);
    assert_eq!(ep_key.len(), 43);

    // Provision encrypted primary + secondary secrets, activate the webhook, and pin an endpoint key.
    sqlx::query(
        "UPDATE workflow_webhook_triggers \
         SET endpoint_key = $3, encrypted_primary_secret = $4, encrypted_secondary_secret = $5, \
             secondary_expires_at = now() + interval '24 hours', status = 'active' \
         WHERE company_id = $1 AND id = $2",
    )
    .bind(first.company)
    .bind(wh_id)
    .bind(ORIGINAL_ENDPOINT_KEY)
    .bind(PRIMARY_ENVELOPE)
    .bind(SECONDARY_ENVELOPE)
    .execute(first.pool())
    .await
    .unwrap();

    // Export company A: portable trigger config is present; secrets & endpoint_key NEVER appear.
    let exported_a = exported(&first, team_a).await;
    for expected in [
        "stripe-invoices",
        "stripe_v1",
        "hubspot-new-deals",
        "list_deals",
        "item_collection",
    ] {
        assert!(
            exported_a.contains(expected),
            "{expected} in:\n{exported_a}"
        );
    }
    for forbidden in [
        "enc:v2:",
        PRIMARY_ENVELOPE,
        SECONDARY_ENVELOPE,
        ORIGINAL_ENDPOINT_KEY,
        "encrypted_primary_secret",
        "endpoint_key",
    ] {
        assert!(
            !exported_a.contains(forbidden),
            "secret/key `{forbidden}` leaked into Blueprint export:\n{exported_a}"
        );
    }

    // Re-previewing the export against company A is a 0-op no-op.
    let export_repreview = blueprints(&first, SpamScanning::Available)
        .preview(
            first.owner,
            first.company,
            team_a,
            exported_a.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert_eq!(export_repreview.refusals, Vec::new());
    assert_eq!(
        export_repreview.operations.len(),
        0,
        "{:?}",
        export_repreview.operations
    );

    // Import into a second company: webhook starts paused with NULL secrets and fresh endpoint_key;
    // re-export matches byte-for-byte.
    let Some(database) = own_database().await else {
        return;
    };
    let second = Departments::on(database.pool.clone()).await;
    let root_b = second.root_id().await;
    ready_model(&second, root_b).await;
    let owner_a = address_of(&first, first.owner_principal).await;
    let owner_b = address_of(&second, second.owner_principal).await;
    let member_a = address_of(&first, first.member_principal).await;
    let member_b = address_of(&second, second.member_principal).await;
    let into_b = exported_a
        .replace(&owner_a, &owner_b)
        .replace(&member_a, &member_b);
    planned_apply(&second, second.owner, root_b, &into_b, "import-b")
        .await
        .unwrap()
        .unwrap();

    let (b_status, b_primary, b_ep_key): (String, Option<String>, String) = sqlx::query_as(
        "SELECT status, encrypted_primary_secret, endpoint_key \
         FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = 'stripe-invoices'",
    )
    .bind(second.company)
    .fetch_one(second.pool())
    .await
    .unwrap();
    assert_eq!(b_status, "paused");
    assert_eq!(b_primary, None);
    assert_ne!(b_ep_key, ORIGINAL_ENDPOINT_KEY);
    assert_eq!(b_ep_key.len(), 43);

    let team_b: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND slug = 'team'")
            .bind(second.company)
            .fetch_one(second.pool())
            .await
            .unwrap();
    let exported_b = exported(&second, DepartmentId::new(team_b)).await;
    assert_eq!(
        exported_b
            .replace(&owner_b, &owner_a)
            .replace(&member_b, &member_a),
        exported_a
    );
}

#[tokio::test]
async fn blueprint_external_triggers_update_preserves_secrets_and_refuses_cross_binding_slug_collision()
 {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_a = Uuid::new_v4();
    let proc_b = Uuid::new_v4();
    let initial = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_a}\n      \
         title: ProcA\n      source: |\n{src_a}    - id: {proc_b}\n      title: ProcB\n      \
         source: |\n{src_b}  desks:\n    - slug: desk-a\n      name: Desk A\n      bindings:\n        \
         - procedure: {{id: {proc_a}}}\n          webhooks:\n            - slug: shared-hook\n              \
         verifier: github_sha256\n              max_runs_per_minute: 20\n    - slug: desk-b\n      \
         name: Desk B\n      bindings:\n        - procedure: {{id: {proc_b}}}\n",
        src_a = indented(&schedulable(proc_a, "A."), 8),
        src_b = indented(&schedulable(proc_b, "B."), 8),
    );
    planned_apply(&f, f.owner, team_id, &initial, "init")
        .await
        .unwrap()
        .unwrap();

    // Activate `shared-hook` with secrets and a pinned endpoint key.
    sqlx::query(
        "UPDATE workflow_webhook_triggers \
         SET endpoint_key = $2, encrypted_primary_secret = $3, status = 'active' \
         WHERE company_id = $1 AND slug = 'shared-hook'",
    )
    .bind(f.company)
    .bind(ORIGINAL_ENDPOINT_KEY)
    .bind(PRIMARY_ENVELOPE)
    .execute(f.pool())
    .await
    .unwrap();

    // Update portable fields on `shared-hook` via Blueprint -> preserves endpoint_key, secret, active status.
    let updated = initial.replace("max_runs_per_minute: 20", "max_runs_per_minute: 50");
    planned_apply(&f, f.owner, team_id, &updated, "update-rate")
        .await
        .unwrap()
        .unwrap();
    let (status, primary, ep_key, rate): (String, Option<String>, String, i32) = sqlx::query_as(
        "SELECT status, encrypted_primary_secret, endpoint_key, max_runs_per_minute \
         FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = 'shared-hook'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!(status, "active");
    assert_eq!(primary.as_deref(), Some(PRIMARY_ENVELOPE));
    assert_eq!(ep_key, ORIGINAL_ENDPOINT_KEY);
    assert_eq!(rate, 50);

    // Cross-binding slug collision against live `shared-hook` on `desk-a` when declared on `desk-b`
    // is refused at plan time with RefusalCode::Conflict.
    let colliding = format!(
        "format_version: 1\nunit:\n  slug: team\n  desks:\n    - slug: desk-b\n      name: Desk B\n      \
         bindings:\n        - procedure: {{id: {proc_b}}}\n          webhooks:\n            \
         - slug: shared-hook\n              verifier: stripe_v1\n",
    );
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            team_id,
            colliding.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    assert!(
        preview
            .refusals
            .iter()
            .any(|refusal| refusal.code == RefusalCode::Conflict
                && refusal.path.contains("shared-hook")),
        "expected Conflict refusal, got {:?}",
        preview.refusals
    );
}

#[tokio::test]
async fn blueprint_external_triggers_apply_enforces_per_desk_management_authorization() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team_id) = team(&f).await;
    let proc_id = Uuid::new_v4();
    let initial = format!(
        "format_version: 1\nunit:\n  slug: team\n  procedures:\n    - id: {proc_id}\n      \
         title: AuthProc\n      source: |\n{src}  desks:\n    - slug: auth-desk\n      \
         name: Auth Desk\n      bindings:\n        - procedure: {{id: {proc_id}}}\n",
        src = indented(&schedulable(proc_id, "Auth."), 8),
    );
    planned_apply(&f, f.owner, team_id, &initial, "setup-desk")
        .await
        .unwrap()
        .unwrap();

    // A plain non-manager member attempting to apply a Blueprint that adds a webhook trigger and
    // a change-watcher on `team`'s desk must be refused with zero rows created.
    let add_triggers = format!(
        "format_version: 1\nunit:\n  slug: team\n  desks:\n    - slug: auth-desk\n      \
         name: Auth Desk\n      bindings:\n        - procedure: {{id: {proc_id}}}\n          \
         webhooks:\n            - slug: unauth-hook\n              verifier: stripe_v1\n          \
         watchers:\n            - slug: unauth-watch\n              source_kind: http_operation\n              \
         connection_slug: hubspot\n              operation_name: list_deals\n              \
         timezone: UTC\n              check_interval_seconds: 600\n              \
         diff_mode: whole_snapshot_hash\n",
    );
    let owner_preview = blueprints(&f, SpamScanning::Available)
        .preview(
            f.owner,
            f.company,
            team_id,
            add_triggers.as_bytes(),
            Encoding::Yaml,
        )
        .await
        .unwrap();
    let plan_digest = owner_preview.plan_digest.expect("owner preview succeeds");
    let member_attempt = super::blueprint_apply::apply_as(
        &f,
        f.member,
        team_id,
        &add_triggers,
        &plan_digest,
        "unauth-trigger-apply",
    )
    .await;
    assert!(
        matches!(
            member_attempt,
            Err(crate::app_error::AppError::NotFound(_) | crate::app_error::AppError::Forbidden(_))
                | Ok(Err(_))
        ),
        "plain member must not create external triggers via Blueprint apply: {member_attempt:?}"
    );
    let wh_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_webhook_triggers WHERE company_id = $1 AND slug = 'unauth-hook'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    let cw_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_change_watchers WHERE company_id = $1 AND slug = 'unauth-watch'",
    )
    .bind(f.company)
    .fetch_one(f.pool())
    .await
    .unwrap();
    assert_eq!((wh_count, cw_count), (0, 0));
}
