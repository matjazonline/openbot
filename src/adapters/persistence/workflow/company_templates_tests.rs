//! `company_templates_` database cases (plan company-workflow-templates, batch 1): the service over
//! `PostgresPersistence` with the production `LifecycleAuthorizer`, each on its own database.
//! Races and revocations are forced with `competing_writes`: the first writer is held after its
//! company lock on a table barrier, the second is seen waiting on it, then the first commits.
use super::*;
use crate::adapters::persistence::test_support::{
    WriteBarrier, company_person, competing_writes, department_use_cases, provisioning_templates,
};
use crate::application::ports::department::DepartmentRoleRemoval;
use crate::application::workflow::reads::WorkflowReads;
use crate::entities::company_member::CompanyAccessRole;
use crate::entities::department::{DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;

type Templates = CompanyTemplateService<
    LifecycleAuthorizer<PostgresPersistence, PostgresPersistence, PostgresPersistence>,
    PostgresPersistence,
    WorkflowSourceDecoder,
>;

fn template(n: u128) -> CompanyTemplateId {
    CompanyTemplateId::new(Uuid::from_u128(0x7e00 + n))
}
fn draft_id(n: u128) -> WorkflowId {
    WorkflowId::new(Uuid::from_u128(0x5c00 + n))
}
fn rev(n: u64) -> TemplateRevision {
    TemplateRevision::new(n).unwrap()
}
fn is_not_found<T: std::fmt::Debug>(result: &Result<T, TemplateError>) -> bool {
    matches!(
        result,
        Err(TemplateError::Missing | TemplateError::Application(AppError::NotFound(_)))
    )
}
fn conflict<T: std::fmt::Debug>(result: &Result<T, TemplateError>) -> String {
    match result {
        Err(TemplateError::Application(AppError::Conflict(message))) => message.clone(),
        other => panic!("expected a conflict, got {other:?}"),
    }
}

/// A company whose owner published one version of the fixture workflow.
struct Saved {
    f: Fixture,
    version: VersionId,
}
impl Saved {
    async fn new() -> Self {
        let f = Fixture::new().await;
        let service = f.service();
        service.save(f.save(None)).await.unwrap();
        let publish = f.publish();
        service.publish(publish.clone()).await.unwrap();
        Self {
            f,
            version: publish.version,
        }
    }
    fn p(&self) -> &PostgresPersistence {
        &self.f.persistence
    }
    fn pool(&self) -> &sqlx::PgPool {
        self.p().pool()
    }
    fn company(&self) -> CompanyId {
        self.f.target.company
    }
    fn owner(&self) -> WorkflowActor {
        self.f.target.actor
    }
    fn templates(&self) -> Templates {
        let p = self.p().clone();
        CompanyTemplateService::new(
            LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
            p,
            WorkflowSourceDecoder,
        )
    }
    fn create(&self, actor: WorkflowActor, n: u128) -> CreateCompanyTemplate {
        CreateCompanyTemplate {
            company: self.company(),
            actor,
            template: template(n),
            version: self.version,
            title: None,
            description: None,
        }
    }
    fn update(&self, actor: WorkflowActor, expected: u64, title: &str) -> UpdateCompanyTemplate {
        UpdateCompanyTemplate {
            company: self.company(),
            actor,
            template: template(1),
            expected: rev(expected),
            title: title.into(),
            description: "Edited".into(),
            version: None,
        }
    }
    fn copy(&self, actor: WorkflowActor, revision: u64, n: u128) -> CopyCompanyTemplate {
        CopyCompanyTemplate {
            company: self.company(),
            actor,
            template: template(1),
            revision: rev(revision),
            workflow: draft_id(n),
        }
    }
    async fn person(&self, role: CompanyAccessRole) -> (WorkflowActor, PrincipalId) {
        let (user, principal) = company_person(self.p(), self.company().as_uuid(), role).await;
        (WorkflowActor::authenticated(user).unwrap(), principal)
    }
    async fn root(&self) -> DepartmentId {
        DepartmentId::new(
            sqlx::query_scalar("SELECT id FROM departments WHERE company_id = $1 AND is_root")
                .bind(self.company().as_uuid())
                .fetch_one(self.pool())
                .await
                .unwrap(),
        )
    }
    /// The owner clears `admin`'s admin role on the root unit: a real, company-locked writer.
    async fn demote(&self, admin: PrincipalId) {
        let root = self.root().await;
        department_use_cases(self.p())
            .clear_role(
                self.owner().user_id(),
                self.company().as_uuid(),
                root,
                DepartmentRoleRemoval {
                    role: DepartmentRole::Admin,
                    principal: admin,
                    successor: None,
                },
            )
            .await
            .unwrap();
    }
    /// A second published version of the fixture workflow, with a marker in its source.
    async fn second_version(&self) -> VersionId {
        let service = self.f.service();
        let mut edit = self.f.save(Some(DraftRevision::new(1).unwrap()));
        edit.content.source.push_str("\n# second\n");
        service.save(edit).await.unwrap();
        let publish = PublishDraft {
            expected: DraftRevision::new(2).unwrap(),
            key: IdempotencyKey::parse("publication-2").unwrap(),
            version: VersionId::new(Uuid::new_v4()),
            ..self.f.publish()
        };
        service.publish(publish.clone()).await.unwrap();
        publish.version
    }
    async fn count(&self, sql: &str) -> i64 {
        sqlx::query_scalar(sql)
            .bind(self.company().as_uuid())
            .fetch_one(self.pool())
            .await
            .unwrap()
    }
    async fn templates_stored(&self) -> i64 {
        self.count("SELECT count(*) FROM workflow_templates WHERE company_id = $1")
            .await
    }
    async fn stored(&self, n: u128) -> Option<(i64, String)> {
        sqlx::query_as(
            "SELECT revision, title FROM workflow_templates WHERE company_id = $1 AND id = $2",
        )
        .bind(self.company().as_uuid())
        .bind(template(n).as_uuid())
        .fetch_optional(self.pool())
        .await
        .unwrap()
    }
    /// The draft row and `copied` events stored under copy `n`.
    async fn copy_rows(&self, n: u128) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM workflow_definitions WHERE company_id = $1 AND id = $2), \
                    (SELECT count(*) FROM workflow_definition_events \
                      WHERE company_id = $1 AND workflow_id = $2 AND event_kind = 'copied')",
        )
        .bind(self.company().as_uuid())
        .bind(draft_id(n).as_uuid())
        .fetch_one(self.pool())
        .await
        .unwrap()
    }
    fn root_of(source: &str) -> Uuid {
        compiler::parse_workflow(
            &crate::adapters::workflow_source::decode(source).unwrap(),
            VersionId::new(Uuid::nil()),
        )
        .unwrap()
        .definition
        .workflow_id
        .as_uuid()
    }
}

