use dotenvy::dotenv;
use std::future::{Future, IntoFuture};
use std::sync::Arc;
use tokio::time::{Duration, sleep, timeout};
use tracing::{info, warn};

/// How long to let in-flight requests finish after a stop signal before exiting regardless.
///
/// Comfortably longer than the 15s a mailbox send can hold its request, and comfortably shorter
/// than the platform's own kill timeout, so the process gets to exit on its own terms.
const DRAIN_GRACE: Duration = Duration::from_secs(20);

mod memory_subject;

#[derive(Debug, PartialEq, Eq)]
enum DrainOutcome {
    Forced,
    DeadlineReached,
}

use open_bots::{
    adapters::persistence::PostgresPersistence,
    infra::{
        app::create_app,
        config::runtime_thread_stack_bytes_from_env,
        events::run_mailbox_event_listener,
        postgres_persistence,
        runtime_metrics::LinuxRuntimeMetricSource,
        setup::{init_app_state, init_tracing},
    },
    services::{
        inbound_event_worker::InboundEventWorker, notification_worker::NotificationWorker,
        runtime_metrics::RuntimeMetricSampler,
    },
};

#[derive(Debug, PartialEq, Eq)]
enum ProcessCommand {
    Serve,
    CredentialStatus {
        required_version: Option<u32>,
    },
    CredentialRotate,
    KnowledgeModelCheck,
    MeetingErasureRedrive {
        company: open_bots::domain::workflow::CompanyId,
        operation: uuid::Uuid,
        job: uuid::Uuid,
    },
    MeetingCleanupRedrive {
        company: open_bots::domain::workflow::CompanyId,
        meeting: open_bots::entities::meeting::MeetingSessionId,
        job: uuid::Uuid,
    },
    MemorySubject {
        operation: memory_subject::SubjectOperation,
        company: open_bots::domain::workflow::CompanyId,
        subject: open_bots::entities::transport::PrincipalId,
    },
    Help,
}

/// Build the runtime by hand rather than through `#[tokio::main]`, which offers no way to widen
/// the worker stacks -- see `DEFAULT_RUNTIME_THREAD_STACK_BYTES` for why 2 MiB is not enough here.
fn main() -> anyhow::Result<()> {
    dotenv().ok();
    init_tracing();
    match parse_process_command(std::env::args().skip(1))? {
        ProcessCommand::Serve => serve_runtime(),
        ProcessCommand::KnowledgeModelCheck => {
            let directory = open_bots::adapters::embedding::model_directory_from_env();
            println!(
                "{}",
                serde_json::to_string(&open_bots::adapters::embedding::model_check(&directory)?)?
            );
            Ok(())
        }
        ProcessCommand::CredentialStatus { required_version } => {
            operational_runtime()?.block_on(run_credential_status(required_version))
        }
        ProcessCommand::CredentialRotate => {
            operational_runtime()?.block_on(run_credential_rotation())
        }
        ProcessCommand::MeetingErasureRedrive {
            company,
            operation,
            job,
        } => operational_runtime()?.block_on(async {
            let persistence = postgres_persistence().await?;
            let count = persistence
                .redrive_meeting_erasure(company, operation, job)
                .await?;
            println!("{count} failed meeting cleanup jobs scheduled");
            Ok(())
        }),
        ProcessCommand::MeetingCleanupRedrive {
            company,
            meeting,
            job,
        } => operational_runtime()?.block_on(async {
            let persistence = postgres_persistence().await?;
            persistence
                .redrive_meeting_cleanup(company, meeting, job)
                .await?;
            println!("1 failed meeting cleanup job scheduled");
            Ok(())
        }),
        ProcessCommand::MemorySubject {
            operation,
            company,
            subject,
        } => operational_runtime()?.block_on(async {
            let persistence = postgres_persistence().await?;
            memory_subject::run(&persistence, operation, company, subject).await
        }),
        ProcessCommand::Help => {
            println!("{}", command_usage());
            Ok(())
        }
    }
}

fn serve_runtime() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(runtime_thread_stack_bytes_from_env())
        .build()?;
    let result = runtime.block_on(serve());
    // A native call can outlive cooperative cancellation; Runtime::drop must not wait forever.
    runtime.shutdown_timeout(Duration::from_secs(1));
    result
}

fn operational_runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

fn parse_process_command(args: impl IntoIterator<Item = String>) -> anyhow::Result<ProcessCommand> {
    let args = args.into_iter().collect::<Vec<_>>();
    match args.as_slice() {
        [] => Ok(ProcessCommand::Serve),
        [help] if help == "--help" || help == "-h" => Ok(ProcessCommand::Help),
        [credentials, status] if credentials == "credentials" && status == "status" => {
            Ok(ProcessCommand::CredentialStatus {
                required_version: None,
            })
        }
        [credentials, status, require, version]
            if credentials == "credentials"
                && status == "status"
                && require == "--require-version" =>
        {
            let required_version = parse_required_version(version)?;
            Ok(ProcessCommand::CredentialStatus {
                required_version: Some(required_version),
            })
        }
        [knowledge, check] if knowledge == "knowledge" && check == "model-check" => {
            Ok(ProcessCommand::KnowledgeModelCheck)
        }
        [
            memory,
            subject_word,
            operation,
            company_flag,
            company,
            subject_flag,
            subject,
        ] if memory == "memory"
            && subject_word == "subject"
            && company_flag == "--company"
            && subject_flag == "--subject" =>
        {
            let operation = match operation.as_str() {
                "list" => memory_subject::SubjectOperation::List,
                "purge" => memory_subject::SubjectOperation::Purge,
                _ => anyhow::bail!("{}", command_usage()),
            };
            Ok(ProcessCommand::MemorySubject {
                operation,
                company: open_bots::domain::workflow::CompanyId::new(
                    company.parse::<uuid::Uuid>()?,
                ),
                subject: open_bots::entities::transport::PrincipalId::new(
                    subject.parse::<uuid::Uuid>()?,
                ),
            })
        }
        [meetings, redrive, company, operation, job]
            if meetings == "meetings" && redrive == "redrive" =>
        {
            Ok(ProcessCommand::MeetingErasureRedrive {
                company: open_bots::domain::workflow::CompanyId::new(company.parse()?),
                operation: operation.parse()?,
                job: job.parse()?,
            })
        }
        [meetings, command, company, meeting, job]
            if meetings == "meetings" && command == "redrive-cleanup" =>
        {
            Ok(ProcessCommand::MeetingCleanupRedrive {
                company: open_bots::domain::workflow::CompanyId::new(company.parse()?),
                meeting: open_bots::entities::meeting::MeetingSessionId::new(meeting.parse()?),
                job: job.parse()?,
            })
        }
        [credentials, rotate] if credentials == "credentials" && rotate == "rotate" => {
            Ok(ProcessCommand::CredentialRotate)
        }
        _ => anyhow::bail!("Invalid command.\n\n{}", command_usage()),
    }
}

