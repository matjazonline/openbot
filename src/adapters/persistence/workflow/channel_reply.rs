//! Selection and frozen admission ownership. Publication is a later durable owner.
use super::*;
use crate::application::workflow::channel_reply::{
    ChannelReplies, ChannelReplyContract, ChannelReplySettings, ConfigureChannelReply,
    ConfigureResponder, ReplySettingsRevision, ReplyText, SelectedResponder,
};
use crate::entities::transport::PrincipalId;
use serde_json::Value;

#[derive(sqlx::FromRow)]
struct SettingsRow {
    revision: i64,
    binding_id: Option<Uuid>,
    binding_revision: Option<i64>,
    contract: Option<Value>,
    approval_policy: Option<Value>,
}

impl SettingsRow {
    fn settings(self) -> AppResult<ChannelReplySettings> {
        let responder = match (self.binding_id, self.binding_revision, self.contract) {
            (None, None, None) => None,
            (Some(binding), Some(revision), Some(contract)) => Some(SelectedResponder {
                binding: WorkflowBindingId::new(binding),
                configuration_revision: BindingRevision::new(
                    u64::try_from(revision).map_err(|_| invalid())?,
                )
                .ok_or_else(invalid)?,
                contract: serde_json::from_value(contract).map_err(|_| invalid())?,
            }),
            _ => return Err(invalid()),
        };
        Ok(ChannelReplySettings {
            revision: ReplySettingsRevision::try_from(
                u64::try_from(self.revision).map_err(|_| invalid())?,
            )
            .map_err(|_| invalid())?,
            responder,
            approval_policy: self
                .approval_policy
                .map(serde_json::from_value)
                .transpose()
                .map_err(|_| invalid())?,
        })
    }
}

/// A desk's or agent's single selection.
pub(super) async fn settings_on(
    db: &mut PgConnection,
    company: CompanyId,
    target: AddressTarget,
) -> AppResult<Option<ChannelReplySettings>> {
    keyed_settings_on(db, company, target, None).await
}

/// A desk's or agent's selection (`member` is `None`), or one room member's (09R-P03-D1 D1.2).
pub(super) async fn keyed_settings_on(
    db: &mut PgConnection,
    company: CompanyId,
    target: AddressTarget,
    member: Option<PrincipalId>,
) -> AppResult<Option<ChannelReplySettings>> {
    sqlx::query_as::<_, SettingsRow>(
        "SELECT revision,binding_id,binding_revision,contract,approval_policy FROM channel_reply_settings \
         WHERE company_id=$1 AND channel_id IS NOT DISTINCT FROM $2::uuid AND principal_id IS NOT DISTINCT FROM $3::uuid \
           AND member_principal_id IS NOT DISTINCT FROM $4::uuid",
    )
    .bind(company.as_uuid())
    .bind(target.desk_id())
    .bind(target.principal_id().map(|id| id.as_uuid()))
    .bind(member.map(|id| id.as_uuid()))
    .fetch_optional(db)
    .await?
    .map(SettingsRow::settings)
    .transpose()
}

/// Only the just-created native binding is selected, inside provisioning's savepoint.
/// Caller authorization and account locks already belong to the provisioning transaction.
pub(super) async fn bootstrap_native_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    target: AddressTarget,
    actor: WorkflowActor,
    binding: WorkflowBindingId,
) -> AppResult<()> {
    bootstrap_on(tx, company, target, None, actor, binding, native_contract()).await
}

/// A room member's binding becomes that member's selection, with the room contract, inside the
/// roster transaction that provisioned it. A re-add re-selects the binding's new revision.
pub(super) async fn bootstrap_member_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    room: Uuid,
    member: PrincipalId,
    actor: WorkflowActor,
    binding: WorkflowBindingId,
) -> AppResult<()> {
    let target = AddressTarget::Desk(room);
    let Some(current) = keyed_settings_on(tx, company, target, Some(member)).await? else {
        return bootstrap_on(
            tx,
            company,
            target,
            Some(member),
            actor,
            binding,
            room_contract(),
        )
        .await;
    };
    let binding_state = binding_rows::read_binding(tx, company, binding)
        .await?
        .ok_or_else(missing)?;
    let request = ConfigureChannelReply {
        company,
        target,
        actor,
        expected: Some(current.revision),
        responder: Some(ConfigureResponder {
            binding,
            expected_binding_revision: binding_state.revision,
            contract: room_contract(),
        }),
        approval_policy: current.approval_policy,
    };
    configure_member_reply_on(tx, &request, Some(member)).await?;
    Ok(())
}

