//! HTTP and application command services; this view owns no handler or worker loop.
use super::*;
use crate::{
    app_error::AppResult,
    application::workflow::{CompanyId, WorkflowActor},
};
#[derive(Clone)]
pub struct WorkflowServices {
    pub(super) persistence: PostgresPersistence,
    pub(super) notices: DecisionNotices,
    pub(super) templates: ProvisioningDeployment,
    pub(super) monitoring: Arc<dyn MonitoringService>,
    pub(super) worker_wakeups: Arc<Notify>,
    pub(super) webhook_wakeups: Arc<Notify>,
    pub(super) webhook_ingress: Arc<
        crate::adapters::webhooks::ingress::WebhookIngressService<
            PostgresPersistence,
            crate::application::workflow::trigger_admission::LiveCompanyExecutionPolicy,
        >,
    >,
    pub(super) change_watch_fetcher:
        Arc<crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher>,
    /// The configured memory provisioner credential id; `None` while memory is unconfigured.
    pub(super) memory_provisioner: Option<Uuid>,
    pub(super) dry_run_limiter:
        Arc<crate::application::workflow::watcher_dry_run_limit::WatcherDryRunLimiter>,
}
pub(crate) struct ProtectedWorkflowRequest {
    pub(crate) engine: Arc<WorkflowServices>,
    active: Option<Arc<crate::adapters::persistence::workflow::meta_financial_http::ActiveRequest>>,
}