fn parse_required_version(value: &str) -> anyhow::Result<u32> {
    let version = value
        .parse::<u32>()
        .map_err(|_| anyhow::anyhow!("--require-version must be a positive integer"))?;
    if version == 0 {
        anyhow::bail!("--require-version must be a positive integer");
    }
    Ok(version)
}

fn command_usage() -> &'static str {
    "Usage:\n  open_bots\n  open_bots credentials status [--require-version <N>]\n  open_bots credentials rotate\n  open_bots knowledge model-check\n  open_bots memory subject list --company <UUID> --subject <UUID>\n  open_bots memory subject purge --company <UUID> --subject <UUID>\n  open_bots meetings redrive <COMPANY_UUID> <ERASURE_UUID> <JOB_UUID>\n  open_bots meetings redrive-cleanup <COMPANY_UUID> <MEETING_UUID> <JOB_UUID>"
}

async fn run_credential_status(required_version: Option<u32>) -> anyhow::Result<()> {
    let persistence = postgres_persistence().await?;
    let status = persistence.credential_status().await?;
    println!("{}", serde_json::to_string(&status)?);
    ensure_credential_status(&status, required_version)
}

fn ensure_credential_status(
    status: &open_bots::adapters::persistence::credential_rotation::CredentialStatus,
    required_version: Option<u32>,
) -> anyhow::Result<()> {
    if !status.is_valid() {
        anyhow::bail!("Credential status found malformed or unavailable rows");
    }
    if let Some(required_version) = required_version
        && !status.satisfies_required_version(required_version)
    {
        anyhow::bail!("Credential rows have not converged on required version {required_version}");
    }
    Ok(())
}

async fn run_credential_rotation() -> anyhow::Result<()> {
    let persistence: PostgresPersistence = postgres_persistence().await?;
    let report = persistence.rotate_credentials().await?;
    println!("{}", serde_json::to_string(&report)?);
    if !report.complete {
        anyhow::bail!("Credential rotation did not converge");
    }
    Ok(())
}