async fn bootstrap_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    target: AddressTarget,
    member: Option<PrincipalId>,
    actor: WorkflowActor,
    binding: WorkflowBindingId,
    contract: ChannelReplyContract,
) -> AppResult<()> {
    authorize_settings(tx, company, target, actor).await?;
    if keyed_settings_on(tx, company, target, member)
        .await?
        .is_some()
    {
        return Err(conflict());
    }
    let binding_state = binding_rows::read_binding(tx, company, binding)
        .await?
        .ok_or_else(missing)?;
    // A native binding runs as whoever bootstraps it; a room member binding runs as the room's
    // actor, which the binding writer already checked (09R-P03-D1 D1.4).
    if member.is_none() && binding_state.configuration.run_as() != actor.into() {
        return Err(conflict());
    }
    let request = ConfigureChannelReply {
        company,
        target,
        actor,
        expected: None,
        responder: Some(ConfigureResponder {
            binding,
            expected_binding_revision: binding_state.revision,
            contract,
        }),
        approval_policy: None,
    };
    let state = ChannelReplySettings {
        revision: ReplySettingsRevision::try_from(1).expect("initial revision"),
        responder: selected_on(tx, &request).await?,
        approval_policy: None,
    };
    write_settings(tx, &request, member, &state).await
}

pub(in crate::adapters::persistence) async fn save_setup_response_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
    member: Option<PrincipalId>,
    authority: &crate::adapters::persistence::company::sandbox::BindingSetupAuthority,
) -> AppResult<()> {
    let (_, state) = setup_response_state(tx, request, member, authority).await?;
    validate_reviewers(tx, request).await?;
    write_settings(tx, request, member, &state).await
}

pub(in crate::adapters::persistence) async fn save_setup_response_with_policy_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
    member: Option<PrincipalId>,
    authority: &crate::adapters::persistence::company::sandbox::BindingSetupAuthority,
    original_reviewers: &[Uuid],
) -> AppResult<()> {
    let (source, state) = setup_response_state(tx, request, member, authority).await?;
    let selected = state.responder.as_ref().ok_or_else(missing)?;
    let policy = state.approval_policy.as_ref().ok_or_else(missing)?;
    super::sandbox_reply_policy::install_on(
        tx,
        request,
        selected.binding,
        source,
        policy,
        original_reviewers,
    )
    .await?;
    write_settings(tx, request, member, &state).await
}

async fn setup_response_state(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
    member: Option<PrincipalId>,
    authority: &crate::adapters::persistence::company::sandbox::BindingSetupAuthority,
) -> AppResult<(Uuid, ChannelReplySettings)> {
    let source = authority
        .verify_on(tx, request.company, request.actor.user_id())
        .await?;
    let selection = request.responder.as_ref().ok_or_else(missing)?;
    if request.expected.is_some()
        || keyed_settings_on(tx, request.company, request.target, member)
            .await?
            .is_some()
    {
        return Err(conflict());
    }
    let owned: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM workflow_bindings AS binding
         JOIN workflow_binding_events AS event ON event.company_id=binding.company_id
            AND event.binding_id=binding.id AND event.state_revision=binding.state_revision
         WHERE binding.company_id=$1 AND binding.id=$2 AND binding.active
           AND binding.member_principal_id IS NOT DISTINCT FROM $3 AND event.setup_source_company_id=$4
           AND event.actor_id=$5 AND event.event_kind='activated')",
    ).bind(request.company.as_uuid()).bind(selection.binding.as_uuid())
        .bind(member.map(|principal| principal.as_uuid())).bind(source).bind(request.actor.user_id())
        .fetch_one(&mut **tx).await?;
    if !owned {
        return Err(missing());
    }
    let state = ChannelReplySettings {
        revision: ReplySettingsRevision::try_from(1).expect("initial revision"),
        responder: selected_on(tx, request).await?,
        approval_policy: request.approval_policy.clone(),
    };
    Ok((source, state))
}

#[async_trait]
impl ChannelReplies for PostgresPersistence {
    async fn channel_reply_settings(
        &self,
        company: CompanyId,
        target: AddressTarget,
        actor: WorkflowActor,
    ) -> AppResult<Option<ChannelReplySettings>> {
        let mut tx = self.pool.begin().await?;
        authorize_settings(&mut tx, company, target, actor).await?;
        let settings = settings_on(&mut tx, company, target).await?;
        tx.commit().await?;
        Ok(settings)
    }

    async fn configure_channel_reply(
        &self,
        request: ConfigureChannelReply,
    ) -> AppResult<ChannelReplySettings> {
        let mut tx = self.pool.begin().await?;
        let state = configure_reply_on(&mut tx, &request).await?;
        tx.commit().await?;
        Ok(state)
    }
}

