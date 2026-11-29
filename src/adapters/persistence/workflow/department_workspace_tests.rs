//! The Departments workspace's reads against a real database (plan `ui-department`, decision
//! UI-DEP-WS2-D1): who inspects which desks, what the run and attention counts mean, and that
//! previews and pages are bounded without capping totals.
//!
//! One company with a four-level tree, root → Ops → Support → Tier 2, each with its own desk.
//! `ops_lead` leads Ops (manages Ops, Support and Tier 2); `support_lead` leads Support. By the
//! one-step grant rule `support_lead` reads Ops's desk without managing Ops, and `ops_lead` manages
//! Tier 2 without reading its desk: the two cases that tell "inspectable" from "readable" and from
//! "managed".
use super::run_finished_at_tests::drive;
use super::*;
use crate::adapters::persistence::test_support::{department_use_cases, insert_root_member};
use crate::application::{
    attention::{AttentionPersistence, AttentionReadContext, AttentionUseCases},
    department_workspace::*,
    ports::department::DepartmentWrite,
    workflow::{
        LifecycleAuthorizer, WorkflowAuthorization, WorkflowOperation, reads::RunStateName,
    },
};
use crate::entities::{
    attention::AttentionSourceKind,
    company_member::CompanyAccessRole,
    department::{Department, DepartmentIcon, DepartmentId, DepartmentRole},
    transport::PrincipalId,
    user::Viewer,
};
use chrono::{Duration, Utc};
use std::sync::Arc;

struct Org {
    f: AdmissionFixture,
    company: Uuid,
    owner: Uuid,
    root: Department,
    ops: Department,
    support: Department,
    tier2: Department,
    /// Each child department's own desk.
    desks: std::collections::HashMap<DepartmentId, Uuid>,
    admin: Uuid,
    ops_lead: Uuid,
    support_lead: Uuid,
    member: Uuid,
}

fn attention_cases(p: &PostgresPersistence) -> Arc<AttentionUseCases> {
    let p = Arc::new(p.clone());
    Arc::new(AttentionUseCases::new(
        p.clone(),
        p.clone(),
        p.clone(),
        p,
        Arc::new(crate::adapters::monitoring::InMemoryMonitor::new()),
    ))
}

fn workspace(p: &PostgresPersistence) -> DepartmentWorkspace {
    DepartmentWorkspace::new(
        department_use_cases(p),
        Arc::new(
            crate::adapters::persistence::department::PostgresDepartments::new(
                p.clone(),
                crate::adapters::persistence::test_support::provisioning_templates(),
            ),
        ),
        attention_cases(p),
        Arc::new(p.clone()),
        Arc::new(p.clone()),
        Arc::new(crate::use_cases::company::CompanyUseCases::new(Arc::new(
            p.clone(),
        ))),
    )
}

async fn viewer(p: &PostgresPersistence, user: Uuid) -> Viewer {
    let email: String = sqlx::query_scalar("SELECT email::text FROM users WHERE id=$1")
        .bind(user)
        .fetch_one(p.pool())
        .await
        .unwrap();
    Viewer {
        user_id: user,
        email: email.into(),
        email_verified_at: Some(Utc::now()),
    }
}

/// A company person with `role`, and their principal.
async fn person(
    p: &PostgresPersistence,
    company: Uuid,
    role: CompanyAccessRole,
) -> (Uuid, PrincipalId) {
    let user = Uuid::new_v4();
    sqlx::query("INSERT INTO users(id,username,email,password_hash) VALUES($1,$2,$3,'test')")
        .bind(user)
        .bind(user.simple().to_string())
        .bind(format!("{}@example.test", user.simple()))
        .execute(p.pool())
        .await
        .unwrap();
    let principal = insert_root_member(
        p.pool(),
        crate::domain::workflow::CompanyId::new(company),
        user,
        role,
        crate::entities::access_level::AccessLevel::PUBLIC,
    )
    .await;
    (user, principal)
}

impl Org {
    async fn new() -> Self {
        Self::admitting(AdmissionFixture::new().await).await
    }

    /// [`Self::new`] whose workflow parks a decision for the owner alone.
    async fn deciding() -> Self {
        let fixture = Fixture::new().await;
        let owner = fixture.principal(fixture.target.actor.user_id()).await;
        let source = super::decision_tests::decision_source(&[owner]);
        Self::admitting(
            AdmissionFixture::with_binding(BindingFixture::from_fixture(fixture, source).await)
                .await,
        )
        .await
    }

    async fn admitting(f: AdmissionFixture) -> Self {
        let p = f.persistence().clone();
        let company = f.binding.target.company.as_uuid();
        let owner = f.binding.target.actor.user_id();
        let departments = department_use_cases(&p);
        let root = departments
            .visible_departments(
                owner,
                company,
                crate::entities::department::ArchivedUnits::Exclude,
            )
            .await
            .unwrap()
            .into_iter()
            .find(|department| department.is_root)
            .unwrap();
        let create = async |name: &str, parent: &Department| {
            departments
                .create_department(
                    owner,
                    company,
                    DepartmentWrite {
                        name: name.into(),
                        slug: name.to_lowercase().replace(' ', "-"),
                        parent_id: Some(parent.id),
                        ..Default::default()
                    },
                    None,
                )
                .await
                .unwrap()
        };
        let ops = create("Ops", &root).await;
        let support = create("Support", &ops).await;
        let tier2 = create("Tier 2", &support).await;
        let (admin, _) = person(&p, company, CompanyAccessRole::Admin).await;
        let (ops_lead, ops_lead_principal) = person(&p, company, CompanyAccessRole::Member).await;
        let (support_lead, support_lead_principal) =
            person(&p, company, CompanyAccessRole::Member).await;
        let (member, _) = person(&p, company, CompanyAccessRole::Member).await;
        for (department, lead) in [
            (&ops, ops_lead_principal),
            (&support, support_lead_principal),
        ] {
            departments
                .assign_role(
                    owner,
                    company,
                    department.id,
                    crate::application::ports::department::DepartmentRoleAssignment {
                        role: DepartmentRole::Lead,
                        principal: lead,
                        decider: false,
                    },
                )
                .await
                .unwrap();
        }
        let mut desks = std::collections::HashMap::new();
        // The root's desks are not created by a department command; no case here needs one.
        for department in [&ops, &support, &tier2] {
            let view = departments
                .department_view(owner, company, department.id)
                .await
                .unwrap();
            let own = view.desks.iter().find(|desk| desk.own).unwrap();
            desks.insert(department.id, own.id);
        }
        Self {
            f,
            company,
            owner,
            root,
            ops,
            support,
            tier2,
            desks,
            admin,
            ops_lead,
            support_lead,
            member,
        }
    }

