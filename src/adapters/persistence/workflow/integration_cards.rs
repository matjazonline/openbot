//! Durable parking & recipient-pinned binding lookup for `integration.request_connect` and
//! `integration.request_secret` workflow steps (FXC-P02 D1).
//!
//! All state transitions commit in a single transaction:
//! - recipient membership, app catalog, HTTPS origin, optional proposal, and deadline validation
//! - canonical in-app `messages` row (`role = 'system'`, `interactive_prompt` JSONB) filed on the
//!   recipient's direct `AddressTarget::Principal` thread
//! - `workflow_waits` (`reason = 'event'`) + `workflow_integration_card_waits` pinning recipient
//!   and every card link parameter
//! - optional verified exclusive Slack and/or Teams DM `message_deliveries` (suppressed when
//!   `workflow_runs.delivery_policy = 'in_app_only'`).

use std::str::FromStr;

use chrono::{DateTime, Duration, Utc};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::*;
use crate::{
    application::{
        integrations::catalog::mcp_directory::validate_https_public_origin,
        workflow::{
            activation::*,
            decisions::{DecisionNotices, IntegrationCardChatDelivery},
            waits::{
                CardWaitMatch, INTEGRATION_CONNECTED_EVENT, INTEGRATION_SECRET_SAVED_EVENT,
                IntegrationCardWaitBinding, ParkedIntegrationCard, ParkedWorkflow,
            },
        },
    },
    domain::{
        entities::{
            address::AddressTarget,
            transport::{
                ChannelBindingId, ConnectAppCardSpec, ExternalConversationKind,
                ExternalEndpointKey, InstallationId, InteractivePrompt, InteractivePromptId,
                RequestSecretCardSpec, TransportKind,
            },
        },
        integrations::{AccountKey, AppId},
        workflow::{CompanyId, ExecutionId, RunId, WaitId, WorkflowBindingId},
    },
};

const DEFAULT_CARD_WAIT_HOURS: i64 = 24;

#[derive(sqlx::FromRow)]
struct CardRunContext {
    company_name: String,
    correlation_id: Uuid,
    delivery_policy: String,
    channel_id: Option<Uuid>,
    principal_id: Option<Uuid>,
    thread_id: Option<Uuid>,
    root_run_id: Uuid,
}

#[derive(sqlx::FromRow)]
struct ExclusiveDmBindingRow {
    binding_id: Uuid,
    channel_id: Uuid,
    installation_id: Uuid,
    transport: String,
    external_endpoint_key: String,
    external_conversation_kind: Option<String>,
    is_origin: bool,
}

#[derive(sqlx::FromRow)]
struct CardWaitBindingRow {
    wait_id: Uuid,
    run_id: Uuid,
    execution_id: Uuid,
    recipient_user_id: Uuid,
    message_id: Uuid,
    prompt_id: Uuid,
    event_name: String,
    correlation: String,
    app_id: String,
    destination: String,
    proposal_id: Option<Uuid>,
    secret_key: Option<String>,
    wait_state: String,
}

enum ParsedCardStep {
    Connect {
        app_slug: String,
        app_display_name: String,
        destination: String,
        recipient_user_id: Uuid,
        proposal_id: Option<Uuid>,
        scopes: Vec<String>,
        deadline: DateTime<Utc>,
    },
    Secret {
        app_slug: String,
        secret_key: String,
        credential_label: String,
        destination: String,
        recipient_user_id: Uuid,
        proposal_id: Option<Uuid>,
        deadline: DateTime<Utc>,
    },
}

async fn settle_invalid(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
) -> AppResult<Option<ParkedIntegrationCard>> {
    pending_recovery::settle(tx, scope, pending_recovery::PendingFailure::InvalidInput).await?;
    Ok(None)
}

fn parse_uuid_field(inputs: &Value, key: &str) -> Option<Uuid> {
    inputs
        .get(key)
        .and_then(Value::as_str)
        .and_then(|s| Uuid::parse_str(s.trim()).ok())
}

fn parse_optional_uuid_field(inputs: &Value, key: &str) -> Result<Option<Uuid>, ()> {
    match inputs.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => Uuid::parse_str(s.trim()).map(Some).map_err(|_| ()),
        Some(_) => Err(()),
    }
}