#[tokio::test]
async fn company_templates_schema_rejects_mixed_provenance() {
    let s = Saved::new().await;
    for (origin, id, revision) in [
        (
            Some(serde_json::json!({"format": 1})),
            Some(Uuid::new_v4()),
            Some(1_i64),
        ),
        (None, Some(Uuid::new_v4()), None),
        (None, None, Some(1)),
        (None, Some(Uuid::new_v4()), Some(0)),
    ] {
        let error = sqlx::query(
            "INSERT INTO workflow_definitions (company_id, id, revision, title, description, \
             source, template_origin, company_template_id, company_template_revision) \
             VALUES ($1, $2, 1, 'T', '', 'x', $3, $4, $5)",
        )
        .bind(s.company().as_uuid())
        .bind(Uuid::new_v4())
        .bind(origin)
        .bind(id)
        .bind(revision)
        .execute(s.pool())
        .await
        .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().constraint(),
            Some("workflow_definitions_company_template_check")
        );
    }
}

#[tokio::test]
async fn company_templates_create_update_copy_delete_round_trip() {
    let s = Saved::new().await;
    let t = s.templates();
    let saved = t.create(s.create(s.owner(), 1)).await.unwrap();
    assert!(saved.created);
    assert_eq!(
        saved.template.summary.title, "Workflow",
        "the version's title"
    );
    assert_eq!(saved.template.summary.revision, rev(1));
    assert_eq!(saved.template.summary.source_version, s.version);
    let saved_from = saved.template.summary.saved_from.clone().unwrap();
    assert_eq!(
        (
            saved_from.workflow,
            saved_from.title.as_str(),
            saved_from.draft_revision
        ),
        (s.f.target.workflow, "Workflow", 1),
        "the source version as published"
    );
    assert_eq!(
        Saved::root_of(&saved.template.source),
        template(1).as_uuid()
    );
    let listed = t.list(s.company(), s.owner()).await.unwrap();
    assert_eq!(listed, vec![saved.template.summary.clone()]);
    assert_eq!(
        t.read(s.company(), s.owner(), template(1)).await.unwrap(),
        saved.template
    );
    let edited = t.update(s.update(s.owner(), 1, "Renamed")).await.unwrap();
    assert_eq!(
        (edited.summary.revision, edited.summary.title.as_str()),
        (rev(2), "Renamed")
    );
    assert_eq!(edited.source, saved.template.source);
    let second = s.second_version().await;
    let replaced = t
        .update(UpdateCompanyTemplate {
            version: Some(second),
            ..s.update(s.owner(), 2, "Replaced")
        })
        .await
        .unwrap();
    assert_eq!(replaced.summary.revision, rev(3));
    assert_eq!(replaced.summary.source_version, second);
    assert!(replaced.source.ends_with("# second\n"));
    assert_eq!(Saved::root_of(&replaced.source), template(1).as_uuid());

    let copied = t.copy(s.copy(s.owner(), 3, 1)).await.unwrap();
    assert!(copied.created);
    assert_eq!(Saved::root_of(copied.draft.source()), draft_id(1).as_uuid());
    let origin = CompanyTemplateOrigin::new(template(1), rev(3));
    let row: (Option<serde_json::Value>, Option<Uuid>, Option<i64>, Uuid, String) = sqlx::query_as(
        "SELECT template_origin, company_template_id, company_template_revision, \
                managing_department_id, title FROM workflow_definitions WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(draft_id(1).as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(
        row,
        (
            None,
            Some(template(1).as_uuid()),
            Some(3),
            s.root().await.as_uuid(),
            "Replaced".into()
        )
    );
    assert_eq!(s.copy_rows(1).await, (1, 1));
    let summary = |p: &PostgresPersistence| {
        let p = p.clone();
        let company = s.company();
        async move {
            p.definition(company, draft_id(1))
                .await
                .unwrap()
                .unwrap()
                .summary
        }
    };
    assert_eq!(summary(s.p()).await.company_template, Some(origin));
    assert_eq!(summary(s.p()).await.template_origin, None);

    assert_eq!(
        conflict(&t.delete(s.company(), s.owner(), template(1), rev(2)).await),
        "The template changed; reload it."
    );
    assert!(is_not_found(
        &t.delete(s.company(), s.owner(), template(9), rev(1)).await
    ));
    t.delete(s.company(), s.owner(), template(1), rev(3))
        .await
        .unwrap();
    assert!(matches!(
        t.read(s.company(), s.owner(), template(1)).await,
        Err(TemplateError::Missing)
    ));
    // D10: the copy keeps its provenance after the template is gone.
    assert_eq!(summary(s.p()).await.company_template, Some(origin));
    assert_eq!(s.copy_rows(1).await, (1, 1));
}

