//! `company_templates_` service cases over the template `Store` double: authorization before any
//! read, bounds, rebasing and the missing/stale split. The SQL recheck at commit is proved by
//! the database tests in `adapters/persistence/workflow/company_templates_tests.rs`.
use super::*;
use crate::application::app_error::{AppError, AppResult};
use crate::application::workflow::LifecycleAuthorizer;
use crate::domain::workflow::CompanyTemplateId;
use chrono::Utc;
use std::sync::{Arc, Mutex};

const VERSION: u128 = 500;
const SOURCE_WORKFLOW: u128 = 501;
const TEMPLATE: u128 = 600;

#[derive(Default)]
struct Saved {
    templates: BTreeMap<CompanyTemplateId, CompanyTemplate>,
    drafts: BTreeMap<WorkflowId, CompanyWorkflowDraft>,
    reads: usize,
}
#[derive(Clone, Default)]
struct Templates(Arc<Mutex<Saved>>);
impl Templates {
    fn reads(&self) -> usize {
        self.0.lock().unwrap().reads
    }
}
fn summary(id: CompanyTemplateId, revision: u64, title: &str) -> CompanyTemplateSummary {
    CompanyTemplateSummary {
        id,
        revision: TemplateRevision::new(revision).unwrap(),
        title: title.into(),
        description: "Saved".into(),
        source_version: VersionId::new(Uuid::from_u128(VERSION)),
        saved_from: Some(SavedFrom {
            workflow: workflow(SOURCE_WORKFLOW),
            title: "Source".into(),
            draft_revision: 1,
        }),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    }
}
#[async_trait::async_trait]
impl CompanyTemplates for Templates {
    async fn list_company_templates(&self, _: CompanyId) -> AppResult<Vec<CompanyTemplateSummary>> {
        let mut saved = self.0.lock().unwrap();
        saved.reads += 1;
        Ok(saved
            .templates
            .values()
            .map(|t| t.summary.clone())
            .collect())
    }
    async fn company_template(
        &self,
        _: CompanyId,
        template: CompanyTemplateId,
    ) -> AppResult<Option<CompanyTemplate>> {
        let mut saved = self.0.lock().unwrap();
        saved.reads += 1;
        Ok(saved.templates.get(&template).cloned())
    }
    async fn published_version_content(
        &self,
        _: CompanyId,
        version: VersionId,
    ) -> AppResult<Option<PublishedVersionContent>> {
        self.0.lock().unwrap().reads += 1;
        Ok(
            (version.as_uuid() == Uuid::from_u128(VERSION)).then(|| PublishedVersionContent {
                workflow: workflow(SOURCE_WORKFLOW),
                title: "Published".into(),
                description: "From the version".into(),
                source: registry::example("data.map").unwrap().source,
            }),
        )
    }
    async fn keyed_copy_draft(
        &self,
        _: CompanyId,
        workflow: WorkflowId,
    ) -> AppResult<Option<CompanyWorkflowDraft>> {
        let mut saved = self.0.lock().unwrap();
        saved.reads += 1;
        Ok(saved.drafts.get(&workflow).cloned())
    }
    async fn insert_company_template(
        &self,
        save: PreparedTemplateSave,
    ) -> AppResult<SavedCompanyTemplate> {
        let template = CompanyTemplate {
            summary: CompanyTemplateSummary {
                description: save.description,
                ..summary(save.template, 1, &save.title)
            },
            source: save.source,
        };
        self.0
            .lock()
            .unwrap()
            .templates
            .insert(save.template, template.clone());
        Ok(SavedCompanyTemplate {
            template,
            created: true,
        })
    }
    async fn update_company_template(
        &self,
        update: PreparedTemplateUpdate,
    ) -> AppResult<CompanyTemplate> {
        let mut saved = self.0.lock().unwrap();
        let template = saved
            .templates
            .get_mut(&update.template)
            .ok_or_else(missing_company_template)?;
        if template.summary.revision != update.expected {
            return Err(stale_company_template());
        }
        template.summary.revision = TemplateRevision::new(update.expected.get() + 1).unwrap();
        template.summary.title = update.title;
        if let Some(source) = update.source {
            template.source = source.source;
        }
        Ok(template.clone())
    }
    async fn delete_company_template(&self, delete: PreparedTemplateDelete) -> AppResult<()> {
        self.0
            .lock()
            .unwrap()
            .templates
            .remove(&delete.template)
            .map(drop)
            .ok_or_else(missing_company_template)
    }
    async fn insert_company_template_copy(
        &self,
        copy: PreparedCompanyTemplateCopy,
    ) -> AppResult<()> {
        let mut saved = self.0.lock().unwrap();
        saved.drafts.insert(copy.draft.workflow(), copy.draft);
        Ok(())
    }
}

type Service = CompanyTemplateService<
    LifecycleAuthorizer<Store, Store, Store>,
    Templates,
    WorkflowSourceDecoder,