fn parse_card_scopes(value: Option<&Value>) -> Result<Vec<String>, ()> {
    Ok(match value {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) if items.len() <= 32 => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let s = item.as_str().map(str::trim).ok_or(())?;
                if s.is_empty() || s.len() > 128 {
                    return Err(());
                }
                out.push(s.to_owned());
            }
            out
        }
        Some(_) => return Err(()),
    })
}

fn parse_card_step(
    step_type: &str,
    inputs: &Value,
    notices: &DecisionNotices,
    now: DateTime<Utc>,
    run_deadline: DateTime<Utc>,
) -> Result<ParsedCardStep, ()> {
    let recipient_user_id = parse_uuid_field(inputs, "recipient_user_id").ok_or(())?;
    let proposal_id = parse_optional_uuid_field(inputs, "proposal_id")?;
    let raw_dest = inputs
        .get("destination")
        .and_then(Value::as_str)
        .ok_or(())?;
    use crate::application::integrations::manifests::{
        is_google_mcp, is_google_mcp_app, reserved_google_mcp,
    };
    let reserved = reserved_google_mcp(raw_dest);
    if reserved && (!is_google_mcp(raw_dest) || step_type != "integration.request_connect") {
        return Err(());
    }
    let destination = validate_https_public_origin(raw_dest)
        .map_err(|_| ())?
        .as_str()
        .trim_end_matches('/')
        .to_owned();
    let deadline = match inputs.get("deadline") {
        None | Some(Value::Null) => {
            (now + Duration::hours(DEFAULT_CARD_WAIT_HOURS)).min(run_deadline)
        }
        Some(Value::String(raw)) => DateTime::parse_from_rfc3339(raw)
            .map_err(|_| ())?
            .with_timezone(&Utc)
            .min(run_deadline),
        Some(_) => return Err(()),
    };
    if deadline <= now {
        return Err(());
    }

    match step_type {
        "integration.request_connect" => {
            let raw_app = inputs.get("app").and_then(Value::as_str).ok_or(())?;
            let app_id = AppId::parse(raw_app).map_err(|_| ())?;
            if is_google_mcp_app(&app_id) != reserved
                || crate::application::integrations::manifests::is_sheets_mcp_app(&app_id)
            {
                return Err(());
            }
            let app_display_name = notices.resolve_connect_app(app_id.as_str()).ok_or(())?;
            let scopes = if reserved {
                notices.connect_scopes(&app_id).ok_or(())?
            } else {
                parse_card_scopes(inputs.get("scopes"))?
            };
            // A connect card always installs a company binding proposal: without one the
            // account it returns has no consumer (fix-review D3.2).
            let proposal_id = Some(proposal_id.ok_or(())?);
            Ok(ParsedCardStep::Connect {
                app_slug: app_id.as_str().to_owned(),
                app_display_name,
                destination,
                recipient_user_id,
                proposal_id,
                scopes,
                deadline,
            })
        }
        "integration.request_secret" => {
            let raw_app = inputs.get("app").and_then(Value::as_str).ok_or(())?;
            if !matches!(raw_app, "static-bearer" | "static-api-key") {
                return Err(());
            }
            let app_id = AppId::parse(raw_app).map_err(|_| ())?;
            let raw_key = inputs.get("secret_key").and_then(Value::as_str).ok_or(())?;
            let secret_key = AccountKey::parse(raw_key).map_err(|_| ())?;
            let credential_label = inputs
                .get("credential_label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.len() <= 256)
                .ok_or(())?
                .to_owned();
            Ok(ParsedCardStep::Secret {
                app_slug: app_id.as_str().to_owned(),
                secret_key: secret_key.as_str().to_owned(),
                credential_label,
                destination,
                recipient_user_id,
                proposal_id,
                deadline,
            })
        }
        _ => Err(()),
    }
}

pub(super) async fn park_integration_card_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    notices: &DecisionNotices,
) -> AppResult<Option<ParkedIntegrationCard>> {
    let Some(run) = waits::lock(tx, scope, waits::LockPurpose::Transition).await? else {
        return Ok(None);
    };
    if sandbox_run::is_sandbox_on(tx, scope.company).await? {
        pending_recovery::settle(
            tx,
            scope,
            pending_recovery::PendingFailure::Sandbox(
                crate::app_error::SandboxFailure::CredentialRefused,
            ),
        )
        .await?;
        return Ok(None);
    }
    if let Some(wait) = waits::row(tx, scope, waits::WaitSelection::Execution).await? {
        return Ok(Some(ParkedIntegrationCard {
            parked: ParkedWorkflow {
                wait: WaitId::new(wait.id),
                deadline: wait.deadline,
            },
            external_deliveries_enqueued: false,
        }));
    }
    let now = waits::now(tx).await?;
    if !matches!(run.state.as_str(), "queued" | "running") || run.deadline <= now {
        return Ok(None);
    }
    let binding = admission_binding::read_saved_binding(
        tx,
        scope.company,
        WorkflowBindingId::new(run.binding_id),
        scope.run.as_uuid(),
    )
    .await?;
    let pending_recovery::Pending::Ready(activation) =
        pending_recovery::activate(tx, scope).await?
    else {
        return Ok(None);
    };
    let Some(step_type) = binding
        .bundle()
        .compiled()
        .graph()
        .definition()
        .steps
        .get(&activation.step)
        .map(|step| step.step_type.as_str())
        .filter(|kind| {
            matches!(
                *kind,
                "integration.request_connect" | "integration.request_secret"
            )
        })
    else {
        return Ok(None);
    };

    let Ok(parsed) = parse_card_step(step_type, &activation.inputs, notices, now, run.deadline)
    else {
        return settle_invalid(tx, scope).await;
    };

    let (
        recipient_user_id,
        app_id,
        destination,
        proposal_id,
        secret_key,
        event_name,
        correlation,
        mut deadline,
    ) = match &parsed {
        ParsedCardStep::Connect {
            app_slug,
            destination,
            recipient_user_id,
            proposal_id,
            deadline,
            ..
        } => (
            *recipient_user_id,
            app_slug.as_str(),
            destination.as_str(),
            *proposal_id,
            None,
            INTEGRATION_CONNECTED_EVENT,
            format!(
                "{CONNECT_CARD_CORRELATION_PREFIX}{}",
                scope.execution.as_uuid()
            ),
            *deadline,
        ),
        ParsedCardStep::Secret {
            app_slug,
            secret_key,
            destination,
            recipient_user_id,
            proposal_id,
            deadline,
            ..
        } => (
            *recipient_user_id,
            app_slug.as_str(),
            destination.as_str(),
            *proposal_id,
            Some(secret_key.as_str()),
            INTEGRATION_SECRET_SAVED_EVENT,
            format!(
                "{SECRET_CARD_CORRELATION_PREFIX}{}",
                scope.execution.as_uuid()
            ),
            *deadline,
        ),
    };

    // Recipient must be a verified active person member of this company.
    let recipient_principal_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT principal.id \
           FROM department_members AS member \
           JOIN principals AS principal \
             ON principal.company_id = member.company_id \
            AND principal.user_id = member.root_user_id \
          WHERE member.company_id = $1 \
            AND member.root_user_id = $2 \
            AND principal.kind = 'person' \
          LIMIT 1",
    )
    .bind(scope.company.as_uuid())
    .bind(recipient_user_id)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(recipient_principal_id) = recipient_principal_id else {
        return settle_invalid(tx, scope).await;
    };

    let wait_id = Uuid::new_v4();
    let google = crate::application::integrations::manifests::is_google_mcp(destination);
    if let Some(pid) = proposal_id {
        let valid_proposal = if google {
            let expires = super::google_card::pin_on(
                tx,
                super::google_card::PinRequest {
                    scope,
                    correlation: &correlation,
                    proposal: pid,
                    wait: wait_id,
                    recipient: recipient_user_id,
                    app: app_id,
                    destination,
                },
            )
            .await?;
            expires.map(|expires| {
                deadline = deadline.min(expires);
                pid
            })
        } else {
            sqlx::query_scalar(
                "UPDATE integration_binding_proposals SET expires_at=GREATEST(expires_at,$5)
                 WHERE id=$1 AND company_id=$2 AND app_id=$3 AND rtrim(destination,'/')=$4
                 AND NOT consumed AND google_consent IS NULL AND expires_at>clock_timestamp() RETURNING id",
            ).bind(pid).bind(scope.company.as_uuid()).bind(app_id).bind(destination).bind(deadline)
                .fetch_optional(&mut **tx).await?
        };
        if valid_proposal.is_none() {
            pending_recovery::settle(
                tx,
                scope,
                pending_recovery::PendingFailure::ProposalUnavailable,
            )
            .await?;
            return Ok(None);
        }
    }

    let ctx: CardRunContext = sqlx::query_as(
        "SELECT company.name AS company_name, run.correlation_id, run.delivery_policy, \
                run.channel_id, run.principal_id, run.thread_id, budget.root_run_id \
           FROM workflow_runs AS run \
           JOIN companies AS company ON company.id = run.company_id \
           JOIN workflow_run_budgets AS budget \
             ON budget.company_id = run.company_id AND budget.run_id = run.id \
          WHERE run.company_id = $1 AND run.id = $2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .fetch_one(&mut **tx)
    .await?;

    let prompt_id = InteractivePromptId::random();
    let prompt = match &parsed {
        ParsedCardStep::Connect {
            app_slug,
            app_display_name,
            destination,
            scopes,
            proposal_id,
            ..
        } => InteractivePrompt::connect_app_card(&ConnectAppCardSpec {
            prompt_id,
            company_id: scope.company.as_uuid(),
            company_name: ctx.company_name.clone(),
            app_slug: app_slug.clone(),
            app_display_name: app_display_name.clone(),
            destination_origin: destination.clone(),
            scopes: scopes.clone(),
            proposal_id: *proposal_id,
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.clone()),
        }),
        ParsedCardStep::Secret {
            app_slug,
            secret_key,
            credential_label,
            destination,
            proposal_id,
            ..
        } => InteractivePrompt::request_secret_card(&RequestSecretCardSpec {
            prompt_id,
            company_id: scope.company.as_uuid(),
            company_name: ctx.company_name.clone(),
            secret_key: secret_key.clone(),
            auth_app: app_slug.clone(),
            credential_label: credential_label.clone(),
            destination_origin: destination.clone(),
            proposal_id: *proposal_id,
            run_id: Some(scope.run.as_uuid()),
            correlation: Some(correlation.clone()),
        }),
    };
    let Ok(prompt) = prompt else {
        return settle_invalid(tx, scope).await;
    };
    let prompt_json = serde_json::to_value(&prompt)
        .map_err(|error| AppError::Internal(format!("Serialize interactive_prompt: {error}")))?;

    // 1. Write ONE canonical in-app system message with structured `interactive_prompt` JSONB,
    //    filed exclusively on the recipient's direct principal thread.
    let system_principal = crate::adapters::persistence::participant::ensure_system_principal_on(
        tx,
        scope.company.as_uuid(),
    )
    .await?;
    let target_thread_id =
        if ctx.channel_id.is_none() && ctx.principal_id == Some(recipient_principal_id) {
            if let Some(tid) = ctx.thread_id {
                tid
            } else {
                open_direct_thread_on(
                    tx,
                    scope.company.as_uuid(),
                    recipient_principal_id,
                    &prompt.title,
                )
                .await?
            }
        } else {
            open_direct_thread_on(
                tx,
                scope.company.as_uuid(),
                recipient_principal_id,
                &prompt.title,
            )
            .await?
        };
    let message_id = Uuid::new_v4();
    let content_hash = Sha256::digest(prompt.summary_markdown.as_bytes()).to_vec();
    sqlx::query(
        "INSERT INTO messages \
            (id, company_id, author_principal_id, subject, clean_text_body, interactive_prompt, \
             direction, role, correlation_id, content_hash, audience, access_level, content_exact) \
         VALUES ($1, $2, $3, $4, $5, $6, 'outbound', 'system', $7, $8, 'internal_only', 0, false)",
    )
    .bind(message_id)
    .bind(scope.company.as_uuid())
    .bind(system_principal.as_uuid())
    .bind(&prompt.title)
    .bind(&prompt.summary_markdown)
    .bind(&prompt_json)
    .bind(ctx.correlation_id)
    .bind(content_hash)
    .execute(&mut **tx)
    .await?;

    sqlx::query(
        "INSERT INTO thread_messages (id, company_id, channel_id, principal_id, thread_id, message_id, entry_kind) \
         VALUES ($1, $2, NULL, $3, $4, $5, 'conversation')",
    )
    .bind(Uuid::new_v4())
    .bind(scope.company.as_uuid())
    .bind(recipient_principal_id)
    .bind(target_thread_id)
    .bind(message_id)
    .execute(&mut **tx)
    .await?;

    // 2. Park durable event wait + recipient-pinned card binding atomically.
    let intent = json!({
        "version": 1,
        "kind": "wait_registered",
        "wait_id": wait_id,
        "run_id": scope.run.as_uuid(),
        "execution_id": scope.execution.as_uuid(),
        "prompt_id": prompt_id.as_uuid(),
    });
    let stored_deadline: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO workflow_waits \
            (company_id, run_id, execution_id, id, reason, deadline, created_at, \
             event_name, correlation, notification_intent, google_card_proposal) \
         VALUES ($1, $2, $3, $4, 'event', $5, clock_timestamp(), $6, $7, $8, $9) \
         RETURNING deadline",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(wait_id)
    .bind(deadline)
    .bind(event_name)
    .bind(&correlation)
    .bind(intent)
    .bind(proposal_id.filter(|_| google))
    .fetch_one(&mut **tx)
    .await?;

    sqlx::query(
        "INSERT INTO workflow_integration_card_waits \
            (company_id, wait_id, run_id, execution_id, recipient_user_id, message_id, \
             prompt_id, event_name, correlation, app_id, destination, proposal_id, secret_key) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(scope.company.as_uuid())
    .bind(wait_id)
    .bind(scope.run.as_uuid())
    .bind(scope.execution.as_uuid())
    .bind(recipient_user_id)
    .bind(message_id)
    .bind(prompt_id.as_uuid())
    .bind(event_name)
    .bind(&correlation)
    .bind(app_id)
    .bind(destination)
    .bind(proposal_id)
    .bind(secret_key)
    .execute(&mut **tx)
    .await?;

    completion_job::finish(tx, scope, completion_job::CompletionOwner::Pure).await?;
    sqlx::query(
        "UPDATE workflow_runs SET state='waiting', waiting_reason='event' \
          WHERE company_id=$1 AND id=$2",
    )
    .bind(scope.company.as_uuid())
    .bind(scope.run.as_uuid())
    .execute(&mut **tx)
    .await?;
    waits::audit(tx, scope, "wait_parked").await?;

    // 3. Enqueue verified exclusive Slack/Teams DM deliveries unless `in_app_only`.
    let mut external_deliveries_enqueued = false;
    if ctx.delivery_policy != "in_app_only" {
        external_deliveries_enqueued = Box::pin(enqueue_external_dm_cards_on(
            tx,
            scope,
            &ctx,
            recipient_principal_id,
            &prompt,
            notices,
        ))
        .await?;
    }

    Ok(Some(ParkedIntegrationCard {
        parked: ParkedWorkflow {
            wait: WaitId::new(wait_id),
            deadline: stored_deadline,
        },
        external_deliveries_enqueued,
    }))
}

