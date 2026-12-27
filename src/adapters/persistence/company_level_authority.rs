//! Short team mutations serialize against the account, invitation, and current membership facts.
use super::*;
use crate::entities::access_level::{AccessLevel, LevelActor, LevelTarget, may_assign_level};
use crate::use_cases::company_invite::level_error;
use sqlx::{PgPool, Postgres, Transaction};

#[derive(Clone, Copy)]
pub(in crate::adapters::persistence) struct TeamScope {
    pub(in crate::adapters::persistence) actor_id: Uuid,
    pub(in crate::adapters::persistence) company_id: Uuid,
}
#[derive(sqlx::FromRow)]
pub(super) struct LockedMember {
    pub user_id: Uuid,
    role: String,
    access_level: i16,
    content_access_level: i16,
}
impl LockedMember {
    pub(super) fn actor(&self) -> AppResult<LevelActor> {
        let membership = super::super::participant::membership_from_db(Some(&self.role))?;
        let access_level = AccessLevel::try_from(self.access_level).map_err(|error| {
            AppError::Internal(format!(
                "Invalid stored team level {}: {error}",
                self.user_id
            ))
        })?;
        if membership.is_owner() && access_level != AccessLevel::MAX {
            return Err(AppError::Internal(format!(
                "Invalid stored owner level {}",
                self.user_id
            )));
        }
        Ok(LevelActor {
            membership,
            access_level,
        })
    }
}
pub(in crate::adapters::persistence) struct TeamAuthority {
    pub(in crate::adapters::persistence) owner_id: Uuid,
    pub(in crate::adapters::persistence) actor: LevelActor,
    members: Vec<LockedMember>,
}
impl TeamAuthority {
    pub(super) fn member(&self, user_id: Uuid) -> Option<&LockedMember> {
        self.members.iter().find(|member| member.user_id == user_id)
    }
    pub(in crate::adapters::persistence) fn content_actor(
        &self,
        user: Uuid,
    ) -> AppResult<LevelActor> {
        let facts = self
            .member(user)
            .ok_or_else(crate::use_cases::company::company_not_found)?;
        let access_level = AccessLevel::try_from(facts.content_access_level)
            .map_err(|error| AppError::Internal(error.into()))?;
        Ok(LevelActor {
            access_level,
            ..self.actor
        })
    }

    pub(in crate::adapters::persistence) fn require_owner(&self) -> AppResult<()> {
        if !self.actor.membership.is_owner() {
            return Err(AppError::Forbidden(
                "Only the company owner may change company membership or administration.".into(),
            ));
        }
        Ok(())
    }
    /// The persistence recheck of the invitation rule: root admins write member invitations only.
    pub(super) fn require_inviter(
        &self,
        roles: impl IntoIterator<Item = crate::entities::company_member::CompanyAccessRole>,
    ) -> AppResult<()> {
        if roles
            .into_iter()
            .all(|role| self.actor.membership.may_invite_as(role))
        {
            return Ok(());
        }
        Err(AppError::Forbidden(
            "Admins manage member invitations; only the company owner may invite an administrator."
                .into(),
        ))
    }
    pub(super) fn assign(&self, current: LevelTarget, requested: AccessLevel) -> AppResult<()> {
        may_assign_level(self.actor, current, requested).map_err(level_error)
    }
}
/// The answer to a write that hit a lock or statement bound: retry, not a refusal.
const BUSY: &str = "Team access is busy or changed; retry the request.";

pub(in crate::adapters::persistence) fn database(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .and_then(|e| e.code())
        .as_deref()
        .is_some_and(|code| matches!(code, "55P03" | "57014" | "40P01"))
    {
        return AppError::Conflict(BUSY.into());
    }
    AppError::from(error)
}

/// Whether `error` is [`database`]'s busy answer, so a caller running several owners can tell
/// it from an owner's own conflict (plan 10 p03 S1).
pub(in crate::adapters::persistence) fn busy() -> AppError {
    AppError::Conflict(BUSY.into())
}