>;
fn templates_service(store: &Store, templates: &Templates) -> Service {
    CompanyTemplateService::new(
        LifecycleAuthorizer::new(store.clone(), store.clone(), store.clone()),
        templates.clone(),
        WorkflowSourceDecoder,
    )
}
fn template_id() -> CompanyTemplateId {
    CompanyTemplateId::new(Uuid::from_u128(TEMPLATE))
}
fn create(title: Option<String>, description: Option<String>) -> CreateCompanyTemplate {
    CreateCompanyTemplate {
        company: company(10),
        actor: actor(),
        template: template_id(),
        version: VersionId::new(Uuid::from_u128(VERSION)),
        title,
        description,
    }
}
fn update(expected: u64, title: &str, description: &str) -> UpdateCompanyTemplate {
    UpdateCompanyTemplate {
        company: company(10),
        actor: actor(),
        template: template_id(),
        expected: TemplateRevision::new(expected).unwrap(),
        title: title.into(),
        description: description.into(),
        version: None,
    }
}
fn copy(revision: u64, destination: u128) -> CopyCompanyTemplate {
    CopyCompanyTemplate {
        company: company(10),
        actor: actor(),
        template: template_id(),
        revision: TemplateRevision::new(revision).unwrap(),
        workflow: workflow(destination),
    }
}
fn root_workflow(source: &str) -> WorkflowId {
    compiler::parse_workflow(&decode(source).unwrap(), VersionId::new(Uuid::nil()))
        .unwrap()
        .definition
        .workflow_id
}
fn not_found<T: std::fmt::Debug>(result: Result<T, TemplateError>) -> bool {
    matches!(
        result,
        Err(TemplateError::Application(AppError::NotFound(_)))
    )
}

#[tokio::test]
async fn company_templates_authorize_before_any_lookup() {
    let templates = Templates::default();
    for membership in [None, Some(CompanyMembership::Member)] {
        let store = Store::default();
        if let Some(membership) = membership {
            store.grant(company(10), actor(), membership);
        }
        let service = templates_service(&store, &templates);
        assert!(not_found(service.list(company(10), actor()).await));
        assert!(not_found(
            service.read(company(10), actor(), template_id()).await
        ));
        assert!(not_found(service.create(create(None, None)).await));
        assert!(not_found(service.update(update(1, "Title", "")).await));
        assert!(not_found(
            service
                .delete(
                    company(10),
                    actor(),
                    template_id(),
                    TemplateRevision::new(1).unwrap()
                )
                .await
        ));
        assert!(not_found(service.copy(copy(1, 70)).await));
    }
    assert_eq!(templates.reads(), 0, "nothing is read before authorization");
}

#[tokio::test]
async fn company_templates_missing_is_not_found_and_stale_is_conflict() {
    let store = Store::default();
    store.grant(company(10), actor(), CompanyMembership::Admin);
    let templates = Templates::default();
    let service = templates_service(&store, &templates);
    assert!(matches!(
        service.read(company(10), actor(), template_id()).await,
        Err(TemplateError::Missing)
    ));
    assert!(matches!(
        service.copy(copy(1, 70)).await,
        Err(TemplateError::Missing)
    ));
    let mut absent_version = create(None, None);
    absent_version.version = VersionId::new(Uuid::from_u128(999));
    assert!(not_found(service.create(absent_version).await));
    service.create(create(None, None)).await.unwrap();
    service.update(update(1, "Second", "")).await.unwrap();
    for stale in [
        service.update(update(1, "Third", "")).await.err(),
        service.copy(copy(1, 71)).await.err(),
    ] {
        assert!(
            matches!(&stale, Some(TemplateError::Application(AppError::Conflict(message))) if message == "The template changed; reload it."),
            "{stale:?}"
        );
    }
}

#[tokio::test]
async fn company_templates_bounds_at_the_edges() {
    let store = Store::default();
    store.grant(company(10), actor(), CompanyMembership::Owner);
    let templates = Templates::default();
    let service = templates_service(&store, &templates);
    let bad_request = |result: Result<_, TemplateError>| {
        matches!(
            result,
            Err(TemplateError::Application(AppError::BadRequest(_)))
        )
    };
    for (title, description) in [
        ("t".repeat(257), String::new()),
        (" ".into(), String::new()),
        ("t".into(), "d".repeat(4097)),
    ] {
        assert!(bad_request(
            service
                .create(create(Some(title.clone()), Some(description.clone())))
                .await
                .map(drop)
        ));
        assert!(bad_request(
            service
                .update(update(1, &title, &description))
                .await
                .map(drop)
        ));
    }
    let saved = service
        .create(create(Some("t".repeat(256)), Some("d".repeat(4096))))
        .await
        .unwrap();
    assert_eq!(saved.template.summary.title.len(), 256);
    assert_eq!(saved.template.summary.description.len(), 4096);
    let edited = service
        .update(update(1, &"u".repeat(256), &"e".repeat(4096)))
        .await
        .unwrap();
    assert_eq!(edited.summary.revision.get(), 2);
}

#[tokio::test]
async fn company_templates_rebase_root_ids() {
    let store = Store::default();
    store.grant(company(10), actor(), CompanyMembership::Admin);
    let templates = Templates::default();
    let service = templates_service(&store, &templates);
    let saved = service.create(create(None, None)).await.unwrap();
    assert_eq!(
        saved.template.summary.title, "Published",
        "defaults to the version's"
    );
    assert_eq!(
        root_workflow(&saved.template.source),
        WorkflowId::new(template_id().as_uuid())
    );
    let copied = service.copy(copy(1, 72)).await.unwrap();
    assert!(copied.created);
    assert_eq!(root_workflow(copied.draft.source()), workflow(72));
    assert_eq!(copied.draft.revision().get(), 1);
    assert_eq!(
        copied.draft.origin(),
        Some(&DraftOrigin::Company(CompanyTemplateOrigin::new(
            template_id(),
            TemplateRevision::new(1).unwrap()
        )))
    );
    assert!(
        copied
            .draft
            .origin()
            .and_then(DraftOrigin::shipped)
            .is_none()
    );
    // A retry of the key returns the draft even after the template is gone (D6).
    service
        .delete(
            company(10),
            actor(),
            template_id(),
            TemplateRevision::new(1).unwrap(),
        )
        .await
        .unwrap();
    let again = service.copy(copy(1, 72)).await.unwrap();
    assert!(!again.created);
    assert_eq!(again.draft, copied.draft);
}
