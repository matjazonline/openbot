use super::{PostgresPersistence, integrations::lifecycle};
use crate::{
    adapters::integrations::owner::{client_namespace, company_binding, owner_for_user},
    app_error::{AppError, AppResult},
    application::ports::account_deletion::HostAccountDeletion,
};
use async_trait::async_trait;
use uuid::Uuid;
#[async_trait]
impl HostAccountDeletion for PostgresPersistence {
    async fn delete_user_account(&self, user: Uuid) -> AppResult<()> {
        let mut tx = self.pool().begin().await.map_err(AppError::from)?;
        let locks = lock_account_on(&mut tx, user).await?;
        finish_account_deletion_on(&mut tx, user, locks).await?;
        tx.commit().await.map_err(AppError::from)?;
        Ok(())
    }
}

/// The rows an account deletion holds before it writes anything.
pub(in crate::adapters::persistence) struct AccountLocks {
    owned: Vec<Uuid>,
    memberships: Vec<Uuid>,
}

/// The account first (serializing against membership and ownership writes), then every company it
/// touches in one id-ordered pass: owned ones `FOR UPDATE` (they are deleted), member companies
/// `FOR NO KEY UPDATE`. Only then the membership rows. Taking the member companies first orders this
/// against a concurrent company delete (`FOR UPDATE`, then the memory rows, then the cascade to
/// members), which otherwise deadlocks with the memory hook below (review p7b r1 M4).
pub(in crate::adapters::persistence) async fn lock_account_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: Uuid,
) -> AppResult<AccountLocks> {
    sqlx::query("SELECT id FROM users WHERE id=$1 FOR UPDATE")
        .bind(user)
        .fetch_optional(&mut **tx)
        .await
        .map_err(AppError::from)?;
    let touched: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT company.id, company.user_id = $1 FROM companies AS company \
         WHERE (company.user_id = $1 AND company.kind = 'production') \
            OR (company.user_id <> $1 AND EXISTS (SELECT 1 FROM department_members AS member \
                WHERE member.company_id = company.id AND member.root_user_id = $1)) \
         ORDER BY company.id",
    )
    .bind(user)
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;
    let mut owned = Vec::new();
    for (company, is_owner) in touched {
        let statement = if is_owner {
            "SELECT id FROM companies WHERE id=$1 AND user_id=$2 AND kind='production' FOR UPDATE"
        } else {
            "SELECT id FROM companies WHERE id=$1 AND $2::uuid IS NOT NULL FOR NO KEY UPDATE"
        };
        let locked: Option<Uuid> = sqlx::query_scalar(statement)
            .bind(company)
            .bind(user)
            .fetch_optional(&mut **tx)
            .await
            .map_err(AppError::from)?;
        if is_owner && locked.is_some() {
            owned.push(company);
        }
    }
    // Creation locks the creator and the source company. Both are fenced before this check.
    let retains_sandbox: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sandbox_companies AS sandbox
         WHERE sandbox.created_by_user_id = $1 OR sandbox.source_company_id = ANY($2))",
    )
    .bind(user)
    .bind(&owned)
    .fetch_one(&mut **tx)
    .await?;
    if retains_sandbox {
        return Err(AppError::Conflict(
            "Account deletion is blocked while its sandboxes or those of its companies are retained".into(),
        ));
    }
    sqlx::query("SELECT id FROM principals WHERE user_id = $1 ORDER BY id FOR UPDATE")
        .bind(user)
        .fetch_all(&mut **tx)
        .await
        .map_err(AppError::from)?;
    let memberships = sqlx::query_scalar::<_, Uuid>(
        "SELECT member.company_id FROM department_members AS member \
         JOIN companies AS company ON company.id = member.company_id \
         WHERE member.root_user_id = $1 AND company.user_id <> $1 \
         ORDER BY member.company_id FOR UPDATE OF member",
    )
    .bind(user)
    .fetch_all(&mut **tx)
    .await
    .map_err(AppError::from)?;
    Ok(AccountLocks { owned, memberships })
}

/// Everything after [`lock_account_on`]: membership teardown, then the owned companies, then the
/// account.
pub(in crate::adapters::persistence) async fn finish_account_deletion_on(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    user: Uuid,
    locks: AccountLocks,
) -> AppResult<()> {
    let AccountLocks {
        owned: companies,
        memberships,
    } = locks;
    // Owned tenants disappear first; their root owner mirror stays valid until the parent goes.
    for company in companies {
        lifecycle::revoke_company_on(tx, &client_namespace(), &company_binding(company))
            .await
            .map_err(AppError::from)?;
        super::memory::retire_company_on(tx, company).await?;
        sqlx::query("DELETE FROM companies WHERE id = $1 AND user_id = $2 AND kind = 'production'")
            .bind(company)
            .bind(user)
            .execute(&mut **tx)
            .await
            .map_err(AppError::from)?;
    }
    // Cards in companies the user only belongs to fail now; the pin rows cascade with the user.
    super::workflow::fail_recipient_card_waits_on(tx, user).await?;
    for company in memberships {
        super::company::retire_member_on(
            tx,
            crate::domain::workflow::CompanyId::new(company),
            user,
        )
        .await?;
    }
    lifecycle::retire_owner_on(tx, &owner_for_user(user))
        .await
        .map_err(AppError::from)?;
    sqlx::query("DELETE FROM users WHERE id=$1")
        .bind(user)
        .execute(&mut **tx)
        .await
        .map_err(AppError::from)?;
    Ok(())
}
