//! Plan 11 p03 (gate 11A-P03-D1): `request_rule_`, the rule writer's bounds, limit and audit,
//! and `request_allowance_`, the SQL allowance over every arm, against PostgreSQL.
use super::*;
use crate::application::ports::department::{DepartmentRoleAssignment, MAX_REQUEST_RULES};
use crate::entities::access_level::AccessLevel;

async fn set(
    f: &Departments,
    actor: Uuid,
    asked: DepartmentId,
    asking: DepartmentId,
    level: AccessLevel,
) -> AppResult<()> {
    f.use_cases
        .set_request_rule(actor, f.company, asked, asking, level)
        .await
}

async fn rule(f: &Departments, asked: DepartmentId, asking: DepartmentId) -> Option<i16> {
    sqlx::query_scalar(
        "SELECT max_level::smallint FROM unit_request_rules WHERE company_id=$1 \
           AND asked_unit_id=$2 AND asking_unit_id=$3",
    )
    .bind(f.company)
    .bind(asked.as_uuid())
    .bind(asking.as_uuid())
    .fetch_optional(f.pool())
    .await
    .unwrap()
}

/// A unit created without provisioning, for bounds that need many units.
async fn raw_unit(f: &Departments, parent: DepartmentId, slug: &str) -> DepartmentId {
    DepartmentId::new(
        sqlx::query_scalar(
            "INSERT INTO departments (id, company_id, parent_id, name, slug, created_by) \
             VALUES (gen_random_uuid(), $1, $2, $3, $3, \
             '{\"actor_type\":\"system\",\"actor_id\":null,\"actor_name\":\"Fixture\"}') RETURNING id",
        )
        .bind(f.company)
        .bind(parent.as_uuid())
        .bind(slug)
        .fetch_one(f.pool())
        .await
        .unwrap(),
    )
}

async fn allowance(
    f: &Departments,
    sender: Option<PrincipalId>,
    asking: DepartmentId,
    asked: DepartmentId,
) -> Option<i16> {
    sqlx::query_scalar("SELECT request_allowance($1, $2, $3, $4)")
        .bind(f.company)
        .bind(sender.map(|sender| sender.as_uuid()))
        .bind(asking.as_uuid())
        .bind(asked.as_uuid())
        .fetch_one(f.pool())
        .await
        .unwrap()
}