/// Every file carrying the "No backward compatibility" note, logged at startup.
const NO_BACKWARD_COMPATIBILITY_NOTES: &[&str] = &[
    "plan/next-level/README.md",
    "plan/next-level/01-workflow-foundation.md",
    "plan/next-level/03-customer-analysis.md",
    "plan/next-level/05-morning-priorities.md",
    "plan/next-level/07-offer-design.md",
    "plan/next-level/09-conversion-and-learning.md",
    "plan/next-level/11-sales-and-feedback.md",
    "plan/next-level/13-market-and-editorial.md",
    "plan/next-level/15-strategy-cycle.md",
    "plan/next-level/17-channel-pilot.md",
    "plan/next-level/19-runtime-setup.md",
    "plan/improve-3d/README.md",
    "plan/external-knowledge-mem/README.md",
    "plan/external-knowledge-mem/01-authority-and-policy.md",
    "plan/external-knowledge-mem/02-oauth-and-connected-apps.md",
    "plan/external-knowledge-mem/03-mcp-and-knowledge.md",
    "plan/external-knowledge-mem/04-memory-and-context.md",
    "plan/external-knowledge-mem/05-personal-saves.md",
    "plan/external-knowledge-mem/06-reviewed-department-saves.md",
    "plan/external-knowledge-mem/07-integration-and-release.md",
    "plan/fix-doop.md",
    "plan/.archive/fix-review-14-12-26/README.md",
    "plan/.archive/fix-review-14-12-26/01-run-diagnostics-and-failure-note.md",
    "plan/.archive/fix-review-14-12-26/02-chat-approval-cards-and-replies.md",
    "plan/.archive/fix-review-14-12-26/03-integration-cards-and-gateways.md",
    "plan/.archive/fix-review-14-12-26/04-rooms-and-thread-composer.md",
    "plan/.archive/fix-review-14-12-26/05-attribution-crm-for-bizi44.md",
    "plan/.archive/fix-review-14-12-26/06-sandbox-plan-06-gaps.md",
    "plan/.archive/mcp-idempotency-key/README.md",
    "plan/fix-chat-reply-reconciliation.md",
    "plan/fix-slack-modal-trigger-window.md",
    "plan/.archive/company-workflow-templates/README.md",
    "plan/.archive/workflow-visualisation/README.md",
    "plan/todo.md",
    "plan/fix-full-suite/README.md",
    "plan/.archive/fix-gmail/README.md",
    "plan/.archive/fix-gmail/01-search-contract.md",
    "plan/.archive/fix-gmail/02-gemini-replies.md",
    "plan/.archive/fix-gmail/03-mailbox-selection.md",
    "plan/.archive/fix-gmail/04-rerun-classification.md",
    "plan/.archive/gmail/README.md",
    "plan/.archive/gmail/01-connector-and-oauth.md",
    "plan/.archive/gmail/02-connection-and-tool-access.md",
    "plan/.archive/gmail/03-read-and-draft.md",
    "plan/.archive/gmail/04-calendar.md",
    "plan/.archive/gmail/05-replacement-and-verification.md",
    "plan/.archive/google-sheets/README.md",
    "plan/improve-scaling/README.md",
    "plan/.archive/fix-review-16-12-26/README.md",
    "plan/.archive/fix-review-16-12-26/COORDINATION.md",
    "plan/.archive/fix-review-16-12-26/fix-01-learning-trust-boundary.md",
    "plan/.archive/fix-review-16-12-26/fix-02-levels-folds-and-skills.md",
    "plan/.archive/fix-review-16-12-26/fix-03-learning-ui-and-copy.md",
    "plan/.archive/fix-review-16-12-26/fix-04-blueprint-and-retention-seams.md",
    "plan/.archive/fix-review-16-12-26/fix-05-mcp-idempotency-key.md",
    "plan/.archive/agent-builder-debugging/README.md",
    "plan/.archive/agent-builder-debugging/01-blueprint-format-for-the-model.md",
    "plan/.archive/agent-builder-debugging/02-step-tool-calls.md",
    "plan/.archive/agent-builder-debugging/03-run-diagnostics-tool.md",
    "plan/.archive/agent-builder-debugging/04-failure-note-in-thread.md",
    "plan/.archive/feedback-learning/README.md",
    "plan/.archive/feedback-learning/01-learning-records-and-prompt-layers.md",
    "plan/.archive/feedback-learning/02-capturing-feedback.md",
    "plan/.archive/feedback-learning/03-analysis-review-and-auto-apply.md",
    "plan/.archive/feedback-learning/04-versioned-skills-on-every-layer.md",
    "plan/.archive/feedback-learning/05-folding-and-effectiveness.md",
    "plan/.archive/feedback-learning/06-integration-and-release.md",
    "plan/.archive/cloudroom-harness/README.md",
    "plan/.archive/workflow-foundation/09-authoring-and-operations-ui.md",
    "plan/.archive/workflow-foundation/README.md",
    "AGENTS.md",
    "src/adapters/persistence/AGENTS.md",
    "plan/.archive/fix-01-run-agent-query/01-agent-run-filter.md",
    "plan/.archive/fix-01-run-agent-query/02-query-plan-evidence-and-index.md",
    "plan/.archive/fix-01-run-agent-query/03-slow-read-tripwire-and-release.md",
    "plan/.archive/fix-02-run-child-duplicates/01-top-level-filter.md",
    "plan/.archive/fix-02-run-child-duplicates/02-child-rollup-on-parent.md",
    "plan/.archive/fix-02-run-child-duplicates/03-verification-and-release.md",
    "plan/.archive/fix-03-run-board-finished-columns/01-run-finished-at.md",
    "plan/.archive/fix-03-run-board-finished-columns/02-bounded-board-read.md",
    "plan/.archive/fix-03-run-board-finished-columns/03-truncation-signal-and-release.md",
    "plan/.archive/new-board-view/README.md",
    "plan/.archive/new-board-view/01-board-view-and-layout.md",
    "plan/.archive/new-board-view/02-filters-and-entry-points.md",
    "plan/.archive/new-board-view/03-live-updates.md",
    "plan/.archive/new-board-view/04-runs-in-navigation.md",
    "plan/.archive/new-board-view/05-verification-and-release.md",
    "plan/.archive/01-knowledge-access-levels/README.md",
    "plan/.archive/01-knowledge-access-levels/01-access-levels-and-member-levels.md",
    "plan/.archive/01-knowledge-access-levels/02-knowledge-library-and-indexing.md",
    "plan/.archive/01-knowledge-access-levels/03-run-levels-history-and-egress.md",
    "plan/.archive/01-knowledge-access-levels/04-knowledge-search-tool.md",
    "plan/.archive/01-knowledge-access-levels/05-read-paths-ui-and-notifications.md",
    "plan/.archive/01-knowledge-access-levels/06-integration-and-verification.md",
    "plan/.archive/02-autonomous-agent/01-capability-contracts-and-storage.md",
    "plan/.archive/02-autonomous-agent/02-agent-publication-and-skills.md",
    "plan/.archive/02-autonomous-agent/03-workflow-references-and-run-snapshots.md",
    "plan/.archive/02-autonomous-agent/04-tool-dispatch-and-live-authority.md",
    "plan/.archive/02-autonomous-agent/05-provisioning-children-and-samples.md",
    "plan/.archive/02-autonomous-agent/06-authoring-and-operations.md",
    "plan/.archive/02-autonomous-agent/07-integration-and-verification.md",
    "plan/.archive/03-channel-handles-send/01-contracts-and-response-ownership.md",
    "plan/.archive/03-channel-handles-send/02-terminal-outcomes-and-no-reply.md",
    "plan/.archive/03-channel-handles-send/03-durable-response-intents.md",
    "plan/.archive/03-channel-handles-send/04-channel-publication-and-delivery.md",
    "plan/.archive/03-channel-handles-send/05-human-input-and-continuations.md",
    "plan/.archive/03-channel-handles-send/06-authoring-observability-and-operations.md",
    "plan/.archive/03-channel-handles-send/07-integration-and-verification.md",
    "plan/.archive/04-autonomous-agent-history/01-contracts-and-conversation-identity.md",
    "plan/.archive/04-autonomous-agent-history/02-durable-exchanges-and-completion.md",
    "plan/.archive/04-autonomous-agent-history/03-turn-ordering-and-recovery.md",
    "plan/.archive/04-autonomous-agent-history/04-automatic-context-and-frozen-preparation.md",
    "plan/.archive/04-autonomous-agent-history/05-callers-continuations-and-channel-integration.md",
    "plan/.archive/04-autonomous-agent-history/06-history-views-retention-and-operations.md",
    "plan/.archive/04-autonomous-agent-history/07-integration-and-verification.md",
    "plan/.archive/agent-workflow-call/README.md",
    "plan/.archive/agent-workflow-call/01-contracts-and-authority.md",
    "plan/.archive/agent-workflow-call/02-target-snapshots-and-dependency-scopes.md",
    "plan/.archive/agent-workflow-call/03-child-execution-and-agent-continuation.md",
    "plan/.archive/agent-workflow-call/04-response-ownership-and-review.md",
    "plan/.archive/agent-workflow-call/05-authoring-inspection-and-samples.md",
    "plan/.archive/agent-workflow-call/06-integration-and-final-verification.md",
    "plan/.archive/departments/01-departments/README.md",
    "plan/.archive/departments/01-departments/01-departments-and-membership.md",
    "plan/.archive/departments/01-departments/02-desks-ownership-and-access.md",
    "plan/.archive/departments/01-departments/03-leads-and-coordination.md",
    "plan/.archive/departments/01-departments/04-ui-and-docs.md",
    "plan/.archive/departments/01-departments/05-integration-and-final-verification.md",
    "plan/.archive/departments/02-workflow-roles/README.md",
    "plan/.archive/departments/02-workflow-roles/01-role-references-and-publication.md",
    "plan/.archive/departments/02-workflow-roles/02-admission-resolution-and-snapshots.md",
    "plan/.archive/departments/02-workflow-roles/03-reviewers-and-ui.md",
    "plan/.archive/departments/02-workflow-roles/04-escalation-and-reassignment.md",
    "plan/.archive/departments/02-workflow-roles/05-integration-and-final-verification.md",
    "plan/.archive/departments/03-principal-addresses/README.md",
    "plan/.archive/departments/03-principal-addresses/01-unified-addresses.md",
    "plan/.archive/departments/03-principal-addresses/02-direct-threads-and-bindings.md",
    "plan/.archive/departments/03-principal-addresses/03-agent-default-binding-and-relay.md",
    "plan/.archive/departments/03-principal-addresses/04-integration-and-final-verification.md",
    "plan/.archive/departments/04-root-unit/README.md",
    "plan/.archive/departments/04-root-unit/01-root-department-and-membership.md",
    "plan/.archive/departments/04-root-unit/02-access-modes.md",
    "plan/.archive/departments/04-root-unit/03-integration-and-final-verification.md",
    "plan/.archive/departments/05-scopes/README.md",
    "plan/.archive/departments/05-scopes/01-unit-and-principal-namespaces.md",
    "plan/.archive/departments/05-scopes/02-scope-resolution-and-tools.md",
    "plan/.archive/departments/05-scopes/03-knowledge-scopes.md",
    "plan/.archive/departments/05-scopes/04-integration-and-final-verification.md",
    "plan/.archive/departments/06-delegated-administration/README.md",
    "plan/.archive/departments/06-delegated-administration/01-predicate-and-owners.md",
    "plan/.archive/departments/06-delegated-administration/02-routes-ui-and-audit.md",
    "plan/.archive/departments/06-delegated-administration/03-integration-and-final-verification.md",
    "plan/.archive/departments/07-unit-resources/README.md",
    "plan/.archive/departments/07-unit-resources/01-ownership-and-selection.md",
    "plan/.archive/departments/07-unit-resources/02-models-budgets-and-usage.md",
    "plan/.archive/departments/07-unit-resources/03-integration-and-final-verification.md",
    "plan/.archive/departments/08-goals/README.md",
    "plan/.archive/departments/08-goals/01-sponsor-role-and-escalation-default.md",
    "plan/.archive/departments/08-goals/02-unit-lifecycle.md",
    "plan/.archive/departments/08-goals/03-goal-units-and-tracking.md",
    "plan/.archive/departments/08-goals/04-integration-and-final-verification.md",
    "plan/.archive/departments/09-rooms/README.md",
    "plan/.archive/departments/09-rooms/01-room-membership-and-access.md",
    "plan/.archive/departments/09-rooms/02-mentions-and-addressed-messages.md",
    "plan/.archive/departments/09-rooms/03-agent-turns-and-ordering.md",
    "plan/.archive/departments/09-rooms/04-scopes-budgets-and-lifecycle.md",
    "plan/.archive/departments/09-rooms/05-ui-transport-and-docs.md",
    "plan/.archive/departments/09-rooms/06-integration-and-final-verification.md",
    "plan/.archive/departments/10-blueprints/README.md",
    "plan/.archive/departments/10-blueprints/01-document-and-export.md",
    "plan/.archive/departments/10-blueprints/02-plan-and-diff.md",
    "plan/.archive/departments/10-blueprints/03-apply.md",
    "plan/.archive/departments/10-blueprints/04-procedures-bindings-and-schedules.md",
    "plan/.archive/departments/10-blueprints/05-builder-agent-and-approval.md",
    "plan/.archive/departments/10-blueprints/06-ui-samples-and-docs.md",
    "plan/.archive/departments/10-blueprints/07-integration-and-final-verification.md",
    "plan/.archive/departments/11-access-rules/README.md",
    "plan/.archive/departments/11-access-rules/01-unit-head.md",
    "plan/.archive/departments/11-access-rules/02-agent-home.md",
    "plan/.archive/departments/11-access-rules/03-requests-between-units.md",
    "plan/.archive/departments/11-access-rules/04-authority-corrections.md",
    "plan/.archive/departments/11-access-rules/05-integration-and-final-verification.md",
    "plan/.archive/departments/12-relay-levels/README.md",
    "plan/.archive/departments/12-relay-levels/01-carried-level.md",
    "plan/.archive/departments/12-relay-levels/02-integration-and-final-verification.md",
    "plan/.archive/ui-department/README.md",
    "plan/.archive/ui-department/01-read-models-and-authority.md",
    "plan/.archive/ui-department/02-map-and-directory.md",
    "plan/.archive/ui-department/03-department-detail.md",
    "plan/.archive/ui-department/04-integration-and-verification.md",
    "plan/.archive/building-3d/README.md",
    "plan/.archive/building-3d/01-building-model-and-reads.md",
    "plan/.archive/building-3d/02-scene-and-navigation.md",
    "plan/.archive/building-3d/03-live-updates-and-movement.md",
    "plan/.archive/building-3d/04-integration-and-verification.md",
    "plan/.archive/building-3d/05-review-fixes.md",
    "plan/.archive/blueprint-integration-portability/README.md",
    "plan/.archive/blueprint-integration-portability/01-http-connection-slugs-and-grants.md",
    "plan/.archive/blueprint-integration-portability/02-blueprint-slot-bindings-and-operations.md",
    "plan/.archive/blueprint-integration-portability/03-integration-and-verification.md",
    "plan/.archive/builder-workflow/README.md",
    "plan/.archive/builder-workflow/01-company-toggle.md",
    "plan/.archive/builder-workflow/02-agent-procedure-guardrails-and-paused-bindings.md",
    "plan/.archive/builder-workflow/03-decision-page-review-and-verification.md",
    "plan/.archive/attribution-service/01-application-boundaries-and-contracts.md",
    "plan/.archive/attribution-service/02-independent-application-foundation.md",
    "plan/.archive/attribution-service/03-single-sign-on-and-company-access.md",
    "plan/.archive/attribution-service/04-merchant-setup-and-api-credentials.md",
    "plan/.archive/attribution-service/05-links-and-durable-clicks.md",
    "plan/.archive/attribution-service/06-website-tracking-and-checkout-handoff.md",
    "plan/.archive/attribution-service/07-orders-refunds-and-attribution.md",
    "plan/.archive/attribution-service/08-analytics-and-attribution-dashboard.md",
    "plan/.archive/attribution-service/09-operations-retention-and-separate-deployment.md",
    "plan/.archive/attribution-service/10-integration-verification-and-pilot.md",
    "plan/.archive/flexible-tracking-crm/README.md",
    "plan/.archive/flexible-tracking-crm/01-profiles-identifiers-and-tags.md",
    "plan/.archive/flexible-tracking-crm/02-activity-types-and-activities.md",
    "plan/.archive/flexible-tracking-crm/03-stages-and-enrollments.md",
    "plan/.archive/flexible-tracking-crm/04-prospect-links-and-unsubscribe.md",
    "plan/.archive/flexible-tracking-crm/05-segments-and-activity-analytics.md",
    "plan/.archive/flexible-tracking-crm/06-retention-erasure-and-final-verification.md",
    "plan/.archive/cloudroom-local/README.md",
    "plan/.archive/cloudroom-local/01-contracts-and-cloudroom-compatibility.md",
    "plan/.archive/cloudroom-local/02-company-machines-and-pairing.md",
    "plan/.archive/cloudroom-local/03-outbound-connection-and-durable-protocol.md",
    "plan/.archive/cloudroom-local/04-cloudroom-plugin-and-session-recovery.md",
    "plan/.archive/cloudroom-local/05-openbot-management-and-workflows.md",
    "plan/.archive/cloudroom-local/06-local-setup-and-operations.md",
    "plan/.archive/cloudroom-local/07-integration-and-verification.md",
    "plan/db_improve/05-deferred-until-traffic.md",
    "plan/db_improve/improve-key-credentials.md",
    "plan/db_improve/run-agent-link-table.md",
    "plan/.archive/doop-canvas/README.md",
    "plan/.archive/doop-canvas/01-contracts-and-company-setup.md",
    "plan/.archive/doop-canvas/02-company-mcp-connections.md",
    "plan/.archive/doop-canvas/03-workflow-and-agent-authoring.md",
    "plan/.archive/doop-canvas/04-results-and-human-access.md",
    "plan/.archive/doop-canvas/05-operations-and-lifecycle.md",
    "plan/.archive/doop-canvas/06-integration-and-verification.md",
    "plan/01-eval-sandbox-companies/README.md",
    "plan/01-eval-sandbox-companies/01-sandbox-company-model-and-authority.md",
    "plan/01-eval-sandbox-companies/02-runtime-egress-and-worker-wall.md",
    "plan/01-eval-sandbox-companies/03-full-company-cloning-and-stubs.md",
    "plan/01-eval-sandbox-companies/04-editing-promotion-and-teardown.md",
    "plan/01-eval-sandbox-companies/05-integration-and-verification.md",
    "plan/02-company-evals/README.md",
    "plan/02-company-evals/01-contracts-and-scenario-model.md",
    "plan/02-company-evals/02-storage-suite-management-and-capture.md",
    "plan/02-company-evals/03-scripted-company-runner-and-orchestration.md",
    "plan/02-company-evals/04-live-models-and-disposable-integrations.md",
    "plan/02-company-evals/05-graders-trace-checks-and-hard-gates.md",
    "plan/02-company-evals/06-comparisons-authoring-and-promotion.md",
    "plan/02-company-evals/07-verification-and-operations.md",
    "plan/.archive/03-workplace-messaging/README.md",
    "plan/.archive/03-workplace-messaging/01-chat-transport-kit-and-interactive-cards.md",
    "plan/.archive/03-workplace-messaging/02-slack-adapter-and-interactive-approvals.md",
    "plan/.archive/03-workplace-messaging/03-microsoft-teams-adapter.md",
    "plan/.archive/03-workplace-messaging/04-whatsapp-business-adapter.md",
    "plan/.archive/03-workplace-messaging/05-integration-verification-and-operations.md",
    "plan/04-enterprise-identity-and-audit/README.md",
    "plan/04-enterprise-identity-and-audit/01-oidc-sso-and-domain-enforcement.md",
    "plan/04-enterprise-identity-and-audit/02-scim-2-directory-provisioning-and-handover.md",
    "plan/04-enterprise-identity-and-audit/03-unified-organization-audit-log.md",
    "plan/04-enterprise-identity-and-audit/04-audit-export-and-siem-forwarding.md",
    "plan/04-enterprise-identity-and-audit/05-integration-verification-and-operations.md",
    "plan/.archive/05-saas-integration-catalog/README.md",
    "plan/.archive/05-saas-integration-catalog/01-declarative-oauth-and-connector-registry.md",
    "plan/.archive/05-saas-integration-catalog/02-managed-catalog-and-external-gateway-bridges.md",
    "plan/.archive/05-saas-integration-catalog/03-openapi-and-graphql-tool-generator.md",
    "plan/.archive/05-saas-integration-catalog/04-in-chat-connect-cards-and-authoring-ui.md",
    "plan/.archive/05-saas-integration-catalog/05-integration-verification-and-operations.md",
    "plan/06-sandboxed-bot-computers/README.md",
    "plan/06-sandboxed-bot-computers/01-sandbox-runtime-port-and-isolation-contract.md",
    "plan/06-sandboxed-bot-computers/02-browser-shell-and-file-workflow-steps.md",
    "plan/06-sandboxed-bot-computers/03-live-viewer-and-human-takeover-gates.md",
    "plan/06-sandboxed-bot-computers/04-teach-by-watching-skill-recorder.md",
    "plan/06-sandboxed-bot-computers/05-integration-verification-and-operations.md",
    "plan/.archive/07-external-event-triggers/README.md",
    "plan/.archive/07-external-event-triggers/01-unified-trigger-contracts-and-admission-spine.md",
    "plan/.archive/07-external-event-triggers/02-signed-inbound-webhook-endpoints.md",
    "plan/.archive/07-external-event-triggers/03-diff-gated-change-watchers.md",
    "plan/.archive/07-external-event-triggers/04-authoring-ui-testing-and-observability.md",
    "plan/.archive/07-external-event-triggers/05-integration-verification-and-operations.md",
    "plan/08-meeting-bots/README.md",
    "plan/08-meeting-bots/01-meeting-bot-contracts-consent-and-provider-port.md",
    "plan/08-meeting-bots/02-calendar-auto-join-and-manual-dispatch.md",
    "plan/08-meeting-bots/03-transcript-ingestion-and-workflow-handoff.md",
    "plan/08-meeting-bots/04-ui-governance-and-deletion-lifecycle.md",
    "plan/08-meeting-bots/05-integration-verification-and-operations.md",
    "plan/.archive/fix-commits/01-56f108ab-workplace-messaging.md",
    "plan/.archive/fix-commits/02-4db92462-saas-integration-catalog.md",
    "plan/.archive/fix-commits/03-8e73f7f0-external-event-triggers.md",
    "plan/.archive/fix-commits/COORDINATION.md",
    "plan/.archive/fix-connections/01-chat-approval-cards-and-agent-replies.md",
    "plan/.archive/fix-connections/02-gateway-bridges-mcp-directory-and-connect-cards.md",
    "plan/.archive/fix-connections/03-change-watcher-skip-items.md",
    "plan/.archive/fix-connections/COORDINATION.md",
    "plan/.archive/fix-app/README.md",
    "plan/.archive/fix-app/01-identity-and-ownership.md",
    "plan/.archive/fix-app/02-silent-stalls.md",
    "plan/.archive/fix-app/03-workflow-database-guards.md",
    "plan/.archive/fix-app/04-authorization-in-application.md",
    "plan/.archive/fix-app/05-tenant-integrity.md",
    "plan/.archive/fix-app/06-workflow-storage-growth.md",
    "plan/.archive/fix-app/07-application-layering.md",
    "plan/.archive/fix-app/08-schema-cleanup.md",
    "plan/.archive/fix-file-access/README.md",
    "plan/.archive/fix-file-access/01-resource-ownership-and-policy.md",
    "plan/.archive/fix-file-access/02-media-authorization-and-caching.md",
    "plan/.archive/fix-file-access/03-rendering-and-export.md",
    "plan/.archive/fix-file-access/04-verification-and-deployment.md",
    "plan/.archive/memory-service/README.md",
    "plan/.archive/memory-service/01-service-boundaries-and-contracts.md",
    "plan/.archive/memory-service/02-rust-application-and-storage.md",
    "plan/.archive/memory-service/03-retrieval-and-context.md",
    "plan/.archive/memory-service/04-observation-generation.md",
    "plan/.archive/memory-service/05-openbot-integration.md",
    "plan/.archive/memory-service/06-operations-and-verification.md",
    "plan/.archive/memory-service/implementation-decisions.md",
    "plan/.archive/slack-integration/README.md",
    "plan/standard-operating-procedures/README.md",
    "plan/standard-operating-procedures/01-shared-contracts-and-workflow-integration.md",
    "plan/standard-operating-procedures/02-guidance-and-authoring.md",
    "plan/standard-operating-procedures/03-verification-and-evidence.md",
    "plan/standard-operating-procedures/04-coordination-and-handoffs.md",
    "plan/standard-operating-procedures/05-flow-measures-and-capacity.md",
    "plan/standard-operating-procedures/06-debriefs-and-improvement-backlog.md",
    "plan/standard-operating-procedures/07-controlled-improvement-experiments.md",
    "plan/standard-operating-procedures/08-integration-verification-and-release.md",
    "plan/.archive/vault-google/README.md",
    "plan/.archive/vault-google/01-contracts-and-ownership.md",
    "plan/.archive/vault-google/02-vault-storage-and-management.md",
    "plan/.archive/vault-google/03-connection-bindings-and-authority.md",
    "plan/.archive/vault-google/04-google-authorization.md",
    "plan/.archive/vault-google/05-token-resolution-and-refresh.md",
    "plan/.archive/vault-google/06-workflow-integration-and-authoring.md",
    "plan/.archive/vault-google/07-integration-verification-and-operations.md",
];

