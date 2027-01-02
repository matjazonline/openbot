//! One sorted account union precedes company ownership, including real message user FKs.
use super::super::approval_accounts::ActionApprovalAccounts;
use super::super::row_locks::RowLocks;
use super::*;
use crate::application::workflow::decisions::DecisionNotices;
use crate::application::workflow::message::{DestinationKind, MessagePlan};

/// The live caller carries the chosen lock policy through its subsequent run ownership.
#[derive(Clone, Copy)]
pub(in crate::adapters::persistence::workflow) struct AccountPrefix {
    pub(in crate::adapters::persistence::workflow) actor: Option<WorkflowActor>,
    pub(in crate::adapters::persistence::workflow) locks: RowLocks,
}

impl AccountPrefix {
    pub(in crate::adapters::persistence::workflow) fn error(self, error: AppError) -> AppError {
        match self.locks {
            RowLocks::NoWait => super::super::native_mcp::busy(error),
            RowLocks::Wait => error,
        }
    }
}

#[derive(Clone, Copy)]
enum Purpose<'a> {
    Effect,
    Reply,
    CardReply([Uuid; 2]),
    Dispatch {
        request: &'a ActionDispatchRequest,
        notices: Option<&'a DecisionNotices>,
    },
    Message {
        request: &'a ActionDispatchRequest,
        plan: &'a MessagePlan,
        notices: Option<&'a DecisionNotices>,
    },
    /// A `channel.call` to `desk`: the destination's `run_as` joins the union (AWC-P02-D1 D3).
    ChannelCall {
        desk: Uuid,
    },
}

/// The destination settings a channel call's account union was built from, read unlocked and
/// confirmed after company ownership. The `run_as` account may be absent from the locked set:
/// a missing destination account answers the call, it never refuses the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::adapters::persistence::workflow) struct CallAccountHint {
    pub(in crate::adapters::persistence::workflow) settings_revision: i64,
    pub(in crate::adapters::persistence::workflow) run_as: Uuid,
}

#[derive(PartialEq, Eq)]
pub(in crate::adapters::persistence::workflow) struct ActorAccountHints {
    actor: Uuid,
    requester: Option<WorkflowActor>,
    reviewer: Option<WorkflowActor>,
}

impl ActorAccountHints {
    pub(in crate::adapters::persistence::workflow) fn actor(&self) -> AppResult<WorkflowActor> {
        WorkflowActor::authenticated(self.actor)
    }

    pub(in crate::adapters::persistence::workflow) fn users(
        &self,
    ) -> impl Iterator<Item = Uuid> + '_ {
        std::iter::once(self.actor)
            .chain(self.requester.map(WorkflowActor::user_id))
            .chain(self.reviewer.map(WorkflowActor::user_id))
    }
}

#[derive(PartialEq, Eq)]
enum Source {
    NotApplicable,
    Reply(super::super::approval_accounts::ApprovalAccounts),
    Dispatch {
        approval: ActionApprovalAccounts,
        escalation: Option<super::super::escalations::CommandTarget>,
        grant_owners: Vec<Uuid>,
        extra: Vec<Uuid>,
    },
    Message {
        recipients: MessageSource,
        approval: ActionApprovalAccounts,
    },
    ChannelCall(Option<CallAccountHint>),
}

#[derive(PartialEq, Eq)]
enum MessageSource {
    FreshMessage(Vec<Uuid>),
    RecordedMessage,
}