    fn p(&self) -> &PostgresPersistence {
        self.f.persistence()
    }

    fn desk(&self, department: &Department) -> Uuid {
        self.desks[&department.id]
    }

    /// An active binding of the fixture's published version on `association`.
    async fn binding_on(&self, association: RelatedAssociation) -> WorkflowBindingId {
        let mut request = self.f.binding.request(None);
        request.target.binding = WorkflowBindingId::new(Uuid::new_v4());
        request.association = association;
        let target = request.target;
        let configured = self.f.binding.service().configure(request).await.unwrap();
        self.f
            .binding
            .service()
            .activate(SetBindingActivity {
                target,
                expected: configured.revision,
            })
            .await
            .unwrap();
        target.binding
    }

    /// A top-level run admitted through `binding` on `association`, driven to `state`.
    async fn run(
        &self,
        binding: WorkflowBindingId,
        association: RelatedAssociation,
        key: &str,
        state: RunStateName,
    ) -> RunId {
        let mut request = self.f.request(key, self.f.manual());
        request.binding_id = binding;
        request.association = association;
        let command = self.f.prepare(request).await;
        self.p().admit(&command).await.unwrap();
        let run = command.proposed_run_id();
        if state != RunStateName::Queued {
            drive(&self.f, run, state).await;
        }
        run
    }

    async fn scope(&self, user: Uuid, window: CompletionWindow) -> WorkspaceScope {
        workspace(self.p())
            .scope(&viewer(self.p(), user).await, self.company, window)
            .await
            .unwrap()
    }
}

fn desk(desk: Uuid) -> RelatedAssociation {
    RelatedAssociation::Channel(RelatedChannelId::new(desk))
}

async fn listing(org: &Org, scope: &WorkspaceScope) -> WorkspaceListing {
    workspace(org.p())
        .listing(scope, &WorkspaceRequest::default())
        .await
        .unwrap()
}

fn card<'a>(listing: &'a WorkspaceListing, department: &Department) -> Option<&'a DepartmentCard> {
    listing
        .cards
        .items
        .iter()
        .find(|card| card.department.id == department.id)
}

/// For every reader and every desk of the company, the workspace's inspectable set is exactly the
/// desks on which `authorize(Inspect)` passes, and the discriminating cases are real: the Support
/// lead reads Ops's desk but cannot inspect it; the Ops lead manages Tier 2 but cannot read its desk.
#[tokio::test]
async fn department_workspace_authority_inspectable_desks_equal_per_desk_inspect() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let attention = attention_cases(p);
    let authorizer = LifecycleAuthorizer::new(p.clone(), p.clone(), p.clone());
    let company = crate::domain::workflow::CompanyId::new(org.company);
    let all_desks: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM channels WHERE company_id=$1 ORDER BY id")
            .bind(org.company)
            .fetch_all(p.pool())
            .await
            .unwrap();
    for user in [
        org.owner,
        org.admin,
        org.ops_lead,
        org.support_lead,
        org.member,
    ] {
        let reader = viewer(p, user).await;
        let inspection = attention.inspection(&reader, org.company).await.unwrap();
        let inspectable: std::collections::BTreeSet<Uuid> = inspection
            .inspectable()
            .iter()
            .map(|(desk, _)| *desk)
            .collect();
        let mut authorized = std::collections::BTreeSet::new();
        for &desk in &all_desks {
            if authorizer
                .authorize(
                    company,
                    WorkflowActor::authenticated(user).unwrap(),
                    RelatedAssociation::Channel(RelatedChannelId::new(desk)),
                    WorkflowOperation::Inspect,
                )
                .await
                .is_ok()
            {
                authorized.insert(desk);
            }
        }
        assert_eq!(inspectable, authorized, "reader {user}");
    }

    let readable =
        |context: &AttentionReadContext, desk: Uuid| context.visible_channel_ids.contains(&desk);
    let support_lead = attention
        .inspection(&viewer(p, org.support_lead).await, org.company)
        .await
        .unwrap();
    assert!(readable(support_lead.read(), org.desk(&org.ops)));
    assert!(!support_lead.managed().contains(&org.ops.id));
    assert_eq!(
        support_lead.inspectable_desks(None).len(),
        2,
        "Support and Tier 2"
    );
    let ops_lead = attention
        .inspection(&viewer(p, org.ops_lead).await, org.company)
        .await
        .unwrap();
    assert!(ops_lead.managed().contains(&org.tier2.id));
    assert!(!readable(ops_lead.read(), org.desk(&org.tier2)));
    assert!(ops_lead.inspectable_desks(Some(org.tier2.id)).is_empty());
    let member = attention
        .inspection(&viewer(p, org.member).await, org.company)
        .await
        .unwrap();
    assert!(member.inspectable().is_empty());
}