/// D1.2: only the asked unit's manager writes; a rule names another active unit of the company;
/// the level is at most the writer's own (owner unbounded), lowering included; removal needs
/// management only; each write is audited with the asking unit, its label and the level.
#[tokio::test]
async fn request_rule_writer_bounds_and_audit() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let finance = f.create("Finance", Some(root)).await.id;
    let sales = f.create("Sales", Some(root)).await.id;
    // The owner sets any level.
    set(&f, f.owner, finance, sales, AccessLevel::L9)
        .await
        .unwrap();
    assert_eq!(rule(&f, finance, sales).await, Some(9));
    // Never the unit itself; never another company's unit; never an archived one.
    assert!(matches!(
        set(&f, f.owner, finance, finance, AccessLevel::L1).await,
        Err(AppError::BadRequest(_))
    ));
    let foreign: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND is_root")
            .bind(f.foreign_company)
            .fetch_one(f.pool())
            .await
            .unwrap();
    assert!(matches!(
        set(
            &f,
            f.owner,
            finance,
            DepartmentId::new(foreign),
            AccessLevel::L1
        )
        .await,
        Err(AppError::NotFound(_))
    ));
    let raw = sqlx::query(
        "INSERT INTO unit_request_rules (company_id, asked_unit_id, asking_unit_id, max_level, changed_by) \
         VALUES ($1, $2, $3, 1, $4)",
    )
    .bind(f.company)
    .bind(finance.as_uuid())
    .bind(foreign)
    .bind(f.owner)
    .execute(f.pool())
    .await;
    assert!(
        raw.is_err(),
        "the foreign key refuses another company's unit"
    );
    let shelved = f.create("Shelved", Some(root)).await.id;
    f.use_cases
        .archive_department(
            f.owner,
            f.company,
            shelved,
            crate::application::ports::department::OpenWork::Refuse,
        )
        .await
        .unwrap();
    assert!(matches!(
        set(&f, f.owner, finance, shelved, AccessLevel::L1).await,
        Err(AppError::BadRequest(message)) if message == "unit.archived"
    ));
    // A plain member manages nothing: not found.
    assert!(matches!(
        set(&f, f.member, finance, sales, AccessLevel::L0).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        f.use_cases
            .remove_request_rule(f.member, f.company, finance, sales)
            .await,
        Err(AppError::NotFound(_))
    ));
    // The member leads Finance at level 0: level 0 at most, lowering a level-9 rule included.
    f.use_cases
        .assign_role(
            f.owner,
            f.company,
            finance,
            DepartmentRoleAssignment {
                role: DepartmentRole::Lead,
                principal: f.member_principal,
                decider: false,
            },
        )
        .await
        .unwrap();
    assert!(matches!(
        set(&f, f.member, finance, sales, AccessLevel::L3).await,
        Err(AppError::BadRequest(_))
    ));
    assert_eq!(rule(&f, finance, sales).await, Some(9), "unchanged");
    set(&f, f.member, finance, sales, AccessLevel::L0)
        .await
        .unwrap();
    assert_eq!(rule(&f, finance, sales).await, Some(0));
    // The lead cannot write Sales' rules.
    assert!(matches!(
        set(&f, f.member, sales, finance, AccessLevel::L0).await,
        Err(AppError::NotFound(_))
    ));
    f.use_cases
        .remove_request_rule(f.member, f.company, finance, sales)
        .await
        .unwrap();
    assert_eq!(rule(&f, finance, sales).await, None);
    assert!(matches!(
        f.use_cases
            .remove_request_rule(f.member, f.company, finance, sales)
            .await,
        Err(AppError::NotFound(_))
    ));
    type AuditRow = (String, Option<Uuid>, Option<String>, Option<i16>);
    let audit: Vec<AuditRow> = sqlx::query_as(
        "SELECT transition_kind, request_unit_id, request_unit_label->>'prefix', request_level::smallint \
         FROM department_administration_events WHERE company_id=$1 AND department_id=$2 \
           AND transition_kind LIKE 'request\\_rule\\_%' ORDER BY created_at, id",
    )
    .bind(f.company)
    .bind(finance.as_uuid())
    .fetch_all(f.pool())
    .await
    .unwrap();
    let sales_id = Some(sales.as_uuid());
    let label = Some("Sales".to_owned());
    assert_eq!(
        audit,
        [
            ("request_rule_set".into(), sales_id, label.clone(), Some(9)),
            ("request_rule_set".into(), sales_id, label.clone(), Some(0)),
            ("request_rule_removed".into(), sales_id, label, None),
        ]
    );
}

/// 03A.1: at most 64 rules per asked unit; the writer refuses the 65th, and so does the database.
/// Changing an existing rule at the limit is still allowed.
#[tokio::test]
async fn request_rule_limit_is_sixty_four_per_asked_unit() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let asked = raw_unit(&f, root, "asked").await;
    let mut asking = Vec::new();
    for index in 0..=MAX_REQUEST_RULES {
        asking.push(raw_unit(&f, root, &format!("asking-{index}")).await);
    }
    for unit in &asking[..MAX_REQUEST_RULES] {
        sqlx::query(
            "INSERT INTO unit_request_rules (company_id, asked_unit_id, asking_unit_id, max_level, changed_by) \
             VALUES ($1, $2, $3, 1, $4)",
        )
        .bind(f.company)
        .bind(asked.as_uuid())
        .bind(unit.as_uuid())
        .bind(f.owner)
        .execute(f.pool())
        .await
        .unwrap();
    }
    let last = asking[MAX_REQUEST_RULES];
    assert!(matches!(
        set(&f, f.owner, asked, last, AccessLevel::L1).await,
        Err(AppError::BadRequest(message)) if message.starts_with("request_rule.limit")
    ));
    let raw = sqlx::query(
        "INSERT INTO unit_request_rules (company_id, asked_unit_id, asking_unit_id, max_level, changed_by) \
         VALUES ($1, $2, $3, 1, $4)",
    )
    .bind(f.company)
    .bind(asked.as_uuid())
    .bind(last.as_uuid())
    .bind(f.owner)
    .execute(f.pool())
    .await
    .unwrap_err();
    assert_eq!(
        raw.as_database_error().and_then(|error| error.constraint()),
        Some("unit_request_rules_limit")
    );
    set(&f, f.owner, asked, asking[0], AccessLevel::L4)
        .await
        .unwrap();
    assert_eq!(rule(&f, asked, asking[0]).await, Some(4));
}