#[tokio::test]
async fn company_templates_create_replays_by_key() {
    let s = Saved::new().await;
    let t = s.templates();
    let first = t.create(s.create(s.owner(), 1)).await.unwrap();
    t.update(s.update(s.owner(), 1, "Edited since"))
        .await
        .unwrap();
    let again = t.create(s.create(s.owner(), 1)).await.unwrap();
    assert!(!again.created);
    assert_eq!(again.template.summary.id, first.template.summary.id);
    assert_eq!(
        again.template.summary.title, "Edited since",
        "the stored template"
    );
    let second = s.second_version().await;
    let other = t
        .create(CreateCompanyTemplate {
            version: second,
            ..s.create(s.owner(), 1)
        })
        .await;
    assert!(conflict(&other).contains("another version"));
    assert_eq!(s.templates_stored().await, 1);
}

#[tokio::test]
async fn company_templates_competing_creates_at_63_and_the_65th() {
    let s = Saved::new().await;
    let t = s.templates();
    for n in 1..=63 {
        t.create(s.create(s.owner(), n)).await.unwrap();
    }
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::WorkflowTemplates,
        t.create(s.create(s.owner(), 64)),
        t.create(s.create(s.owner(), 65)),
    )
    .await;
    assert!(raced.first.unwrap().created);
    assert_eq!(
        conflict(&raced.second),
        "This company already has 64 workflow templates. Delete one first."
    );
    assert_eq!(s.templates_stored().await, 64);
    assert!(conflict(&t.create(s.create(s.owner(), 66)).await).contains("64 workflow templates"));
    // A retry of an existing key still answers at the limit (D6 before D7).
    assert!(!t.create(s.create(s.owner(), 1)).await.unwrap().created);
    assert_eq!(s.templates_stored().await, 64);
}