/// Structure follows `GET /departments`, operational slots are empty (not zero) where the reader
/// inspects nothing, and a department whose parent the reader cannot see is marked, after the
/// root's tree, without naming the parent.
#[tokio::test]
async fn department_workspace_authority_restricted_states_and_hidden_parents() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let departments = department_use_cases(p);
    let member_principal = PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(org.company)
            .bind(org.member)
            .fetch_one(p.pool())
            .await
            .unwrap(),
    );
    departments
        .add_member(org.owner, org.company, org.tier2.id, member_principal)
        .await
        .unwrap();

    let scope = org.scope(org.member, CompletionWindow::Today).await;
    assert!(!scope.operational());
    let listed = listing(&org, &scope).await;
    assert_eq!(listed.total, None, "a plain member sees no team totals");
    let ids: Vec<DepartmentId> = listed.cards.items.iter().map(|c| c.department.id).collect();
    assert_eq!(
        ids,
        [org.root.id, org.tier2.id],
        "the root first, then the detached department"
    );
    let tier2 = card(&listed, &org.tier2).unwrap();
    assert!(tier2.parent_unavailable);
    assert_eq!(tier2.metrics, None);
    assert!(
        scope.department(org.support.id).is_err(),
        "a hidden parent is not found"
    );
    assert_eq!(
        listed.selected.as_ref().map(|card| card.department.id),
        Some(org.root.id),
        "with no selection, the first department in tree order"
    );
    let snapshot = workspace(p).snapshot(&scope, org.tier2.id).await.unwrap();
    assert!(snapshot.attention.is_none() && snapshot.work.is_none());
    assert!(
        workspace(p)
            .attention_page(&scope, org.tier2.id, None, 3)
            .await
            .is_err(),
        "the manager attention entry refuses a reader who manages nothing"
    );

    // The Ops lead manages Tier 2 but reads none of its desks: restricted there, not zero.
    let scope = org.scope(org.ops_lead, CompletionWindow::Today).await;
    let listed = listing(&org, &scope).await;
    assert_eq!(card(&listed, &org.tier2).unwrap().metrics, None);
    assert!(card(&listed, &org.ops).unwrap().metrics.is_some());
    assert!(listed.total.is_some());
    // A foreign department id is not found.
    assert!(scope.department(DepartmentId::new(Uuid::new_v4())).is_err());

    // A manager whose only department owns a desk they cannot inspect: the card and the summary
    // are both restricted, not zero.
    let annex = departments
        .create_department(
            org.owner,
            org.company,
            DepartmentWrite {
                name: "Annex".into(),
                slug: "annex".into(),
                parent_id: Some(org.root.id),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap();
    let (annex_lead, annex_lead_principal) =
        person(p, org.company, CompanyAccessRole::Member).await;
    departments
        .assign_role(
            org.owner,
            org.company,
            annex.id,
            crate::application::ports::department::DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: annex_lead_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    let annex_desk = departments
        .department_view(org.owner, org.company, annex.id)
        .await
        .unwrap()
        .desks
        .into_iter()
        .find(|desk| desk.own)
        .unwrap()
        .id;
    for (moved, to) in [(annex_desk, org.root.id), (org.desk(&org.tier2), annex.id)] {
        sqlx::query("UPDATE channels SET department_id=$3 WHERE company_id=$1 AND id=$2")
            .bind(org.company)
            .bind(moved)
            .bind(to.as_uuid())
            .execute(p.pool())
            .await
            .unwrap();
    }
    let scope = org.scope(annex_lead, CompletionWindow::Today).await;
    assert!(!scope.operational());
    let listed = listing(&org, &scope).await;
    let annex_card = card(&listed, &annex).unwrap();
    assert_eq!(annex_card.summary.desks, 1);
    assert_eq!(annex_card.metrics, None);
    assert_eq!(
        listed.total, None,
        "no card has numbers, so neither has the summary"
    );

    // Another company in the same database: its id and its departments are not found here, and
    // its owner, whose company has only the root and no desks, sees the summary at zero.
    let foreign = org.f.foreign().await;
    let foreign_company = foreign.binding.target.company.as_uuid();
    let foreign_owner = foreign.binding.target.actor.user_id();
    assert!(matches!(
        workspace(p)
            .scope(
                &viewer(p, org.owner).await,
                foreign_company,
                CompletionWindow::Today
            )
            .await,
        Err(AppError::NotFound(_))
    ));
    let foreign_scope = workspace(p)
        .scope(
            &viewer(p, foreign_owner).await,
            foreign_company,
            CompletionWindow::Today,
        )
        .await
        .unwrap();
    let foreign_root = foreign_scope.visible()[0].id;
    let owner_scope = org.scope(org.owner, CompletionWindow::Today).await;
    assert!(owner_scope.department(foreign_root).is_err());
    assert!(
        workspace(p)
            .snapshot(&owner_scope, foreign_root)
            .await
            .is_err()
    );
    let foreign_listed = listing(&org, &foreign_scope).await;
    assert_eq!(foreign_listed.cards.items.len(), 1);
    let root_card = &foreign_listed.cards.items[0];
    assert_eq!(
        root_card.summary.desks, 0,
        "a root-only company has no desks"
    );
    assert_eq!(root_card.metrics, Some(WorkMetrics::default()));
    assert_eq!(
        foreign_listed.total,
        Some(WorkMetrics::default()),
        "the summary follows the cards: an honest zero"
    );
}

/// Run counts: the six states, the completion window's exact UTC boundary, current desk ownership, non-desk runs excluded, a reader's unmanaged readable desk excluded,
/// and the company summary equal to the sum of the cards.
#[tokio::test]
async fn department_workspace_metrics_states_windows_ownership_and_summary() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    let ops = org.binding_on(desk(ops_desk)).await;
    let support = org.binding_on(desk(support_desk)).await;
    for (index, state) in [
        RunStateName::Queued,
        RunStateName::Running,
        RunStateName::Running,
        RunStateName::Waiting,
        RunStateName::Failed,
        RunStateName::Cancelled,
    ]
    .into_iter()
    .enumerate()
    {
        org.run(ops, desk(ops_desk), &format!("ops-{index}"), state)
            .await;
    }
    let at_midnight = org
        .run(ops, desk(ops_desk), "ops-midnight", RunStateName::Succeeded)
        .await;
    let before_midnight = org
        .run(
            ops,
            desk(ops_desk),
            "ops-yesterday",
            RunStateName::Succeeded,
        )
        .await;
    org.run(
        support,
        desk(support_desk),
        "support-0",
        RunStateName::Running,
    )
    .await;
    // Company-associated and direct-address work is on no desk and in no department.
    org.run(
        org.f.binding.target.binding,
        RelatedAssociation::Company,
        "company-0",
        RunStateName::Running,
    )
    .await;
    let (_, someone) = person(p, org.company, CompanyAccessRole::Member).await;
    let direct = RelatedAssociation::Principal(someone);
    org.run(
        org.f.binding.target.binding,
        direct,
        "direct-0",
        RunStateName::Running,
    )
    .await;
    // A child carries its parent's desk but is part of the parent's work, not more of it.
    let parent = org
        .run(ops, desk(ops_desk), "ops-parent", RunStateName::Running)
        .await;
    let child = org
        .f
        .lineage_child(super::child_support::entry(&org.f, parent).await)
        .await;
    drive(&org.f, child.run, RunStateName::Running).await;
    let midnight = CompletionWindow::Today.cutoff(Utc::now());
    for (run, finished) in [
        (at_midnight, midnight),
        (before_midnight, midnight - Duration::milliseconds(1)),
    ] {
        sqlx::query("UPDATE workflow_runs SET finished_at=$3 WHERE company_id=$1 AND id=$2")
            .bind(org.company)
            .bind(run.as_uuid())
            .bind(finished)
            .execute(p.pool())
            .await
            .unwrap();
    }

    let today = listing(&org, &org.scope(org.owner, CompletionWindow::Today).await).await;
    let ops_card = card(&today, &org.ops).unwrap().metrics.unwrap();
    assert_eq!(
        (
            ops_card.queued,
            ops_card.running,
            ops_card.waiting,
            ops_card.done
        ),
        (1, 3, 1, 1),
        "failed and cancelled runs are in no indicator; the run finished 1 ms before midnight is not today's; the child is not counted"
    );
    let support_card = card(&today, &org.support).unwrap().metrics.unwrap();
    assert_eq!(support_card.running, 1);
    let mut sum = WorkMetrics::default();
    for card in &today.cards.items {
        if let Some(metrics) = card.metrics {
            sum.running += metrics.running;
            sum.waiting += metrics.waiting;
            sum.queued += metrics.queued;
            sum.done += metrics.done;
            sum.attention += metrics.attention;
        }
    }
    assert_eq!(
        today.total,
        Some(sum),
        "the summary is the sum of the cards"
    );
    assert_eq!(
        sum.running, 4,
        "the company-associated and direct-address runs are in no department"
    );

    let week = listing(&org, &org.scope(org.owner, CompletionWindow::Week).await).await;
    assert_eq!(card(&week, &org.ops).unwrap().metrics.unwrap().done, 2);

    // The Support lead reads Ops's desk but neither belongs to nor manages Ops: Ops is not shown,
    // Support's parent is unavailable, and none of Ops's work is counted.
    let lead = listing(
        &org,
        &org.scope(org.support_lead, CompletionWindow::Today).await,
    )
    .await;
    assert!(card(&lead, &org.ops).is_none());
    assert!(card(&lead, &org.support).unwrap().parent_unavailable);
    assert_eq!(lead.total.unwrap().running, 1);

    // Attribution follows the desk's department now.
    sqlx::query("UPDATE channels SET department_id=$3 WHERE company_id=$1 AND id=$2")
        .bind(org.company)
        .bind(support_desk)
        .bind(org.ops.id.as_uuid())
        .execute(p.pool())
        .await
        .unwrap();
    let moved = listing(&org, &org.scope(org.owner, CompletionWindow::Today).await).await;
    assert_eq!(card(&moved, &org.ops).unwrap().metrics.unwrap().running, 4);
    assert_eq!(
        card(&moved, &org.support).unwrap().metrics,
        Some(WorkMetrics::default()),
        "a managed department that owns no desks shows zero, not the restricted state"
    );
    // Its inspector agrees with its card: empty work, not the restricted state (`UI-DEP-WS2-B2-F1`).
    let snapshot = workspace(p)
        .snapshot(
            &org.scope(org.owner, CompletionWindow::Today).await,
            org.support.id,
        )
        .await
        .unwrap();
    assert!(snapshot.attention.is_some_and(|page| page.items.is_empty()));
    assert!(snapshot.work.is_some_and(|rows| rows.is_empty()));
}

/// An archived unit has no card, and its work leaves the summary with it (`UI-DEP-WS2-B1-F7`):
/// its desks stay inspectable to its managers, but nothing on them is counted, so the summary is
/// still the sum of the cards. Its attention page is not found.
#[tokio::test]
async fn department_workspace_metrics_leave_out_an_archived_unit() {
    let org = Box::pin(Org::new()).await;
    let tier2_desk = org.desk(&org.tier2);
    let tier2 = org.binding_on(desk(tier2_desk)).await;
    org.run(
        tier2,
        desk(tier2_desk),
        "tier2-done",
        RunStateName::Succeeded,
    )
    .await;
    org.run(
        tier2,
        desk(tier2_desk),
        "tier2-failed",
        RunStateName::Failed,
    )
    .await;
    let sum = |listing: &WorkspaceListing| {
        let mut sum = WorkMetrics::default();
        for card in &listing.cards.items {
            if let Some(metrics) = card.metrics {
                sum.running += metrics.running;
                sum.waiting += metrics.waiting;
                sum.queued += metrics.queued;
                sum.done += metrics.done;
                sum.attention += metrics.attention;
            }
        }
        sum
    };
    let before = listing(&org, &org.scope(org.owner, CompletionWindow::Today).await).await;
    let tier2_card = card(&before, &org.tier2).unwrap().metrics.unwrap();
    assert_eq!((tier2_card.done, tier2_card.attention), (1, 1));
    assert_eq!(before.total, Some(sum(&before)));

    department_use_cases(org.p())
        .archive_department(
            org.owner,
            org.company,
            org.tier2.id,
            crate::application::ports::department::OpenWork::Refuse,
        )
        .await
        .unwrap();
    for user in [org.owner, org.ops_lead] {
        let scope = org.scope(user, CompletionWindow::Today).await;
        let after = listing(&org, &scope).await;
        assert!(card(&after, &org.tier2).is_none());
        let total = after.total.unwrap();
        assert_eq!(total, sum(&after), "the summary is the sum of the cards");
        assert_eq!(
            (total.done, total.attention),
            (0, 0),
            "the archived unit's succeeded and failed runs are counted nowhere"
        );
        assert!(matches!(
            workspace(org.p())
                .attention_page(&scope, org.tier2.id, None, 10)
                .await,
            Err(AppError::NotFound(_))
        ));
    }
}

/// UI-DEP-WS2-B3-F2: the Work tab's Succeeded list holds exactly the runs the card's Done count
/// counts: top-level runs that succeeded within the completion window, so one finished before UTC
/// midnight is in the 7-day list and count but in neither today's.
#[tokio::test]
async fn department_workspace_detail_succeeded_lists_what_done_counts() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let ops_desk = org.desk(&org.ops);
    let ops = org.binding_on(desk(ops_desk)).await;
    let today = org
        .run(ops, desk(ops_desk), "done-today", RunStateName::Succeeded)
        .await;
    let yesterday = org
        .run(
            ops,
            desk(ops_desk),
            "done-yesterday",
            RunStateName::Succeeded,
        )
        .await;
    sqlx::query("UPDATE workflow_runs SET finished_at=$3 WHERE company_id=$1 AND id=$2")
        .bind(org.company)
        .bind(yesterday.as_uuid())
        .bind(CompletionWindow::Today.cutoff(Utc::now()) - Duration::milliseconds(1))
        .execute(p.pool())
        .await
        .unwrap();
    let service = workspace(p);
    for (window, expected) in [
        (CompletionWindow::Today, vec![today]),
        (CompletionWindow::Week, vec![yesterday, today]),
    ] {
        let scope = org.scope(org.owner, window).await;
        let detail = service
            .detail(
                &scope,
                org.ops.id,
                &WorkspaceRequest {
                    tab: DepartmentTab::Work,
                    filter: WorkFilter::Succeeded,
                    ..WorkspaceRequest::default()
                },
            )
            .await
            .unwrap();
        let DetailContent::Work(WorkContent::Runs(page)) = detail.content else {
            panic!("not a run page");
        };
        let mut listed: Vec<_> = page.items.iter().map(|row| row.summary.run).collect();
        listed.sort();
        let mut expected = expected.clone();
        expected.sort();
        assert_eq!(listed, expected, "{window:?}");
        assert_eq!(
            detail.card.metrics.unwrap().done,
            listed.len() as u64,
            "{window:?}: the list is what Done counts"
        );
    }
}