impl Source {
    fn users(&self) -> impl Iterator<Item = Uuid> + '_ {
        let (recipients, approval) = match self {
            Self::NotApplicable | Self::Reply(_) | Self::ChannelCall(_) => (&[][..], None),
            Self::Dispatch { approval, .. } => (&[][..], Some(approval)),
            Self::Message {
                recipients,
                approval,
            } => (
                match recipients {
                    MessageSource::FreshMessage(users) => users.as_slice(),
                    MessageSource::RecordedMessage => &[],
                },
                Some(approval),
            ),
        };
        let reply = match self {
            Self::Reply(approval) => Some(approval),
            _ => None,
        };
        let escalation = match self {
            Self::Dispatch {
                escalation: Some(target),
                ..
            } => Some(target.account),
            _ => None,
        };
        let destination = match self {
            Self::ChannelCall(hint) => hint.map(|hint| hint.run_as),
            _ => None,
        };
        let grant_owners = match self {
            Self::Dispatch { grant_owners, .. } => grant_owners.as_slice(),
            _ => &[],
        };
        let extra = match self {
            Self::Dispatch { extra, .. } => extra.as_slice(),
            _ => &[][..],
        };
        recipients
            .iter()
            .copied()
            .chain(approval.into_iter().flat_map(|hint| hint.users()))
            .chain(reply.into_iter().flat_map(|hint| hint.users()))
            .chain(escalation)
            .chain(destination)
            .chain(grant_owners.iter().copied())
            .chain(extra.iter().copied())
    }

    /// Accounts this source may lose without refusing the caller.
    fn optional(&self) -> bool {
        matches!(self, Self::ChannelCall(_))
    }

    fn required_google_accounts(&self) -> bool {
        matches!(
            self,
            Self::Dispatch {
                grant_owners,
                ..
            } if !grant_owners.is_empty()
        )
    }

    fn has_google_decider(&self) -> bool {
        matches!(
            self,
            Self::Dispatch {
                approval: ActionApprovalAccounts::GoogleDecider(_),
                ..
            }
        )
    }

    fn recorded(&self) -> bool {
        matches!(
            self,
            Self::Dispatch {
                approval: ActionApprovalAccounts::Recorded(_),
                ..
            } | Self::Message {
                recipients: MessageSource::RecordedMessage,
                ..
            }
        )
    }
}

pub(in crate::adapters::persistence::workflow) fn prelock_accounts_on(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
) -> impl std::future::Future<Output = AppResult<Option<WorkflowActor>>> + '_ {
    prelock(
        db,
        scope,
        reviewer,
        Purpose::Effect,
        super::super::row_locks::RowLocks::Wait,
    )
}

pub(in crate::adapters::persistence::workflow) fn prelock_accounts_with_locks_on(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
    locks: super::super::row_locks::RowLocks,
) -> impl std::future::Future<Output = AppResult<Option<WorkflowActor>>> + '_ {
    prelock(db, scope, reviewer, Purpose::Effect, locks)
}

/// Final-response owners may actually create or consume the frozen reply approval.
pub(in crate::adapters::persistence::workflow) fn prelock_reply_on(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
) -> impl std::future::Future<Output = AppResult<Option<WorkflowActor>>> + '_ {
    prelock(
        db,
        scope,
        reviewer,
        Purpose::Reply,
        super::super::row_locks::RowLocks::Wait,
    )
}

pub(in crate::adapters::persistence::workflow) async fn prelock_card_reply_on(
    db: &mut PgConnection,
    scope: ActionScope,
    users: [Uuid; 2],
) -> AppResult<()> {
    prelock(db, scope, None, Purpose::CardReply(users), RowLocks::Wait)
        .await?
        .ok_or_else(missing)?;
    Ok(())
}

pub(in crate::adapters::persistence::workflow) fn prelock_message_on<'a>(
    db: &'a mut PgConnection,
    request: &'a ActionDispatchRequest,
    plan: &'a MessagePlan,
    notices: Option<&'a DecisionNotices>,
) -> impl std::future::Future<Output = AppResult<Option<WorkflowActor>>> + 'a {
    prelock(
        db,
        request.scope(),
        None,
        Purpose::Message {
            request,
            plan,
            notices,
        },
        super::super::row_locks::RowLocks::Wait,
    )
}

pub(in crate::adapters::persistence::workflow) fn prelock_dispatch_on<'a>(
    db: &'a mut PgConnection,
    request: &'a ActionDispatchRequest,
    notices: Option<&'a DecisionNotices>,
) -> impl std::future::Future<Output = AppResult<AccountPrefix>> + 'a {
    prelock_dispatch_with_owner_on(db, request, notices, None)
}

pub(in crate::adapters::persistence::workflow) fn prelock_dispatch_with_owner_on<'a>(
    db: &'a mut PgConnection,
    request: &'a ActionDispatchRequest,
    notices: Option<&'a DecisionNotices>,
    owner: Option<WorkflowActor>,
) -> impl std::future::Future<Output = AppResult<AccountPrefix>> + 'a {
    live_prefix(
        db,
        request.scope(),
        owner,
        Purpose::Dispatch { request, notices },
    )
}

pub(in crate::adapters::persistence::workflow) fn prelock_live_on(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
) -> impl std::future::Future<Output = AppResult<AccountPrefix>> + '_ {
    live_prefix(db, scope, reviewer, Purpose::Effect)
}

pub(in crate::adapters::persistence::workflow) async fn prelock_native_on(
    db: &mut PgConnection,
    scope: ActionScope,
) -> AppResult<Option<AccountPrefix>> {
    let Some(native) = super::super::native_mcp::account_hints_on(db, scope).await? else {
        return Ok(None);
    };
    current_prefix(db, scope, None, Purpose::Effect, Some(native))
        .await
        .map(Some)
}