/// One responder configuration on the caller's transaction: the accounts it names, the channel
/// row, the expected revision, the selection and reviewer checks, then the write.
/// `configure_channel_reply` and a department desk following its lead (01DEP-P03-D9) both
/// configure through it.
pub(super) async fn configure_reply_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
) -> AppResult<ChannelReplySettings> {
    configure_member_reply_on(tx, request, None).await
}

/// `configure_reply_on` for one room member's selection (`member` set, the target is the room).
pub(super) async fn configure_member_reply_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
    member: Option<PrincipalId>,
) -> AppResult<ChannelReplySettings> {
    let protected = super::sandbox_reply_policy::selected_policy_on(tx, request, member).await?;
    let reviewer_ids = if protected.is_some() {
        &[][..]
    } else {
        request
            .approval_policy
            .as_ref()
            .map_or(&[][..], |policy| policy.reviewers())
    };
    let approval_accounts = lock_settings_accounts(tx, request, reviewer_ids).await?;
    authorize_settings(tx, request.company, request.target, request.actor).await?;
    if let AddressTarget::Desk(desk) = request.target {
        crate::adapters::persistence::department::require_active_desk_on(tx, request.company, desk)
            .await?;
    }
    if super::approval_accounts::resolve_on(tx, request.company, reviewer_ids).await?
        != approval_accounts
    {
        return Err(missing());
    }
    let query = match request.target {
        AddressTarget::Desk(_) => {
            "SELECT id FROM channels WHERE company_id=$1 AND id=$2 FOR UPDATE"
        }
        AddressTarget::Principal(_) => {
            "SELECT id FROM principals WHERE company_id=$1 AND id=$2 AND kind='agent' FOR UPDATE"
        }
    };
    let id = match request.target {
        AddressTarget::Desk(id) => id,
        AddressTarget::Principal(id) => id.as_uuid(),
    };
    sqlx::query(query)
        .bind(request.company.as_uuid())
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(missing)?;
    let current = keyed_settings_on(tx, request.company, request.target, member).await?;
    if current.as_ref().map(|value| value.revision) != request.expected {
        return Err(conflict());
    }
    if let Some((binding, policy)) = &protected {
        if super::sandbox_reply_policy::selected_policy_on(tx, request, member).await? != protected
        {
            return Err(conflict());
        }
        if request
            .responder
            .as_ref()
            .map(|selection| selection.binding.as_uuid())
            != Some(*binding)
            || request.approval_policy.as_ref() != Some(policy)
        {
            return Err(AppError::CloneOnlySetup);
        }
    }
    let responder = selected_on(tx, request).await?;
    if protected.is_none() {
        validate_reviewers(tx, request).await?;
    }
    let next = request
        .expected
        .map_or(0, ReplySettingsRevision::get)
        .checked_add(1)
        .ok_or_else(conflict)?;
    let state = ChannelReplySettings {
        revision: ReplySettingsRevision::try_from(next).map_err(|_| conflict())?,
        responder,
        approval_policy: request.approval_policy.clone(),
    };
    write_settings(tx, request, member, &state).await?;
    tracing::info!(company=%request.company.as_uuid(),target=%request.target,
        revision=next,"Channel responder configured");
    Ok(state)
}

/// A room member's reply: the native reply, addressing the members the result names.
pub(super) fn room_contract() -> ChannelReplyContract {
    ChannelReplyContract {
        recipients: Some(
            "/input/mentions"
                .to_owned()
                .try_into()
                .expect("room recipients reference"),
        ),
        ..native_contract()
    }
}

/// The reply a provisioned native workflow sends: its body, under the subject "Response".
pub(super) fn native_contract() -> ChannelReplyContract {
    ChannelReplyContract {
        format_version: 1,
        subject: ReplyText::Literal {
            literal: "Response".into(),
        },
        body: ReplyText::Reference {
            r#ref: "/input/body"
                .to_owned()
                .try_into()
                .expect("native response reference"),
        },
        recipients: None,
    }
}

