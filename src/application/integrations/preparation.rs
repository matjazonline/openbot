use super::*;
use super::{manifests::CALENDAR_MCP_ENDPOINT, renewal::ExecutionCredentials};
use crate::application::services::mcp_client::{
    CalendarDriftReporter, McpPreparation, McpPreparationFailure as Failure, McpPreparationResult,
    McpRequestAuthority,
};
use crate::domain::integrations::{
    AccountId, AuthorizationRevision, CredentialGeneration, IntegrationError, IntegrationResult,
};
use async_trait::async_trait;
use std::sync::Arc;

enum Subject {
    Business(Box<BusinessSubject>),
    Configuration(Box<OwnerDiscoveryContext>),
    OwnerSheets(Box<OwnerSheetsSubject>),
}
struct BusinessSubject {
    invocation: AuthorizedInvocation,
    context: ExecutionContext,
}
struct OwnerSheetsSubject {
    owner: VerifiedOwner,
    account: AccountId,
    expected: AuthorizationRevision,
    deadline: chrono::DateTime<chrono::Utc>,
    cancellation: tokio_util::sync::CancellationToken,
}
struct Authority {
    credentials: Arc<dyn ExecutionCredentials>,
    subject: Subject,
    generation: CredentialGeneration,
}

pub(super) async fn check_business_authority(
    credentials: &dyn ExecutionCredentials,
    invocation: &AuthorizedInvocation,
    context: &ExecutionContext,
    generation: CredentialGeneration,
) -> IntegrationResult<()> {
    credentials
        .check_generation(invocation, context, generation)
        .await?;
    if context.cancellation.is_cancelled() || invocation.deadline <= chrono::Utc::now() {
        return Err(IntegrationError::Denied);
    }
    Ok(())
}

pub(crate) fn business(
    credentials: Arc<dyn ExecutionCredentials>,
    i: &AuthorizedInvocation,
    c: &ExecutionContext,
    generation: CredentialGeneration,
) -> McpPreparation {
    let authority = Arc::new(Authority {
        credentials,
        subject: Subject::Business(Box::new(BusinessSubject {
            invocation: i.clone(),
            context: c.clone(),
        })),
        generation,
    });
    let preparation = McpPreparation::new(i.deadline, c.cancellation.clone(), authority.clone());
    if i.authorization.destination.as_str() == CALENDAR_MCP_ENDPOINT {
        preparation.with_calendar_drift(authority)
    } else {
        preparation
    }
}
pub(super) fn configuration(
    credentials: Arc<dyn ExecutionCredentials>,
    c: &OwnerDiscoveryContext,
    generation: CredentialGeneration,
) -> McpPreparation {
    McpPreparation::new(
        c.deadline,
        c.cancellation.clone(),
        Arc::new(Authority {
            credentials,
            subject: Subject::Configuration(Box::new(c.clone())),
            generation,
        }),
    )
}
pub(super) fn owner_sheets(
    credentials: Arc<dyn ExecutionCredentials>,
    owner: &VerifiedOwner,
    account: AccountId,
    expected: AuthorizationRevision,
    work: &ConnectWork,
    generation: CredentialGeneration,
) -> McpPreparation {
    McpPreparation::new(
        work.deadline,
        work.cancellation.clone(),
        Arc::new(Authority {
            credentials,
            subject: Subject::OwnerSheets(Box::new(OwnerSheetsSubject {
                owner: owner.clone(),
                account,
                expected,
                deadline: work.deadline,
                cancellation: work.cancellation.clone(),
            })),
            generation,
        }),
    )
}
#[async_trait]
impl CalendarDriftReporter for Authority {
    async fn record_drift(&self) -> McpPreparationResult<()> {
        let Subject::Business(subject) = &self.subject else {
            return Err(Failure::Denied);
        };
        self.credentials
            .calendar_owner_drift(&subject.invocation, &subject.context, self.generation)
            .await
            .map_err(|_| Failure::Denied)
    }
}

#[async_trait]
impl McpRequestAuthority for Authority {
    async fn check(&self) -> McpPreparationResult<()> {
        let result = match &self.subject {
            Subject::Business(subject) => {
                check_business_authority(
                    self.credentials.as_ref(),
                    &subject.invocation,
                    &subject.context,
                    self.generation,
                )
                .await
            }
            Subject::Configuration(c) => {
                self.credentials
                    .check_configuration(c, self.generation)
                    .await
            }
            Subject::OwnerSheets(subject) => {
                if subject.cancellation.is_cancelled() || subject.deadline <= chrono::Utc::now() {
                    Err(IntegrationError::Denied)
                } else {
                    self.credentials
                        .check_owner_sheets_generation(
                            &subject.owner,
                            subject.account,
                            subject.expected,
                            self.generation,
                        )
                        .await
                }
            }
        };
        result.map_err(|error| match error {
            IntegrationError::Conflict => Failure::Changed,
            IntegrationError::Unavailable | IntegrationError::Storage => Failure::Unavailable,
            _ => Failure::Denied,
        })
    }
}