async fn live_prefix(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
    purpose: Purpose<'_>,
) -> AppResult<AccountPrefix> {
    let native = super::super::native_mcp::account_hints_on(db, scope).await?;
    current_prefix(db, scope, reviewer, purpose, native).await
}

async fn current_prefix(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
    purpose: Purpose<'_>,
    native: Option<super::super::native_mcp::NativeAccounts>,
) -> AppResult<AccountPrefix> {
    let prefix = AccountPrefix {
        actor: None,
        locks: if native.is_some() {
            RowLocks::NoWait
        } else {
            RowLocks::Wait
        },
    };
    // Box the full account/source union seam so native preparation does not grow the poll stack.
    let actor = Box::pin(prelock_with_native(
        db,
        scope,
        reviewer,
        purpose,
        prefix.locks,
        native,
    ))
    .await
    .map_err(|error| prefix.error(error))?
    .map(|prelocked| prelocked.actor);
    if matches!(prefix.locks, RowLocks::NoWait) {
        actor.ok_or_else(missing)?;
        // Shared fence readers take this run before job/attempt ownership. Pin it NOWAIT
        // here so an earlier generic fence helper cannot introduce a waiting native edge.
        sqlx::query_scalar::<_, Uuid>(
            "SELECT id FROM workflow_runs WHERE company_id=$1 AND id=$2 FOR UPDATE NOWAIT",
        )
        .bind(scope.company.as_uuid())
        .bind(scope.run.as_uuid())
        .fetch_optional(db)
        .await
        .map_err(|error| prefix.error(error.into()))?
        .ok_or_else(missing)?;
    }
    Ok(AccountPrefix { actor, ..prefix })
}

pub(in crate::adapters::persistence::workflow) async fn actor_hints_on(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
) -> AppResult<Option<ActorAccountHints>> {
    let actor: Option<Uuid> =
        sqlx::query_scalar("SELECT actor_id FROM workflow_runs WHERE company_id=$1 AND id=$2")
            .bind(scope.company.as_uuid())
            .bind(scope.run.as_uuid())
            .fetch_optional(&mut *db)
            .await?;
    let Some(actor) = actor else { return Ok(None) };
    Ok(Some(ActorAccountHints {
        actor,
        reviewer,
        requester: super::super::provisioning::requester_on(db, scope).await?,
    }))
}

async fn source_on(
    db: &mut PgConnection,
    scope: ActionScope,
    purpose: Purpose<'_>,
) -> AppResult<Source> {
    let job = match purpose {
        Purpose::Dispatch { request, .. } | Purpose::Message { request, .. } => {
            Some(request.fence.scope.job)
        }
        _ => None,
    };
    if super::super::meta_financial::restricted_action_on(db, scope, job).await? {
        return match purpose {
            Purpose::Effect | Purpose::Dispatch { .. } => Ok(Source::NotApplicable),
            _ => Err(crate::application::workflow::meta_financial::denied()),
        };
    }
    match purpose {
        Purpose::Effect => Ok(Source::NotApplicable),
        Purpose::Reply | Purpose::CardReply(_) => Ok(Source::Reply(
            super::super::approval_accounts::load_on(db, scope).await?,
        )),
        Purpose::Dispatch { request, notices } => {
            let approval = super::super::approval_accounts::action_on(db, request, notices).await?;
            let grant_owners = google_grant_owners_on(db, request).await?;
            let escalation = if matches!(approval, ActionApprovalAccounts::Recorded(_)) {
                None
            } else {
                super::super::escalation_tools::target_hint_on(db, request).await?
            };
            let extra = if matches!(approval, ActionApprovalAccounts::Recorded(_)) {
                Vec::new()
            } else {
                blueprint_run_as_hint_on(db, request).await?
            };
            Ok(Source::Dispatch {
                approval,
                escalation,
                grant_owners,
                extra,
            })
        }
        Purpose::ChannelCall { desk } => Ok(Source::ChannelCall(
            call_hint_on(db, scope.company, desk).await?,
        )),
        Purpose::Message {
            request,
            plan,
            notices,
        } => {
            let recipients = message_source_on(db, request, plan).await?;
            let approval = match recipients {
                MessageSource::RecordedMessage => ActionApprovalAccounts::Recorded(None),
                _ => super::super::approval_accounts::action_on(db, request, notices).await?,
            };
            Ok(Source::Message {
                recipients,
                approval,
            })
        }
    }
}