/// UI-DEP-WS2-B3-F3: a manager who reads one of a department's two desks sees the department's
/// Work and Activity for that desk only, while its Desks tab lists both. `ops_lead` manages Tier 2
/// without a grant on its members-only desk; the second desk is public.
#[tokio::test]
async fn department_workspace_detail_narrows_work_and_activity_to_readable_desks() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let closed = org.desk(&org.tier2);
    let open = crate::adapters::persistence::test_support::create_channel(
        p,
        org.company,
        crate::application::ports::channel::ChannelWrite {
            name: "Tier 2 open".into(),
            slug: "tier2-open".into(),
            enabled: true,
            department_id: Some(org.tier2.id),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    sqlx::query("UPDATE channels SET access_mode='public' WHERE company_id=$1 AND id=$2")
        .bind(org.company)
        .bind(open)
        .execute(p.pool())
        .await
        .unwrap();
    let mut runs = std::collections::HashMap::new();
    for (key, channel) in [("closed", closed), ("open", open)] {
        let binding = org.binding_on(desk(channel)).await;
        runs.insert(
            channel,
            org.run(binding, desk(channel), key, RunStateName::Running)
                .await,
        );
    }
    let service = workspace(p);
    let scope = org.scope(org.ops_lead, CompletionWindow::Today).await;
    assert!(scope.capabilities().manages(org.tier2.id));
    assert!(
        scope.inspects(org.tier2.id),
        "ops_lead inspects the open desk"
    );
    let request = |tab: DepartmentTab| WorkspaceRequest {
        tab,
        ..WorkspaceRequest::default()
    };
    let detail = service
        .detail(&scope, org.tier2.id, &request(DepartmentTab::Work))
        .await
        .unwrap();
    assert_eq!(detail.card.metrics.unwrap().running, 1);
    let DetailContent::Work(WorkContent::Runs(page)) = detail.content else {
        panic!("not a run page");
    };
    let listed: Vec<_> = page.items.iter().map(|row| row.summary.run).collect();
    assert_eq!(listed, [runs[&open]], "the closed desk's run is not listed");

    let DetailContent::Activity(activity) = service
        .detail(&scope, org.tier2.id, &request(DepartmentTab::Activity))
        .await
        .unwrap()
        .content
    else {
        panic!("not activity");
    };
    assert!(activity.history.is_some(), "ops_lead manages Tier 2");
    let events = activity.events.unwrap().items;
    assert!(!events.is_empty(), "the open desk's run has events");
    assert!(
        events
            .iter()
            .all(|row| row.event.channel == open && row.event.run == runs[&open]),
        "no event of the closed desk's run"
    );

    let DetailContent::Desks(desks) = service
        .detail(&scope, org.tier2.id, &request(DepartmentTab::Desks))
        .await
        .unwrap()
        .content
    else {
        panic!("not desks");
    };
    let mut listed: Vec<_> = desks
        .items
        .iter()
        .map(|row| (row.desk.id, row.readable))
        .collect();
    listed.sort();
    let mut expected = vec![(closed, false), (open, true)];
    expected.sort();
    assert_eq!(listed, expected, "a manager lists every owned desk");
}

/// A department's Work tab pages its top-level runs by state on its inspectable desks, newest
/// first, with cursors scoped to the filter; the attention view is the queue, not a run state; the
/// detail card agrees with the workspace card. Activity pages the desks' run events newest first,
/// without repeats, and only on inspectable desks.
#[tokio::test]
async fn department_workspace_detail_work_filters_activity_and_card_agreement() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    let ops = org.binding_on(desk(ops_desk)).await;
    let support = org.binding_on(desk(support_desk)).await;
    let mut created = Vec::new();
    for (index, state) in [
        RunStateName::Queued,
        RunStateName::Running,
        RunStateName::Waiting,
        RunStateName::Succeeded,
        RunStateName::Failed,
        RunStateName::Cancelled,
    ]
    .into_iter()
    .enumerate()
    {
        created.push((
            state,
            org.run(ops, desk(ops_desk), &format!("ops-{index}"), state)
                .await,
        ));
    }
    org.run(
        support,
        desk(support_desk),
        "support-0",
        RunStateName::Running,
    )
    .await;
    let parent = org
        .run(ops, desk(ops_desk), "ops-parent", RunStateName::Running)
        .await;
    org.f
        .lineage_child(super::child_support::entry(&org.f, parent).await)
        .await;
    let service = workspace(p);
    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    let detail = |tab: DepartmentTab, filter: WorkFilter, page: PageInput| WorkspaceRequest {
        tab,
        filter,
        page,
        ..WorkspaceRequest::default()
    };
    let runs = |content: DetailContent| match content {
        DetailContent::Work(WorkContent::Runs(page)) => page,
        other => panic!("not a run page: {other:?}"),
    };
    for (state, run) in &created {
        let filter = match state {
            RunStateName::Queued => WorkFilter::Queued,
            RunStateName::Running => WorkFilter::Running,
            RunStateName::Waiting => WorkFilter::Waiting,
            RunStateName::Succeeded => WorkFilter::Succeeded,
            RunStateName::Failed => WorkFilter::Failed,
            RunStateName::Cancelled => WorkFilter::Cancelled,
        };
        let page = runs(
            service
                .detail(
                    &scope,
                    org.ops.id,
                    &detail(DepartmentTab::Work, filter, PageInput::default()),
                )
                .await
                .unwrap()
                .content,
        );
        let shown: Vec<_> = page.items.iter().map(|row| row.summary.run).collect();
        let expected = if *state == RunStateName::Running {
            vec![parent, *run]
        } else {
            vec![*run]
        };
        assert_eq!(
            shown, expected,
            "{filter:?}: top-level runs of that state, newest first"
        );
        assert!(
            page.items
                .iter()
                .all(|row| row.desk.is_some() && row.title.is_some())
        );
        assert!(
            page.items.iter().all(|row| row.agents.is_empty()),
            "no agent is on a step"
        );
    }
    // Open: queued, running (two) and waiting, newest first, paged one at a time.
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = runs(
            service
                .detail(
                    &scope,
                    org.ops.id,
                    &detail(
                        DepartmentTab::Work,
                        WorkFilter::Open,
                        PageInput::new(cursor.as_deref(), 1).unwrap(),
                    ),
                )
                .await
                .unwrap()
                .content,
        );
        seen.extend(page.items.iter().map(|row| row.summary.run));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(seen.len(), 4, "the child is not a top-level run");
    let foreign_filter = service
        .detail(
            &scope,
            org.ops.id,
            &detail(
                DepartmentTab::Work,
                WorkFilter::Failed,
                PageInput::new(
                    runs(
                        service
                            .detail(
                                &scope,
                                org.ops.id,
                                &detail(
                                    DepartmentTab::Work,
                                    WorkFilter::Open,
                                    PageInput::new(None, 1).unwrap(),
                                ),
                            )
                            .await
                            .unwrap()
                            .content,
                    )
                    .next_cursor
                    .as_deref(),
                    1,
                )
                .unwrap(),
            ),
        )
        .await;
    assert!(
        matches!(foreign_filter, Err(AppError::BadRequest(_))),
        "a cursor belongs to its filter"
    );
    match service
        .detail(
            &scope,
            org.ops.id,
            &detail(
                DepartmentTab::Work,
                WorkFilter::Attention,
                PageInput::default(),
            ),
        )
        .await
        .unwrap()
        .content
    {
        DetailContent::Work(WorkContent::Attention(page)) => {
            assert!(
                page.items
                    .iter()
                    .any(|item| item.run_id == Some(created[4].1.as_uuid()))
            )
        }
        other => panic!("not the attention view: {other:?}"),
    }

    let detail_card = service
        .detail(
            &scope,
            org.ops.id,
            &detail(
                DepartmentTab::Overview,
                WorkFilter::Open,
                PageInput::default(),
            ),
        )
        .await
        .unwrap()
        .card;
    let listing = listing(&org, &scope).await;
    assert_eq!(
        detail_card.metrics,
        card(&listing, &org.ops).unwrap().metrics
    );

    // Activity: every event of Ops's runs once, newest first, none of Support's.
    let mut events = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let content = service
            .detail(
                &scope,
                org.ops.id,
                &detail(
                    DepartmentTab::Activity,
                    WorkFilter::Open,
                    PageInput::new(cursor.as_deref(), 2).unwrap(),
                ),
            )
            .await
            .unwrap()
            .content;
        let DetailContent::Activity(activity) = content else {
            panic!("not activity");
        };
        assert!(activity.history.is_some(), "the owner manages Ops");
        let page = activity.events.unwrap();
        events.extend(page.items.iter().map(|row| {
            (
                row.event.at,
                row.event.run.as_uuid(),
                row.event.sequence,
                row.event.channel,
            )
        }));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let stored: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM workflow_run_events AS event JOIN workflow_runs AS run \
         ON run.company_id = event.company_id AND run.id = event.run_id \
         WHERE run.company_id = $1 AND run.channel_id = $2",
    )
    .bind(org.company)
    .bind(ops_desk)
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(stored > 0, "the fixture records run events");
    assert_eq!(events.len() as i64, stored, "every event once");
    assert!(events.iter().all(|event| event.3 == ops_desk));
    let mut sorted = events.clone();
    sorted.sort_by_key(|event| std::cmp::Reverse((event.0, event.1, event.2)));
    assert_eq!(events, sorted, "newest first by (time, run, sequence)");
}