impl ProtectedWorkflowRequest {
    pub(crate) async fn bind_rerun_result(
        &self,
        run: crate::domain::workflow::RunId,
    ) -> AppResult<()> {
        if let Some(active) = &self.active {
            active
                .bind_rerun_result(&self.engine.persistence, run)
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn finish(&self) -> AppResult<()> {
        if let Some(active) = &self.active {
            active.finish(&self.engine.persistence).await?;
        }
        Ok(())
    }
}

impl WorkflowServices {
    pub(crate) fn request_persistence(&self) -> &PostgresPersistence {
        &self.persistence
    }

    pub(crate) async fn protect_http_request(
        self: &Arc<Self>,
        plan: crate::adapters::persistence::workflow::meta_financial_http::RequestPlan,
        cutoff: Option<chrono::DateTime<chrono::Utc>>,
    ) -> AppResult<ProtectedWorkflowRequest> {
        let active = plan.admit(&self.persistence, cutoff).await?;
        let engine = match &active {
            None => self.clone(),
            Some(active) => {
                let mut scoped = self.as_ref().clone();
                scoped.persistence = scoped
                    .persistence
                    .with_meta_financial_request(active.clone());
                Arc::new(scoped)
            }
        };
        Ok(ProtectedWorkflowRequest { engine, active })
    }

    pub fn agent_authoring_reads(&self) -> &dyn crate::application::agent::AgentAuthoringReads {
        &self.persistence
    }

    pub fn agent_publications(&self) -> &dyn crate::application::agent::AgentPublications {
        &self.persistence
    }

    fn authorizer(&self) -> ProductionAuthorizer {
        LifecycleAuthorizer::new(
            self.persistence.clone(),
            self.persistence.clone(),
            self.persistence.clone(),
        )
    }

    pub fn service(&self) -> ProductionWorkflowService {
        let p = self.persistence.clone();
        WorkflowService::new(p.clone(), p.clone(), p.clone(), p, self.authorizer())
    }

    /// Lifecycle authorization as the HTTP and schedule use cases preflight it.
    pub fn authorization(&self) -> Arc<dyn WorkflowAuthorization> {
        Arc::new(self.authorizer())
    }

    pub(super) fn schedule_materializer(
        &self,
    ) -> ScheduleMaterializer<PostgresPersistence, ProductionWorkflowService> {
        ScheduleMaterializer::new(self.persistence.clone(), self.service())
            .with_monitoring(self.monitoring.clone())
            .with_admitted(self.worker_wakeups.clone())
    }

    /// Run-now's inline materialization, through the materializer's own path (p08 D1.9).
    pub fn schedule_run_now(&self) -> Arc<dyn ScheduleRunNow> {
        Arc::new(self.schedule_materializer())
    }

    pub fn webhook_ingress(
        &self,
    ) -> Arc<
        crate::adapters::webhooks::ingress::WebhookIngressService<
            PostgresPersistence,
            crate::application::workflow::trigger_admission::LiveCompanyExecutionPolicy,
        >,
    > {
        self.webhook_ingress.clone()
    }

    pub fn webhook_wakeups(&self) -> Arc<Notify> {
        self.webhook_wakeups.clone()
    }

    pub fn change_watch_fetcher(
        &self,
    ) -> Arc<crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher> {
        self.change_watch_fetcher.clone()
    }

    pub fn triggers_admin(
        &self,
    ) -> &dyn crate::application::workflow::triggers_admin::ExternalTriggersAdminStore {
        &self.persistence
    }

    pub async fn dry_run_watcher(
        &self,
        scope: &crate::application::workflow::triggers_admin::TriggerAuthoringScope,
        watcher_id: crate::domain::workflow::ChangeWatcherId,
        cancel: &CancellationToken,
    ) -> crate::app_error::AppResult<
        crate::application::workflow::triggers_admin::WatcherDryRunResult,
    > {
        // Finding 03 #17: a dry run is a live upstream request, so it is rate limited per watcher
        // and per company. The refusal is shown to the author like any other dry-run outcome.
        let _permit = self
            .dry_run_limiter
            .try_start(
                scope.company_id.as_uuid(),
                watcher_id.as_uuid(),
                std::time::Instant::now(),
            )
            .map_err(|refusal| crate::app_error::AppError::BadRequest(refusal.message().into()))?;
        crate::adapters::persistence::workflow::triggers_admin::dry_run_watcher_with_fetcher(
            &self.persistence,
            &self.change_watch_fetcher,
            scope,
            watcher_id,
            cancel,
        )
        .await
    }

    #[cfg(test)]
    pub(crate) fn for_triggers_test(
        persistence: PostgresPersistence,
        http_destinations: crate::adapters::guarded_http::HttpDestinationPolicy,
        mcp_client: Arc<dyn crate::application::services::mcp_client::McpClient>,
    ) -> Arc<Self> {
        let monitoring: Arc<dyn MonitoringService> =
            Arc::new(crate::adapters::monitoring::InMemoryMonitor::new());
        let webhook_wakeups = Arc::new(Notify::new());
        let worker_wakeups = Arc::new(Notify::new());
        let webhook_ingress = Arc::new(
            crate::adapters::webhooks::ingress::WebhookIngressService::new(
                persistence.clone(),
                webhook_wakeups.clone(),
            )
            .with_monitoring(monitoring.clone()),
        );
        let change_watch_fetcher = Arc::new(
            crate::adapters::workflow_change_watch::PostgresChangeWatchFetcher::new(
                persistence.clone(),
                http_destinations,
                mcp_client,
                Arc::new(crate::application::integrations::unavailable::UnavailableIntegrations),
            ),
        );
        let renderers = crate::application::transport::TransportRenderers::new()
            .register(Arc::new(
                crate::adapters::protocols::email::EmailRenderer::new("agents.test"),
            ))
            .expect("email renderer");
        let composer = crate::application::transport::DeliveryComposer::new(
            Arc::new(renderers),
            Arc::new(persistence.clone()),
        );
        Arc::new(Self {
            persistence,
            notices: DecisionNotices::new(composer, "http://localhost:3000", "localhost:3000"),
            templates: crate::adapters::persistence::test_support::provisioning_templates(),
            monitoring,
            worker_wakeups,
            webhook_wakeups,
            webhook_ingress,
            change_watch_fetcher,
            memory_provisioner: None,
            dry_run_limiter: Default::default(),
        })
    }

    pub async fn meeting_trigger_configuration(
        &self,
        company: crate::domain::workflow::CompanyId,
        actor: crate::application::workflow::WorkflowActor,
        binding: crate::domain::workflow::WorkflowBindingId,
    ) -> crate::app_error::AppResult<(i64, bool)> {
        self.persistence
            .meeting_trigger_configuration(company, actor, binding)
            .await
    }

    pub async fn set_meeting_trigger(
        &self,
        company: crate::domain::workflow::CompanyId,
        actor: crate::application::workflow::WorkflowActor,
        binding: crate::domain::workflow::WorkflowBindingId,
        expected: i64,
        enabled: bool,
    ) -> crate::app_error::AppResult<(i64, bool)> {
        self.persistence
            .set_meeting_trigger(company, actor, binding, expected, enabled)
            .await
    }

    pub fn trigger_admission(
        &self,
    ) -> crate::application::workflow::trigger_admission::TriggerAdmissionService<
        ProductionWorkflowService,
        PostgresPersistence,
    > {
        crate::application::workflow::trigger_admission::TriggerAdmissionService::new(
            self.service(),
            self.persistence.clone(),
        )
        .with_monitoring(self.monitoring.clone())
        .with_admitted(self.worker_wakeups.clone())
    }

    /// The workflow routes' read models (p08 B3b-1).
    pub(crate) async fn google_binding_evidence(
        &self,
        company: crate::domain::workflow::CompanyId,
        actor: crate::application::workflow::WorkflowActor,
        binding: crate::domain::workflow::WorkflowBindingId,
    ) -> crate::app_error::AppResult<
        Option<crate::adapters::persistence::workflow::google_selection::BindingEvidence>,
    > {
        self.persistence
            .google_binding_evidence(company, actor, binding)
            .await
    }

    pub fn reads(&self) -> &dyn crate::application::workflow::reads::WorkflowReads {
        &self.persistence
    }

    /// The authoring pages' read models (p09 B1a).
    pub fn authoring_reads(&self) -> &dyn crate::application::workflow::reads::AuthoringReads {
        &self.persistence
    }

    /// The run pages' read models (p09 B2a).
    pub fn run_views(&self) -> &dyn crate::application::workflow::run_views::RunViews {
        &self.persistence
    }

    pub fn channel_replies(
        &self,
    ) -> &dyn crate::application::workflow::channel_reply::ChannelReplies {
        &self.persistence
    }

    /// A published version of this company whose workflow is not archived — the one a binding
    /// may select — for the binding form's parameter fields and resource slots (p09 B1b). It
    /// authorizes nothing; the route has.
    pub async fn selectable_bundle(
        &self,
        company: crate::domain::workflow::CompanyId,
        version: crate::domain::workflow::VersionId,
    ) -> crate::app_error::AppResult<
        Option<Arc<crate::application::workflow::publication::PublishedBundle>>,
    > {
        crate::application::workflow::lifecycle::WorkflowDefinitions::selectable_version(
            &self.persistence,
            company,
            version,
        )
        .await
    }

    /// The editor's step catalogue reference: every kind this deployment runs, each derived from
    /// a compiling example. The memory kinds are listed only where the memory service is
    /// configured; their notes say publication still needs memory enabled for the company
    /// (`memory.not_enabled`). Built once per configuration; it depends only on the binary.
    pub fn step_catalogue(
        &self,
    ) -> &'static [crate::application::workflow::authoring::CatalogueEntry] {
        type Catalogue =
            std::sync::LazyLock<Vec<crate::application::workflow::authoring::CatalogueEntry>>;
        static WITHOUT_MEMORY: Catalogue = std::sync::LazyLock::new(|| {
            crate::application::workflow::authoring::catalogue_reference(
                &WorkflowSourceDecoder,
                UNHANDLED_STEP_KINDS,
            )
        });
        static WITH_MEMORY: Catalogue = std::sync::LazyLock::new(|| {
            crate::application::workflow::authoring::catalogue_reference(
                &WorkflowSourceDecoder,
                &[],
            )
        });
        if self.refused_kinds().is_empty() {
            &WITH_MEMORY
        } else {
            &WITHOUT_MEMORY
        }
    }

    /// An isolated sample receives only inert validated content and scripted data.
    pub fn sample(
        &self,
        sample: crate::application::workflow::sample::PreparedSample,
    ) -> crate::app_error::AppResult<crate::application::workflow::sample::SampleReport> {
        crate::application::workflow::sample::execute(sample)
    }
    pub fn sample_capture(
        &self,
        http: Vec<HttpPublicationSelection>,
        mcp: Vec<McpPublicationSelection>,
    ) -> crate::adapters::persistence::workflow::SampleCapture {
        crate::adapters::persistence::workflow::SampleCapture {
            persistence: self.persistence.clone(),
            http,
            mcp,
            refused_kinds: self.refused_kinds(),
        }
    }

    /// Without the memory service the memory kinds are unhandled; with it they are handled and
    /// gated per company at publication (E4).
    fn refused_kinds(&self) -> &'static [&'static str] {
        if self.memory_provisioner.is_some() {
            &[]
        } else {
            UNHANDLED_STEP_KINDS
        }
    }