#[tokio::test]
async fn company_templates_competing_updates() {
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::WorkflowTemplates,
        t.update(s.update(s.owner(), 1, "First")),
        t.update(s.update(s.owner(), 1, "Second")),
    )
    .await;
    assert_eq!(raced.first.unwrap().summary.revision, rev(2));
    assert_eq!(conflict(&raced.second), "The template changed; reload it.");
    assert_eq!(s.stored(1).await, Some((2, "First".into())));
}

#[tokio::test]
async fn company_templates_copy_and_delete_in_both_orders() {
    // Copy first: it commits at the old revision, then the delete.
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::DefinitionEvents,
        t.copy(s.copy(s.owner(), 1, 1)),
        t.delete(s.company(), s.owner(), template(1), rev(1)),
    )
    .await;
    let copied = raced.first.unwrap();
    assert!(copied.created);
    raced.second.unwrap();
    assert_eq!(s.copy_rows(1).await, (1, 1));
    assert_eq!(
        copied.draft.origin().and_then(DraftOrigin::company),
        Some(CompanyTemplateOrigin::new(template(1), rev(1)))
    );
    assert_eq!(s.stored(1).await, None);

    // Delete first: the copy finds no template and writes nothing.
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::WorkflowTemplates,
        t.delete(s.company(), s.owner(), template(1), rev(1)),
        t.copy(s.copy(s.owner(), 1, 1)),
    )
    .await;
    raced.first.unwrap();
    assert!(is_not_found(&raced.second), "{:?}", raced.second);
    assert_eq!(s.copy_rows(1).await, (0, 0));
}

#[tokio::test]
async fn company_templates_simultaneous_copy_submits_return_one_draft() {
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::DefinitionEvents,
        t.copy(s.copy(s.owner(), 1, 1)),
        t.copy(s.copy(s.owner(), 1, 1)),
    )
    .await;
    let (first, second) = (raced.first.unwrap(), raced.second.unwrap());
    assert!(first.created);
    assert!(!second.created, "the insert conflict resolved as a replay");
    assert_eq!(first.draft, second.draft);
    assert_eq!(s.copy_rows(1).await, (1, 1));
}

#[tokio::test]
async fn company_templates_copy_replays_after_update_and_delete() {
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let copied = t.copy(s.copy(s.owner(), 1, 1)).await.unwrap();
    t.update(s.update(s.owner(), 1, "Changed")).await.unwrap();
    let after_update = t.copy(s.copy(s.owner(), 1, 1)).await.unwrap();
    assert!(!after_update.created);
    assert_eq!(after_update.draft, copied.draft);
    t.delete(s.company(), s.owner(), template(1), rev(2))
        .await
        .unwrap();
    let after_delete = t.copy(s.copy(s.owner(), 1, 1)).await.unwrap();
    assert!(!after_delete.created);
    assert_eq!(after_delete.draft, copied.draft);
    // A key that names another draft is a conflict.
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let other = t
        .copy(CopyCompanyTemplate {
            workflow: s.f.target.workflow,
            ..s.copy(s.owner(), 1, 1)
        })
        .await;
    assert!(conflict(&other).contains("another workflow draft"));
    assert_eq!(s.copy_rows(1).await, (1, 1));
}

