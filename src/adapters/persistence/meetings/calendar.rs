use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use hmac::{Hmac, Mac};
use secrecy::{ExposeSecret, SecretString};
use sha2::{Digest, Sha256};
use sqlx::{PgConnection, Postgres, Transaction};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::{
    adapters::{
        integrations::{
            meeting_calendar as http,
            owner::{company_binding, owner_for_user},
        },
        persistence::{
            PostgresPersistence,
            credentials::{CredentialContext, envelope::MeetingCredentialSlot},
            integrations::PostgresVault,
        },
    },
    app_error::{AppError, AppResult},
    application::{
        integrations::{
            AuthorizedInvocation, BusinessDispatch, CredentialDispatchGate, DispatchAuthority,
            ExecutionContext, ExecutionOutcome, IntegrationGateway, OperationArguments,
            OperationTarget, OwnerConfirmation, PreparedBusinessCall, ResponseBound, VerifiedOwner,
            grants::GrantWriter,
        },
        meetings::{
            calendar_sync::{
                CalendarAccountChoice, CalendarAuthorizations, CalendarBrowseOccurrence,
                CalendarBrowsePage, CalendarBrowseRule, CalendarBrowser, CalendarClaim,
                CalendarOwnership, CalendarPage, CalendarProvider, CalendarReader, CalendarRule,
                CalendarRuleInput, CalendarRuleView, CalendarSelection, CalendarStore,
                CalendarWindow, DispatchOccurrence, JoinMode, Occurrence, PrejoinProof,
                SelectionKind, calendar_unavailable,
            },
            dispatch::{
                DispatchClaim, MeetingActor, MeetingReadiness, MeetingTarget, allow_effect,
            },
            ports::{MeetingEffect, MeetingEgressPolicy},
        },
        transport::lease::WorkerId,
    },
    domain::integrations::{
        AccountId, AccountStatus, AppId, AuthorizationRevision, CancellationId, CatalogRevision,
        ConnectedAccount, ConnectionRevision, CorrelationId, DispatchId, GrantRevision,
        HostAuthorityReference, HostBinding, IntegrationError, IntegrationResult, OperationId,
        UseGrantId,
        authority::{
            ApprovedDestination, AuthorizationSnapshot, GrantAuthorityFacts, HostAuthorityFacts,
            InvocationKind, UseGrant,
        },
    },
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel,
        meeting::{MeetingSessionId, ScopedMeeting},
    },
};

use super::{
    admission::{
        TargetRow, authorize_target, authorized_tx, cancel_on, conflict, hidden, lock_settings,
        visibility,
    },
    leases::LeaseColumns,
    transitions::{MeetingAuditActor, enqueue_meeting_dispatch_on, set_meeting_audit_actor_on},
};

pub(crate) struct PostgresMeetingCalendar {
    pub persistence: PostgresPersistence,
    pub gateway: Arc<dyn IntegrationGateway>,
    pub policy: Arc<dyn MeetingEgressPolicy>,
    pub readiness: MeetingReadiness,
}

#[derive(sqlx::FromRow)]
struct RuleRow {
    id: Uuid,
    company_id: Uuid,
    user_id: Uuid,
    integration_account_id: Uuid,
    use_grant_id: Option<Uuid>,
    account_authorization: Option<i64>,
    grant_revision: Option<i64>,
    rule_revision: i64,
    calendar_provider: String,
    calendar_id: String,
    target_channel_id: Option<Uuid>,
    access_level: i16,
    join_mode: String,
    title_filter: Option<String>,
    enabled: bool,
    scan_exhausted: bool,
    configuration_revision: Option<i64>,
    consent_confirmed_at: DateTime<Utc>,
}

const RULE_COLUMNS: &str = "id,company_id,user_id,integration_account_id,use_grant_id,account_authorization,
  grant_revision,rule_revision,calendar_provider,calendar_id,target_channel_id,access_level,join_mode,title_filter,enabled,configuration_revision,consent_confirmed_at,
  attempts>=8 AND COALESCE(lease_expires_at,next_sync_at)<=clock_timestamp() AS scan_exhausted";

impl RuleRow {
    fn actor(&self) -> MeetingActor {
        MeetingActor {
            company: CompanyId::new(self.company_id),
            user: self.user_id,
        }
    }

    fn target(&self) -> AppResult<MeetingTarget> {
        Ok(MeetingTarget {
            channel_id: self.target_channel_id,
            thread_id: None,
            access_level: AccessLevel::try_from(self.access_level)
                .map_err(|why| AppError::Internal(why.into()))?,
        })
    }

    async fn active(&self, tx: &mut PgConnection) -> AppResult<CalendarRule> {
        if !self.enabled || self.scan_exhausted {
            return Err(hidden());
        }
        Ok(CalendarRule {
            id: self.id,
            actor: self.actor(),
            provider: CalendarProvider::from_code(&self.calendar_provider)?,
            account_id: self.integration_account_id,
            grant_id: self.use_grant_id.ok_or_else(hidden)?,
            account_authorization: self.account_authorization.ok_or_else(hidden)?,
            grant_revision: self.grant_revision.ok_or_else(hidden)?,
            revision: self.rule_revision,
            calendar_id: self.calendar_id.clone(),
            mode: JoinMode::from_code(&self.join_mode)?,
            title_prefix: self.title_filter.clone(),
            selections: selections_on(tx, self.company_id, self.id)
                .await?
                .into_iter()
                .collect(),
        })
    }
}

async fn selections_on(
    tx: &mut PgConnection,
    company: Uuid,
    rule: Uuid,
) -> AppResult<std::collections::BTreeSet<CalendarSelection>> {
    let rows: Vec<(String,String)> = sqlx::query_as(
        "SELECT kind,selection_key FROM meeting_calendar_selections WHERE (company_id,rule_id)=($1,$2)",
    ).bind(company).bind(rule).fetch_all(tx).await?;
    rows.into_iter()
        .map(|(kind, key)| {
            Ok(CalendarSelection {
                kind: SelectionKind::from_code(&kind)?,
                key,
            })
        })
        .collect()
}

async fn rule_row(
    tx: &mut PgConnection,
    company: CompanyId,
    rule: Uuid,
) -> AppResult<Option<RuleRow>> {
    Ok(sqlx::query_as(&format!(
        "SELECT {RULE_COLUMNS} FROM meeting_calendar_rules
        WHERE (company_id,id)=($1,$2) FOR UPDATE"
    ))
    .bind(company.as_uuid())
    .bind(rule)
    .fetch_optional(tx)
    .await?)
}

fn calendar_account_provider(provider: CalendarProvider) -> &'static str {
    match provider {
        CalendarProvider::GoogleCalendar => "google-calendar",
        CalendarProvider::MicrosoftOutlook => "microsoft",
    }
}

fn browse_reference(company: Uuid, preview: Uuid) -> IntegrationResult<HostAuthorityReference> {
    HostAuthorityReference::parse(format!("meeting-calendar-browse/{company}/{preview}/1"))
}

#[derive(sqlx::FromRow)]
struct CalendarPreview {
    account_id: Uuid,
    account_authorization: i64,
    provider: String,
}

async fn preview_on(
    tx: &mut PgConnection,
    actor: MeetingActor,
    id: Uuid,
) -> IntegrationResult<CalendarPreview> {
    sqlx::query_as(
        "SELECT account_id,account_authorization,provider FROM meeting_calendar_previews
         WHERE (company_id,user_id,id)=($1,$2,$3) AND expires_at>clock_timestamp() FOR SHARE",
    )
    .bind(actor.company.as_uuid())
    .bind(actor.user)
    .bind(id)
    .fetch_optional(tx)
    .await
    .map_err(|_| IntegrationError::Storage)?
    .ok_or(IntegrationError::Denied)
}

async fn confirm_calendar_preview(
    persistence: &PostgresPersistence,
    confirmation: OwnerConfirmation,
    writer: &dyn GrantWriter,
    company: Uuid,
    id: Uuid,
) -> IntegrationResult<UseGrant> {
    let owner = confirmation.owner.owner();
    let user = owner
        .subject
        .as_str()
        .parse::<Uuid>()
        .map_err(|_| IntegrationError::Denied)?;
    if owner != &owner_for_user(user) {
        return Err(IntegrationError::Denied);
    }
    let actor = MeetingActor {
        company: CompanyId::new(company),
        user,
    };
    let (mut tx, _) = authorized_tx(persistence, actor, None)
        .await
        .map_err(|_| IntegrationError::Denied)?;
    let settings = lock_settings(&mut tx, company)
        .await
        .map_err(|_| IntegrationError::Denied)?;
    if !settings.enabled || !settings.remote_enabled {
        return Err(IntegrationError::Denied);
    }
    let preview = preview_on(&mut tx, actor, id).await?;
    let provider =
        CalendarProvider::from_code(&preview.provider).map_err(|_| IntegrationError::Denied)?;
    if confirmation.host_scope != company_binding(company)
        || confirmation.binding != binding(company, id)?
        || confirmation.account.as_uuid() != preview.account_id
        || confirmation.expected_authorization.get() != preview.account_authorization
        || confirmation.purpose != InvocationKind::DeterministicHttp
        || confirmation.app != app(provider)?
        || confirmation.destination != ApprovedDestination::parse(provider.origin())?
    {
        return Err(IntegrationError::Denied);
    }
    let grant = writer
        .create_confirmed(
            &confirmation,
            GrantAuthorityFacts {
                owner_is_member: true,
                administrator_can_edit: true,
                owner_confirmed: true,
            },
        )
        .await?;
    tx.commit().await.map_err(|_| IntegrationError::Storage)?;
    Ok(grant)
}

