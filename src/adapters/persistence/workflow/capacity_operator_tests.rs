//! Operators changing the job limits while workers claim against them.
use super::*;
use crate::app_error::AppError;

fn limits(total: u16, company: u16) -> WorkflowCapacityPolicy {
    WorkflowCapacityPolicy::new(total, company).unwrap()
}

fn operator(f: &AdmissionFixture) -> Uuid {
    f.binding.fixture.target.actor.user_id()
}

async fn set_policy(f: &AdmissionFixture, policy: WorkflowCapacityPolicy) {
    let p = f.persistence();
    let expected_revision = p.capacity().await.unwrap().revision;
    p.write_policy(PolicyWrite {
        actor: operator(f),
        policy,
        expected_revision,
    })
    .await
    .unwrap();
}

async fn set_company(
    f: &AdmissionFixture,
    company: CompanyId,
    limit: Option<u16>,
) -> crate::app_error::AppResult<()> {
    f.persistence()
        .write_company_limit(CompanyLimitWrite {
            actor: operator(f),
            company: company.as_uuid(),
            limit,
        })
        .await
}

async fn claim(p: &PostgresPersistence, scope: ActivationRequest) -> Option<ClaimedWorkflow> {
    p.settled()
        .claim_io(scope, worker(), lease())
        .await
        .unwrap()
}

/// Every scope claims at once, round after round, until a round starts nothing.
async fn claim_all(p: &PostgresPersistence, scopes: &[ActivationRequest]) -> Vec<ClaimedWorkflow> {
    let mut owned: Vec<ClaimedWorkflow> = Vec::new();
    loop {
        let open: Vec<_> = scopes
            .iter()
            .filter(|scope| owned.iter().all(|claim| claim.fence.scope != **scope))
            .collect();
        let barrier = Barrier::new(open.len());
        let round = futures::future::join_all(open.into_iter().map(|scope| {
            let barrier = &barrier;
            async move {
                barrier.wait().await;
                claim(&PostgresPersistence::new(p.pool().clone()), *scope).await
            }
        }))
        .await;
        let before = owned.len();
        owned.extend(round.into_iter().flatten());
        if owned.len() == before {
            return owned;
        }
    }
}

fn held(claims: &[ClaimedWorkflow], company: CompanyId) -> usize {
    claims
        .iter()
        .filter(|claim| claim.fence.scope.company == company)
        .count()
}

#[tokio::test]
async fn workflow_capacity_competing_operators_cannot_overwrite_each_other() {
    let (f, scope) = fixture().await;
    let p = f.persistence();
    let running = claim(p, scope).await.unwrap();
    let barrier = Barrier::new(2);
    let write = |policy| {
        let barrier = &barrier;
        let write = PolicyWrite {
            actor: operator(&f),
            policy,
            expected_revision: 1,
        };
        async move {
            barrier.wait().await;
            PostgresPersistence::new(p.pool().clone())
                .write_policy(write)
                .await
        }
    };
    let (a, b) = tokio::join!(write(limits(30, 3)), write(limits(40, 4)));
    assert_ne!(a.is_ok(), b.is_ok());
    let (kept, refused) = if a.is_ok() {
        (limits(30, 3), b)
    } else {
        (limits(40, 4), a)
    };
    assert!(matches!(refused, Err(AppError::Conflict(_))));
    let installed = p.capacity().await.unwrap();
    assert_eq!((installed.policy, installed.revision), (kept, 2));
    let username: String = sqlx::query_scalar("SELECT username::text FROM users WHERE id=$1")
        .bind(operator(&f))
        .fetch_one(p.pool())
        .await
        .unwrap();
    assert_eq!(installed.changed.unwrap().by, Some(username));
    assert!(
        p.settled()
            .validate_io(running.fence, lease())
            .await
            .unwrap()
    );
    let error = sqlx::query("DELETE FROM workflow_capacity_policy")
        .execute(p.pool())
        .await
        .unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
}