#[tokio::test]
async fn company_templates_root_lead_cannot_manage_but_can_copy() {
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let (lead, principal) = s.person(CompanyAccessRole::Member).await;
    department_use_cases(s.p())
        .assign_role(
            s.owner().user_id(),
            s.company().as_uuid(),
            s.root().await,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    assert!(is_not_found(&t.create(s.create(lead, 2)).await));
    assert!(is_not_found(&t.update(s.update(lead, 1, "Lead's")).await));
    assert!(is_not_found(
        &t.delete(s.company(), lead, template(1), rev(1)).await
    ));
    assert_eq!(s.templates_stored().await, 1);
    assert_eq!(s.stored(1).await, Some((1, "Workflow".into())));
    assert_eq!(t.list(s.company(), lead).await.unwrap().len(), 1);
    t.read(s.company(), lead, template(1)).await.unwrap();
    assert!(t.copy(s.copy(lead, 1, 1)).await.unwrap().created);
    let (member, _) = s.person(CompanyAccessRole::Member).await;
    assert!(is_not_found(&t.list(s.company(), member).await));
    assert!(is_not_found(&t.copy(s.copy(member, 1, 2)).await));
}

#[tokio::test]
async fn company_templates_demotion_and_write_in_both_orders() {
    let s = Saved::new().await;
    let t = s.templates();
    // The write first: it commits, then the demotion.
    let (admin, principal) = s.person(CompanyAccessRole::Admin).await;
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::WorkflowTemplates,
        t.create(s.create(admin, 1)),
        s.demote(principal),
    )
    .await;
    assert!(raced.first.unwrap().created);
    assert_eq!(s.templates_stored().await, 1);

    // The demotion first: each write passed the service's check, and its commit refuses it.
    let (admin, principal) = s.person(CompanyAccessRole::Admin).await;
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::DepartmentRoles,
        s.demote(principal),
        t.create(s.create(admin, 2)),
    )
    .await;
    assert!(is_not_found(&raced.second), "{:?}", raced.second);
    assert_eq!(s.templates_stored().await, 1);
    let (admin, principal) = s.person(CompanyAccessRole::Admin).await;
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::DepartmentRoles,
        s.demote(principal),
        t.update(s.update(admin, 1, "Demoted")),
    )
    .await;
    assert!(is_not_found(&raced.second), "{:?}", raced.second);
    let (admin, principal) = s.person(CompanyAccessRole::Admin).await;
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::DepartmentRoles,
        s.demote(principal),
        t.delete(s.company(), admin, template(1), rev(1)),
    )
    .await;
    assert!(is_not_found(&raced.second), "{:?}", raced.second);
    let (admin, principal) = s.person(CompanyAccessRole::Admin).await;
    let raced = competing_writes(
        s.pool(),
        WriteBarrier::DepartmentRoles,
        s.demote(principal),
        t.copy(s.copy(admin, 1, 1)),
    )
    .await;
    assert!(is_not_found(&raced.second), "{:?}", raced.second);
    assert_eq!(s.stored(1).await, Some((1, "Workflow".into())));
    assert_eq!(s.copy_rows(1).await, (0, 0));
}