async fn lock_settings_accounts(
    db: &mut PgConnection,
    request: &ConfigureChannelReply,
    reviewer_ids: &[Uuid],
) -> AppResult<Vec<super::approval_accounts::PrincipalAccount>> {
    let mut accounts = vec![request.actor.user_id()];
    let approval_accounts =
        super::approval_accounts::resolve_on(db, request.company, reviewer_ids).await?;
    accounts.extend(approval_accounts.iter().map(|mapping| mapping.user_id));
    if let Some(responder) = &request.responder {
        let run_as: Option<Option<Uuid>> = sqlx::query_scalar("SELECT revision.run_as_user_id FROM workflow_bindings AS binding \
            JOIN workflow_binding_revisions AS revision ON revision.company_id=binding.company_id AND revision.binding_id=binding.id \
            AND revision.revision=binding.configuration_revision WHERE binding.company_id=$1 AND binding.id=$2")
            .bind(request.company.as_uuid()).bind(responder.binding.as_uuid()).fetch_optional(&mut *db).await?;
        accounts.extend(run_as.flatten());
    }
    accounts.sort_unstable();
    accounts.dedup();
    let locked: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE id=ANY($1) ORDER BY id FOR SHARE")
            .bind(&accounts)
            .fetch_all(db)
            .await?;
    if locked != accounts {
        return Err(missing());
    }
    Ok(approval_accounts)
}