async fn serve() -> anyhow::Result<()> {
    // Logged before migrations run, so it is visible when one fails against existing data.
    warn!(
        notes = ?NO_BACKWARD_COMPATIBILITY_NOTES,
        "No backward compatibility: schema and persisted data are not migrated across releases. \
         The schema is a single init migration edited in place, so an existing database whose \
         recorded migrations or checksum no longer match must be reset. When compatibility is required, \
         freeze the init schema, reinstate follow-up migrations, and remove this warning and the \
         listed notes."
    );
    let open_bots::infra::setup::Application {
        http: app_state,
        workers,
    } = init_app_state().await?;
    let mcp_use_cases = app_state.mcp_use_cases.clone();
    let inbound_event_worker: Arc<InboundEventWorker> = workers.inbound_events;
    let notification_worker: Arc<NotificationWorker> = workers.notifications;
    let workflow = workers.workflow;
    let delivery_worker = workers.deliveries;
    let reconcile_worker = workers.reconcile;
    let smtp_server = workers.smtp;

    // Create broadcast channel for background worker graceful shutdown
    let (shutdown_tx, shutdown_rx) = tokio::sync::broadcast::channel(1);
    // The workflow loops take a cancellation token; one bridge turns the broadcast into it.
    let workflow_shutdown = tokio_util::sync::CancellationToken::new();
    let mut workflow_bridge_handle = {
        let token = workflow_shutdown.clone();
        let mut stop = shutdown_tx.subscribe();
        tokio::spawn(async move {
            let _ = stop.recv().await;
            token.cancel();
        })
    };
    let mut knowledge_shutdown_handle =
        supervise_knowledge_shutdown(app_state.knowledge.clone(), shutdown_tx.subscribe());
    let mut local_machine_shutdown_handle = supervise_local_machine_shutdown(
        app_state.local_machine_connections.clone(),
        shutdown_tx.subscribe(),
    );
    let mut workflow_handles = workflow.spawn(&workflow_shutdown);
    workflow_handles.extend(open_bots::infra::setup::spawn_meeting_workers(
        workers.meetings,
        workers.meeting_runtime,
        workers.meeting_operations,
        &workflow_shutdown,
    ));
    if let Some(attribution) = workers.attribution {
        let stop = workflow_shutdown.clone();
        workflow_handles.push((
            "attribution lifecycle",
            tokio::spawn(open_bots::adapters::http::attribution::worker::run(
                attribution,
                stop,
            )),
        ));
    }

    // The runtime panel samples the workflow worker slots and the jobs they hold (p08 D4.8).
    let runtime_source = LinuxRuntimeMetricSource::new(
        app_state.runtime_identity.clone(),
        workflow.active_jobs(),
        workflow.slots(),
    );
    let runtime_sampler =
        RuntimeMetricSampler::new(app_state.runtime_metrics.clone(), runtime_source);
    let mut runtime_sampler_handle = tokio::spawn(runtime_sampler.run(shutdown_rx.resubscribe()));
    let mut session_cleanup_handle = tokio::spawn(
        app_state
            .sessions
            .clone()
            .run_cleanup(shutdown_rx.resubscribe()),
    );

    let mut inbound_event_worker_handle =
        tokio::spawn(inbound_event_worker.run(shutdown_rx.resubscribe()));
    let mut notification_worker_handle =
        tokio::spawn(notification_worker.run(shutdown_rx.resubscribe()));

    // The delivery queue is drained by its own worker: a delivery outlives the run that produced
    // it, plenty of deliveries have no run behind them at all, and a long agent run must not hold
    // up a queued reply.
    let mut delivery_worker_handle = tokio::spawn(delivery_worker.run(shutdown_rx.resubscribe()));
    let mut reconcile_worker_handle = tokio::spawn(reconcile_worker.run(shutdown_rx.resubscribe()));

    let smtp_handle = tokio::spawn(smtp_server.start_server_loop(shutdown_rx.resubscribe()));

    // Republish committed messages to open mailboxes. It listens on the database rather than
    // in-process because the writer is usually a workflow worker or the SMTP loop above.
    let mailbox_listener_handle = tokio::spawn(run_mailbox_event_listener(
        app_state.db.clone(),
        app_state.events.clone(),
        app_state.inbound_event_wakeups.clone(),
        shutdown_rx.resubscribe(),
    ));

    let app = create_app(app_state);
    let listener = tokio::net::TcpListener::bind("0.0.0.0:3001").await.unwrap();

    info!("Backend listening at {}", &listener.local_addr().unwrap());

    // Serve axum app with graceful shutdown listener
    let mut draining = shutdown_tx.subscribe();
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal(shutdown_tx.clone()))
    .into_future();
    tokio::pin!(server);

    tokio::select! {
        result = &mut server => result.unwrap(),
        // The mailbox holds SSE streams open for as long as a tab is, and a graceful shutdown waits
        // for every connection to close — so without a deadline one open tab pins the process until
        // the platform loses patience and kills it mid-request. Cutting a stream is harmless: the
        // client reconnects and resumes from its last event id.
        outcome = wait_for_drain_end(&mut draining, second_interrupt(), DRAIN_GRACE) => {
            match outcome {
                DrainOutcome::Forced => {
                    warn!("Second interrupt received; exiting without remaining connections.");
                }
                DrainOutcome::DeadlineReached => {
                    warn!(
                        "Connections still open {}s into the drain; exiting without them.",
                        DRAIN_GRACE.as_secs()
                    );
                }
            }
        }
    }

    // Also covers an HTTP server that ended without a signal: every background owner receives the
    // same stop notification, and the sampler is explicitly joined rather than detached.
    let _ = shutdown_tx.send(());
    if let Err(error) = mcp_use_cases.shutdown().await {
        warn!(error = %error, "MCP shutdown failed");
    }
    let mut smtp_handle = smtp_handle;
    let mut mailbox_listener_handle = mailbox_listener_handle;
    tokio::join!(
        join_background("knowledge indexing", &mut knowledge_shutdown_handle),
        join_background(
            "local machine connections",
            &mut local_machine_shutdown_handle
        ),
        join_background("runtime metric sampler", &mut runtime_sampler_handle),
        join_background("session cleanup", &mut session_cleanup_handle),
        join_background("inbound event worker", &mut inbound_event_worker_handle),
        join_background("notification projector", &mut notification_worker_handle),
        join_background("delivery worker", &mut delivery_worker_handle),
        join_background("chat reconcile sweep", &mut reconcile_worker_handle),
        join_background("SMTP listener", &mut smtp_handle),
        join_background("mailbox listener", &mut mailbox_listener_handle),
        join_background("workflow shutdown bridge", &mut workflow_bridge_handle),
        futures::future::join_all(
            workflow_handles
                .iter_mut()
                .map(|(name, handle)| join_background(name, handle)),
        ),
    );

    Ok(())
}