pub(in crate::adapters::persistence) fn is_busy(error: &AppError) -> bool {
    matches!(error, AppError::Conflict(message) if message == BUSY)
}
/// The lock and statement bounds a company-level write runs under. A caller that runs several
/// owners in one transaction re-asserts them, since an owner may set its own (plan 10 p03 r2.2).
pub(in crate::adapters::persistence) async fn bound_statements_on(
    transaction: &mut Transaction<'_, Postgres>,
) -> AppResult<()> {
    sqlx::query("SELECT set_config('lock_timeout','1000ms',true),set_config('statement_timeout','5000ms',true)")
        .execute(&mut **transaction).await.map_err(database)?;
    Ok(())
}

pub(in crate::adapters::persistence) async fn start(
    pool: &PgPool,
    scope: TeamScope,
    target: Option<Uuid>,
) -> AppResult<Transaction<'_, Postgres>> {
    match target {
        Some(user) => start_with_accounts(pool, scope, &[user]).await,
        None => start_with_accounts(pool, scope, &[]).await,
    }
}

/// Begin a bounded company-level transaction locking `[scope.actor_id, ..extra]` sorted in
/// `users ORDER BY id FOR SHARE` BEFORE acquiring `companies FOR NO KEY UPDATE`, preserving the
/// global `users -> companies` lock order against `user_lifecycle::lock_account_on`.
pub(in crate::adapters::persistence) async fn start_with_accounts<'a>(
    pool: &'a PgPool,
    scope: TeamScope,
    extra: &[Uuid],
) -> AppResult<Transaction<'a, Postgres>> {
    let mut transaction = pool.begin().await.map_err(database)?;
    bound_statements_on(&mut transaction).await?;
    let mut accounts = Vec::with_capacity(1 + extra.len());
    accounts.push(scope.actor_id);
    accounts.extend_from_slice(extra);
    accounts.sort_unstable();
    accounts.dedup();
    let locked: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM users WHERE id = ANY($1) ORDER BY id FOR SHARE")
            .bind(&accounts)
            .fetch_all(&mut *transaction)
            .await
            .map_err(database)?;
    if !locked.contains(&scope.actor_id) {
        return Err(AppError::NotFound("Company not found".into()));
    }
    Ok(transaction)
}
pub(in crate::adapters::persistence) async fn lock_team(
    tx: &mut Transaction<'_, Postgres>,
    scope: TeamScope,
    target: Option<Uuid>,
) -> AppResult<TeamAuthority> {
    let owner_id = sqlx::query_scalar::<_, Uuid>(
        "SELECT user_id FROM companies WHERE id=$1 FOR NO KEY UPDATE",
    )
    .bind(scope.company_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(database)?
    .ok_or_else(|| AppError::NotFound("Company not found".into()))?;
    let mut users = vec![scope.actor_id];
    if let Some(target) = target {
        users.push(target);
    }
    sqlx::query(
        "SELECT id FROM principals WHERE company_id = $1 AND user_id = ANY($2) \
         ORDER BY id FOR UPDATE",
    )
    .bind(scope.company_id)
    .bind(&users)
    .fetch_all(&mut **tx)
    .await
    .map_err(database)?;
    sqlx::query(
        "SELECT id FROM department_members WHERE company_id = $1 AND root_user_id = ANY($2) \
         ORDER BY root_user_id FOR UPDATE",
    )
    .bind(scope.company_id)
    .bind(&users)
    .fetch_all(&mut **tx)
    .await
    .map_err(database)?;
    let members = sqlx::query_as::<_, LockedMember>(
        "SELECT member.user_id, member.role, member.access_level::smallint AS access_level,
                member.content_access_level::smallint AS content_access_level \
         FROM principals AS principal \
         JOIN LATERAL membership_of(principal.user_id, principal.company_id) AS member ON true \
         WHERE principal.company_id = $1 AND principal.user_id = ANY($2) ORDER BY principal.user_id",
    )
    .bind(scope.company_id).bind(users).fetch_all(&mut **tx).await.map_err(database)?;
    let actor = members
        .iter()
        .find(|member| member.user_id == scope.actor_id)
        .ok_or_else(|| AppError::NotFound("Company not found".into()))?
        .actor()?;
    Ok(TeamAuthority {
        owner_id,
        actor,
        members,
    })
}
const INVITE_SELECT: &str = "SELECT invite.id,invite.company_id,company.name AS company_name,
    invite.email::text AS email,invite.role,invite.access_level::smallint AS access_level,
    invite.status,invite.created_at FROM company_invites AS invite
    JOIN companies AS company ON company.id=invite.company_id WHERE invite.company_id=$1";
pub(super) enum InviteTarget<'a> {
    Id(Uuid),
    Email(&'a str),
}
pub(super) async fn lock_invite(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    target: InviteTarget<'_>,
) -> AppResult<Option<CompanyInviteDb>> {
    let mut query = sqlx::QueryBuilder::<Postgres>::new(INVITE_SELECT);
    // The first placeholder belongs to the shared SELECT; target values are always bound.
    let mut args = sqlx::postgres::PgArguments::default();
    use sqlx::Arguments;
    args.add(company)
        .map_err(|e| AppError::Internal(e.to_string()))?;
    match target {
        InviteTarget::Id(id) => {
            query.push(" AND invite.id=$2");
            args.add(id)
                .map_err(|e| AppError::Internal(e.to_string()))?;
        }
        InviteTarget::Email(email) => {
            query.push(" AND invite.email=$2::citext");
            args.add(email)
                .map_err(|e| AppError::Internal(e.to_string()))?;
        }
    }
    query.push(" FOR UPDATE OF invite");
    sqlx::query_as_with::<_, CompanyInviteDb, _>(query.sql(), args)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database)
}
pub(super) async fn read_invite(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    id: Uuid,
) -> AppResult<Option<CompanyInviteDb>> {
    sqlx::query_as(&format!("{INVITE_SELECT} AND invite.id=$2"))
        .bind(company)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database)
}
/// The address's invitation as committed under the company lock. Every role and level writer
/// holds that lock, so this read is stable for the rest of the transaction.
pub(super) async fn read_invite_by_email(
    tx: &mut Transaction<'_, Postgres>,
    company: Uuid,
    email: &str,
) -> AppResult<Option<CompanyInviteDb>> {
    sqlx::query_as(&format!("{INVITE_SELECT} AND invite.email=$2::citext"))
        .bind(company)
        .bind(email)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database)
}
/// Accepting a member invitation demotes a current admin, so only the owner may address one.
pub(super) async fn refuse_admin_address(
    tx: &mut Transaction<'_, Postgres>,
    team: &TeamAuthority,
    company: Uuid,
    email: &str,
) -> AppResult<()> {
    if team.actor.membership.is_owner() {
        return Ok(());
    }
    let admin: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users AS account CROSS JOIN LATERAL membership_of(account.id,$1) AS member
         WHERE account.email=$2::citext AND member.role='admin')",
    )
    .bind(company)
    .bind(email)
    .fetch_one(&mut **tx)
    .await
    .map_err(database)?;
    if admin {
        return Err(AppError::Forbidden(
            "Only the company owner may invite a current administrator.".into(),
        ));
    }
    Ok(())
}
pub(super) async fn refuse_owner_address(
    tx: &mut Transaction<'_, Postgres>,
    owner: Uuid,
    email: &str,
) -> AppResult<()> {
    let own: bool = sqlx::query_scalar("SELECT email=$2::citext FROM users WHERE id=$1")
        .bind(owner)
        .bind(email)
        .fetch_one(&mut **tx)
        .await
        .map_err(database)?;
    if own {
        return Err(AppError::BadRequest(
            "The company owner cannot be invited to their own company.".into(),
        ));
    }
    Ok(())
}
pub(super) const MEMBER_SELECT: &str = "SELECT member.id,member.company_id,member.user_id,
    account.username::text AS username,account.email::text AS email,account.avatar_url,
    member.role,member.access_level::smallint AS access_level,member.created_at
    FROM membership_of($2, $1) AS member JOIN users AS account ON account.id=member.user_id
    WHERE member.company_id=$1 AND member.user_id=$2 AND member.role<>'owner'";