#[tokio::test]
async fn company_templates_copies_are_procedures_and_shipped_copies_are_not() {
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    t.copy(s.copy(s.owner(), 1, 1)).await.unwrap();
    let example = registry::example("data.map").unwrap();
    let catalogue = TemplateCatalogue::build(
        &[TemplateOffer {
            id: TemplateId::parse("example").unwrap(),
            revision: TemplateRevision::new(1).unwrap(),
            title: "Example",
            description: "Description",
            source: &example.source,
            facts: &example.facts,
            dependencies: &std::collections::BTreeMap::from([(
                WorkflowId::new(Uuid::from_u128(1)),
                std::collections::BTreeSet::new(),
            )]),
        }],
        &WorkflowSourceDecoder,
    )
    .unwrap();
    TemplateCopyService::new(Preflight, s.p().clone(), WorkflowSourceDecoder)
        .copy(
            &catalogue,
            CopyTemplateRequest::new(
                s.company(),
                s.owner(),
                TemplateId::parse("example").unwrap(),
                TemplateRevision::new(1).unwrap(),
                draft_id(2),
            )
            .unwrap(),
        )
        .await
        .unwrap();
    let root = s.root().await;
    let mut db = s.pool().acquire().await.unwrap();
    let carried: Vec<Uuid> = crate::adapters::persistence::blueprint_bindings::unit_procedures(
        &mut db,
        s.company().as_uuid(),
        &[root.as_uuid()],
    )
    .await
    .unwrap()
    .into_iter()
    .map(|procedure| procedure.id)
    .collect();
    assert!(carried.contains(&draft_id(1).as_uuid()), "{carried:?}");
    assert!(!carried.contains(&draft_id(2).as_uuid()), "{carried:?}");
    let available =
        super::provisioning::available_on(&mut db, &provisioning_templates(), s.company(), root)
            .await
            .unwrap();
    let listed: Vec<&str> = available["procedures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|procedure| procedure["id"].as_str().unwrap())
        .collect();
    assert!(
        listed.contains(&draft_id(1).to_string().as_str()),
        "{available}"
    );
    assert!(
        !listed.contains(&draft_id(2).to_string().as_str()),
        "{available}"
    );
}

#[tokio::test]
async fn company_templates_copy_provenance_survives_edit_publish_archive() {
    let s = Saved::new().await;
    let t = s.templates();
    t.create(s.create(s.owner(), 1)).await.unwrap();
    let copied = t.copy(s.copy(s.owner(), 1, 1)).await.unwrap();
    let origin = copied.draft.origin().cloned();
    let target = DefinitionTarget {
        workflow: draft_id(1),
        ..s.f.target
    };
    let service = s.f.service();
    service
        .save(SaveDraft {
            target,
            expected: Some(DraftRevision::new(1).unwrap()),
            content: DraftContent {
                title: "Edited copy".into(),
                description: String::new(),
                source: copied.draft.source().into(),
            },
        })
        .await
        .unwrap();
    let draft = |p: PostgresPersistence| async move {
        p.draft(target.company, target.workflow)
            .await
            .unwrap()
            .unwrap()
    };
    assert_eq!(draft(s.p().clone()).await.draft.origin().cloned(), origin);
    let publish = PublishDraft {
        target,
        expected: DraftRevision::new(2).unwrap(),
        version: VersionId::new(Uuid::new_v4()),
        key: IdempotencyKey::parse("copy-publication").unwrap(),
        practice_moves: Vec::new(),
    };
    service.publish(publish.clone()).await.unwrap();
    let version_origin: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT template_origin FROM workflow_versions WHERE company_id = $1 AND id = $2",
    )
    .bind(s.company().as_uuid())
    .bind(publish.version.as_uuid())
    .fetch_one(s.pool())
    .await
    .unwrap();
    assert_eq!(
        version_origin, None,
        "a version stores no company provenance (D5)"
    );
    assert_eq!(draft(s.p().clone()).await.draft.origin().cloned(), origin);
    service
        .archive(target, DraftRevision::new(2).unwrap())
        .await
        .unwrap();
    let archived = draft(s.p().clone()).await;
    assert!(archived.archived);
    assert_eq!(archived.draft.origin().cloned(), origin);
}