async fn authorize_settings(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    target: AddressTarget,
    actor: WorkflowActor,
) -> AppResult<()> {
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut **tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout = '20s'")
        .execute(&mut **tx)
        .await?;
    management::authorize_association_on(tx, company, actor, RelatedAssociation::inbox(target))
        .await?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn validate_reviewers(
    db: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
) -> AppResult<()> {
    let Some(policy) = &request.approval_policy else {
        return Ok(());
    };
    for principal in policy.reviewers() {
        let user: Uuid = sqlx::query_scalar(
            "SELECT user_id FROM principals WHERE company_id=$1 AND id=$2 AND kind='person'",
        )
        .bind(request.company.as_uuid())
        .bind(principal)
        .fetch_optional(&mut **db)
        .await?
        .ok_or_else(missing)?;
        let actor = WorkflowActor::authenticated(user)?;
        let reviewer = authority::authorize_reviewer_on(db, request.company, actor).await?;
        if !reviewer.privileged {
            return Err(AppError::BadRequest(
                "Final reply reviewers must be company admins".into(),
            ));
        }
        association::authorize_association(
            db,
            request.company,
            actor,
            RelatedAssociation::inbox(request.target),
        )
        .await?;
    }
    Ok(())
}

async fn selected_on(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
) -> AppResult<Option<SelectedResponder>> {
    let Some(selection) = &request.responder else {
        return Ok(None);
    };
    let state = binding_rows::read_binding(tx, request.company, selection.binding)
        .await?
        .ok_or_else(missing)?;
    if !state.active
        || state.revision != selection.expected_binding_revision
        || state.association != RelatedAssociation::inbox(request.target)
        || state.configuration.message_trigger().is_none()
    {
        return Err(conflict());
    }
    let configuration = &state.configuration;
    if let Some(actor) = configuration.run_as().user() {
        management::authorize_association_on(
            tx,
            request.company,
            actor,
            RelatedAssociation::inbox(request.target),
        )
        .await?;
        // Plan 11 04D: selecting a responder on a desk (never a room, whose automation actor does not
        // need roster membership) also requires its run-as person to see the desk.
        if let AddressTarget::Desk(desk) = request.target {
            let is_desk: bool = sqlx::query_scalar(
                "SELECT kind = 'desk' FROM channels WHERE company_id = $1 AND id = $2",
            )
            .bind(request.company.as_uuid())
            .bind(desk)
            .fetch_optional(&mut **tx)
            .await?
            .unwrap_or(false);
            if is_desk {
                association::authorize_association(
                tx,
                request.company,
                actor,
                RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            )
            .await
            .map_err(|error| match error {
                AppError::NotFound(_) => AppError::BadRequest(
                    "binding.run_as_cannot_see_desk: the binding's run-as person cannot see its desk"
                        .into(),
                ),
                other => other,
            })?;
            }
        }
        bindings::verify_selection(tx, configuration, actor).await?;
    } else if let binding::BindingRunAs::StandIn(standin) = configuration.run_as() {
        bindings::check_standin_association_on(
            tx,
            request.company,
            standin,
            RelatedAssociation::inbox(request.target),
        )
        .await?;
    }
    let reach = resources::association_reach_on(
        tx,
        request.company,
        RelatedAssociation::inbox(request.target),
    )
    .await?;
    resources::check_readiness(
        tx,
        resources::ReadinessSelection::of(
            configuration.as_ref(),
            reach,
            // Choosing a responder is a configuration write (B2-F8).
            crate::app_error::UnitCheckStage::Binding,
        ),
    )
    .await?;
    selection.contract.validate(
        configuration
            .bundle()
            .compiled()
            .graph()
            .definition()
            .output_schema
            .as_ref()
            .unwrap_or(&Value::Bool(true)),
    )?;
    Ok(Some(SelectedResponder {
        binding: selection.binding,
        configuration_revision: configuration.revision(),
        contract: selection.contract.clone(),
    }))
}

async fn write_settings(
    tx: &mut Transaction<'_, Postgres>,
    request: &ConfigureChannelReply,
    member: Option<PrincipalId>,
    state: &ChannelReplySettings,
) -> AppResult<()> {
    let selection = state.responder.as_ref();
    let contract = selection
        .map(|value| serde_json::to_value(&value.contract))
        .transpose()
        .map_err(|_| invalid())?;
    // One arbiter per target kind (09R-P03-D1 r2 F1).
    let conflict = match (request.target, member) {
        (AddressTarget::Desk(_), None) => {
            "(company_id,channel_id) WHERE channel_id IS NOT NULL AND member_principal_id IS NULL"
        }
        (AddressTarget::Desk(_), Some(_)) => "(company_id,channel_id,member_principal_id)",
        (AddressTarget::Principal(_), None) => "(company_id,principal_id)",
        (AddressTarget::Principal(_), Some(_)) => return Err(invalid()),
    };
    let query = format!(
        "INSERT INTO channel_reply_settings(company_id,channel_id,revision,binding_id,binding_revision,contract,approval_policy,principal_id,member_principal_id) \
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT {conflict} DO UPDATE \
         SET revision=EXCLUDED.revision,binding_id=EXCLUDED.binding_id,\
         binding_revision=EXCLUDED.binding_revision,contract=EXCLUDED.contract,approval_policy=EXCLUDED.approval_policy"
    );
    sqlx::query(&query)
        .bind(request.company.as_uuid())
        .bind(request.target.desk_id())
        .bind(revision(state.revision.get())?)
        .bind(selection.map(|value| value.binding.as_uuid()))
        .bind(
            selection
                .map(|value| revision(value.configuration_revision.get()))
                .transpose()?,
        )
        .bind(contract)
        .bind(
            state
                .approval_policy
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
                .map_err(|_| invalid())?,
        )
        .bind(request.target.principal_id().map(|id| id.as_uuid()))
        .bind(member.map(|id| id.as_uuid()))
        .execute(&mut **tx)
        .await
        .map_err(write_error)?;
    Ok(())
}

pub(super) async fn frozen_revision(
    db: &mut PgConnection,
    company: CompanyId,
    binding: WorkflowBindingId,
    trigger: &TriggerRef,
) -> AppResult<Option<BindingRevision>> {
    let TriggerSource::Message { message_id } = trigger.source() else {
        return Ok(None);
    };
    sqlx::query_scalar::<_, i64>(
        "SELECT binding_revision FROM channel_reply_contexts WHERE company_id=$1 AND intent_id=$2 \
         AND binding_id=$3 AND message_id=$4",
    )
    .bind(company.as_uuid())
    .bind(trigger.trigger_id().as_uuid())
    .bind(binding.as_uuid())
    .bind(message_id.as_uuid())
    .fetch_optional(db)
    .await?
    .map(|value| {
        BindingRevision::new(u64::try_from(value).map_err(|_| invalid())?).ok_or_else(invalid)
    })
    .transpose()
}

pub(super) async fn link_run(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedAdmission,
    run: RunId,
) -> AppResult<()> {
    let Some(AdmissionClaim::Message(claim)) = command.admission_claim() else {
        return Ok(());
    };
    link_intent_run_on(
        tx,
        claim.company,
        claim.intent,
        command.binding().id(),
        command.binding().revision(),
        run,
    )
    .await
}

pub(super) async fn link_intent_run_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    intent: Uuid,
    binding: WorkflowBindingId,
    selected: BindingRevision,
    run: RunId,
) -> AppResult<()> {
    let linked = sqlx::query_scalar::<_,Uuid>(
        "INSERT INTO channel_reply_runs(company_id,owner_kind,intent_id,run_id,binding_id,binding_revision) \
         SELECT company_id,'ingress',intent_id,$3,binding_id,binding_revision FROM channel_reply_contexts \
         WHERE company_id=$1 AND intent_id=$2 AND binding_id=$4 AND binding_revision=$5 \
         ON CONFLICT(company_id,owner_id) DO UPDATE SET run_id=channel_reply_runs.run_id RETURNING run_id",
    )
    .bind(company.as_uuid())
    .bind(intent)
    .bind(run.as_uuid())
    .bind(binding.as_uuid())
    .bind(revision(selected.get())?)
    .fetch_optional(&mut **tx)
    .await?;
    if linked.is_some_and(|saved| saved != run.as_uuid()) {
        return Err(conflict());
    }
    Ok(())
}