    pub fn decisions(&self) -> &dyn crate::application::workflow::decisions::WorkflowDecisions {
        &self.persistence
    }

    /// The decision page's plan of an `apply_blueprint` proposal for `viewer`, who has read the
    /// decision (plan 10 p05, 05C.3); `None` for any other decision.
    pub async fn blueprint_review(
        &self,
        company: crate::domain::workflow::CompanyId,
        viewer: crate::application::workflow::WorkflowActor,
        decision: crate::application::workflow::decisions::DecisionId,
    ) -> crate::app_error::AppResult<
        Option<crate::application::workflow::provisioning::blueprint_review::BlueprintReview>,
    > {
        crate::adapters::persistence::workflow::provisioning::PostgresBlueprintProposals::new(
            self.persistence.clone(),
            self.templates.clone(),
        )
        .review(company, viewer, decision)
        .await
    }

    /// The decision page's structured learning-proposal review view for `viewer`
    /// (`plan/.archive/feedback-learning/03` Batch B #4); `None` for any other decision.
    pub async fn learning_review(
        &self,
        company: crate::domain::workflow::CompanyId,
        viewer: crate::application::workflow::WorkflowActor,
        decision: crate::application::workflow::decisions::DecisionId,
    ) -> crate::app_error::AppResult<
        Option<crate::application::workflow::learning_steps::LearningReviewView>,
    > {
        crate::adapters::persistence::workflow::learning_steps::review_view::load_learning_review(
            &self.persistence,
            company,
            viewer,
            decision,
        )
        .await
    }

