use super::*;
use crate::{
    application::integrations::choices::BindingStatusRequest,
    domain::integrations::authority::CredentialSource, entities::mcp::McpAuth,
};
struct SourceRow {
    destination: ApprovedDestination,
    revision: i64,
    binding: HostBinding,
    reference: Option<IntegrationReference>,
}
async fn source_on(
    tx: &mut Transaction<'_, Postgres>,
    target: BindingTarget,
) -> AppResult<SourceRow> {
    match target.kind {
        BindingKind::Http => {
            let c = crate::adapters::persistence::workflow::http::connection_on(
                tx,
                CompanyId::new(target.company),
                target.connection,
            )
            .await?
            .ok_or_else(denied)?;
            Ok(SourceRow {
                destination: ApprovedDestination::parse(c.origin.as_str())?,
                revision: c.revision,
                binding: binding(target.company, target.connection, target.kind),
                reference: match c.credential_source {
                    CredentialSource::Integration(reference) => Some(reference),
                    _ => None,
                },
            })
        }
        BindingKind::Mcp => {
            let c = crate::adapters::persistence::mcp::connection_on(
                tx,
                target.company,
                target.connection,
            )
            .await?
            .ok_or_else(denied)?;
            Ok(SourceRow {
                destination: ApprovedDestination::parse(c.endpoint.as_str())?,
                revision: c.revision,
                binding: mcp_binding(&c),
                reference: match c.auth {
                    McpAuth::Integration(reference) => Some(reference),
                    _ => None,
                },
            })
        }
    }
}
impl PostgresIntegrationBindings {
    pub(super) async fn inspect_source(
        &self,
        actor: Uuid,
        target: BindingTarget,
    ) -> AppResult<BindingSourceInfo> {
        let mut tx = self.persistence.pool().begin().await?;
        sqlx::query("SET LOCAL lock_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        users_on(&mut tx, vec![actor]).await?;
        // Reading a connection's credential source is its configuration: its unit manager's.
        crate::adapters::persistence::unit_resources::authorize_resource_on(
            &mut tx,
            WorkflowActor::authenticated(actor)?,
            CompanyId::new(target.company),
            target.kind.unit_resource(),
            target.connection,
        )
        .await?;
        let current = source_on(&mut tx, target).await?;
        let source = match &current.reference {
            None => CurrentCredentialSource::Owned,
            Some(reference) => CurrentCredentialSource::Vault {
                account: reference.account,
                status: self
                    .vault
                    .binding_status(BindingStatusRequest {
                        reference,
                        client: &client_namespace(),
                        scope: &company_binding(target.company),
                        binding: &current.binding,
                    })
                    .await?,
            },
        };
        let google_setup = if target.kind == BindingKind::Mcp {
            if let Some(setup) =
                super::super::mcp::google_setup::on(&mut tx, target.company, target.connection)
                    .await?
            {
                let reviewed_sheets =
                    if crate::application::integrations::manifests::is_sheets_mcp_app(&setup.app) {
                        super::super::mcp::google_setup::sheet_grants_on(
                            &mut tx,
                            target.company,
                            target.connection,
                        )
                        .await?
                    } else {
                        Vec::new()
                    };
                Some(GoogleSetupInfo {
                    reconfirm_pending: setup.phase == GoogleSetupPhase::Reviewed
                        && setup.proposal.is_none(),
                    app: setup.app,
                    phase: setup.phase,
                    reviewed_sheets,
                })
            } else {
                None
            }
        } else {
            None
        };
        tx.rollback().await?;
        Ok(BindingSourceInfo {
            target,
            destination: current.destination,
            revision: current.revision,
            source,
            google_setup,
        })
    }
}