/// Manager attention: the count is exact and equals the listed items; a lead sees only their
/// inspectable desks; company-associated items are excluded; a non-administrator gets no link to
/// a run's page; a plain member is refused.
#[tokio::test]
async fn department_workspace_attention_counts_match_items_and_follow_inspection() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let attention = attention_cases(p);
    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    let ops = org.binding_on(desk(ops_desk)).await;
    let support = org.binding_on(desk(support_desk)).await;
    for index in 0..2 {
        org.run(
            ops,
            desk(ops_desk),
            &format!("ops-failed-{index}"),
            RunStateName::Failed,
        )
        .await;
    }
    org.run(
        support,
        desk(support_desk),
        "support-failed",
        RunStateName::Failed,
    )
    .await;
    org.run(
        org.f.binding.target.binding,
        RelatedAssociation::Company,
        "company-failed",
        RunStateName::Failed,
    )
    .await;
    let (_, someone) = person(p, org.company, CompanyAccessRole::Member).await;
    let direct = RelatedAssociation::Principal(someone);
    org.run(
        org.f.binding.target.binding,
        direct,
        "direct-failed",
        RunStateName::Failed,
    )
    .await;

    let owner = viewer(p, org.owner).await;
    let counts: std::collections::HashMap<Uuid, u64> = attention
        .managed_team_work_counts(&owner, org.company)
        .await
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(counts.get(&ops_desk), Some(&2));
    assert_eq!(counts.get(&support_desk), Some(&1));
    assert_eq!(
        counts.values().sum::<u64>(),
        3,
        "the company-associated and direct-address failures are excluded"
    );
    let listed = attention
        .managed_team_work(&owner, org.company, None, None, 100)
        .await
        .unwrap();
    assert_eq!(listed.items.len(), 3, "count == list below the working set");
    assert!(listed.items.iter().all(|item| matches!(
        item.target,
        Some(crate::entities::address::AddressTarget::Desk(_))
    )));
    assert!(
        listed
            .items
            .iter()
            .all(|item| item.href.is_some() && item.source_kind == AttentionSourceKind::RunFailure),
        "an owner keeps the run links"
    );
    let ops_items: Vec<_> = listed
        .items
        .iter()
        .filter(|item| item.target == Some(crate::entities::address::AddressTarget::Desk(ops_desk)))
        .collect();
    assert_eq!(ops_items.len(), 2);
    assert_eq!(ops_items[0].title, ops_items[1].title);
    assert_ne!(
        ops_items[0].source_id, ops_items[1].source_id,
        "identical titles are still two items"
    );
    // Past the working set the list says it is truncated; the count is still exact.
    let inspection = attention.inspection(&owner, org.company).await.unwrap();
    let desks = crate::application::attention::managed_desks(&inspection, None).unwrap();
    let query = crate::application::attention::managed_query(&inspection, &desks, None, 100);
    let truncated = p.attention_page(query, 1).await.unwrap();
    assert!(truncated.truncated && truncated.items.len() < 3);
    assert_eq!(
        p.attention_desk_counts(query)
            .await
            .unwrap()
            .iter()
            .map(|(_, items)| items)
            .sum::<u64>(),
        3,
        "the count is not bounded by the working set"
    );

    let lead = viewer(p, org.support_lead).await;
    let counts = attention
        .managed_team_work_counts(&lead, org.company)
        .await
        .unwrap();
    assert_eq!(
        counts,
        [(support_desk, 1)],
        "only the desks the lead inspects"
    );
    let page = attention
        .managed_team_work(&lead, org.company, Some(org.support.id), None, 100)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(
        page.items.iter().all(|item| item.href.is_none()),
        "a non-administrator manager's team items carry no link"
    );
    assert!(
        matches!(
            attention
                .managed_team_work(&lead, org.company, Some(org.ops.id), None, 100)
                .await,
            Err(AppError::NotFound(_))
        ),
        "a department the lead does not manage is not found"
    );
    let summary = listing(&org, &org.scope(org.owner, CompletionWindow::Today).await).await;
    assert_eq!(summary.total.unwrap().attention, 3);
    assert_eq!(
        card(&summary, &org.ops).unwrap().metrics.unwrap().attention,
        2
    );

    let member = viewer(p, org.member).await;
    assert!(matches!(
        attention
            .managed_team_work_counts(&member, org.company)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        attention
            .managed_team_work(&member, org.company, None, None, 10)
            .await,
        Err(AppError::NotFound(_))
    ));
}