    pub fn escalations(
        &self,
    ) -> &dyn crate::application::workflow::escalation::WorkflowEscalations {
        &self.persistence
    }

    pub fn http_connections(&self) -> &dyn crate::application::workflow::http::HttpConnections {
        &self.persistence
    }

    pub fn http_connection_operations(
        &self,
    ) -> &dyn crate::application::workflow::http::HttpConnectionOperations {
        &self.persistence
    }

    pub(crate) fn decision_notices(&self) -> &DecisionNotices {
        &self.notices
    }

    pub fn waits(&self) -> &dyn crate::application::workflow::waits::WorkflowWaits {
        &self.persistence
    }

    /// Resolves the recipient-pinned `workflow_integration_card_waits` row for `(company, run, correlation)`.
    pub async fn integration_card_wait(
        &self,
        company: crate::domain::workflow::CompanyId,
        run: crate::domain::workflow::RunId,
        correlation: Option<&str>,
    ) -> crate::app_error::AppResult<crate::application::workflow::waits::CardWaitMatch> {
        self.waits()
            .integration_card_wait(company, run, correlation)
            .await
    }

    /// Authorizes an authenticated user to emit an integration-card resume event for a parked
    /// workflow run, checking company membership, desk/room/thread visibility, and company-admin
    /// privilege for company-scoped runs.
    pub async fn authorize_run_event_resume(
        &self,
        company: crate::domain::workflow::CompanyId,
        run: crate::domain::workflow::RunId,
        actor: crate::application::workflow::WorkflowActor,
    ) -> crate::app_error::AppResult<()> {
        crate::adapters::persistence::workflow::association::authorize_run_event_resume(
            self.persistence.pool(),
            company,
            run,
            actor,
        )
        .await
    }

    pub fn mcp_operations(&self) -> &dyn crate::application::workflow::mcp::McpOperations {
        &self.persistence
    }

    pub fn jev_connections(&self) -> &dyn crate::application::workflow::jev::JevConnections {
        &self.persistence
    }