fn app(provider: CalendarProvider) -> IntegrationResult<AppId> {
    AppId::parse(match provider {
        CalendarProvider::GoogleCalendar => "google_calendar-read_only",
        CalendarProvider::MicrosoftOutlook => "microsoft_outlook-meeting_calendar",
    })
}

fn binding(company: Uuid, rule: Uuid) -> IntegrationResult<HostBinding> {
    HostBinding::parse(format!("{}{company}/{rule}", http::BINDING_PREFIX))
}

fn host_reference(
    company: Uuid,
    rule: Uuid,
    revision: i64,
) -> IntegrationResult<HostAuthorityReference> {
    HostAuthorityReference::parse(format!("meeting-calendar/{company}/{rule}/{revision}"))
}

fn integration_error(error: IntegrationError) -> AppError {
    match error {
        IntegrationError::Denied
        | IntegrationError::NotFound
        | IntegrationError::Authentication => hidden(),
        IntegrationError::Conflict => conflict("Calendar authorization changed."),
        _ => calendar_unavailable(),
    }
}

impl PostgresMeetingCalendar {
    async fn configuration_tx(
        &self,
        actor: MeetingActor,
        input: &CalendarRuleInput,
    ) -> AppResult<(Transaction<'_, Postgres>, Option<RuleRow>)> {
        let (mut tx, authority) =
            authorized_tx(&self.persistence, actor, input.target.channel_id).await?;
        authorize_target(&mut tx, actor, authority, input.target).await?;
        let company = actor.company.as_uuid();
        let settings = lock_settings(&mut tx, company).await?;
        let current = rule_row(&mut tx, actor.company, input.id).await?;
        match &current {
            Some(row) if row.user_id != actor.user => return Err(hidden()),
            None => {
                // Rule IDs are globally unique. A create must hide IDs used by other companies.
                if input.expected_revision.is_some()
                    || sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM meeting_calendar_rules WHERE id=$1)",
                    )
                    .bind(input.id)
                    .fetch_one(&mut *tx)
                    .await?
                {
                    return Err(hidden());
                }
            }
            _ => {}
        }
        if !settings.enabled
            || !settings.remote_enabled
            || !self.readiness.remote_consumer
            || !super::admission::cleanup_ready_on(&mut tx, company, self.readiness).await?
        {
            return Err(conflict("Remote meeting capture is unavailable."));
        }
        Ok((tx, current))
    }
}

#[async_trait]
impl CalendarAuthorizations for PostgresMeetingCalendar {
    async fn configure(
        &self,
        actor: MeetingActor,
        mut input: CalendarRuleInput,
    ) -> AppResult<CalendarRuleView> {
        input.validate()?;
        allow_effect(self.policy.as_ref(), actor.company, MeetingEffect::Calendar).await?;
        let owner = VerifiedOwner::from_verified_client(owner_for_user(actor.user));
        let account = self
            .gateway
            .get_account(&owner, AccountId::new(input.account_id))
            .await
            .map_err(integration_error)?;
        let app = app(input.provider).map_err(integration_error)?;
        if account.status != AccountStatus::Ready
            || account.provider_id.as_str()
                != match input.provider {
                    CalendarProvider::GoogleCalendar => "google-calendar",
                    CalendarProvider::MicrosoftOutlook => "microsoft",
                }
            || account.authorization_revision.get() != input.account_authorization
        {
            return Err(hidden());
        }
        let preview = if input.calendar_id != "primary" {
            let (tx, _) = self.configuration_tx(actor, &input).await?;
            let preview = self
                .preview_rule(tx, actor, owner.clone(), &account, input.provider)
                .await?;
            let response = self
                .read(
                    &preview,
                    CalendarOwnership::Browse,
                    http::PRIMARY_ID_OPERATION,
                    http::primary_id_request(input.provider),
                )
                .await?;
            let primary = http::primary_id(response.value())?;
            if primary == input.calendar_id {
                input.calendar_id = "primary".into();
            }
            Some(preview)
        } else {
            None
        };
        let (mut tx, current) = self.configuration_tx(actor, &input).await?;
        let company = actor.company.as_uuid();
        if let Some(preview) = preview {
            preview_on(&mut tx, actor, preview.id)
                .await
                .map_err(integration_error)?;
            grant_on(&mut tx, &preview)
                .await
                .map_err(integration_error)?;
        }
        let retry_revision = input
            .expected_revision
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| conflict("Calendar rule changed. Reload and retry."))?;
        let requested_configuration = if let Some(row) = current.as_ref() {
            let saved = selections_on(&mut tx, company, input.id).await?;
            let expected: std::collections::BTreeSet<_> =
                input.selections.iter().cloned().collect();
            row.configuration_revision == Some(retry_revision)
                && (row.enabled
                    || row.consent_confirmed_at
                        > super::leases::database_now(&mut tx).await?
                            - chrono::Duration::minutes(10))
                && row.integration_account_id == input.account_id
                && row.calendar_provider == input.provider.code()
                && row.calendar_id == input.calendar_id
                && row.target()? == input.target
                && row.join_mode == input.mode.code()
                && row.title_filter == input.title_prefix
                && saved == expected
        } else {
            false
        };
        let revision = match current {
            Some(row) if requested_configuration => row.rule_revision,
            Some(row) if Some(row.rule_revision) == input.expected_revision => {
                let next = row.rule_revision + 1;
                sqlx::query(
                    "UPDATE meeting_calendar_rules SET integration_account_id=$3,account_authorization=NULL,
                        use_grant_id=NULL,grant_revision=NULL,rule_revision=$4,configuration_revision=$4,
                        calendar_provider=$5,calendar_id=$6,
                        target_channel_id=$7,access_level=$8,join_mode=$9,title_filter=$10,default_visibility=$11,
                        enabled=false,lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
                        consent_confirmed_at=clock_timestamp(),next_sync_at=clock_timestamp(),last_synced_at=NULL,attempts=0
                     WHERE (company_id,id)=($1,$2)",
                ).bind(company).bind(input.id).bind(input.account_id).bind(next)
                    .bind(input.provider.code()).bind(&input.calendar_id).bind(input.target.channel_id)
                    .bind(input.target.access_level.as_i16()).bind(input.mode.code()).bind(&input.title_prefix)
                    .bind(visibility(input.target)).execute(&mut *tx).await?;
                suspend_rule(&mut tx, company, input.id).await?;
                next
            }
            None if input.expected_revision.is_none() => {
                let inserted = sqlx::query(
                    "INSERT INTO meeting_calendar_rules(id,company_id,user_id,integration_account_id,
                        calendar_provider,calendar_id,target_channel_id,access_level,join_mode,title_filter,
                        default_visibility,consent_confirmed_at)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,clock_timestamp())
                     ON CONFLICT(id) DO NOTHING",
                ).bind(input.id).bind(company).bind(actor.user).bind(input.account_id)
                    .bind(input.provider.code()).bind(&input.calendar_id).bind(input.target.channel_id)
                    .bind(input.target.access_level.as_i16()).bind(input.mode.code()).bind(&input.title_prefix)
                    .bind(visibility(input.target)).execute(&mut *tx).await?;
                if inserted.rows_affected() != 1 {
                    return Err(hidden());
                }
                1
            }
            _ => return Err(conflict("Calendar rule changed. Reload and retry.")),
        };
        sqlx::query("DELETE FROM meeting_calendar_selections WHERE (company_id,rule_id)=($1,$2)")
            .bind(company)
            .bind(input.id)
            .execute(&mut *tx)
            .await?;
        let (kinds, keys): (Vec<_>, Vec<_>) = input
            .selections
            .iter()
            .map(|selection| (selection.kind.code(), selection.key.as_str()))
            .unzip();
        sqlx::query(
            "INSERT INTO meeting_calendar_selections(company_id,rule_id,kind,selection_key)
            SELECT $1,$2,kind,key FROM unnest($3::text[],$4::text[]) AS selection(kind,key)",
        )
        .bind(company)
        .bind(input.id)
        .bind(kinds)
        .bind(keys)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        let binding = binding(company, input.id).map_err(integration_error)?;
        self.gateway
            .create_use_grant(OwnerConfirmation {
                host_scope: company_binding(company),
                purpose: InvocationKind::DeterministicHttp,
                expected_authorization: account.authorization_revision,
                owner,
                account: account.id,
                binding,
                app,
                destination: ApprovedDestination::parse(input.provider.origin())
                    .map_err(integration_error)?,
                host_authority: host_reference(company, input.id, revision)
                    .map_err(integration_error)?,
            })
            .await
            .map_err(integration_error)?;
        Ok(CalendarRuleView {
            id: input.id,
            revision,
            enabled: true,
        })
    }

    async fn revoke(&self, actor: MeetingActor, rule: Uuid, revision: i64) -> AppResult<()> {
        let (mut tx, _) = authorized_tx(&self.persistence, actor, None).await?;
        let current = rule_row(&mut tx, actor.company, rule)
            .await?
            .filter(|row| row.user_id == actor.user)
            .ok_or_else(hidden)?;
        let retry = !current.enabled
            && current.configuration_revision.is_none()
            && revision.checked_add(1) == Some(current.rule_revision);
        if current.rule_revision != revision && !retry {
            return Err(conflict("Calendar rule changed. Reload and retry."));
        }
        let company = actor.company.as_uuid();
        if !retry {
            sqlx::query("UPDATE meeting_calendar_rules SET enabled=false,rule_revision=rule_revision+1,
                configuration_revision=NULL,lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL WHERE (company_id,id)=($1,$2)")
                .bind(company).bind(rule).execute(&mut *tx).await?;
            suspend_rule(&mut tx, company, rule).await?;
        }
        tx.commit().await?;
        if let (Some(grant), Some(revision)) = (current.use_grant_id, current.grant_revision) {
            let owner = VerifiedOwner::from_verified_client(owner_for_user(actor.user));
            let grant = UseGrantId::new(grant);
            let result = self
                .gateway
                .revoke_use_grant(
                    &owner,
                    grant,
                    GrantRevision::new(revision).map_err(integration_error)?,
                )
                .await;
            if let Err(error) = result {
                let current = PostgresVault::grant_metadata_on(
                    &mut *self.persistence.pool.acquire().await?,
                    grant,
                )
                .await;
                if !matches!(current, Ok(metadata) if !metadata.enabled) {
                    return Err(integration_error(error));
                }
            }
        }
        Ok(())
    }
}