/// Previews are bounded, totals are not; member and desk pages continue by cursor without
/// duplicates or gaps; a cursor from another list is refused; desks the reader cannot read are
/// listed without an open link.
#[tokio::test]
async fn department_workspace_paging_previews_cursors_and_desk_readability() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let departments = department_use_cases(p);
    let mut added = Vec::new();
    for _ in 0..7 {
        let (_, principal) = person(p, org.company, CompanyAccessRole::Member).await;
        departments
            .add_member(org.owner, org.company, org.support.id, principal)
            .await
            .unwrap();
        added.push(principal);
    }
    let ops = org.binding_on(desk(org.desk(&org.support))).await;
    for index in 0..5 {
        org.run(
            ops,
            desk(org.desk(&org.support)),
            &format!("open-{index}"),
            RunStateName::Running,
        )
        .await;
    }
    let service = workspace(p);
    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    let snapshot = service.snapshot(&scope, org.support.id).await.unwrap();
    assert_eq!(snapshot.members.items.len(), MEMBER_PREVIEW);
    assert!(snapshot.members.next_cursor.is_some());
    assert_eq!(
        snapshot.card.summary.people, 7,
        "the total is not the preview's length"
    );
    assert_eq!(snapshot.work.as_ref().unwrap().len(), WORK_PREVIEW);
    assert_eq!(snapshot.card.metrics.unwrap().running, 5);
    assert_eq!(
        snapshot.card.lead.as_ref().map(|lead| lead.kind),
        Some(crate::entities::participant::PrincipalKind::Person),
        "the lead need not be a member"
    );

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = service
            .members(
                &scope,
                org.support.id,
                &PageInput::new(cursor.as_deref(), 3).unwrap(),
            )
            .await
            .unwrap();
        seen.extend(
            page.items
                .iter()
                .map(|(principal, _)| principal.principal_id),
        );
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let mut expected = added.clone();
    expected.sort();
    let mut got = seen.clone();
    got.sort();
    assert_eq!(got, expected, "every member once");
    let first = service
        .members(&scope, org.support.id, &PageInput::new(None, 3).unwrap())
        .await
        .unwrap();
    assert!(
        service
            .desks(
                &scope,
                org.support.id,
                &PageInput::new(first.next_cursor.as_deref(), 3).unwrap()
            )
            .await
            .is_err(),
        "a members cursor does not continue the desks list"
    );
    assert!(PageInput::new(None, 101).is_err() && PageInput::new(None, 0).is_err());

    let scope = org.scope(org.ops_lead, CompletionWindow::Today).await;
    let desks = service
        .desks(&scope, org.tier2.id, &PageInput::new(None, 50).unwrap())
        .await
        .unwrap();
    assert_eq!(desks.items.len(), 1, "every owned desk is listed");
    assert!(desks.items[0].desk.own);
    assert!(
        !desks.items[0].readable,
        "but the Ops lead cannot open Tier 2's desk"
    );

    // Desk pages continue by cursor from the own desk through the others, by slug.
    for moved in [org.desk(&org.ops), org.desk(&org.tier2)] {
        sqlx::query("UPDATE channels SET department_id=$3 WHERE company_id=$1 AND id=$2")
            .bind(org.company)
            .bind(moved)
            .bind(org.support.id.as_uuid())
            .execute(p.pool())
            .await
            .unwrap();
    }
    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    let mut walked = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = service
            .desks(
                &scope,
                org.support.id,
                &PageInput::new(cursor.as_deref(), 1).unwrap(),
            )
            .await
            .unwrap();
        walked.extend(
            page.items
                .iter()
                .map(|row| (!row.desk.own, row.desk.slug.clone(), row.desk.id)),
        );
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let mut expected = walked.clone();
    expected.sort();
    assert_eq!(walked, expected, "own desk first, then by slug");
    let mut ids: Vec<Uuid> = walked.iter().map(|(_, _, id)| *id).collect();
    ids.sort();
    let mut owned = vec![
        org.desk(&org.support),
        org.desk(&org.ops),
        org.desk(&org.tier2),
    ];
    owned.sort();
    assert_eq!(ids, owned, "every desk once");
    assert!(!walked[0].0, "the own desk leads");
}