/// Storage that runs `before` just before a copy commits, standing in for a concurrent writer
/// that commits between the service's reads and the copy's transaction.
#[derive(Clone)]
struct BeforeCopyCommit {
    inner: PostgresPersistence,
    before: std::sync::Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>,
}
#[async_trait]
impl CompanyTemplates for BeforeCopyCommit {
    async fn list_company_templates(&self, c: CompanyId) -> AppResult<Vec<CompanyTemplateSummary>> {
        self.inner.list_company_templates(c).await
    }
    async fn company_template(
        &self,
        c: CompanyId,
        t: CompanyTemplateId,
    ) -> AppResult<Option<CompanyTemplate>> {
        self.inner.company_template(c, t).await
    }
    async fn published_version_content(
        &self,
        c: CompanyId,
        v: VersionId,
    ) -> AppResult<Option<PublishedVersionContent>> {
        self.inner.published_version_content(c, v).await
    }
    async fn keyed_copy_draft(
        &self,
        c: CompanyId,
        w: WorkflowId,
    ) -> AppResult<Option<CompanyWorkflowDraft>> {
        self.inner.keyed_copy_draft(c, w).await
    }
    async fn insert_company_template(
        &self,
        save: PreparedTemplateSave,
    ) -> AppResult<SavedCompanyTemplate> {
        self.inner.insert_company_template(save).await
    }
    async fn update_company_template(
        &self,
        update: PreparedTemplateUpdate,
    ) -> AppResult<CompanyTemplate> {
        self.inner.update_company_template(update).await
    }
    async fn delete_company_template(&self, delete: PreparedTemplateDelete) -> AppResult<()> {
        self.inner.delete_company_template(delete).await
    }
    async fn insert_company_template_copy(
        &self,
        copy: PreparedCompanyTemplateCopy,
    ) -> AppResult<()> {
        (self.before)().await;
        self.inner.insert_company_template_copy(copy).await
    }
}

#[tokio::test]
async fn company_templates_copy_refuses_a_recreated_template() {
    let s = Saved::new().await;
    s.templates().create(s.create(s.owner(), 1)).await.unwrap();
    let recreate = {
        let templates = s.templates();
        let (company, owner, version) = (s.company(), s.owner(), s.version);
        let templates = std::sync::Arc::new(templates);
        move || {
            let templates = templates.clone();
            Box::pin(async move {
                templates
                    .delete(company, owner, template(1), rev(1))
                    .await
                    .unwrap();
                templates
                    .create(CreateCompanyTemplate {
                        company,
                        actor: owner,
                        template: template(1),
                        version,
                        title: Some("Recreated".into()),
                        description: None,
                    })
                    .await
                    .unwrap();
            }) as futures::future::BoxFuture<'static, ()>
        }
    };
    let p = s.p().clone();
    let copying = CompanyTemplateService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        BeforeCopyCommit {
            inner: p,
            before: std::sync::Arc::new(recreate),
        },
        WorkflowSourceDecoder,
    );
    let copied = copying.copy(s.copy(s.owner(), 1, 1)).await;
    assert_eq!(conflict(&copied), "The template changed; reload it.");
    assert_eq!(s.copy_rows(1).await, (0, 0));
    assert_eq!(s.stored(1).await, Some((1, "Recreated".into())));
}

/// CWT-B1-F8: a retry of a copy key whose first submit committed, and whose template was then
/// deleted, while the retry was between its reads and its commit, returns the first draft.
#[tokio::test]
async fn company_templates_copy_retry_racing_a_delete_returns_the_draft() {
    let s = Saved::new().await;
    s.templates().create(s.create(s.owner(), 1)).await.unwrap();
    let first = {
        let templates = std::sync::Arc::new(s.templates());
        let request = (s.company(), s.owner());
        move || {
            let templates = templates.clone();
            Box::pin(async move {
                let (company, owner) = request;
                templates
                    .copy(CopyCompanyTemplate {
                        company,
                        actor: owner,
                        template: template(1),
                        revision: rev(1),
                        workflow: draft_id(1),
                    })
                    .await
                    .unwrap();
                templates
                    .delete(company, owner, template(1), rev(1))
                    .await
                    .unwrap();
            }) as futures::future::BoxFuture<'static, ()>
        }
    };
    let p = s.p().clone();
    let retrying = CompanyTemplateService::new(
        LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone()),
        BeforeCopyCommit {
            inner: p,
            before: std::sync::Arc::new(first),
        },
        WorkflowSourceDecoder,
    );
    let retried = retrying.copy(s.copy(s.owner(), 1, 1)).await.unwrap();
    assert!(!retried.created);
    assert_eq!(
        retried.draft.origin().and_then(DraftOrigin::company),
        Some(CompanyTemplateOrigin::new(template(1), rev(1)))
    );
    assert_eq!(s.copy_rows(1).await, (1, 1));
    assert_eq!(s.stored(1).await, None);
}
