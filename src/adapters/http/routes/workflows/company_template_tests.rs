//! The company workflow template routes (plan company-workflow-templates, batch 2): each route by
//! role, key replays, stale revisions, and the definition summary's `company_template` field.
use super::*;
use crate::application::ports::department::DepartmentWrite;
use crate::entities::transport::PrincipalId;

/// The routes' fixture: a published workflow of `company`, and a lead of a unit under its root.
struct Templates {
    f: Fixture,
    version: Uuid,
    lead: Uuid,
}

impl Templates {
    async fn new() -> Option<Self> {
        let f = Fixture::new().await?;
        let (_, version) = f
            .published(f.owner, f.company, example("data.map", Uuid::new_v4()))
            .await;
        let lead = teammate(&f.persistence, f.company, "member").await;
        let principal: Uuid = sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
        )
        .bind(f.company)
        .bind(lead)
        .fetch_one(f.persistence.pool())
        .await
        .unwrap();
        crate::adapters::persistence::test_support::department_use_cases(&f.persistence)
            .create_department(
                f.owner,
                f.company,
                DepartmentWrite {
                    name: "Research".into(),
                    slug: "research".into(),
                    ..Default::default()
                },
                Some(PrincipalId::new(principal)),
            )
            .await
            .unwrap();
        Some(Self { f, version, lead })
    }

    async fn list(&self, user: Uuid) -> (StatusCode, Value) {
        answer(company_templates::list(self.f.state(), by(user), Path(self.f.company)).await).await
    }

    async fn read(&self, user: Uuid, template: Uuid) -> (StatusCode, Value) {
        answer(
            company_templates::read(self.f.state(), by(user), Path((self.f.company, template)))
                .await,
        )
        .await
    }

    async fn create(&self, user: Uuid, version: Uuid, key: &str) -> (StatusCode, Value) {
        answer(
            company_templates::create(
                self.f.state(),
                by(user),
                Path(self.f.company),
                body(json!({"version_id": version, "title": "Shared report",
                    "command_key": key})),
            )
            .await,
        )
        .await
    }

    async fn update(&self, user: Uuid, template: Uuid, expected: u64) -> (StatusCode, Value) {
        answer(
            company_templates::update(
                self.f.state(),
                by(user),
                Path((self.f.company, template)),
                body(json!({"expected_revision": expected, "title": "Renamed",
                    "description": "Edited", "version_id": null})),
            )
            .await,
        )
        .await
    }

    async fn delete(&self, user: Uuid, template: Uuid, expected: u64) -> (StatusCode, Value) {
        answer(
            company_templates::delete(
                self.f.state(),
                by(user),
                Path((self.f.company, template)),
                Query(company_templates::DeleteQuery {
                    expected_revision: expected,
                }),
            )
            .await,
        )
        .await
    }

    async fn copy(
        &self,
        user: Uuid,
        template: Uuid,
        revision: u64,
        key: &str,
    ) -> (StatusCode, Value) {
        answer(
            company_templates::copy(
                self.f.state(),
                by(user),
                Path((self.f.company, template)),
                body(json!({"revision": revision, "command_key": key})),
            )
            .await,
        )
        .await
    }

    /// A template saved by the owner: its id.
    async fn saved(&self, key: &str) -> Uuid {
        let (status, created) = self.create(self.f.owner, self.version, key).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        uuid(&created["template_id"])
    }

    async fn stored(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM workflow_templates WHERE company_id = $1")
            .bind(self.f.company)
            .fetch_one(self.f.persistence.pool())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn company_template_routes_by_role() {
    let Some(t) = Templates::new().await else {
        return;
    };
    let f = &t.f;
    // Owners and admins do everything.
    for (n, user) in [f.owner, f.admin].into_iter().enumerate() {
        let (status, created) = t.create(user, t.version, &format!("role-{n}")).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let template = uuid(&created["template_id"]);
        assert_eq!(created["revision"], 1);
        assert_eq!(created["title"], "Shared report");
        assert_eq!(created["source_version_id"], json!(t.version));
        assert!(
            created["source"]
                .as_str()
                .unwrap()
                .contains("format_version")
        );
        let (status, listed) = t.list(user).await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        assert!(
            listed
                .as_array()
                .unwrap()
                .iter()
                .all(|row| row.get("source").is_none())
        );
        assert_eq!(t.read(user, template).await.0, StatusCode::OK);
        let (status, updated) = t.update(user, template, 1).await;
        assert_eq!(
            (status, updated["revision"].clone()),
            (StatusCode::OK, json!(2))
        );
        assert_eq!(updated["title"], "Renamed");
        let (status, copied) = t.copy(user, template, 2, &format!("role-copy-{n}")).await;
        assert_eq!(status, StatusCode::CREATED, "{copied}");
        assert_eq!(t.delete(user, template, 2).await.0, StatusCode::NO_CONTENT);
        assert_eq!(t.read(user, template).await.0, StatusCode::NOT_FOUND);
    }
    assert_eq!(t.stored().await, 0);

    // A unit lead lists, reads and copies; managing templates is not found.
    let template = t.saved("lead-target").await;
    let (status, listed) = t.list(t.lead).await;
    assert_eq!(
        (status, listed.as_array().unwrap().len()),
        (StatusCode::OK, 1)
    );
    assert_eq!(t.read(t.lead, template).await.0, StatusCode::OK);
    let (status, copied) = t.copy(t.lead, template, 1, "lead-copy").await;
    assert_eq!(status, StatusCode::CREATED, "{copied}");
    assert_eq!(
        t.create(t.lead, t.version, "lead-create").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(t.update(t.lead, template, 1).await.0, StatusCode::NOT_FOUND);
    assert_eq!(t.delete(t.lead, template, 1).await.0, StatusCode::NOT_FOUND);

    // A plain member and an outsider get not found on everything.
    for user in [f.member, f.stranger] {
        assert_eq!(t.list(user).await.0, StatusCode::NOT_FOUND);
        assert_eq!(t.read(user, template).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            t.create(user, t.version, "outside").await.0,
            StatusCode::NOT_FOUND
        );
        assert_eq!(t.update(user, template, 1).await.0, StatusCode::NOT_FOUND);
        assert_eq!(t.delete(user, template, 1).await.0, StatusCode::NOT_FOUND);
        assert_eq!(
            t.copy(user, template, 1, "outside").await.0,
            StatusCode::NOT_FOUND
        );
    }
    let (_, kept) = t.read(f.owner, template).await;
    assert_eq!((kept["revision"].clone(), t.stored().await), (json!(1), 1));
}

#[tokio::test]
async fn company_template_routes_replay_keys_and_refuse_stale_revisions() {
    let Some(t) = Templates::new().await else {
        return;
    };
    let f = &t.f;
    let (status, first) = t.create(f.owner, t.version, "save").await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let template = uuid(&first["template_id"]);
    let (status, replay) = t.create(f.owner, t.version, "save").await;
    assert_eq!(
        (status, replay["template_id"].clone()),
        (StatusCode::OK, first["template_id"].clone())
    );
    let (_, other_version) = f
        .published(f.owner, f.company, example("data.map", Uuid::new_v4()))
        .await;
    assert_eq!(
        t.create(f.owner, other_version, "save").await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        t.create(f.owner, Uuid::new_v4(), "missing").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(t.stored().await, 1);

    // Edits and deletes carry the revision the caller saw.
    assert_eq!(t.update(f.owner, template, 2).await.0, StatusCode::CONFLICT);
    assert_eq!(t.update(f.owner, template, 1).await.0, StatusCode::OK);
    assert_eq!(t.update(f.owner, template, 1).await.0, StatusCode::CONFLICT);
    assert_eq!(t.delete(f.owner, template, 1).await.0, StatusCode::CONFLICT);
    assert_eq!(
        t.update(f.owner, template, 0).await.0,
        StatusCode::BAD_REQUEST
    );

    // A copy names the revision it was shown, and its key replays to the same draft.
    assert_eq!(
        t.copy(f.owner, template, 1, "copy").await.0,
        StatusCode::CONFLICT
    );
    let (status, copied) = t.copy(f.owner, template, 2, "copy").await;
    assert_eq!(status, StatusCode::CREATED, "{copied}");
    assert_eq!(copied["revision"], 1);
    let (status, again) = t.copy(f.owner, template, 2, "copy").await;
    assert_eq!(
        (status, again["workflow_id"].clone()),
        (StatusCode::OK, copied["workflow_id"].clone())
    );
    let other = t.saved("other").await;
    assert_eq!(
        t.copy(f.owner, other, 1, "copy").await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        t.copy(f.owner, Uuid::new_v4(), 1, "unknown").await.0,
        StatusCode::NOT_FOUND
    );
    // The key's draft survives its template: a retry after the delete still returns it.
    assert_eq!(
        t.delete(f.owner, template, 2).await.0,
        StatusCode::NO_CONTENT
    );
    let (status, after) = t.copy(f.owner, template, 2, "copy").await;
    assert_eq!(
        (status, after["workflow_id"].clone()),
        (StatusCode::OK, copied["workflow_id"].clone())
    );
    assert_eq!(
        t.delete(f.owner, template, 2).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn company_template_routes_definition_summary_names_the_template() {
    let Some(t) = Templates::new().await else {
        return;
    };
    let f = &t.f;
    let template = t.saved("summary").await;
    let (_, copied) = t.copy(f.owner, template, 1, "summary-copy").await;
    let copy = uuid(&copied["workflow_id"]);
    let origin = json!({"template_id": template, "revision": 1});
    let (status, detail) =
        answer(definitions::read(f.state(), by(f.owner), Path((f.company, copy))).await).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["company_template"], origin);
    assert_eq!(detail["template_origin"], Value::Null);
    let (status, listed) = answer(
        definitions::list(
            f.state(),
            by(f.owner),
            Path(f.company),
            Query(ListQuery::default()),
        )
        .await,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let rows = listed["items"].as_array().unwrap();
    let row = |id: Uuid| {
        rows.iter()
            .find(|row| row["workflow_id"] == json!(id))
            .unwrap_or_else(|| panic!("{id} in {listed}"))
    };
    assert_eq!(row(copy)["company_template"], origin);
    // The workflow the template was saved from is not a copy of it.
    let (_, saved) = t.read(f.owner, template).await;
    let source = uuid(&saved["source_workflow_id"]);
    assert_eq!(row(source)["company_template"], Value::Null);
}

#[test]
fn company_template_bodies_refuse_unknown_fields() {
    assert!(
        serde_json::from_value::<company_templates::CreateBody>(json!({
            "version_id": Uuid::new_v4(), "command_key": "k", "source": "format_version: 1"
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<company_templates::UpdateBody>(json!({
            "expected_revision": 1, "title": "T", "description": "", "revision": 2
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<company_templates::CopyBody>(json!({
            "revision": 1, "command_key": "k", "workflow_id": Uuid::new_v4()
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<company_templates::DeleteQuery>(json!({
            "expected_revision": 1, "force": true
        }))
        .is_err()
    );
}
