use super::*;
use crate::application::workflow::binding::BindingRunAs;
use binding_rows::{read_binding, read_version};

#[derive(Clone, Copy)]
enum Change {
    Configuration,
    Activate,
    Deactivate,
}
impl Change {
    fn event(self) -> &'static str {
        match self {
            Self::Configuration => "configured",
            Self::Activate => "activated",
            Self::Deactivate => "deactivated",
        }
    }
}

#[async_trait]
impl BindingLifecycle for PostgresPersistence {
    async fn binding(
        &self,
        company: CompanyId,
        binding: WorkflowBindingId,
    ) -> AppResult<Option<BindingState>> {
        read_binding(&mut *self.pool.acquire().await?, company, binding).await
    }

    async fn save_binding(&self, command: PreparedBinding) -> AppResult<()> {
        let run_as = command.state().configuration.run_as().columns().0;
        let mut tx = management::begin_with_accounts(
            self,
            command.state().configuration.company_id(),
            command.actor(),
            run_as.as_slice(),
        )
        .await?;
        save_binding_on(&mut tx, &command).await?;
        tx.commit().await?;
        Ok(())
    }
}

/// One binding change on the caller's transaction: company lock and association access, then the
/// change's checks, head, revision and event. `save_binding` and assistant provisioning (p08
/// D2.3) both write through it.
pub(super) async fn save_binding_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
) -> AppResult<()> {
    let company = command.state().configuration.company_id();
    management::authorize_association_on(tx, company, command.actor(), command.state().association)
        .await?;
    save_binding_change_on(tx, command, None).await
}

pub(in crate::adapters::persistence) async fn save_setup_binding_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
    authority: &crate::adapters::persistence::company::sandbox::BindingSetupAuthority,
) -> AppResult<()> {
    let configuration = &command.state().configuration;
    let source = authority
        .verify_on(tx, configuration.company_id(), command.actor().user_id())
        .await?;
    if configuration.run_as().user().is_some() {
        return Err(missing());
    }
    save_binding_change_on(tx, command, Some(source)).await
}