#[tokio::test]
async fn workflow_capacity_company_limit_binds_only_that_company_among_competing_claims() {
    let (f, first) = fixture().await;
    let other = tenant(&f).await;
    let p = f.persistence();
    set_policy(&f, limits(16, 1)).await;
    set_company(&f, first.company, Some(3)).await.unwrap();
    let mut scopes = vec![first];
    for index in 0..4 {
        scopes.push(admit(&f, &format!("a{index}")).await);
        scopes.push(admit(&other, &format!("b{index}")).await);
    }
    let quiet = scopes[2].company;
    let owned = claim_all(p, &scopes).await;
    assert_eq!((held(&owned, first.company), held(&owned, quiet)), (3, 1));

    // Back to the default: the three running jobs keep their leases and nothing new starts
    // until the company is below the default again.
    set_company(&f, first.company, None).await.unwrap();
    let mine: Vec<_> = owned
        .iter()
        .filter(|claim| claim.fence.scope.company == first.company)
        .collect();
    for claim in &mine {
        assert!(
            p.settled()
                .renew_io(claim.fence, lease())
                .await
                .unwrap()
                .is_some()
        );
    }
    let next = *scopes
        .iter()
        .find(|scope| {
            scope.company == first.company && owned.iter().all(|claim| claim.fence.scope != **scope)
        })
        .unwrap();
    for claimed in &mine {
        assert!(claim(p, next).await.is_none());
        finish(p, claimed).await;
    }
    assert!(claim(p, next).await.is_some());
}

#[tokio::test]
async fn workflow_capacity_lowered_total_drains_and_caps_a_company_limit_above_it() {
    let (f, first) = fixture().await;
    let p = f.persistence();
    set_policy(&f, limits(8, 1)).await;
    set_company(&f, first.company, Some(6)).await.unwrap();
    let mut scopes = vec![first];
    for index in 0..5 {
        scopes.push(admit(&f, &format!("a{index}")).await);
    }
    let owned = claim_all(p, &scopes[..4]).await;
    assert_eq!(owned.len(), 4);
    set_policy(&f, limits(3, 1)).await;
    // Four running against a total of three: none is stopped, none starts.
    assert!(claim(p, scopes[4]).await.is_none());
    finish(p, &owned[0]).await;
    finish(p, &owned[1]).await;
    // Two running: the total has room, but the company may hold only 2 of 3.
    assert!(claim(p, scopes[4]).await.is_none());
    finish(p, &owned[2]).await;
    assert!(claim(p, scopes[4]).await.is_some());
    assert!(claim(p, scopes[5]).await.is_none());
    set_policy(&f, limits(8, 1)).await;
    assert!(claim(p, scopes[5]).await.is_some());
}

#[tokio::test]
async fn workflow_capacity_lowering_the_offered_company_frees_the_offer() {
    let (f, first) = fixture().await;
    let (b, c, d, e) = (
        tenant(&f).await,
        tenant(&f).await,
        tenant(&f).await,
        tenant(&f).await,
    );
    let p = f.persistence();
    set_policy(&f, limits(3, 2)).await;
    claim(p, first).await.unwrap();
    claim(p, admit(&c, "c").await).await.unwrap();
    let leaving = claim(p, admit(&d, "d").await).await.unwrap();
    let mine = admit(&f, "second").await;
    let theirs = admit(&b, "b").await;
    assert!(claim(p, mine).await.is_none());
    assert!(claim(p, theirs).await.is_none());
    finish(p, &leaving).await;
    // Room opens and is offered to the first company, which asked first.
    assert!(claim(p, theirs).await.is_none());
    let offered: Uuid = sqlx::query_scalar(
        "SELECT company_id FROM workflow_dispatch_demand WHERE opportunity_until IS NOT NULL",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(offered, first.company.as_uuid());
    // Its limit drops to what it already runs, so the offer must pass to the next company.
    set_company(&f, first.company, Some(1)).await.unwrap();
    assert!(claim(p, admit(&e, "e").await).await.is_none());
    assert!(claim(p, theirs).await.is_some());
    assert!(claim(p, mine).await.is_none());
}

#[tokio::test]
async fn workflow_capacity_company_limit_is_bounded_and_goes_with_its_company() {
    let (f, first) = fixture().await;
    let p = f.persistence();
    for limit in [0, 16, u16::MAX] {
        assert!(matches!(
            set_company(&f, first.company, Some(limit)).await,
            Err(AppError::BadRequest(_))
        ));
    }
    assert!(matches!(
        set_company(&f, CompanyId::new(Uuid::new_v4()), Some(2)).await,
        Err(AppError::NotFound(_))
    ));
    let stored = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM workflow_company_capacity")
            .fetch_one(p.pool())
            .await
            .unwrap()
    };
    assert_eq!(stored().await, 0);
    set_company(&f, first.company, Some(15)).await.unwrap();
    assert_eq!(stored().await, 1);
    set_company(&f, first.company, None).await.unwrap();
    assert_eq!(stored().await, 0);
}