pub(in crate::adapters::persistence) async fn confirm_calendar_rule(
    p: &PostgresPersistence,
    confirmation: OwnerConfirmation,
    writer: &dyn GrantWriter,
) -> IntegrationResult<UseGrant> {
    let identity = confirmation
        .host_authority
        .as_str()
        .split('/')
        .collect::<Vec<_>>();
    if let ["meeting-calendar-browse", company, preview, "1"] = identity.as_slice() {
        let company = Uuid::parse_str(company).map_err(|_| IntegrationError::Denied)?;
        let preview = Uuid::parse_str(preview).map_err(|_| IntegrationError::Denied)?;
        return confirm_calendar_preview(p, confirmation, writer, company, preview).await;
    }
    let ["meeting-calendar", company, id, revision] = identity.as_slice() else {
        return Err(IntegrationError::Denied);
    };
    let company = Uuid::parse_str(company).map_err(|_| IntegrationError::Denied)?;
    let id = Uuid::parse_str(id).map_err(|_| IntegrationError::Denied)?;
    let revision: i64 = revision.parse().map_err(|_| IntegrationError::Denied)?;
    let user = Uuid::parse_str(confirmation.owner.owner().subject.as_str())
        .map_err(|_| IntegrationError::Denied)?;
    if confirmation.owner.owner() != &owner_for_user(user) {
        return Err(IntegrationError::Denied);
    }
    let actor = MeetingActor {
        company: CompanyId::new(company),
        user,
    };
    let hint = rule_row(
        &mut *p
            .pool
            .acquire()
            .await
            .map_err(|_| IntegrationError::Storage)?,
        actor.company,
        id,
    )
    .await
    .map_err(|_| IntegrationError::Storage)?
    .ok_or(IntegrationError::Denied)?;
    let (mut tx, authority) = authorized_tx(p, actor, hint.target_channel_id)
        .await
        .map_err(|_| IntegrationError::Denied)?;
    let settings = lock_settings(&mut tx, actor.company.as_uuid())
        .await
        .map_err(|_| IntegrationError::Denied)?;
    if !settings.enabled || !settings.remote_enabled {
        return Err(IntegrationError::Denied);
    }
    let rule = rule_row(&mut tx, actor.company, id)
        .await
        .map_err(|_| IntegrationError::Storage)?
        .ok_or(IntegrationError::Denied)?;
    let provider = CalendarProvider::from_code(&rule.calendar_provider)
        .map_err(|_| IntegrationError::Denied)?;
    if rule.user_id != user
        || rule.rule_revision != revision
        || rule.configuration_revision != Some(revision)
        || rule.target_channel_id != hint.target_channel_id
        || confirmation.host_scope != company_binding(company)
        || confirmation.binding != binding(company, id)?
        || confirmation.purpose != InvocationKind::DeterministicHttp
        || confirmation.app != app(provider)?
        || confirmation.destination != ApprovedDestination::parse(provider.origin())?
        || confirmation.account.as_uuid() != rule.integration_account_id
    {
        return Err(IntegrationError::Denied);
    }
    authorize_target(
        &mut tx,
        actor,
        authority,
        rule.target().map_err(|_| IntegrationError::Denied)?,
    )
    .await
    .map_err(|_| IntegrationError::Denied)?;
    if rule.enabled {
        let active = rule
            .active(&mut tx)
            .await
            .map_err(|_| IntegrationError::Denied)?;
        let grant = grant_on(&mut tx, &active).await?;
        if grant.account_authorization != confirmation.expected_authorization {
            return Err(IntegrationError::Conflict);
        }
        tx.commit().await.map_err(|_| IntegrationError::Storage)?;
        return Ok(grant);
    }
    let now = super::leases::database_now(&mut tx)
        .await
        .map_err(|_| IntegrationError::Storage)?;
    if now - rule.consent_confirmed_at > chrono::Duration::minutes(10) {
        return Err(IntegrationError::Denied);
    }
    let grant = writer
        .create_confirmed(
            &confirmation,
            GrantAuthorityFacts {
                owner_is_member: true,
                administrator_can_edit: true,
                owner_confirmed: true,
            },
        )
        .await?;
    sqlx::query("UPDATE meeting_calendar_rules SET use_grant_id=$3,account_authorization=$4,
        grant_revision=$5,enabled=true,next_sync_at=clock_timestamp() WHERE (company_id,id)=($1,$2)")
        .bind(company).bind(id).bind(grant.id.as_uuid()).bind(grant.account_authorization.get())
        .bind(grant.revision.get()).execute(&mut *tx).await.map_err(|_|IntegrationError::Storage)?;
    tx.commit().await.map_err(|_| IntegrationError::Storage)?;
    Ok(grant)
}

async fn suspend_rule(tx: &mut PgConnection, company: Uuid, id: Uuid) -> AppResult<()> {
    use crate::adapters::persistence::company_invite::authority;
    sqlx::query("UPDATE meeting_jobs AS job SET state='pending',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        FROM meeting_calendar_occurrences AS occurrence JOIN meeting_sessions AS session
          ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
        WHERE (occurrence.company_id,occurrence.rule_id)=($1,$2) AND session.status='scheduled'
          AND (job.company_id,job.meeting_session_id)=(occurrence.company_id,occurrence.meeting_session_id)
          AND job.action='dispatch' AND job.state='leased'")
        .bind(company).bind(id).execute(&mut *tx).await.map_err(authority::database)?;
    sqlx::query("UPDATE meeting_calendar_occurrences AS occurrence SET eligible=false,schedule_revision=schedule_revision+1
        FROM meeting_sessions AS session
        WHERE (occurrence.company_id,occurrence.rule_id)=($1,$2) AND occurrence.eligible
          AND (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
          AND session.status='scheduled'")
        .bind(company).bind(id).execute(tx).await.map_err(authority::database)?;
    Ok(())
}

async fn grant_on(tx: &mut PgConnection, rule: &CalendarRule) -> IntegrationResult<UseGrant> {
    let company = rule.actor.company.as_uuid();
    let grant = PostgresVault::meeting_calendar_grant_on(
        tx,
        &owner_for_user(rule.actor.user),
        &company_binding(company),
        &binding(company, rule.id)?,
        &ApprovedDestination::parse(rule.provider.origin())?,
        &crate::domain::integrations::authority::IntegrationReference {
            account: AccountId::new(rule.account_id),
            grant: UseGrantId::new(rule.grant_id),
            authorization: AuthorizationRevision::new(rule.account_authorization)?,
            grant_revision: GrantRevision::new(rule.grant_revision)?,
        },
    )
    .await?
    .ok_or(IntegrationError::Denied)?;
    if grant.app != app(rule.provider)? {
        return Err(IntegrationError::Denied);
    }
    Ok(grant)
}

#[derive(sqlx::FromRow)]
struct DueRule {
    #[sqlx(flatten)]
    lease: LeaseColumns,
    rule_revision: i64,
    starts_at: DateTime<Utc>,
}

async fn calendar_claim_live(
    tx: &mut PgConnection,
    claim: CalendarClaim,
    rule: &CalendarRule,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_calendar_rules AS rule
      JOIN company_meeting_settings AS settings ON settings.company_id=rule.company_id
      WHERE (rule.company_id,rule.id,rule.rule_revision,rule.lease_owner,rule.lease_execution)=($1,$2,$3,$4,$5)
        AND settings.enabled AND settings.remote_enabled AND rule.enabled AND rule.lease_expires_at>clock_timestamp())")
        .bind(rule.actor.company.as_uuid()).bind(rule.id).bind(claim.revision).bind(claim.lease.owner.as_uuid())
        .bind(claim.lease.execution.as_uuid()).fetch_one(tx).await?)
}

async fn retire_exhausted_rule(p: &PostgresPersistence) -> AppResult<()> {
    use crate::adapters::persistence::company_invite::authority;
    let mut tx = p.pool.begin().await?;
    authority::bound_statements_on(&mut tx).await?;
    let retired: Option<(Uuid, Uuid)> = sqlx::query_as(
        "WITH exhausted AS (
            SELECT id FROM meeting_calendar_rules
            WHERE enabled AND attempts>=8
              AND ((lease_execution IS NULL AND next_sync_at<=clock_timestamp()) OR lease_expires_at<=clock_timestamp())
            ORDER BY COALESCE(lease_expires_at,next_sync_at),id LIMIT 1 FOR UPDATE SKIP LOCKED
        ) UPDATE meeting_calendar_rules AS rule SET enabled=false,configuration_revision=NULL,
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
          FROM exhausted WHERE rule.id=exhausted.id RETURNING rule.company_id,rule.id",
    ).fetch_optional(&mut *tx).await.map_err(authority::database)?;
    if let Some((company, rule)) = retired {
        suspend_rule(&mut tx, company, rule).await?;
    }
    tx.commit().await.map_err(authority::database)?;
    Ok(())
}

#[async_trait]
impl CalendarStore for PostgresMeetingCalendar {
    async fn claim_calendar(
        &self,
        owner: WorkerId,
    ) -> AppResult<Option<(CalendarClaim, CalendarRule)>> {
        use crate::adapters::persistence::company_invite::authority;
        if let Err(error) = retire_exhausted_rule(&self.persistence).await
            && !authority::is_busy(&error)
        {
            return Err(error);
        }
        let mut tx = self.persistence.pool.begin().await?;
        let due: Option<DueRule> = sqlx::query_as(
            "WITH ready AS (
                SELECT rule.id FROM meeting_calendar_rules AS rule
                JOIN company_meeting_settings AS settings ON settings.company_id=rule.company_id
                WHERE rule.enabled AND settings.enabled AND settings.remote_enabled AND rule.attempts<8
                  AND ((rule.lease_execution IS NULL AND rule.next_sync_at<=clock_timestamp())
                    OR rule.lease_expires_at<=clock_timestamp())
                ORDER BY COALESCE(rule.lease_expires_at,rule.next_sync_at),rule.id
                LIMIT 1 FOR UPDATE OF rule SKIP LOCKED
            ) UPDATE meeting_calendar_rules AS rule SET attempts=attempts+1,lease_owner=$1,
                  lease_execution=gen_random_uuid(),lease_expires_at=clock_timestamp()+interval '60 seconds'
              FROM ready WHERE rule.id=ready.id
              RETURNING rule.id,rule.company_id,rule.lease_owner,rule.lease_execution,rule.lease_expires_at,
                        rule.rule_revision,clock_timestamp() AS starts_at",
        ).bind(owner.as_uuid()).fetch_optional(&mut *tx).await?;
        let Some(due) = due else {
            tx.commit().await?;
            return Ok(None);
        };
        let company = CompanyId::new(due.lease.company_id);
        let row = rule_row(&mut tx, company, due.lease.id)
            .await?
            .ok_or_else(hidden)?;
        let rule = row.active(&mut tx).await?;
        let claim = CalendarClaim {
            lease: due.lease.lease(|id| id),
            revision: due.rule_revision,
            window: CalendarWindow {
                start: due.starts_at,
                end: due.starts_at + chrono::Duration::hours(24),
            },
        };
        tx.commit().await?;
        Ok(Some((claim, rule)))
    }

    async fn calendar_live(&self, claim: CalendarClaim, rule: &CalendarRule) -> AppResult<bool> {
        calendar_claim_live(&mut *self.persistence.pool.acquire().await?, claim, rule).await
    }

    async fn cancel_observed(
        &self,
        claim: CalendarClaim,
        rule: &CalendarRule,
        event: &Occurrence,
    ) -> AppResult<()> {
        let hint = rule_row(
            &mut *self.persistence.pool.acquire().await?,
            rule.actor.company,
            rule.id,
        )
        .await?
        .ok_or_else(hidden)?;
        let (mut tx, authority) =
            authorized_tx(&self.persistence, rule.actor, hint.target_channel_id).await?;
        lock_settings(&mut tx, rule.actor.company.as_uuid()).await?;
        let current = rule_row(&mut tx, rule.actor.company, rule.id)
            .await?
            .ok_or_else(hidden)?;
        if current.target_channel_id != hint.target_channel_id
            || !calendar_claim_live(&mut tx, claim, rule).await?
        {
            return Ok(());
        }
        authorize_target(&mut tx, rule.actor, authority, current.target()?).await?;
        grant_on(&mut tx, rule).await.map_err(integration_error)?;
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
        cancel_observed_on(&mut tx, rule, event).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn finish_scan(
        &self,
        claim: CalendarClaim,
        rule: &CalendarRule,
        events: Vec<Occurrence>,
    ) -> AppResult<()> {
        let hint = rule_row(
            &mut *self.persistence.pool.acquire().await?,
            rule.actor.company,
            rule.id,
        )
        .await?
        .ok_or_else(hidden)?;
        let (mut tx, authority) =
            authorized_tx(&self.persistence, rule.actor, hint.target_channel_id).await?;
        lock_settings(&mut tx, rule.actor.company.as_uuid()).await?;
        let current = rule_row(&mut tx, rule.actor.company, rule.id)
            .await?
            .ok_or_else(hidden)?;
        if current.target_channel_id != hint.target_channel_id
            || !calendar_claim_live(&mut tx, claim, rule).await?
        {
            return Ok(());
        }
        authorize_target(&mut tx, rule.actor, authority, current.target()?).await?;
        grant_on(&mut tx, rule).await.map_err(integration_error)?;
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
        let dispatch_allowed = self.readiness.remote_consumer
            && super::admission::cleanup_ready_on(
                &mut tx,
                rule.actor.company.as_uuid(),
                self.readiness,
            )
            .await?
            && allow_effect(
                self.policy.as_ref(),
                rule.actor.company,
                MeetingEffect::Dispatch,
            )
            .await
            .is_ok();
        let mut seen: Vec<String> = Vec::new();
        for event in events {
            seen.push(event.key.clone());
            if event.cancelled || event.disqualified {
                cancel_observed_on(&mut tx, rule, &event).await?;
            } else if dispatch_allowed
                && rule.selects(&event)
                && event
                    .start
                    .is_some_and(|start| start >= claim.window.start && start < claim.window.end)
            {
                upsert_schedule(&self.persistence, &mut tx, &current, rule, event).await?;
            } else {
                park_occurrence_key(&mut tx, rule, &event.key).await?;
            }
        }
        let missing: Vec<Uuid> = sqlx::query_scalar(
            "SELECT occurrence.meeting_session_id FROM meeting_calendar_occurrences AS occurrence
            JOIN meeting_sessions AS session ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
            WHERE (occurrence.company_id,occurrence.rule_id,occurrence.calendar_id)=($1,$2,$3)
              AND occurrence.eligible AND occurrence.observed_start_at >= $4 AND occurrence.observed_start_at < $5
              AND session.status='scheduled' AND NOT (occurrence.occurrence_key=ANY($6))",
        ).bind(rule.actor.company.as_uuid()).bind(rule.id).bind(&rule.calendar_id).bind(claim.window.start)
            .bind(claim.window.end).bind(seen).fetch_all(&mut *tx).await?;
        for meeting in missing {
            park_dispatch_on(
                &mut tx,
                ScopedMeeting {
                    company: rule.actor.company,
                    session: MeetingSessionId::new(meeting),
                },
            )
            .await?;
        }
        if settle_scan(&mut tx, claim, rule, true).await? {
            tx.commit().await?;
        }
        Ok(())
    }

    async fn retry_scan(&self, claim: CalendarClaim, rule: &CalendarRule) -> AppResult<()> {
        let mut tx = self.persistence.pool.begin().await?;
        crate::adapters::persistence::company_invite::authority::bound_statements_on(&mut tx)
            .await?;
        settle_scan(&mut tx, claim, rule, false).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn dispatch_occurrence(
        &self,
        claim: DispatchClaim,
    ) -> AppResult<Option<DispatchOccurrence>> {
        let mut tx = self.persistence.pool.begin().await?;
        load_dispatch_occurrence(&mut tx, claim.meeting).await
    }

    async fn apply_prejoin_change(
        &self,
        claim: DispatchClaim,
        occurrence: &DispatchOccurrence,
        event: &Occurrence,
    ) -> AppResult<()> {
        let hint = rule_row(
            &mut *self.persistence.pool.acquire().await?,
            occurrence.rule.actor.company,
            occurrence.rule.id,
        )
        .await?
        .ok_or_else(hidden)?;
        let (mut tx, authority) = authorized_tx(
            &self.persistence,
            occurrence.rule.actor,
            hint.target_channel_id,
        )
        .await?;
        lock_settings(&mut tx, claim.meeting.company.as_uuid()).await?;
        let current = rule_row(&mut tx, occurrence.rule.actor.company, occurrence.rule.id)
            .await?
            .ok_or_else(hidden)?;
        let Some(current_occurrence) = load_dispatch_occurrence(&mut tx, claim.meeting).await?
        else {
            return Ok(());
        };
        if hint.target_channel_id != current.target_channel_id
            || current_occurrence.schedule_revision != occurrence.schedule_revision
            || current.rule_revision != occurrence.rule.revision
            || !leased_dispatch(&mut tx, claim).await?
        {
            return Ok(());
        }
        authorize_target(&mut tx, occurrence.rule.actor, authority, current.target()?).await?;
        grant_on(&mut tx, &occurrence.rule)
            .await
            .map_err(integration_error)?;
        set_meeting_audit_actor_on(&mut tx, MeetingAuditActor::Worker(claim.lease.owner)).await?;
        if event.cancelled || event.disqualified {
            cancel_observed_on(&mut tx, &occurrence.rule, event).await?;
        } else if occurrence.rule.selects(event)
            && allow_effect(
                self.policy.as_ref(),
                claim.meeting.company,
                MeetingEffect::Dispatch,
            )
            .await
            .is_ok()
        {
            upsert_schedule(
                &self.persistence,
                &mut tx,
                &current,
                &occurrence.rule,
                event.clone(),
            )
            .await?;
        } else {
            park_dispatch_on(&mut tx, claim.meeting).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

async fn settle_scan(
    tx: &mut PgConnection,
    claim: CalendarClaim,
    rule: &CalendarRule,
    success: bool,
) -> AppResult<bool> {
    let enabled: Option<bool> = sqlx::query_scalar("UPDATE meeting_calendar_rules SET
            lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL,
            enabled=CASE WHEN NOT $6 AND attempts>=8 THEN false ELSE enabled END,
            configuration_revision=CASE WHEN NOT $6 AND attempts>=8 THEN NULL ELSE configuration_revision END,
            attempts=CASE WHEN $6 THEN 0 ELSE attempts END,
            last_synced_at=CASE WHEN $6 THEN clock_timestamp() ELSE last_synced_at END,
            next_sync_at=clock_timestamp()+CASE WHEN $6 THEN interval '2 minutes'
                ELSE (least(2^least(attempts,7),180)+(get_byte(uuid_send(id),15)%7))*interval '1 second' END
         WHERE (company_id,id,rule_revision,lease_owner,lease_execution)=($1,$2,$3,$4,$5)
            AND lease_expires_at>clock_timestamp() RETURNING enabled")
        .bind(rule.actor.company.as_uuid()).bind(rule.id).bind(claim.revision).bind(claim.lease.owner.as_uuid())
        .bind(claim.lease.execution.as_uuid()).bind(success).fetch_optional(&mut *tx).await?;
    if enabled == Some(false) {
        suspend_rule(tx, rule.actor.company.as_uuid(), rule.id).await?;
    }
    Ok(enabled.is_some())
}

async fn cancel_observed_on(
    tx: &mut PgConnection,
    rule: &CalendarRule,
    event: &Occurrence,
) -> AppResult<()> {
    let meeting: Option<Uuid> = sqlx::query_scalar(
        "SELECT occurrence.meeting_session_id FROM meeting_calendar_occurrences AS occurrence
            JOIN meeting_sessions AS session ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
            WHERE (occurrence.company_id,occurrence.rule_id,occurrence.calendar_id)=($1,$2,$3)
              AND (occurrence.occurrence_key=$4 OR occurrence.event_id=$5)
              AND session.status='scheduled' AND session.deletion_requested_at IS NULL
            ORDER BY session.id LIMIT 1 FOR UPDATE OF occurrence,session",
    ).bind(rule.actor.company.as_uuid()).bind(rule.id).bind(&rule.calendar_id).bind(&event.key).bind(&event.event_id)
        .fetch_optional(&mut *tx).await?;
    if let Some(id) = meeting {
        park_dispatch_on(
            tx,
            ScopedMeeting {
                company: rule.actor.company,
                session: MeetingSessionId::new(id),
            },
        )
        .await?;
        cancel_on(
            tx,
            ScopedMeeting {
                company: rule.actor.company,
                session: MeetingSessionId::new(id),
            },
            None,
            false,
        )
        .await?;
    }
    Ok(())
}

async fn park_occurrence_key(
    tx: &mut PgConnection,
    rule: &CalendarRule,
    key: &str,
) -> AppResult<()> {
    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT meeting_session_id FROM meeting_calendar_occurrences
         WHERE (company_id,rule_id,calendar_id,occurrence_key)=($1,$2,$3,$4) AND eligible",
    )
    .bind(rule.actor.company.as_uuid())
    .bind(rule.id)
    .bind(&rule.calendar_id)
    .bind(key)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(id) = existing {
        park_dispatch_on(
            tx,
            ScopedMeeting {
                company: rule.actor.company,
                session: MeetingSessionId::new(id),
            },
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn park_dispatch_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
) -> AppResult<()> {
    sqlx::query("UPDATE meeting_calendar_occurrences SET eligible=false,schedule_revision=schedule_revision+1
        WHERE (company_id,meeting_session_id)=($1,$2) AND eligible")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).execute(&mut *tx).await?;
    sqlx::query("UPDATE meeting_jobs SET state='pending',lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id)=($1,$2) AND action='dispatch' AND state='leased' AND EXISTS(
          SELECT 1 FROM meeting_sessions WHERE (company_id,id)=($1,$2) AND status='scheduled')")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).execute(tx).await?;
    Ok(())
}

pub(super) async fn erase_occurrence_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
) -> AppResult<()> {
    sqlx::query(
        "WITH removed AS (
            DELETE FROM meeting_calendar_occurrences WHERE (company_id,meeting_session_id)=($1,$2)
            RETURNING company_id,replay_digest
         ) INSERT INTO meeting_calendar_suppressions(company_id,replay_digest)
           SELECT company_id,replay_digest FROM removed ON CONFLICT DO NOTHING",
    )
    .bind(meeting.company.as_uuid())
    .bind(meeting.session.as_uuid())
    .execute(tx)
    .await?;
    Ok(())
}

async fn occurrence_digest(
    persistence: &PostgresPersistence,
    tx: &mut PgConnection,
    rule: &CalendarRule,
    occurrence_key: &str,
) -> AppResult<Vec<u8>> {
    let company = rule.actor.company.as_uuid();
    let context = CredentialContext::meeting_credential(
        company,
        company,
        MeetingCredentialSlot::CalendarReplayKey,
    );
    let encrypted: Option<String> = sqlx::query_scalar(
        "SELECT encrypted_calendar_replay_key FROM company_meeting_settings WHERE company_id=$1",
    )
    .bind(company)
    .fetch_one(&mut *tx)
    .await?;
    let cipher = persistence.credential_cipher()?;
    let key = if let Some(encrypted) = encrypted {
        cipher.open_envelope(&context, &encrypted)?
    } else {
        // The scan holds the company's meeting settings lock.
        let key = SecretString::from(format!(
            "{}{}",
            Uuid::new_v4().simple(),
            Uuid::new_v4().simple()
        ));
        let envelope = cipher.seal_envelope(&context, &key)?;
        sqlx::query("UPDATE company_meeting_settings SET encrypted_calendar_replay_key=$2 WHERE company_id=$1")
            .bind(company).bind(envelope).execute(&mut *tx).await?;
        key
    };
    let subject = super::super::integrations::calendar_replay_identity_on(
        tx,
        rule.actor.user,
        rule.account_id,
        calendar_account_provider(rule.provider),
    )
    .await
    .map_err(integration_error)?;
    let identity = serde_json::to_vec(&(
        company,
        rule.actor.user,
        rule.provider.code(),
        subject,
        &rule.calendar_id,
        occurrence_key,
    ))
    .map_err(|_| calendar_unavailable())?;
    let mut mac = Hmac::<Sha256>::new_from_slice(key.expose_secret().as_bytes())
        .map_err(|_| calendar_unavailable())?;
    mac.update(b"openbot/meeting-calendar-replay/v1");
    mac.update(&identity);
    Ok(mac.finalize().into_bytes().to_vec())
}

async fn upsert_schedule(
    p: &PostgresPersistence,
    tx: &mut PgConnection,
    row: &RuleRow,
    rule: &CalendarRule,
    event: Occurrence,
) -> AppResult<()> {
    let (Some(start), Some(link)) = (event.start, event.link.as_ref()) else {
        return Ok(());
    };
    let tenant = rule.actor.company.as_uuid();
    let replay_digest = occurrence_digest(p, tx, rule, &event.key).await?;
    if sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_calendar_suppressions WHERE (company_id,replay_digest)=($1,$2))")
        .bind(tenant).bind(&replay_digest).fetch_one(&mut *tx).await?
    {
        return Ok(());
    }
    let existing: Option<(Uuid, DateTime<Utc>, String, bool, i64, String, Option<Uuid>, i16)> = sqlx::query_as(
        "SELECT session.id,occurrence.observed_start_at,session.status,occurrence.eligible,occurrence.rule_revision,
            occurrence.event_id,session.channel_id,session.access_level
         FROM meeting_calendar_occurrences AS occurrence JOIN meeting_sessions AS session
           ON (session.company_id,session.id)=(occurrence.company_id,occurrence.meeting_session_id)
         WHERE (occurrence.company_id,occurrence.rule_id,occurrence.calendar_id,occurrence.occurrence_key)=($1,$2,$3,$4)
         FOR UPDATE OF session,occurrence",
    ).bind(tenant).bind(rule.id).bind(&rule.calendar_id).bind(&event.key).fetch_optional(&mut *tx).await?;
    let target = row.target()?;
    let id = existing.as_ref().map_or_else(Uuid::new_v4, |row| row.0);
    let meeting = ScopedMeeting {
        company: rule.actor.company,
        session: MeetingSessionId::new(id),
    };
    let envelope = p.seal_meeting_join_url(meeting, link)?;
    let due = start - chrono::Duration::seconds(60);
    if let Some((_, previous, status, eligible, revision, event_id, channel, access_level)) =
        existing
    {
        if status != "scheduled" {
            return Ok(());
        }
        let changed = !eligible
            || previous != start
            || event_id != event.event_id
            || revision != rule.revision;
        if !changed {
            return Ok(());
        }
        if (channel, access_level) != (target.channel_id, target.access_level.as_i16()) {
            // The original target is immutable and this rule revision no longer authorizes it.
            return park_dispatch_on(tx, meeting).await;
        }
        let changed = sqlx::query("UPDATE meeting_sessions SET encrypted_join_url=$3,platform=$4,scheduled_start_at=$5,
            updated_at=clock_timestamp() WHERE (company_id,id)=($1,$2) AND status='scheduled' AND deletion_requested_at IS NULL")
            .bind(tenant).bind(id).bind(envelope).bind(link.platform().as_str()).bind(start).execute(&mut *tx).await?.rows_affected();
        if changed != 1 {
            return Ok(());
        }
        sqlx::query("UPDATE meeting_calendar_occurrences SET eligible=true,event_id=$3,observed_start_at=$4,rule_revision=$5,schedule_revision=schedule_revision+1
            WHERE (company_id,meeting_session_id)=($1,$2)")
            .bind(tenant).bind(id).bind(event.event_id).bind(start).bind(rule.revision).execute(&mut *tx).await?;
    } else {
        sqlx::query(
            "INSERT INTO meeting_sessions(id,company_id,requested_by_user_id,source,status,
            meeting_title,consent_confirmed_at,consent_confirmed_by_user_id,visibility,access_level,
            channel_id,platform,encrypted_join_url,scheduled_start_at)
            SELECT $1,$2,$3,'remote_bot','scheduled',$4,consent_confirmed_at,$3,$5,$6,$7,$8,$9,$10
             FROM meeting_calendar_rules WHERE (company_id,id)=($2,$11)",
        )
        .bind(id)
        .bind(tenant)
        .bind(rule.actor.user)
        .bind(
            event
                .title
                .filter(|title| !title.trim().is_empty())
                .unwrap_or("Calendar meeting".into()),
        )
        .bind(visibility(target))
        .bind(target.access_level.as_i16())
        .bind(target.channel_id)
        .bind(link.platform().as_str())
        .bind(envelope)
        .bind(start)
        .bind(rule.id)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO meeting_calendar_occurrences(company_id,rule_id,calendar_id,occurrence_key,event_id,
            meeting_session_id,rule_revision,observed_start_at,eligible,replay_digest) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,true,$9)")
            .bind(tenant).bind(rule.id).bind(&rule.calendar_id).bind(event.key).bind(event.event_id)
            .bind(id).bind(rule.revision).bind(start).bind(&replay_digest).execute(&mut *tx).await?;
        enqueue_meeting_dispatch_on(tx, meeting, 1, 0).await?;
    }
    sqlx::query("UPDATE meeting_jobs SET state='pending',available_at=$3,attempts=0,
        lease_owner=NULL,lease_execution=NULL,lease_expires_at=NULL
        WHERE (company_id,meeting_session_id)=($1,$2) AND action='dispatch' AND state IN ('pending','leased')")
        .bind(tenant).bind(id).bind(due).execute(tx).await?;
    Ok(())
}

async fn load_dispatch_occurrence(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
) -> AppResult<Option<DispatchOccurrence>> {
    let row: Option<(Uuid,String,String,DateTime<Utc>,i64,i64,bool)> = sqlx::query_as(
        "SELECT rule_id,event_id,occurrence_key,observed_start_at,schedule_revision,rule_revision,eligible
         FROM meeting_calendar_occurrences AS occurrence WHERE (company_id,meeting_session_id)=($1,$2)
         AND NOT EXISTS(SELECT 1 FROM meeting_calendar_suppressions AS erased
           WHERE (erased.company_id,erased.replay_digest)=(occurrence.company_id,occurrence.replay_digest))",
    ).bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).fetch_optional(&mut *tx).await?;
    let Some((id, event_id, key, start, schedule_revision, revision, eligible)) = row else {
        return Ok(None);
    };
    if !eligible {
        return Err(hidden());
    }
    let current = rule_row(tx, meeting.company, id)
        .await?
        .ok_or_else(hidden)?;
    if current.rule_revision != revision {
        return Err(hidden());
    }
    let rule = current.active(tx).await?;
    Ok(Some(DispatchOccurrence {
        meeting,
        event_id,
        key,
        start,
        schedule_revision,
        rule,
    }))
}

pub(super) async fn verify_prejoin_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    proof: Option<&PrejoinProof>,
) -> AppResult<bool> {
    let Some(stored) = load_dispatch_occurrence(tx, meeting).await? else {
        return Ok(proof.is_none());
    };
    let Some(proof) = proof else {
        return Ok(false);
    };
    Ok(proof.occurrence.meeting == meeting
        && proof.occurrence.schedule_revision == stored.schedule_revision
        && proof.occurrence.rule.revision == stored.rule.revision
        && proof.event.key == stored.key
        && proof.event.start == Some(stored.start)
        && stored.rule.selects(&proof.event)
        && grant_on(tx, &stored.rule).await.is_ok())
}

pub(super) async fn dispatch_session(
    p: &PostgresPersistence,
    meeting: ScopedMeeting,
    request: crate::entities::meeting::MeetingRequestId,
) -> AppResult<Option<TargetRow>> {
    Ok(sqlx::query_as("SELECT requested_by_user_id,channel_id,thread_id,access_level FROM meeting_sessions
        WHERE (company_id,id,provider_request_id)=($1,$2,$3) AND status='dispatching' AND deletion_requested_at IS NULL")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(request.as_uuid()).fetch_optional(&p.pool).await?)
}

pub(super) async fn dispatch_still_eligible_on(
    tx: &mut PgConnection,
    meeting: ScopedMeeting,
    request: crate::entities::meeting::MeetingRequestId,
) -> AppResult<bool> {
    let same: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_sessions
      WHERE (company_id,id,provider_request_id)=($1,$2,$3) AND status='dispatching' AND deletion_requested_at IS NULL
        AND (scheduled_start_at IS NULL OR scheduled_start_at>clock_timestamp()))")
        .bind(meeting.company.as_uuid()).bind(meeting.session.as_uuid()).bind(request.as_uuid()).fetch_one(&mut *tx).await?;
    if !same {
        return Ok(false);
    }
    match load_dispatch_occurrence(tx, meeting).await {
        Ok(Some(occurrence)) => Ok(grant_on(tx, &occurrence.rule).await.is_ok()),
        Ok(None) => Ok(true),
        Err(AppError::NotFound(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

async fn leased_dispatch(tx: &mut PgConnection, claim: DispatchClaim) -> AppResult<bool> {
    Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM meeting_jobs AS job
        JOIN meeting_sessions AS session ON (session.company_id,session.id,session.generation)=(job.company_id,job.meeting_session_id,job.generation)
        WHERE (job.company_id,job.meeting_session_id,job.id,job.lease_owner,job.lease_execution)=($1,$2,$3,$4,$5)
          AND job.action='dispatch' AND job.state='leased' AND job.lease_expires_at>clock_timestamp()
          AND session.status='scheduled' AND session.deletion_requested_at IS NULL)")
        .bind(claim.meeting.company.as_uuid()).bind(claim.meeting.session.as_uuid()).bind(claim.lease.row.as_uuid())
        .bind(claim.lease.owner.as_uuid()).bind(claim.lease.execution.as_uuid()).fetch_one(tx).await?)
}

struct CalendarDispatchAuthority {
    persistence: PostgresPersistence,
    policy: Arc<dyn MeetingEgressPolicy>,
    rule: CalendarRule,
    ownership: CalendarOwnership,
    expected: AuthorizedInvocation,
}

#[async_trait]
impl DispatchAuthority for CalendarDispatchAuthority {
    async fn check(
        &self,
        invocation: &AuthorizedInvocation,
        gate: &dyn CredentialDispatchGate,
    ) -> IntegrationResult<()> {
        if Self::digest(invocation)? != Self::digest(&self.expected)?
            || Utc::now() >= invocation.deadline
        {
            return Err(IntegrationError::Denied);
        }
        allow_effect(
            self.policy.as_ref(),
            self.rule.actor.company,
            MeetingEffect::Calendar,
        )
        .await
        .map_err(|_| IntegrationError::Denied)?;
        let company = self.rule.actor.company;
        if matches!(self.ownership, CalendarOwnership::Browse) {
            let (mut tx, _) = authorized_tx(&self.persistence, self.rule.actor, None)
                .await
                .map_err(|_| IntegrationError::Denied)?;
            let settings = lock_settings(&mut tx, company.as_uuid())
                .await
                .map_err(|_| IntegrationError::Denied)?;
            if !settings.enabled || !settings.remote_enabled {
                return Err(IntegrationError::Denied);
            }
            let preview = preview_on(&mut tx, self.rule.actor, self.rule.id).await?;
            if !matches!(
                self.expected.operation.as_str(),
                http::LIST_OPERATION | http::PRIMARY_ID_OPERATION
            ) || preview.account_id != self.rule.account_id
                || preview.account_authorization != self.rule.account_authorization
                || preview.provider != self.rule.provider.code()
            {
                return Err(IntegrationError::Denied);
            }
            grant_on(&mut tx, &self.rule).await?;
            tx.commit().await.map_err(|_| IntegrationError::Storage)?;
            return gate
                .check(
                    invocation,
                    HostAuthorityFacts {
                        owner_is_member: true,
                        connection_enabled: true,
                        action_authorized: true,
                        server_created_provenance: true,
                        kind: InvocationKind::DeterministicHttp,
                        connection_revision: ConnectionRevision::new(1)?,
                        catalog_revision: CatalogRevision::INITIAL,
                    },
                )
                .await;
        }
        let hint = rule_row(
            &mut *self
                .persistence
                .pool
                .acquire()
                .await
                .map_err(|_| IntegrationError::Storage)?,
            company,
            self.rule.id,
        )
        .await
        .map_err(|_| IntegrationError::Storage)?
        .ok_or(IntegrationError::Denied)?;
        let (mut tx, authority) =
            authorized_tx(&self.persistence, self.rule.actor, hint.target_channel_id)
                .await
                .map_err(|_| IntegrationError::Denied)?;
        let settings = lock_settings(&mut tx, company.as_uuid())
            .await
            .map_err(|_| IntegrationError::Denied)?;
        let current = rule_row(&mut tx, company, self.rule.id)
            .await
            .map_err(|_| IntegrationError::Storage)?
            .ok_or(IntegrationError::Denied)?;
        if !current.enabled
            || current.scan_exhausted
            || !settings.enabled
            || !settings.remote_enabled
            || current.rule_revision != self.rule.revision
            || current.user_id != self.rule.actor.user
            || current.target_channel_id != hint.target_channel_id
            || current.calendar_id != self.rule.calendar_id
            || current.use_grant_id != Some(self.rule.grant_id)
            || current.grant_revision != Some(self.rule.grant_revision)
            || current.account_authorization != Some(self.rule.account_authorization)
        {
            return Err(IntegrationError::Denied);
        }
        authorize_target(
            &mut tx,
            self.rule.actor,
            authority,
            current.target().map_err(|_| IntegrationError::Denied)?,
        )
        .await
        .map_err(|_| IntegrationError::Denied)?;
        let owned = match self.ownership {
            CalendarOwnership::Browse => Ok(false),
            CalendarOwnership::Scan(claim) => calendar_claim_live(&mut tx, claim, &self.rule).await,
            CalendarOwnership::Prejoin {
                claim,
                schedule_revision,
            } => match load_dispatch_occurrence(&mut tx, claim.meeting).await {
                Ok(Some(occurrence))
                    if occurrence.schedule_revision == schedule_revision
                        && occurrence.rule.id == self.rule.id
                        && occurrence.rule.revision == self.rule.revision =>
                {
                    leased_dispatch(&mut tx, claim).await
                }
                Ok(_) | Err(AppError::NotFound(_)) => Ok(false),
                Err(error) => Err(error),
            },
        }
        .map_err(|_| IntegrationError::Storage)?;
        if !owned {
            return Err(IntegrationError::Denied);
        }
        // Check the vault under its own row locks. Release those before the gate's credential read,
        // which may obtain a fresh connection, while the host auth and lease facts remain locked.
        let reference =
            PostgresVault::grant_metadata_on(&mut tx, UseGrantId::new(self.rule.grant_id)).await?;
        if reference.revision != invocation.authorization.grant_revision
            || reference.account != invocation.authorization.account
            || !reference.enabled
        {
            return Err(IntegrationError::Denied);
        }
        gate.check(
            invocation,
            HostAuthorityFacts {
                owner_is_member: true,
                connection_enabled: true,
                action_authorized: true,
                server_created_provenance: true,
                kind: InvocationKind::DeterministicHttp,
                connection_revision: ConnectionRevision::new(current.rule_revision)?,
                catalog_revision: CatalogRevision::INITIAL,
            },
        )
        .await?;
        tx.commit().await.map_err(|_| IntegrationError::Storage)?;
        Ok(())
    }
}

impl CalendarDispatchAuthority {
    fn digest(invocation: &AuthorizedInvocation) -> IntegrationResult<[u8; 32]> {
        Ok(
            Sha256::digest(serde_json::to_vec(invocation).map_err(|_| IntegrationError::Invalid)?)
                .into(),
        )
    }
}

struct ReadCalendar;

#[async_trait]
impl BusinessDispatch for ReadCalendar {
    async fn dispatch(
        &self,
        _invocation: &AuthorizedInvocation,
        call: &dyn PreparedBusinessCall,
    ) -> IntegrationResult<ExecutionOutcome> {
        Ok(ExecutionOutcome::Committed {
            data: call.call().await?,
        })
    }
}

impl PostgresMeetingCalendar {
    async fn preview_rule(
        &self,
        mut tx: Transaction<'_, Postgres>,
        actor: MeetingActor,
        owner: VerifiedOwner,
        account: &ConnectedAccount,
        provider: CalendarProvider,
    ) -> AppResult<CalendarRule> {
        let id: Uuid=sqlx::query_scalar(
            "INSERT INTO meeting_calendar_previews(id,company_id,user_id,account_id,account_authorization,provider,expires_at)
             VALUES(gen_random_uuid(),$1,$2,$3,$4,$5,clock_timestamp()+interval '60 seconds')
             ON CONFLICT(company_id,user_id,account_id) DO UPDATE SET
                 account_authorization=excluded.account_authorization,provider=excluded.provider,expires_at=excluded.expires_at
             RETURNING id",
        ).bind(actor.company.as_uuid()).bind(actor.user).bind(account.id.as_uuid())
         .bind(account.authorization_revision.get()).bind(provider.code())
         .fetch_one(&mut *tx).await?;
        tx.commit().await?;
        let grant = self
            .gateway
            .create_use_grant(OwnerConfirmation {
                host_scope: company_binding(actor.company.as_uuid()),
                purpose: InvocationKind::DeterministicHttp,
                expected_authorization: account.authorization_revision,
                owner,
                account: account.id,
                binding: binding(actor.company.as_uuid(), id).map_err(integration_error)?,
                app: app(provider).map_err(integration_error)?,
                destination: ApprovedDestination::parse(provider.origin())
                    .map_err(integration_error)?,
                host_authority: browse_reference(actor.company.as_uuid(), id)
                    .map_err(integration_error)?,
            })
            .await
            .map_err(integration_error)?;
        Ok(CalendarRule {
            id,
            actor,
            provider,
            account_id: account.id.as_uuid(),
            grant_id: grant.id.as_uuid(),
            account_authorization: grant.account_authorization.get(),
            grant_revision: grant.revision.get(),
            revision: 1,
            calendar_id: "primary".into(),
            mode: JoinMode::SelectedEventsOnly,
            title_prefix: None,
            selections: Vec::new(),
        })
    }

    async fn read(
        &self,
        rule: &CalendarRule,
        ownership: CalendarOwnership,
        operation: &str,
        args: serde_json::Value,
    ) -> AppResult<crate::application::integrations::ProviderData> {
        allow_effect(
            self.policy.as_ref(),
            rule.actor.company,
            MeetingEffect::Calendar,
        )
        .await?;
        let grant = {
            let mut tx = self.persistence.pool.begin().await?;
            let grant = grant_on(&mut tx, rule).await.map_err(integration_error)?;
            tx.commit().await?;
            grant
        };
        let request_digest: [u8; 32] =
            Sha256::digest(serde_json::to_vec(&args).map_err(|_| calendar_unavailable())?).into();
        let invocation = AuthorizedInvocation {
            calendar: None,
            sheets: None,
            authorization: AuthorizationSnapshot {
                account: grant.account,
                grant: grant.id,
                client: grant.client,
                binding: grant.binding,
                app: grant.app,
                app_policy: grant.app_policy,
                destination: grant.destination,
                account_authorization: grant.account_authorization,
                grant_revision: grant.revision,
                connection_revision: ConnectionRevision::new(rule.revision)
                    .map_err(integration_error)?,
                catalog_revision: CatalogRevision::INITIAL,
            },
            operation: OperationId::parse(operation).map_err(integration_error)?,
            target: OperationTarget::Http,
            arguments: OperationArguments::new(args).map_err(integration_error)?,
            request_digest,
            correlation: CorrelationId::parse(Uuid::new_v4().to_string())
                .map_err(integration_error)?,
            dispatch: DispatchId::new(Uuid::new_v4()),
            deadline: Utc::now() + chrono::Duration::seconds(15),
            cancellation: CancellationId::parse(Uuid::new_v4().to_string())
                .map_err(integration_error)?,
            host_authority: if matches!(ownership, CalendarOwnership::Browse) {
                browse_reference(rule.actor.company.as_uuid(), rule.id)
            } else {
                host_reference(rule.actor.company.as_uuid(), rule.id, rule.revision)
            }
            .map_err(integration_error)?,
        };
        let cancellation = CancellationToken::new();
        let _cancel_on_drop = cancellation.clone().drop_guard();
        let outcome = self
            .gateway
            .execute_http(
                invocation.clone(),
                ExecutionContext {
                    authority: Arc::new(CalendarDispatchAuthority {
                        persistence: self.persistence.clone(),
                        policy: self.policy.clone(),
                        rule: rule.clone(),
                        ownership,
                        expected: invocation,
                    }),
                    dispatch: Arc::new(ReadCalendar),
                    cancellation,
                    response_bound: if operation == http::PRIMARY_ID_OPERATION {
                        ResponseBound::Standard
                    } else {
                        ResponseBound::Extended
                    },
                },
            )
            .await
            .map_err(integration_error)?;
        match outcome {
            ExecutionOutcome::Committed { data } => Ok(data),
            _ => Err(calendar_unavailable()),
        }
    }
}

#[async_trait]
impl CalendarReader for PostgresMeetingCalendar {
    async fn page(
        &self,
        rule: &CalendarRule,
        claim: CalendarClaim,
        cursor: Option<&SecretString>,
    ) -> AppResult<CalendarPage> {
        let data = self
            .read(
                rule,
                CalendarOwnership::Scan(claim),
                http::LIST_OPERATION,
                http::list_request(rule, claim.window, cursor)?,
            )
            .await?;
        let body_bytes = data.value()["body_bytes"]
            .as_u64()
            .and_then(|bytes| usize::try_from(bytes).ok())
            .ok_or_else(calendar_unavailable)?;
        http::normalized_page(rule, &data.value()["body"], body_bytes)
    }

    async fn event(
        &self,
        rule: &CalendarRule,
        claim: DispatchClaim,
        occurrence: &DispatchOccurrence,
    ) -> AppResult<Option<Occurrence>> {
        let data = self
            .read(
                rule,
                CalendarOwnership::Prejoin {
                    claim,
                    schedule_revision: occurrence.schedule_revision,
                },
                http::GET_OPERATION,
                http::get_request(rule, &occurrence.event_id)?,
            )
            .await?;
        http::normalized_event(rule, &data.value()["body"]).map(Some)
    }
}

#[async_trait]
impl CalendarBrowser for PostgresMeetingCalendar {
    async fn accounts(&self, actor: MeetingActor) -> AppResult<Vec<CalendarAccountChoice>> {
        let (tx, _) = authorized_tx(&self.persistence, actor, None).await?;
        tx.commit().await?;
        let owner = VerifiedOwner::from_verified_client(owner_for_user(actor.user));
        let result = self
            .gateway
            .list_accounts(
                &owner,
                crate::domain::integrations::PageRequest::new(None, 50)
                    .map_err(integration_error)?,
            )
            .await
            .map_err(integration_error)?;
        Ok(result
            .accounts
            .into_iter()
            .filter_map(|account| {
                let provider = match account.provider_id.as_str() {
                    "google-calendar" => CalendarProvider::GoogleCalendar,
                    "microsoft" => CalendarProvider::MicrosoftOutlook,
                    _ => return None,
                };
                (account.status == AccountStatus::Ready).then(|| CalendarAccountChoice {
                    id: account.id.as_uuid(),
                    provider,
                    label: account.metadata.label().to_owned(),
                })
            })
            .collect())
    }

    async fn browse_primary(
        &self,
        actor: MeetingActor,
        account: Uuid,
    ) -> AppResult<CalendarBrowsePage> {
        allow_effect(self.policy.as_ref(), actor.company, MeetingEffect::Calendar).await?;
        let owner = VerifiedOwner::from_verified_client(owner_for_user(actor.user));
        let account = self
            .gateway
            .get_account(&owner, AccountId::new(account))
            .await
            .map_err(integration_error)?;
        let provider = match account.provider_id.as_str() {
            "google-calendar" => CalendarProvider::GoogleCalendar,
            "microsoft" => CalendarProvider::MicrosoftOutlook,
            _ => return Err(hidden()),
        };
        if account.status != AccountStatus::Ready {
            return Err(hidden());
        }
        let (tx, _) = authorized_tx(&self.persistence, actor, None).await?;
        let rule = self
            .preview_rule(tx, actor, owner, &account, provider)
            .await?;
        let id = rule.id;
        let start = Utc::now();
        let data = self
            .read(
                &rule,
                CalendarOwnership::Browse,
                http::LIST_OPERATION,
                http::list_request(
                    &rule,
                    CalendarWindow {
                        start,
                        end: start + chrono::Duration::days(7),
                    },
                    None,
                )?,
            )
            .await?;
        let (mut tx, authority) = authorized_tx(&self.persistence, actor, None).await?;
        preview_on(&mut tx, actor, id)
            .await
            .map_err(integration_error)?;
        grant_on(&mut tx, &rule).await.map_err(integration_error)?;
        let saved: Option<(Uuid,i64,bool,Option<Uuid>,i16)> = sqlx::query_as(
            "SELECT id,rule_revision,enabled,target_channel_id,access_level FROM meeting_calendar_rules
             WHERE (company_id,user_id,integration_account_id,calendar_id,join_mode)=($1,$2,$3,'primary','selected_events_only')
             ORDER BY enabled DESC,consent_confirmed_at DESC,id LIMIT 1",
        ).bind(actor.company.as_uuid()).bind(actor.user).bind(rule.account_id)
          .fetch_optional(&mut *tx).await?;
        let current_rule = if let Some((id, revision, enabled, channel_id, level)) = saved {
            let access_level =
                AccessLevel::try_from(level).map_err(|why| AppError::Internal(why.into()))?;
            let saved_target = MeetingTarget {
                channel_id,
                thread_id: None,
                access_level,
            };
            let target = match authorize_target(&mut tx, actor, authority, saved_target).await {
                Ok(()) => Some(saved_target),
                Err(AppError::NotFound(_)) => None,
                Err(error) => return Err(error),
            };
            let selections = selections_on(&mut tx, actor.company.as_uuid(), id)
                .await?
                .into_iter()
                .collect();
            Some(CalendarBrowseRule {
                id,
                revision,
                enabled,
                target,
                access_level,
                selections,
            })
        } else {
            None
        };
        tx.commit().await?;
        let body_bytes = data.value()["body_bytes"]
            .as_u64()
            .and_then(|size| usize::try_from(size).ok())
            .ok_or_else(calendar_unavailable)?;
        let page = http::normalized_page(&rule, &data.value()["body"], body_bytes)?;
        Ok(CalendarBrowsePage {
            account: rule.account_id,
            account_authorization: rule.account_authorization,
            provider,
            current_rule,
            occurrences: page
                .events
                .into_iter()
                .filter(|event| !event.cancelled && !event.disqualified && event.link.is_some())
                .filter_map(|event| {
                    Some(CalendarBrowseOccurrence {
                        key: event.key,
                        series: event.series_id,
                        title: event.title.unwrap_or_else(|| "Calendar meeting".into()),
                        start: event.start?,
                    })
                })
                .collect(),
        })
    }
}