async fn open_direct_thread_on(
    tx: &mut Transaction<'_, Postgres>,
    company_id: Uuid,
    recipient_principal_id: Uuid,
    subject: &str,
) -> AppResult<Uuid> {
    let thread_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO threads (id, company_id, channel_id, principal_id, subject) \
         VALUES ($1, $2, NULL, $3, $4)",
    )
    .bind(thread_id)
    .bind(company_id)
    .bind(recipient_principal_id)
    .bind(subject)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "INSERT INTO thread_principals \
            (company_id, channel_id, thread_id, principal_id, role, target_principal_id) \
         VALUES ($1, NULL, $2, $3, 'participant', $3)",
    )
    .bind(company_id)
    .bind(thread_id)
    .bind(recipient_principal_id)
    .execute(&mut **tx)
    .await?;
    Ok(thread_id)
}

async fn resolve_origin_binding_id_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    root_run_id: Uuid,
) -> AppResult<Option<Uuid>> {
    let source_message_id: Option<Uuid> = if let Some(source) =
        super::channel_call_source::enclosing_call_source_on(tx, scope.company, scope.run).await?
    {
        Some(source)
    } else {
        sqlx::query_scalar(
            "SELECT intent.message_id \
               FROM workflow_message_intent_bindings AS outcome \
               JOIN workflow_message_intents AS intent \
                 ON (intent.company_id, intent.id) = (outcome.company_id, outcome.intent_id) \
              WHERE outcome.company_id = $1 AND outcome.run_id = $2 \
              LIMIT 1",
        )
        .bind(scope.company.as_uuid())
        .bind(root_run_id)
        .fetch_optional(&mut **tx)
        .await?
    };
    let Some(source_message_id) = source_message_id else {
        return Ok(None);
    };
    sqlx::query_scalar(
        "SELECT mapping.binding_id \
           FROM external_messages AS mapping \
          WHERE mapping.company_id = $1 \
            AND mapping.message_id = $2 \
          ORDER BY mapping.created_at ASC, mapping.id ASC \
          LIMIT 1",
    )
    .bind(scope.company.as_uuid())
    .bind(source_message_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(AppError::from)
}

async fn enqueue_external_dm_cards_on(
    tx: &mut Transaction<'_, Postgres>,
    scope: ActivationRequest,
    ctx: &CardRunContext,
    recipient_principal_id: Uuid,
    prompt: &InteractivePrompt,
    notices: &DecisionNotices,
) -> AppResult<bool> {
    let origin_binding_id = resolve_origin_binding_id_on(tx, scope, ctx.root_run_id).await?;
    let active_select = crate::adapters::persistence::integration::active_binding_select();
    let query = format!(
        "WITH candidates AS ( \
             SELECT active.id AS binding_id, \
                    active.channel_id, \
                    active.installation_id, \
                    active.transport, \
                    active.external_endpoint_key, \
                    active.external_conversation_kind, \
                    COALESCE(active.id = $3::uuid, false) AS is_origin, \
                    (SELECT MAX(em.created_at) \
                       FROM external_messages AS em \
                       JOIN messages AS m \
                         ON m.company_id = em.company_id AND m.id = em.message_id \
                      WHERE em.company_id = active.company_id \
                        AND em.binding_id = active.id \
                        AND m.direction = 'inbound' \
                        AND m.author_principal_id = $2) AS last_inbound_at \
               FROM ({active_select}) AS active \
              WHERE active.company_id = $1 \
                AND active.channel_id IS NOT NULL \
                AND active.installation_id IS NOT NULL \
                AND active.transport IN ('slack', 'microsoft_teams') \
                AND active.external_conversation_kind = 'direct_message' \
                AND EXISTS ( \
                    SELECT 1 \
                      FROM participant_identities AS pi \
                     WHERE pi.company_id = active.company_id \
                       AND pi.transport = active.transport \
                       AND pi.namespace = active.namespace \
                       AND pi.status = 'verified' \
                       AND pi.principal_id = $2 \
                ) \
                AND EXISTS ( \
                    SELECT 1 \
                      FROM external_messages AS em \
                      JOIN messages AS m \
                        ON m.company_id = em.company_id AND m.id = em.message_id \
                     WHERE em.company_id = active.company_id \
                       AND em.binding_id = active.id \
                       AND m.direction = 'inbound' \
                       AND m.author_principal_id = $2 \
                ) \
                AND NOT EXISTS ( \
                    SELECT 1 \
                      FROM external_messages AS em \
                      JOIN messages AS m \
                        ON m.company_id = em.company_id AND m.id = em.message_id \
                     WHERE em.company_id = active.company_id \
                       AND em.binding_id = active.id \
                       AND m.direction = 'inbound' \
                       AND m.author_principal_id <> $2 \
                ) \
         ) \
         SELECT DISTINCT ON (transport) \
                binding_id, channel_id, installation_id, transport, \
                external_endpoint_key, external_conversation_kind, is_origin \
           FROM candidates \
          ORDER BY transport, is_origin DESC, last_inbound_at DESC NULLS LAST, binding_id ASC"
    );
    let bindings = sqlx::query_as::<_, ExclusiveDmBindingRow>(&query)
        .bind(scope.company.as_uuid())
        .bind(recipient_principal_id)
        .bind(origin_binding_id)
        .fetch_all(&mut **tx)
        .await?;

    let mut enqueued = false;
    for binding in bindings {
        let transport = TransportKind::from_str(&binding.transport).map_err(|error| {
            AppError::Internal(format!("Invalid DM binding transport: {error}"))
        })?;
        let binding_id = ChannelBindingId::new(binding.binding_id);
        let installation_id = InstallationId::new(binding.installation_id);
        let external_endpoint_key = ExternalEndpointKey::parse(binding.external_endpoint_key)
            .map_err(|error| AppError::Internal(format!("Invalid DM binding endpoint: {error}")))?;
        let conversation_kind = binding
            .external_conversation_kind
            .as_deref()
            .map(ExternalConversationKind::from_str)
            .transpose()
            .map_err(|error| {
                AppError::Internal(format!("Invalid DM binding conversation_kind: {error}"))
            })?;
        let external_thread_key = if binding.is_origin
            && let Some(run_thread_id) = ctx.thread_id
        {
            let (mapped_thread, first_message) =
                crate::adapters::persistence::thread::external::outbound_thread_placement_on(
                    tx,
                    scope.company.as_uuid(),
                    binding_id,
                    run_thread_id,
                )
                .await?;
            crate::transport::derive_outbound_thread_key(
                transport,
                &external_endpoint_key,
                conversation_kind,
                mapped_thread.as_ref(),
                first_message.as_ref(),
            )
        } else {
            None
        };

        let delivery = match notices.compose_integration_card_delivery(
            &IntegrationCardChatDelivery {
                company: scope.company.as_uuid(),
                execution: scope.execution.as_uuid(),
                target: AddressTarget::Desk(binding.channel_id),
                correlation: ctx.correlation_id,
                prompt,
                transport,
                installation_id,
                binding_id,
                external_endpoint_key,
                external_thread_key,
                conversation_kind,
            },
        ) {
            Ok(delivery) => delivery,
            Err(error) => {
                tracing::warn!(
                    company_id = %scope.company.as_uuid(),
                    execution_id = %scope.execution.as_uuid(),
                    binding_id = %binding_id,
                    transport = transport.as_str(),
                    error = %error,
                    "Could not compose external DM integration card; in-app card remains authoritative"
                );
                continue;
            }
        };
        let created =
            crate::adapters::persistence::delivery::enqueue::insert_binding_notification_delivery_on(
                tx, &delivery,
            )
            .await?;
        if matches!(created, crate::transport::DeliveryCreation::Created(_)) {
            enqueued = true;
        }
    }
    Ok(enqueued)
}

pub(super) async fn integration_card_wait_on(
    pool: &sqlx::PgPool,
    company: CompanyId,
    run: RunId,
    correlation: Option<&str>,
) -> AppResult<CardWaitMatch> {
    let clean_correlation = correlation.map(str::trim).filter(|s| !s.is_empty());
    if let Some(corr) = clean_correlation {
        let matched: Option<CardWaitBindingRow> = sqlx::query_as(
            "SELECT card.wait_id, card.run_id, card.execution_id, card.recipient_user_id, \
                    card.message_id, card.prompt_id, card.event_name, card.correlation, \
                    card.app_id, card.destination, card.proposal_id, card.secret_key, \
                    wait.state AS wait_state \
               FROM workflow_integration_card_waits AS card \
               JOIN workflow_waits AS wait \
                 ON wait.company_id = card.company_id \
                AND wait.run_id = card.run_id \
                AND wait.execution_id = card.execution_id \
                AND wait.id = card.wait_id \
              WHERE card.company_id = $1 \
                AND card.run_id = $2 \
                AND card.correlation = $3 \
              LIMIT 1",
        )
        .bind(company.as_uuid())
        .bind(run.as_uuid())
        .bind(corr)
        .fetch_optional(pool)
        .await?;
        if let Some(row) = matched {
            return Ok(CardWaitMatch::Matched(Box::new(
                IntegrationCardWaitBinding {
                    wait_id: WaitId::new(row.wait_id),
                    run_id: RunId::new(row.run_id),
                    execution_id: ExecutionId::new(row.execution_id),
                    recipient_user_id: row.recipient_user_id,
                    message_id: row.message_id,
                    prompt_id: row.prompt_id,
                    event_name: row.event_name,
                    correlation: row.correlation,
                    app_id: row.app_id,
                    destination: row.destination,
                    proposal_id: row.proposal_id,
                    secret_key: row.secret_key,
                    wait_state: row.wait_state,
                },
            )));
        }
    }
    let has_any: bool = sqlx::query_scalar(
        "SELECT EXISTS( \
             SELECT 1 FROM workflow_integration_card_waits \
              WHERE company_id = $1 AND run_id = $2 \
         )",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(pool)
    .await?;
    // A card correlation never falls back to the run's ordinary event authorization: once the
    // pin row is gone (its recipient or card message was deleted) nobody may answer the card
    // (fix-review 3.3). The wait then ends at its deadline.
    let card_correlation = clean_correlation.is_some_and(|value| {
        value.starts_with(CONNECT_CARD_CORRELATION_PREFIX)
            || value.starts_with(SECRET_CARD_CORRELATION_PREFIX)
    });
    if has_any || card_correlation {
        Ok(CardWaitMatch::MissingOrMismatchedCorrelation)
    } else {
        Ok(CardWaitMatch::NoneOnRun)
    }
}

const CONNECT_CARD_CORRELATION_PREFIX: &str = "connect-card:";
const SECRET_CARD_CORRELATION_PREFIX: &str = "secret-card:";

/// Fails every card still waiting on `user`, in the account deletion's transaction, before the
/// pin row cascades away with the user (fix-review 3.3). Nobody else may answer a card, so the
/// step fails terminally with `workflow.recipient_gone` instead of waiting out its deadline.
pub(in crate::adapters::persistence) async fn fail_recipient_card_waits_on(
    tx: &mut Transaction<'_, Postgres>,
    user: Uuid,
) -> AppResult<()> {
    let waiting: Vec<(Uuid, Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
        "SELECT card.company_id, card.run_id, card.execution_id, job.id, card.wait_id \
           FROM workflow_integration_card_waits AS card \
           JOIN workflow_waits AS wait \
             ON wait.company_id = card.company_id AND wait.run_id = card.run_id \
            AND wait.execution_id = card.execution_id AND wait.id = card.wait_id \
           JOIN background_tasks AS job \
             ON job.company_id = card.company_id AND job.workflow_execution_id = card.execution_id \
          WHERE card.recipient_user_id = $1 AND wait.state = 'waiting' \
          ORDER BY card.company_id, card.run_id, card.execution_id",
    )
    .bind(user)
    .fetch_all(&mut **tx)
    .await?;
    for (company, run, execution, job, card_wait) in waiting {
        let scope = ActivationRequest {
            company: CompanyId::new(company),
            run: RunId::new(run),
            execution: ExecutionId::new(execution),
            job: WorkflowJobId(job),
        };
        if waits::lock(tx, scope, waits::LockPurpose::Transition)
            .await?
            .is_none()
        {
            continue;
        }
        // Re-read under the locks: a submit or the deadline may have settled it meanwhile.
        let current = waits::row(tx, scope, waits::WaitSelection::Execution).await?;
        if current.is_some_and(|wait| wait.id == card_wait && wait.state == "waiting") {
            // Boxed: the failure files a note and may open an escalation case.
            Box::pin(wait_commit::fail(
                tx,
                scope,
                crate::application::workflow::waits::WaitFailureReason::RecipientGone,
            ))
            .await?;
        }
    }
    Ok(())
}