fn supervise_local_machine_shutdown(
    connections: Arc<
        open_bots::adapters::http::routes::local_machine_connection::LocalMachineConnections,
    >,
    mut shutdown: tokio::sync::broadcast::Receiver<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _ = shutdown.recv().await;
        if connections.shutdown().await.is_err() {
            warn!("Local machine connections exceeded their shutdown drain");
        }
    })
}

fn supervise_knowledge_shutdown(
    knowledge: Arc<open_bots::application::knowledge::KnowledgeLibrary>,
    mut stop: tokio::sync::broadcast::Receiver<()>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let _ = stop.recv().await;
        if let Err(error) = knowledge.shutdown().await {
            warn!(error=%error,"Knowledge indexing shutdown failed");
        }
    })
}

async fn join_background(name: &str, handle: &mut tokio::task::JoinHandle<()>) {
    match timeout(DRAIN_GRACE, &mut *handle).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => warn!(%error, component = name, "Background task ended unexpectedly"),
        Err(_) => {
            warn!(
                component = name,
                "Background task did not stop within drain grace; aborting it"
            );
            handle.abort();
            let _ = handle.await;
        }
    }
}

/// Waits until graceful shutdown has begun, then bounds how long connections may keep draining.
async fn wait_for_drain_end<F>(
    draining: &mut tokio::sync::broadcast::Receiver<()>,
    force_shutdown: F,
    grace: Duration,
) -> DrainOutcome
where
    F: Future<Output = ()>,
{
    let _ = draining.recv().await;

    tokio::select! {
        _ = force_shutdown => DrainOutcome::Forced,
        _ = sleep(grace) => DrainOutcome::DeadlineReached,
    }
}