async fn google_grant_owners_on(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
) -> AppResult<Vec<Uuid>> {
    let scope = request.scope();
    let grants: Vec<Uuid> = sqlx::query_scalar(
        "SELECT DISTINCT grant_id::uuid
         FROM workflow_action_intents
         CROSS JOIN LATERAL (VALUES
             (operation #>> '{context,integration,grant}'),
             (operation #>> '{context,gmail,source,authorization,grant}')) AS selected_grants(grant_id)
         WHERE company_id=$1 AND run_id=$2 AND execution_id=$3 AND id=$4 AND argument_digest=$5
           AND grant_id IS NOT NULL AND operation #>> '{context,integration,app}' IN
             ('gmail_mcp-read_only','gmail_mcp-reply_draft','calendar_mcp-read_only','calendar_mcp-create_event')
         ORDER BY grant_id::uuid",
    ).bind(scope.company.as_uuid()).bind(scope.run.as_uuid()).bind(scope.execution.as_uuid())
        .bind(request.subject.invocation.as_uuid()).bind(request.subject.argument_digest.as_str())
        .fetch_all(&mut *db).await?;
    let mut owners = Vec::new();
    for grant in grants {
        owners.push(
            super::super::integration_authority::grant_owner_user(
                db,
                crate::domain::integrations::UseGrantId::new(grant),
            )
            .await?,
        );
    }
    owners.sort_unstable();
    owners.dedup();
    Ok(owners)
}

async fn blueprint_run_as_hint_on(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
) -> AppResult<Vec<Uuid>> {
    let operation: Option<serde_json::Value> = sqlx::query_scalar(
        "SELECT operation FROM workflow_action_intents WHERE company_id=$1 AND run_id=$2 \
         AND execution_id=$3 AND id=$4 AND argument_digest=$5",
    )
    .bind(request.scope().company.as_uuid())
    .bind(request.scope().run.as_uuid())
    .bind(request.scope().execution.as_uuid())
    .bind(request.subject.invocation.as_uuid())
    .bind(request.subject.argument_digest.as_str())
    .fetch_optional(&mut *db)
    .await?;
    let Some(operation) = operation else {
        return Ok(Vec::new());
    };
    let action = FrozenAction::restore(operation)?;
    if action.request().operation_key.as_str()
        != crate::application::workflow::provisioning::APPLY_BLUEPRINT
    {
        return Ok(Vec::new());
    }
    let Some(document) = action.request().arguments.get("document") else {
        return Ok(Vec::new());
    };
    let Some(blueprint) = serde_json::to_vec(document).ok().and_then(|bytes| {
        crate::application::blueprint::parse::parse(
            &bytes,
            crate::application::blueprint::Encoding::Json,
        )
        .ok()
    }) else {
        return Ok(Vec::new());
    };
    crate::adapters::persistence::blueprint_apply::run_as_accounts_on(
        db,
        request.scope().company,
        &blueprint,
    )
    .await
}

async fn message_source_on(
    db: &mut PgConnection,
    request: &ActionDispatchRequest,
    plan: &MessagePlan,
) -> AppResult<MessageSource> {
    let recorded: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_action_dispatches WHERE company_id=$1 AND invocation_id=$2)")
        .bind(request.scope().company.as_uuid()).bind(request.subject.invocation.as_uuid()).fetch_one(db).await?;
    if recorded {
        return Ok(MessageSource::RecordedMessage);
    }
    if plan.destinations.len() > registry::MAX_MESSAGE_DESTINATIONS {
        return Err(invalid());
    }
    // These are the typed values written to destination_user_id, not UUIDs guessed from JSON
    // or the route-check variant. The later authoritative route/subject checks still decide.
    let users = plan
        .destinations
        .iter()
        .filter(|destination| matches!(destination.kind, DestinationKind::User))
        .map(|destination| destination.destination_id)
        .collect();
    Ok(MessageSource::FreshMessage(users))
}

async fn prelock(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
    purpose: Purpose<'_>,
    locks: RowLocks,
) -> AppResult<Option<WorkflowActor>> {
    Ok(
        prelock_with_native(db, scope, reviewer, purpose, locks, None)
            .await?
            .map(|prelocked| prelocked.actor),
    )
}

/// The caller's prelock for a `channel.call` to `desk`, with the destination hint confirmed after
/// company ownership. A hint is returned only when its `run_as` account is in the locked set;
/// `Some(None)` then means the desk named no lockable destination account.
pub(in crate::adapters::persistence::workflow) async fn prelock_channel_call_on(
    db: &mut PgConnection,
    scope: ActionScope,
    desk: Uuid,
) -> AppResult<Option<(WorkflowActor, Option<CallAccountHint>)>> {
    match prelock_with_native(
        db,
        scope,
        None,
        Purpose::ChannelCall { desk },
        RowLocks::Wait,
        None,
    )
    .await?
    {
        None => Ok(None),
        Some(Prelocked {
            actor,
            source: Source::ChannelCall(hint),
            locked,
        }) => Ok(Some((
            actor,
            hint.filter(|hint| locked.binary_search(&hint.run_as).is_ok()),
        ))),
        Some(_) => Err(invalid()),
    }
}

/// Company-scoped, so a foreign or missing desk names no account.
async fn call_hint_on(
    db: &mut PgConnection,
    company: CompanyId,
    desk: Uuid,
) -> AppResult<Option<CallAccountHint>> {
    let hint: Option<(i64, Uuid)> = sqlx::query_as(
        "SELECT settings.revision, configuration.run_as_user_id FROM channel_reply_settings AS settings \
         JOIN channels AS desk ON desk.company_id=settings.company_id AND desk.id=settings.channel_id \
         JOIN workflow_binding_revisions AS configuration ON configuration.company_id=settings.company_id \
           AND configuration.binding_id=settings.binding_id AND configuration.revision=settings.binding_revision \
         WHERE settings.company_id=$1 AND settings.channel_id=$2 AND settings.member_principal_id IS NULL",
    )
    .bind(company.as_uuid())
    .bind(desk)
    .fetch_optional(db)
    .await?;
    Ok(hint.map(|(settings_revision, run_as)| CallAccountHint {
        settings_revision,
        run_as,
    }))
}

/// What the account prefix holds once company ownership is taken: the run's actor, the source
/// read under those locks, and the sorted accounts actually locked.
struct Prelocked {
    actor: WorkflowActor,
    source: Source,
    locked: Vec<Uuid>,
}

async fn prelock_with_native(
    db: &mut PgConnection,
    scope: ActionScope,
    reviewer: Option<WorkflowActor>,
    purpose: Purpose<'_>,
    locks: RowLocks,
    native: Option<super::super::native_mcp::NativeAccounts>,
) -> AppResult<Option<Prelocked>> {
    let Some(hints) = actor_hints_on(db, scope, reviewer).await? else {
        return Ok(None);
    };
    let mut source = source_on(db, scope, purpose).await?;
    let extra = match purpose {
        Purpose::CardReply(ref users) => users.as_slice(),
        _ => &[],
    };
    let mut accounts = hints
        .users()
        .chain(source.users())
        .chain(extra.iter().copied())
        .chain(native.iter().flat_map(|native| native.users()))
        .collect();
    let locked =
        super::super::reviewer_accounts::lock_users_with_locks_on(db, &mut accounts, locks).await?;
    if locked != accounts {
        // A concurrent publication can turn this into observation while a destination account
        // retires. Observation needs no historical recipient; every live base account must
        // already be locked. Never acquire a replacement account after company ownership.
        source = source_on(db, scope, purpose).await?;
        if !extra.is_empty()
            || source.required_google_accounts()
            || !(source.recorded() || source.optional())
            || !hints
                .users()
                .all(|user| locked.binary_search(&user).is_ok())
            || native
                .iter()
                .flat_map(|native| native.users())
                .any(|user| locked.binary_search(&user).is_err())
        {
            return Err(missing());
        }
    }
    let actor = hints.actor()?;
    match super::super::management::authorize_run_with_locks(
        db,
        scope.company,
        scope.run,
        actor,
        locks,
    )
    .await
    {
        Ok(_) => {
            if actor_hints_on(db, scope, reviewer).await?.as_ref() != Some(&hints) {
                return Err(missing());
            }
            if native.is_some()
                && super::super::native_mcp::account_hints_on(db, scope).await? != native
            {
                return Err(missing());
            }
            let current = source_on(db, scope, purpose).await?;
            if source != current
                && (!current.recorded()
                    || source.required_google_accounts()
                    || current.required_google_accounts())
            {
                return Err(conflict());
            }
            if current.has_google_decider()
                && current
                    .users()
                    .any(|user| locked.binary_search(&user).is_err())
            {
                return Err(conflict());
            }
            Ok(Some(Prelocked {
                actor,
                source: current,
                locked,
            }))
        }
        Err(AppError::NotFound(_)) => Ok(None),
        Err(error) => Err(error),
    }
}