async fn save_binding_change_on(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
    setup_source: Option<Uuid>,
) -> AppResult<()> {
    let state = command.state();
    let configuration = &state.configuration;
    let company = configuration.company_id();
    if let Some(AddressTarget::Principal(principal)) = state.association.target() {
        let agent: bool =
            sqlx::query_scalar("SELECT kind='agent' FROM principals WHERE company_id=$1 AND id=$2")
                .bind(company.as_uuid())
                .bind(principal.as_uuid())
                .fetch_one(&mut **tx)
                .await?;
        if !agent {
            return Err(AppError::BadRequest(
                "Workflow bindings require an agent's direct address".into(),
            ));
        }
    }
    // All workflow lifecycle mutations serialize on company before their heads.
    let current = read_binding(tx, company, configuration.id()).await?;
    let change = validate_change(command, current.as_ref())?;
    if setup_source.is_some()
        && (configuration.revision().get() != 1
            || !matches!(
                (state.revision.get(), change),
                (1, Change::Configuration) | (2, Change::Activate)
            ))
    {
        return Err(conflict());
    }
    // Plan08 02B.4: deactivating stops work and stays allowed on an archived unit's desk;
    // configuring or activating there is refused.
    if !matches!(change, Change::Deactivate)
        && let Some(AddressTarget::Desk(desk)) = state.association.target()
    {
        crate::adapters::persistence::department::require_active_desk_on(tx, company, desk).await?;
    }
    if state.active {
        super::role_binding::check_on(tx, configuration, state.association).await?;
    }
    if !matches!(change, Change::Deactivate) {
        verify_selection_for_seat_on(
            tx,
            configuration,
            configuration.run_as().user().map(|_| command.actor()),
        )
        .await?;
        let reach = resources::association_reach_on(tx, company, state.association).await?;
        resources::check_readiness(
            tx,
            resources::ReadinessSelection::of(
                configuration.as_ref(),
                reach,
                crate::app_error::UnitCheckStage::Binding,
            ),
        )
        .await?;
        check_run_as(tx, command, current.as_ref()).await?;
        if state.active && configuration.message_trigger().is_some() {
            check_message_binding_cap(tx, command).await?;
        }
    }
    if current.is_some() && matches!(change, Change::Configuration) {
        schedules::revalidate_schedules(tx, configuration, state.association).await?;
    }
    write_head(tx, command).await?;
    if matches!(change, Change::Configuration) {
        insert_configuration(tx, command).await?;
    }
    let acting = if setup_source.is_some() {
        None
    } else {
        management::association_role_on(tx, company, command.actor(), state.association).await?
    };
    sqlx::query("INSERT INTO workflow_binding_events (company_id, binding_id, state_revision, configuration_revision, event_kind, actor_id, acting_role, setup_source_company_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
        .bind(company.as_uuid()).bind(configuration.id().as_uuid()).bind(revision(state.revision.get())?)
        .bind(revision(configuration.revision().get())?).bind(change.event()).bind(command.actor().user_id())
        .bind(acting.map(|role| role.to_string()))
        .bind(setup_source)
        .execute(&mut **tx).await.map_err(write_error)?;
    // A copy of authority-carrying configuration is rewritten by every writer of its source
    // (src/AGENTS.md): an agent's room member bindings follow its direct binding (fix-review D4.1).
    super::provisioning::follow_direct_binding_on(tx, command).await
}

fn validate_change(command: &PreparedBinding, current: Option<&BindingState>) -> AppResult<Change> {
    let state = command.state();
    let expected = command.expected().map_or(0, BindingStateRevision::get);
    if state.revision.get() != expected.checked_add(1).ok_or_else(conflict)? {
        return Err(conflict());
    }
    let Some(previous) = current else {
        if command.expected().is_some() || state.configuration.revision().get() != 1 || state.active
        {
            return Err(conflict());
        }
        return Ok(Change::Configuration);
    };
    if command.expected() != Some(previous.revision) || state.association != previous.association {
        return Err(conflict());
    }
    let old = &previous.configuration;
    let new = &state.configuration;
    if new.revision().get() == old.revision().get().checked_add(1).ok_or_else(conflict)? {
        if state.active != previous.active {
            return Err(conflict());
        }
        return Ok(Change::Configuration);
    }
    if new.revision() != old.revision()
        || new.params() != old.params()
        || new.resources() != old.resources()
        || new.run_as() != old.run_as()
        || new.message_trigger() != old.message_trigger()
        || store_bundle(new.bundle())? != store_bundle(old.bundle())?
    {
        return Err(conflict());
    }
    Ok(if state.active {
        Change::Activate
    } else {
        Change::Deactivate
    })
}

pub(super) async fn verify_selection(
    tx: &mut Transaction<'_, Postgres>,
    configuration: &binding::ConfiguredBinding,
    actor: WorkflowActor,
) -> AppResult<()> {
    verify_selection_for_seat_on(tx, configuration, Some(actor)).await
}

pub(super) async fn verify_selection_for_seat_on(
    tx: &mut Transaction<'_, Postgres>,
    configuration: &binding::ConfiguredBinding,
    actor: Option<WorkflowActor>,
) -> AppResult<()> {
    let bundle = configuration.bundle();
    let definition = bundle.compiled().graph().definition();
    let archived: bool = sqlx::query_scalar(
        "SELECT archived FROM workflow_definitions WHERE company_id = $1 AND id = $2 FOR SHARE",
    )
    .bind(configuration.company_id().as_uuid())
    .bind(definition.workflow_id.as_uuid())
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(missing)?;
    if archived {
        return Err(missing());
    }
    let stored = read_version(&mut *tx, configuration.company_id(), definition.version_id).await?;
    if store_bundle(&stored)? != store_bundle(bundle)? {
        return Err(conflict());
    }
    super::google_selection::validate_graph_on(tx, &stored).await?;
    if !stored.snapshots().google_tools.is_empty() {
        let has_gmail_or_calendar = stored
            .snapshots()
            .google_tools
            .iter()
            .any(|tool| tool.app.as_str() != "sheets_mcp");
        if has_gmail_or_calendar && configuration.message_trigger().is_some() {
            return Err(AppError::BadRequest(
                "Google MCP connections require a manually started workflow".into(),
            ));
        }
        super::agent_publication::require_google_agent_on(
            tx,
            configuration.company_id(),
            actor.ok_or(crate::app_error::SandboxFailure::UnsupportedEffect)?,
            &stored.snapshots().agents,
        )
        .await?;
    }
    authority::supported_publication(tx, &stored, workflow_tools::ToolCheck::Run).await
}

async fn write_head(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
) -> AppResult<()> {
    let state = command.state();
    let configuration = &state.configuration;
    let association = association_columns(state.association);
    let count = match command.expected() {
        None => sqlx::query("INSERT INTO workflow_bindings (company_id, id, state_revision, configuration_revision, active, channel_id, thread_id, principal_id, member_principal_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)")
            .bind(configuration.company_id().as_uuid()).bind(configuration.id().as_uuid()).bind(revision(state.revision.get())?)
            .bind(revision(configuration.revision().get())?).bind(state.active).bind(association.channel_id).bind(association.thread_id).bind(association.principal_id)
            .bind(command.room_member().map(|member| member.as_uuid()))
            .execute(&mut **tx).await.map_err(write_error)?.rows_affected(),
        // `activated_at` marks when the current activation began; configuring an active binding
        // keeps it, so message eligibility (`activated_at <= accepted`) is unchanged (p08 D1.2).
        Some(expected) => sqlx::query("UPDATE workflow_bindings SET state_revision = $3, configuration_revision = $4, active = $5, activated_at = CASE WHEN $5 THEN COALESCE(activated_at, clock_timestamp()) END WHERE company_id = $1 AND id = $2 AND state_revision = $6")
            .bind(configuration.company_id().as_uuid()).bind(configuration.id().as_uuid()).bind(revision(state.revision.get())?)
            .bind(revision(configuration.revision().get())?).bind(state.active).bind(revision(expected.get())?)
            .execute(&mut **tx).await?.rows_affected(),
    };
    if count != 1 {
        return Err(conflict());
    }
    Ok(())
}

async fn insert_configuration(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
) -> AppResult<()> {
    let configuration = &command.state().configuration;
    let (run_as_user, run_as_standin) = configuration.run_as().columns();
    sqlx::query("INSERT INTO workflow_binding_revisions (company_id, binding_id, revision, version_id, params, resources, actor_id, run_as_user_id, run_as_standin_principal_id, message_trigger, escalation) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)")
        .bind(configuration.company_id().as_uuid()).bind(configuration.id().as_uuid()).bind(revision(configuration.revision().get())?)
        .bind(configuration.bundle().compiled().graph().definition().version_id.as_uuid()).bind(configuration.params())
        .bind(serde_json::to_value(configuration.resources()).map_err(|_| invalid())?).bind(command.actor().user_id())
        .bind(run_as_user).bind(run_as_standin).bind(configuration.message_trigger().map(MessageTrigger::as_str))
        .bind(configuration.escalation().map(serde_json::to_value).transpose().map_err(|_| invalid())?)
        .execute(&mut **tx).await.map_err(write_error)?;
    Ok(())
}

/// The run-as must be a current owner/admin who can see the association, and only the company
/// owner may name somebody other than themselves; keeping the stored run-as is not a choice
/// (p08 D1.1, the legacy schedule attribution rule).
async fn check_run_as(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
    current: Option<&BindingState>,
) -> AppResult<()> {
    let state = command.state();
    let company = state.configuration.company_id();
    let run_as = match state.configuration.run_as() {
        BindingRunAs::User(actor) => actor,
        BindingRunAs::StandIn(principal) => {
            check_standin_association_on(tx, company, principal, state.association).await?;
            if command.room_member().is_some()
                && let Some(agreed) = room_seat_on(
                    tx,
                    company,
                    state.association,
                    Some(state.configuration.id()),
                )
                .await?
                && agreed != BindingRunAs::StandIn(principal)
            {
                return Err(AppError::BadRequest(
                    "Room member bindings must use the same local stand-in".into(),
                ));
            }
            return Ok(());
        }
    };
    let refused = |error: AppError| match error {
        AppError::NotFound(_) => {
            AppError::BadRequest("The binding's run-as must currently manage its unit".into())
        }
        other => other,
    };
    // An inherited room actor is not a choice; `set_room_agent_actor` chooses one under the
    // ordinary rule below.
    if command.room_member().is_some() && !command.room_actor_chosen() {
        return check_room_run_as(tx, command, run_as).await;
    }
    management::authorize_association_on(&mut *tx, company, run_as, state.association)
        .await
        .map_err(refused)?;
    // Plan 11 04D: saving a desk binding checks that its run-as person can see the desk, so
    // the failure is not left for the first occurrence. Company-wide bindings, agent direct
    // bindings, room member bindings (handled above), and deactivation are exempt; the actor's
    // own view is still not required.
    if command.room_member().is_none()
        && let Some(AddressTarget::Desk(desk)) = state.association.target()
    {
        association::authorize_association(
            &mut *tx,
            company,
            run_as,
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
    let chosen = current.is_none_or(|previous| previous.configuration.run_as() != run_as.into());
    if !chosen || run_as == command.actor() {
        return Ok(());
    }
    let owner: bool = sqlx::query_scalar("SELECT user_id = $2 FROM companies WHERE id = $1")
        .bind(company.as_uuid())
        .bind(command.actor().user_id())
        .fetch_one(&mut **tx)
        .await?;
    if !owner {
        return Err(AppError::BadRequest(
            "Only the company owner may make a binding run as somebody else".into(),
        ));
    }
    Ok(())
}

/// Room provisioning (gate 09R-P03-D1 D1.4, r2 F7): the binding runs as the room's agreed actor,
/// which is inherited rather than chosen, or, with no other active member binding, as the
/// requester itself. Either way the actor must still manage the room's unit; an inherited actor
/// that no longer does refuses the roster add until `set_room_agent_actor` names another.
async fn check_room_run_as(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
    run_as: WorkflowActor,
) -> AppResult<()> {
    let state = command.state();
    let company = state.configuration.company_id();
    let agreed = room_actor_on(
        tx,
        company,
        state.association,
        Some(state.configuration.id()),
    )
    .await?;
    match agreed {
        Some(actor) if actor != run_as => {
            return Err(AppError::BadRequest(
                "A room's agents run as the room's automation actor".into(),
            ));
        }
        None if run_as != command.actor() => {
            return Err(AppError::BadRequest(
                "Only the company owner may make a binding run as somebody else".into(),
            ));
        }
        _ => {}
    }
    management::authorize_association_on(&mut *tx, company, run_as, state.association)
        .await
        .map_err(|error| match error {
            AppError::NotFound(_) => AppError::BadRequest(
                "The room's automation actor no longer manages its unit; set a new actor first"
                    .into(),
            ),
            other => other,
        })?;
    Ok(())
}

/// The run-as every active member binding of the room agrees on, other than `except`.
pub(super) async fn room_actor_on(
    db: &mut PgConnection,
    company: CompanyId,
    association: RelatedAssociation,
    except: Option<WorkflowBindingId>,
) -> AppResult<Option<WorkflowActor>> {
    room_seat_on(db, company, association, except)
        .await?
        .map(BindingRunAs::require_user)
        .transpose()
}

pub(super) async fn room_seat_on(
    db: &mut PgConnection,
    company: CompanyId,
    association: RelatedAssociation,
    except: Option<WorkflowBindingId>,
) -> AppResult<Option<BindingRunAs>> {
    let Some(AddressTarget::Desk(room)) = association.target() else {
        return Err(invalid());
    };
    let rows: Vec<(Option<Uuid>, Option<Uuid>)> = sqlx::query_as(
        "SELECT DISTINCT configuration.run_as_user_id, configuration.run_as_standin_principal_id
           FROM workflow_bindings AS binding
           JOIN workflow_binding_revisions AS configuration ON configuration.company_id=binding.company_id
            AND configuration.binding_id=binding.id AND configuration.revision=binding.configuration_revision
          WHERE binding.company_id=$1 AND binding.channel_id=$2 AND binding.member_principal_id IS NOT NULL
            AND binding.active AND binding.id IS DISTINCT FROM $3::uuid LIMIT 2",
    )
    .bind(company.as_uuid())
    .bind(room)
    .bind(except.map(|id| id.as_uuid()))
    .fetch_all(db)
    .await?;
    match rows.as_slice() {
        [] => Ok(None),
        [(user, standin)] => BindingRunAs::from_columns(*user, *standin).map(Some),
        _ => Err(AppError::Conflict(
            "Room bindings have different automation seats".into(),
        )),
    }
}

/// A scoped setup check. The runtime binds this witness to the frozen revision and rechecks it.
pub(in crate::adapters::persistence) async fn check_standin_association_on(
    db: &mut PgConnection,
    company: CompanyId,
    standin: crate::entities::transport::PrincipalId,
    association: RelatedAssociation,
) -> AppResult<(Uuid, crate::entities::access_level::AccessLevel)> {
    let target = association_columns(association);
    let response: Option<(Uuid, i16)> = sqlx::query_as(
        "SELECT member.id, LEAST(member.access_level,sandbox.access_level_ceiling)::smallint
           FROM sandbox_companies AS sandbox
           JOIN sandbox_standins AS seat ON seat.company_id=sandbox.company_id
           JOIN departments AS root ON root.company_id=seat.company_id AND root.is_root
           JOIN department_members AS member ON member.company_id=seat.company_id
             AND member.department_id=root.id AND member.principal_id=seat.principal_id
           LEFT JOIN channels AS desk ON desk.company_id=seat.company_id AND desk.id=$3
           LEFT JOIN department_members AS agent_home ON agent_home.company_id=seat.company_id
             AND agent_home.principal_id=$4 AND agent_home.agent_id IS NOT NULL
          WHERE seat.company_id=$1 AND seat.principal_id=$2
            AND sandbox.status IN ('creating','ready') AND sandbox.expires_at>clock_timestamp()
            AND member.access_level IS NOT NULL
            AND ($3::uuid IS NULL OR desk.enabled)
            AND ($4::uuid IS NULL OR agent_home.id IS NOT NULL)
            AND ($5::uuid IS NULL OR EXISTS (
                SELECT 1 FROM threads WHERE company_id=seat.company_id AND id=$5
                   AND channel_id IS NOT DISTINCT FROM $3::uuid
                   AND principal_id IS NOT DISTINCT FROM $4::uuid))
            AND public.unit_management_role_for_principal(
                seat.company_id, COALESCE(desk.department_id,agent_home.department_id), seat.principal_id,
                (SELECT role FROM department_roles
                  WHERE company_id=seat.company_id AND department_id=root.id AND principal_id=seat.principal_id
                    AND role IN ('owner','admin') ORDER BY role DESC LIMIT 1)) IS NOT NULL
            AND (desk.id IS NULL OR desk.access_mode='public' OR EXISTS (
                SELECT 1 FROM channel_principal_grants AS access_grant
                 WHERE access_grant.company_id=seat.company_id AND access_grant.channel_id=desk.id
                   AND access_grant.principal_id=seat.principal_id AND access_grant.capability='view'))
            AND (desk.kind IS DISTINCT FROM 'room' OR EXISTS (
                SELECT 1 FROM room_members AS roster
                 WHERE roster.company_id=seat.company_id AND roster.channel_id=desk.id
                   AND roster.principal_id=seat.principal_id AND roster.member_kind='standin'
                   AND roster.root_membership_id=member.id))
            FOR SHARE OF member,root",
    )
    .bind(company.as_uuid())
    .bind(standin.as_uuid())
    .bind(target.channel_id)
    .bind(target.principal_id)
    .bind(target.thread_id)
    .fetch_optional(db)
    .await?;
    let (incarnation, level) = response
        .ok_or_else(|| AppError::NotFound("Eligible local workflow seat not found".into()))?;
    Ok((incarnation, level.try_into().map_err(|_| invalid())?))
}

/// One channel admits at most `MAX_MESSAGE_BINDINGS_PER_CHANNEL` message-triggered bindings at
/// once, checked for every change that leaves one active (p08 D1.2). The channel lock follows
/// the company lock `authorize_company` already holds.
async fn check_message_binding_cap(
    tx: &mut Transaction<'_, Postgres>,
    command: &PreparedBinding,
) -> AppResult<()> {
    let state = command.state();
    let company = state.configuration.company_id();
    let Some(target) = state.association.target() else {
        return Err(AppError::BadRequest(
            "A message trigger needs an inbox or thread association".into(),
        ));
    };
    let association = association_columns(state.association);
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('workflow_message_bindings:' || $1::text || ':' || $2, 0))")
        .bind(company.as_uuid()).bind(target.to_string()).execute(&mut **tx).await?;
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM workflow_bindings AS binding \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id = binding.company_id \
           AND configuration.binding_id = binding.id AND configuration.revision = binding.configuration_revision \
         WHERE binding.company_id = $1 AND binding.channel_id IS NOT DISTINCT FROM $2::uuid AND binding.active \
           AND configuration.message_trigger IS NOT NULL AND binding.id <> $3 \
           AND binding.principal_id IS NOT DISTINCT FROM $4::uuid",
    )
    .bind(company.as_uuid())
    .bind(association.channel_id)
    .bind(state.configuration.id().as_uuid())
    .bind(association.principal_id)
    .fetch_one(&mut **tx)
    .await?;
    if others >= MAX_MESSAGE_BINDINGS_PER_CHANNEL {
        return Err(AppError::BadRequest(format!(
            "A channel can have at most {MAX_MESSAGE_BINDINGS_PER_CHANNEL} active message-triggered bindings"
        )));
    }
    Ok(())
}