/// D1.3: the allowance over every arm. Same unit, a member, a role holder who is not a head, the
/// head one step up and one step down: 9. Otherwise the highest rule naming the asking unit or
/// an ancestor; a sibling or cousin without one: none; an archived unit on either side: none. A
/// NULL sender skips the principal arms.
#[tokio::test]
async fn request_allowance_sql_matrix() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let root = f.root_id().await;
    let a = f.create("A", Some(root)).await.id;
    let a1 = f.create("A1", Some(a)).await.id;
    let b = f.create("B", Some(root)).await.id;
    let b1 = f.create("B1", Some(b)).await.id;
    let c = f.create("C", Some(root)).await.id;
    let (_, member) = teammate(f.pool(), f.company, "member").await;
    let (_, reviewer) = teammate(f.pool(), f.company, "member").await;
    let (_, up) = teammate(f.pool(), f.company, "member").await;
    let (_, down) = teammate(f.pool(), f.company, "member").await;
    let (_, nobody) = teammate(f.pool(), f.company, "member").await;
    f.use_cases
        .add_member(f.owner, f.company, a, member)
        .await
        .unwrap();
    let role = |unit, role, principal| {
        f.use_cases.assign_role(
            f.owner,
            f.company,
            unit,
            DepartmentRoleAssignment {
                role,
                principal,
                decider: false,
            },
        )
    };
    role(a, DepartmentRole::Reviewer, reviewer).await.unwrap();
    role(root, DepartmentRole::Lead, up).await.unwrap();
    role(a1, DepartmentRole::Lead, down).await.unwrap();
    // The principal arms, from an unrelated asking unit (C), with no rule anywhere.
    assert_eq!(allowance(&f, None, a, a).await, Some(9), "same unit");
    assert_eq!(allowance(&f, Some(member), c, a).await, Some(9), "member");
    assert_eq!(
        allowance(&f, Some(reviewer), c, a).await,
        Some(9),
        "role holder"
    );
    assert_eq!(
        allowance(&f, Some(up), c, a).await,
        Some(9),
        "heads the parent"
    );
    assert_eq!(
        allowance(&f, Some(down), c, a).await,
        Some(9),
        "heads a child"
    );
    assert_eq!(
        allowance(&f, Some(up), c, a1).await,
        None,
        "two steps down: no"
    );
    assert_eq!(allowance(&f, Some(nobody), c, a).await, None);
    assert_eq!(
        allowance(&f, None, c, a).await,
        None,
        "no sender, no principal arm"
    );
    // Rules: on the asking unit, on its ancestor, the highest of several.
    set(&f, f.owner, a, b, AccessLevel::L3).await.unwrap();
    assert_eq!(
        allowance(&f, None, b, a).await,
        Some(3),
        "rule on the asking unit"
    );
    assert_eq!(
        allowance(&f, None, b1, a).await,
        Some(3),
        "rule on its ancestor"
    );
    set(&f, f.owner, a, b1, AccessLevel::L5).await.unwrap();
    assert_eq!(
        allowance(&f, None, b1, a).await,
        Some(5),
        "highest of several"
    );
    assert_eq!(
        allowance(&f, None, b, a).await,
        Some(3),
        "a child's rule is not its parent's"
    );
    assert_eq!(
        allowance(&f, None, c, a).await,
        None,
        "a sibling without a rule"
    );
    assert_eq!(
        allowance(&f, None, b1, a1).await,
        None,
        "a cousin without a rule"
    );
    // A rule on the asked unit's parent does not reach the child.
    assert_eq!(allowance(&f, Some(nobody), b, a1).await, None);
    // An archived unit on either side allows nothing.
    for (archived, asking, asked) in [(b1, b1, a), (a1, b, a1)] {
        if archived == a1 {
            set(&f, f.owner, a1, b, AccessLevel::L2).await.unwrap();
            assert_eq!(allowance(&f, None, asking, asked).await, Some(2));
        }
        f.use_cases
            .archive_department(
                f.owner,
                f.company,
                archived,
                crate::application::ports::department::OpenWork::Refuse,
            )
            .await
            .unwrap();
        assert_eq!(allowance(&f, None, asking, asked).await, None);
    }
    // A missing or foreign unit is none.
    assert_eq!(
        allowance(&f, None, DepartmentId::new(Uuid::new_v4()), a).await,
        None
    );
}