async fn second_interrupt() {
    tokio::signal::ctrl_c()
        .await
        .expect("failed to listen for a second ctrl+c event");
}

/// Resolves on whichever stop signal arrives first, then tells the background loops to wind down.
///
/// SIGTERM matters as much as ^C here: it is what `docker stop`, Kubernetes, and a bare `kill`
/// send, and without a handler the process dies where it stands — cutting off whatever agent run
/// an HTTP request was holding open.
async fn shutdown_signal(shutdown_tx: tokio::sync::broadcast::Sender<()>) {
    let interrupt = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to listen for ctrl+c event");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("failed to install the SIGTERM handler")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = interrupt => {}
        _ = terminate => {}
    }

    info!("Received termination signal. Triggering graceful shutdown...");
    let _ = shutdown_tx.send(());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::pending;
    use tokio::time::Instant;

    #[test]
    fn operational_subject_commands_validate_ids_before_startup() {
        let company = uuid::Uuid::new_v4();
        let subject = uuid::Uuid::new_v4();
        for (operation, expected) in [
            ("list", memory_subject::SubjectOperation::List),
            ("purge", memory_subject::SubjectOperation::Purge),
        ] {
            let args = [
                "memory",
                "subject",
                operation,
                "--company",
                &company.to_string(),
                "--subject",
                &subject.to_string(),
            ]
            .map(str::to_owned);
            assert_eq!(
                parse_process_command(args).unwrap(),
                ProcessCommand::MemorySubject {
                    operation: expected,
                    company: open_bots::domain::workflow::CompanyId::new(company),
                    subject: open_bots::entities::transport::PrincipalId::new(subject),
                }
            );
        }
        assert!(
            parse_process_command(
                [
                    "memory",
                    "subject",
                    "purge",
                    "--company",
                    "not-a-uuid",
                    "--subject",
                    "not-a-uuid"
                ]
                .map(str::to_owned)
            )
            .is_err()
        );
    }

    #[test]
    fn operational_commands_are_parsed_before_server_startup() {
        assert_eq!(
            parse_process_command(["knowledge", "model-check"].map(str::to_owned)).unwrap(),
            ProcessCommand::KnowledgeModelCheck
        );
        assert_eq!(
            parse_process_command(["credentials".into(), "status".into()]).unwrap(),
            ProcessCommand::CredentialStatus {
                required_version: None
            }
        );
        assert_eq!(
            parse_process_command([
                "credentials".into(),
                "status".into(),
                "--require-version".into(),
                "2".into(),
            ])
            .unwrap(),
            ProcessCommand::CredentialStatus {
                required_version: Some(2)
            }
        );
        assert_eq!(
            parse_process_command(["credentials".into(), "rotate".into()]).unwrap(),
            ProcessCommand::CredentialRotate
        );
    }

    #[test]
    fn operational_command_rejects_zero_and_unknown_arguments() {
        assert!(
            parse_process_command([
                "credentials".into(),
                "status".into(),
                "--require-version".into(),
                "0".into(),
            ])
            .is_err()
        );
        assert!(parse_process_command(["credentials".into(), "unknown".into()]).is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn drain_deadline_expires_when_no_second_interrupt_arrives() {
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::broadcast::channel(1);
        shutdown_tx.send(()).unwrap();
        let started = Instant::now();

        let outcome = wait_for_drain_end(&mut shutdown_rx, pending(), DRAIN_GRACE).await;

        assert_eq!(outcome, DrainOutcome::DeadlineReached);
        assert_eq!(started.elapsed(), DRAIN_GRACE);
    }

    #[tokio::test(start_paused = true)]
    async fn second_interrupt_ends_the_drain_immediately() {
        let (shutdown_tx, mut shutdown_rx) = tokio::sync::broadcast::channel(1);
        shutdown_tx.send(()).unwrap();
        let started = Instant::now();

        let outcome =
            wait_for_drain_end(&mut shutdown_rx, std::future::ready(()), DRAIN_GRACE).await;

        assert_eq!(outcome, DrainOutcome::Forced);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_background_owner_that_ignores_shutdown_is_aborted_inside_the_drain_grace() {
        let mut handle = tokio::spawn(std::future::pending::<()>());
        let started = Instant::now();

        join_background("test owner", &mut handle).await;

        assert!(handle.is_finished());
        assert_eq!(started.elapsed(), DRAIN_GRACE);
    }
}