    /// Per-company memory opt-in (U1), owner/admin only.
    pub fn memory_settings(&self) -> crate::application::memory::MemorySettings<'_> {
        crate::application::memory::MemorySettings::new(&self.persistence, self.memory_provisioner)
    }

    /// Named workflow tool registrations (07-D2, notice WF-C003).
    pub fn workflow_tools(&self) -> &dyn crate::application::workflow::tools::WorkflowTools {
        &self.persistence
    }

    /// The shipped template catalogue (p08 D2.5).
    pub fn template_catalogue(&self) -> &TemplateCatalogue {
        self.templates.catalogue()
    }

    pub fn blueprint_deployment(&self) -> crate::application::blueprint::BlueprintDeployment {
        self.templates.blueprint()
    }

    pub fn template_copies(
        &self,
    ) -> TemplateCopyService<ProductionAuthorizer, PostgresPersistence, WorkflowSourceDecoder> {
        TemplateCopyService::new(
            self.authorizer(),
            self.persistence.clone(),
            WorkflowSourceDecoder,
        )
    }

    /// A company's own workflow templates (plan company-workflow-templates).
    pub fn company_templates(
        &self,
    ) -> crate::application::workflow::templates::CompanyTemplateService<
        ProductionAuthorizer,
        PostgresPersistence,
        WorkflowSourceDecoder,
    > {
        crate::application::workflow::templates::CompanyTemplateService::new(
            self.authorizer(),
            self.persistence.clone(),
            WorkflowSourceDecoder,
        )
    }

    /// Reconciliation checks the actor's current resource access. Only the exact native
    /// variant-plan reservation can use an independently verified receipt.
    pub fn reconciliation(&self) -> ProductionReconciliation {
        crate::application::workflow::actions::ActionReconciliationService::new(
            crate::adapters::persistence::workflow::action_reconciliation::PostgresActionReconciliation::new(
                self.persistence.clone(),
                crate::adapters::persistence::workflow::action_reconciliation::CompanyReconciliationResources,
            ),
            self.authorizer(),
            self.persistence.clone(),
            None,
        )
    }

    /// Wake an idle worker slot for work a route just committed (a decision's continuation).
    pub fn wake_workers(&self) {
        self.worker_wakeups.notify_one();
    }

    /// "Create assistant channel" (p08 D2.4), over the same provisioning as the Builder's tool.
    pub fn onboarding_persistence(
        &self,
    ) -> Arc<dyn crate::use_cases::onboarding::OnboardingPersistence> {
        Arc::new(
            crate::adapters::persistence::onboarding::PostgresOnboarding::new(
                self.persistence.clone(),
                self.templates.clone(),
            ),
        )
    }

    /// Company-agent creation with each agent's default desk (01DEP-P03-D2), over the same
    /// provisioning templates.
    pub fn company_agents(&self) -> Arc<dyn crate::use_cases::agent::CompanyAgents> {
        Arc::new(
            crate::adapters::persistence::company_agent::CompanyAgentService::new(
                self.persistence.clone(),
                self.templates.clone(),
            ),
        )
    }

    /// Blueprint apply (plan 10 p03): it runs department, agent and desk writes, so it carries the
    /// provisioning templates they create desks and agents with.
    pub fn blueprint_apply(&self) -> Arc<dyn crate::application::ports::blueprint::BlueprintApply> {
        Arc::new(
            crate::adapters::persistence::blueprint_apply::PostgresBlueprintApply::new(
                self.persistence.clone(),
                self.templates.clone(),
            ),
        )
    }

    /// Departments, whose writes create and re-point the department desk (01DEP-P03-D7).
    pub fn departments(
        &self,
    ) -> Arc<dyn crate::application::ports::department::DepartmentPersistence> {
        Arc::new(
            crate::adapters::persistence::department::PostgresDepartments::new(
                self.persistence.clone(),
                self.templates.clone(),
            ),
        )
    }

    pub fn assistant_channels(&self) -> Arc<dyn AssistantChannels> {
        Arc::new(AssistantChannelService::new(
            self.persistence.clone(),
            self.templates.clone(),
        ))
    }

    pub fn bindings(&self) -> ProductionBindings {
        let p = self.persistence.clone();
        BindingService::new(self.authorizer(), p.clone(), p.clone(), p)
    }

    pub(crate) async fn claim_meta_financial_enrollment(
        &self,
        company: CompanyId,
        actor: WorkflowActor,
        invite: crate::application::workflow::meta_financial::EnrollmentInvite,
    ) -> AppResult<()> {
        crate::adapters::persistence::workflow::meta_financial::accept_invite(
            &self.persistence,
            company,
            actor,
            invite,
        )
        .await
    }

    /// The definition service for one publication, capturing exactly the HTTP and MCP
    /// operations the publisher selected (WF-C001 r2 nesting; unhandled kinds refused).
    pub fn definitions(
        &self,
        http: Vec<HttpPublicationSelection>,
        mcp: Vec<McpPublicationSelection>,
    ) -> ProductionDefinitions {
        let p = self.persistence.clone();
        let directory = ChildPublicationDirectory {
            persistence: p.clone(),
            inner: AgentPublicationDirectory {
                persistence: p.clone(),
                inner: ToolPublicationDirectory {
                    persistence: p.clone(),
                    http,
                    mcp,
                },
            },
        };
        let definitions = DefinitionService::new(
            self.authorizer(),
            p.clone(),
            WorkflowSourceDecoder,
            directory,
        )
        .with_refused_kinds(self.refused_kinds());
        match self.memory_provisioner {
            Some(_) => definitions.with_memory_gate(Arc::new(p)),
            None => definitions,
        }
    }
}