/// The work preview is the newest open work even when one state holds more runs than a board
/// column reads.
#[tokio::test]
async fn department_workspace_paging_work_preview_is_newest_above_the_board_column_cap() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let support_desk = org.desk(&org.support);
    let binding = org.binding_on(desk(support_desk)).await;
    for index in 0..52 {
        org.run(
            binding,
            desk(support_desk),
            &format!("queued-{index}"),
            RunStateName::Queued,
        )
        .await;
    }
    let newest: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM workflow_runs WHERE company_id=$1 AND channel_id=$2 \
         AND state IN ('queued','running','waiting') AND parent_run_id IS NULL \
         ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(org.company)
    .bind(support_desk)
    .bind(WORK_PREVIEW as i64)
    .fetch_all(p.pool())
    .await
    .unwrap();
    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    let snapshot = workspace(p).snapshot(&scope, org.support.id).await.unwrap();
    let previewed: Vec<Uuid> = snapshot
        .work
        .unwrap()
        .iter()
        .map(|row| row.summary.run.as_uuid())
        .collect();
    assert_eq!(previewed, newest);
    assert_eq!(snapshot.card.metrics.unwrap().queued, 52);
}

/// Plan 04 scale: a tree at the deepest nesting the schema allows lists in tree order, each card
/// at its depth, and a lead in the middle of it sees their own branch down to the bottom.
#[tokio::test]
async fn department_workspace_paging_deepest_tree_lists_in_order_with_depths() {
    use crate::entities::department::MAX_DEPARTMENT_DEPTH;
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let departments = department_use_cases(p);
    let mut chain = vec![org.root.id, org.ops.id, org.support.id, org.tier2.id];
    while chain.len() < MAX_DEPARTMENT_DEPTH {
        let level = chain.len();
        let created = departments
            .create_department(
                org.owner,
                org.company,
                DepartmentWrite {
                    name: format!("Level {level}"),
                    slug: format!("level-{level}"),
                    parent_id: chain.last().copied(),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        chain.push(created.id);
    }
    let too_deep = departments
        .create_department(
            org.owner,
            org.company,
            DepartmentWrite {
                name: "Too deep".into(),
                slug: "too-deep".into(),
                parent_id: chain.last().copied(),
                ..Default::default()
            },
            None,
        )
        .await;
    assert!(too_deep.is_err(), "the schema's depth bound holds");
    let service = workspace(p);
    let listed = service
        .listing(
            &org.scope(org.owner, CompletionWindow::Today).await,
            &WorkspaceRequest::default(),
        )
        .await
        .unwrap();
    let order: Vec<_> = listed
        .cards
        .items
        .iter()
        .map(|card| (card.department.id, card.depth))
        .collect();
    let expected: Vec<_> = chain.iter().copied().zip(0..).collect();
    assert_eq!(order, expected, "tree order, each at its depth");
    let branch = service
        .listing(
            &org.scope(org.support_lead, CompletionWindow::Today).await,
            &WorkspaceRequest::default(),
        )
        .await
        .unwrap();
    let ids: Vec<_> = branch
        .cards
        .items
        .iter()
        .map(|card| card.department.id)
        .collect();
    assert!(
        chain[2..].iter().all(|id| ids.contains(id)),
        "Support's lead sees their branch to the bottom"
    );
}

/// More departments than one listing returns continue by cursor, the company summary still
/// covers all of them, and an over-long search is refused.
#[tokio::test]
async fn department_workspace_paging_listing_over_the_node_limit() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let departments = department_use_cases(p);
    for index in 0..MAP_NODE_LIMIT {
        departments
            .create_department(
                org.owner,
                org.company,
                DepartmentWrite {
                    name: format!("Unit {index:03}"),
                    slug: format!("unit-{index:03}"),
                    parent_id: Some(org.root.id),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
    }
    let service = workspace(p);
    let scope = org.scope(org.owner, CompletionWindow::Today).await;
    let total = scope.visible().len();
    assert_eq!(total, MAP_NODE_LIMIT + 4);
    let mut seen = std::collections::BTreeSet::new();
    let mut request = WorkspaceRequest {
        page: PageInput::new(None, 100).unwrap(),
        ..Default::default()
    };
    loop {
        let listed = service.listing(&scope, &request).await.unwrap();
        assert!(listed.cards.items.len() <= MAP_NODE_LIMIT);
        assert_eq!(listed.matched, total);
        for card in &listed.cards.items {
            assert!(seen.insert(card.department.id.as_uuid()), "no duplicates");
        }
        match listed.cards.next_cursor {
            Some(next) => request.page = PageInput::new(Some(&next), 100).unwrap(),
            None => break,
        }
    }
    assert_eq!(seen.len(), total);
    let long = WorkspaceRequest {
        q: "x".repeat(MAX_SEARCH_CHARS + 1),
        ..Default::default()
    };
    assert!(service.listing(&scope, &long).await.is_err());
    let searched = service
        .listing(
            &scope,
            &WorkspaceRequest {
                q: "TIER".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        searched.matched, 1,
        "search is case-insensitive over name and slug"
    );
}

/// Every icon round-trips; an edit of another field keeps it; the root is created with the
/// building; the schema refuses an unknown stored value.
#[tokio::test]
async fn department_workspace_icon_round_trips_and_the_schema_refuses_unknown_values() {
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let departments = department_use_cases(p);
    assert_eq!(org.root.icon, DepartmentIcon::Building);
    assert_eq!(
        org.ops.icon,
        DepartmentIcon::Team,
        "the default for a new department"
    );
    for icon in DepartmentIcon::ALL {
        let created = departments
            .create_department(
                org.owner,
                org.company,
                DepartmentWrite {
                    name: format!("Icon {}", icon.as_str()),
                    slug: format!("icon-{}", icon.as_str()),
                    icon: Some(icon),
                    ..Default::default()
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(created.icon, icon);
        let renamed = departments
            .update_department(
                org.owner,
                org.company,
                created.id,
                crate::application::ports::department::DepartmentEdit {
                    name: Some(format!("Renamed {}", icon.as_str())),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        assert_eq!(renamed.icon, icon, "a name edit keeps the icon");
    }
    let edited = departments
        .update_department(
            org.owner,
            org.company,
            org.root.id,
            crate::application::ports::department::DepartmentEdit {
                icon: Some(DepartmentIcon::Gear),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(
        edited.icon,
        DepartmentIcon::Gear,
        "the root's icon is editable too"
    );
    let refused = sqlx::query("UPDATE departments SET icon='svg' WHERE company_id=$1 AND id=$2")
        .bind(org.company)
        .bind(org.ops.id.as_uuid())
        .execute(p.pool())
        .await
        .unwrap_err();
    assert_eq!(
        refused
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("departments_icon_known")
    );
}

/// Query-plan evidence for the grouped attention count (D1 F5): the production statement and
/// binding over 120 eligible failures on two desks, printed for the phase record. The count stays
/// exact; the plan is recorded, not asserted, since its shape depends on table statistics.
#[tokio::test]
async fn department_workspace_attention_count_query_plan() {
    use crate::entities::attention::{AttentionQuery, AttentionView};
    let org = Box::pin(Org::new()).await;
    let p = org.p();
    let ops_desk = org.desk(&org.ops);
    let support_desk = org.desk(&org.support);
    let ops = org.binding_on(desk(ops_desk)).await;
    let support = org.binding_on(desk(support_desk)).await;
    for index in 0..60 {
        org.run(
            ops,
            desk(ops_desk),
            &format!("plan-ops-{index}"),
            RunStateName::Failed,
        )
        .await;
        org.run(
            support,
            desk(support_desk),
            &format!("plan-support-{index}"),
            RunStateName::Failed,
        )
        .await;
    }
    sqlx::query("ANALYZE workflow_runs, channels")
        .execute(p.pool())
        .await
        .unwrap();
    let owner = PrincipalId::new(
        sqlx::query_scalar("SELECT id FROM principals WHERE company_id=$1 AND user_id=$2")
            .bind(org.company)
            .bind(org.owner)
            .fetch_one(p.pool())
            .await
            .unwrap(),
    );
    let desks = [ops_desk, support_desk];
    let query = AttentionQuery {
        company_id: org.company,
        principal_id: owner,
        visible_channel_ids: &desks,
        manager: true,
        company_items: false,
        direct_items: false,
        view: AttentionView::TeamWork,
        cursor: None,
        limit: 1,
    };
    let plan = p.explain_attention_desk_counts(query).await;
    println!("ATTENTION DESK COUNTS PLAN\n{}", plan.join("\n"));
    let counts = attention_cases(p)
        .managed_team_work_counts(&viewer(p, org.owner).await, org.company)
        .await
        .unwrap();
    assert_eq!(counts.iter().map(|(_, items)| items).sum::<u64>(), 120);
}

#[path = "department_workspace_live_tests.rs"]
mod live;
