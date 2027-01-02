use super::*;
use crate::{
    application::{
        agent::{
            AgentAuthoringReads, AgentPublicationKey, AgentPublicationScope, AgentPublications,
            PublishAgent,
        },
        use_cases::company::CompanyPersistence,
    },
    entities::{
        agent_capability::AgentId,
        skill::Skill,
        skill_bundle::{MAX_SKILL_FILE_BYTES, SkillFile},
    },
    use_cases::skill::{SkillManagementPersistence, SkillWrite},
};
use sqlx::types::Json;

pub(super) fn write(instructions: &str, files: Option<Vec<SkillFile>>) -> SkillWrite {
    SkillWrite {
        slug: "call-playbook".to_owned(),
        name: "Call playbook".to_owned(),
        description: "Use the assigned call guidance.".to_owned(),
        instructions: instructions.to_owned(),
        access_level: Some(AccessLevel::PUBLIC),
        files,
        required_tools: None,
        created_by: None,
    }
}

pub(super) async fn source_v1(p: &PostgresPersistence, source: &Source) -> Skill {
    let file = SkillFile::from_bytes(
        "references/v1.txt".into(),
        b"original pinned guidance",
        false,
    )
    .unwrap();
    p.create_company(
        source.actor.user_id(),
        source.company.as_uuid(),
        source.root.as_uuid(),
        write("Original pinned instructions.", Some(vec![file])),
    )
    .await
    .unwrap()
}

async fn publish_current(
    p: &PostgresPersistence,
    source: &Source,
    slug: &str,
    key: &str,
) -> crate::application::agent::PublishedAgentRevision {
    let agent: Uuid = sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND slug=$2")
        .bind(source.company.as_uuid())
        .bind(slug)
        .fetch_one(p.pool())
        .await
        .unwrap();
    let scope = AgentPublicationScope {
        actor: source.actor,
        company: source.company,
        agent: AgentId::new(agent),
    };
    let state = p.authoring_state(scope).await.unwrap();
    p.publish_agent(PublishAgent {
        scope,
        key: AgentPublicationKey::parse(key).unwrap(),
        expected_draft_revision: state.agent.draft_revision,
        expected_active_revision: state.active.map(|active| active.id),
    })
    .await
    .unwrap()
}

pub(super) async fn advance_source(
    p: &PostgresPersistence,
    source: &Source,
    first: &Skill,
) -> Skill {
    let edit = |previous, change| {
        p.update_company(
            source.actor.user_id(),
            source.company.as_uuid(),
            first.id,
            previous,
            change,
        )
    };
    // Two historical rows share bytes but are used by different current immutable publications.
    let second = edit(first.current_revision_id, write(&first.instructions, None))
        .await
        .unwrap();
    let selected = publish_current(p, source, "second-caller", "setup-second-skill-pin").await;
    assert_eq!(
        selected.definition.skills[0].skill.revision_id,
        second.current_revision_id
    );
    let unselected = edit(
        second.current_revision_id,
        write("Unselected history.", None),
    )
    .await
    .unwrap();
    let current = edit(
        unselected.current_revision_id,
        write("Editable later head.", Some(Vec::new())),
    )
    .await
    .unwrap();
    assert_eq!(current.revision_number, 4);
    assert_eq!(
        pinned(p.pool(), source.company, "attempt-caller")
            .await
            .revision_id,
        first.current_revision_id
    );
    current
}

#[derive(Debug, PartialEq, sqlx::FromRow)]
pub(super) struct SkillProjection {
    pub skill_id: Uuid,
    pub revision_id: Uuid,
    number: i32,
    instructions: String,
    files: Json<Vec<SkillFile>>,
    grant_live: bool,
}

pub(super) async fn pinned(pool: &PgPool, company: CompanyId, slug: &str) -> SkillProjection {
    sqlx::query_as(
        "SELECT member.skill_id,skill.id AS revision_id,skill.number,skill.instructions,skill.files,
                grant_row.revoked_at IS NULL AND assignment.live_skill_id=member.skill_id AS grant_live
           FROM agents AS agent
           JOIN agent_active_revisions AS active ON (active.company_id,active.agent_id)=(agent.company_id,agent.id)
           JOIN agent_revision_skills AS member ON (member.company_id,member.agent_id,member.revision_id)=
               (active.company_id,active.agent_id,active.revision_id)
           JOIN skill_revisions AS skill ON (skill.company_id,skill.skill_id,skill.id)=
               (member.company_id,member.skill_id,member.skill_revision_id)
           JOIN agent_skill_assignments AS assignment ON (assignment.company_id,assignment.agent_id,assignment.id)=
               (member.company_id,member.agent_id,member.assignment_id)
           JOIN agent_skill_grants AS grant_row ON
               (grant_row.company_id,grant_row.agent_id,grant_row.assignment_id)=
               (member.company_id,member.agent_id,member.assignment_id)
          WHERE agent.company_id=$1 AND agent.slug=$2 AND member.position=0",
    )
    .bind(company.as_uuid())
    .bind(slug)
    .fetch_one(pool)
    .await
    .unwrap()
}

pub(super) async fn verify_install(
    pool: &PgPool,
    company: CompanyId,
    original: &Skill,
) -> SkillProjection {
    let first = pinned(pool, company, "attempt-caller").await;
    let second = pinned(pool, company, "second-caller").await;
    assert_ne!(first.skill_id, original.id);
    assert_ne!(first.revision_id, original.current_revision_id);
    assert_eq!(
        first.skill_id, second.skill_id,
        "both assigned the same local owning skill"
    );
    assert_ne!(
        first.revision_id, second.revision_id,
        "identical selected content retains distinct local pins"
    );
    assert_eq!((first.number, second.number), (1, 2));
    assert_eq!(
        (&first.instructions, &first.files.0),
        (&original.instructions, &original.files)
    );
    assert_eq!(
        (&first.instructions, &first.files.0),
        (&second.instructions, &second.files.0)
    );
    assert!(first.grant_live && second.grant_live);
    let history: Vec<(i32, String)> = sqlx::query_as(
        "SELECT number,instructions FROM skill_revisions WHERE company_id=$1 AND skill_id=$2 ORDER BY number",
    ).bind(company.as_uuid()).bind(first.skill_id).fetch_all(pool).await.unwrap();
    assert_eq!(
        history,
        [
            (1, original.instructions.clone()),
            (2, original.instructions.clone()),
            (3, "Editable later head.".to_owned()),
        ]
    );
    first
}

fn assert_scope_guard(error: sqlx::Error) {
    assert_eq!(
        error
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("sandbox_clone_only_setup"),
    );
}

pub(super) async fn verify_ready_head(
    p: &PostgresPersistence,
    source: &Source,
    clone: CompanyId,
    expected: &SkillProjection,
) {
    let owner = source.actor.user_id();
    let load = || p.get_company(owner, clone.as_uuid(), expected.skill_id);
    let current = load().await.unwrap().unwrap();
    assert!(current.files.is_empty());
    assert_eq!(current.revision_number, 3);

    let select = |revision| {
        sqlx::query("UPDATE skills SET current_revision_id=$3 WHERE company_id=$1 AND id=$2")
            .bind(clone.as_uuid())
            .bind(current.id)
            .bind(revision)
            .execute(p.pool())
    };
    assert_scope_guard(select(expected.revision_id).await.unwrap_err());
    let immutable = sqlx::query(
        "UPDATE skill_revisions SET files='[]' WHERE company_id=$1 AND skill_id=$2 AND id=$3",
    )
    .bind(clone.as_uuid())
    .bind(current.id)
    .bind(expected.revision_id)
    .execute(p.pool())
    .await
    .unwrap_err();
    assert!(
        immutable
            .to_string()
            .contains("skill revisions are immutable")
    );
    let delete = sqlx::query("DELETE FROM skill_revisions WHERE company_id=$1 AND id=$2")
        .bind(clone.as_uuid())
        .bind(expected.revision_id)
        .execute(p.pool())
        .await
        .unwrap_err();
    assert!(delete.to_string().contains("skill revisions are immutable"));
    let wrong_company = sqlx::query(
        "INSERT INTO skill_revisions
             (id,company_id,skill_id,number,slug,name,description,instructions,files,required_tools,created_by,access_level)
         SELECT $4,$5,skill_id,number+1,slug,name,description,instructions,files,required_tools,created_by,access_level
         FROM skill_revisions WHERE company_id=$1 AND skill_id=$2 AND id=$3",
    )
    .bind(clone.as_uuid())
    .bind(current.id)
    .bind(current.current_revision_id)
    .bind(Uuid::new_v4())
    .bind(source.company.as_uuid())
    .execute(p.pool())
    .await
    .unwrap_err();
    assert!(
        wrong_company
            .to_string()
            .contains("skill revision company must match owning skill")
    );

    let mut detached = p.pool().begin().await.unwrap();
    sqlx::query(
        "INSERT INTO skill_revisions (id,company_id,skill_id,number,slug,name,description,instructions,files,required_tools,created_by,access_level)
         SELECT $4,company_id,skill_id,number+1,slug,name,description,instructions,files,required_tools,created_by,access_level
         FROM skill_revisions WHERE company_id=$1 AND skill_id=$2 AND id=$3",
    ).bind(clone.as_uuid()).bind(current.id).bind(current.current_revision_id).bind(Uuid::new_v4())
        .execute(&mut *detached).await.unwrap();
    assert_scope_guard(detached.commit().await.unwrap_err());
    assert_eq!(
        load().await.unwrap().unwrap().current_revision_id,
        current.current_revision_id
    );
    assert_eq!(pinned(p.pool(), clone, "attempt-caller").await, *expected);

    let edit = |text| {
        p.update_company(
            owner,
            clone.as_uuid(),
            current.id,
            current.current_revision_id,
            write(text, None),
        )
    };
    let (a, b) = tokio::join!(edit("Ordinary text edit A."), edit("Ordinary text edit B."));
    let updated = match (a, b) {
        (Ok(next), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(next)) => next,
        _ => panic!("competing owner calls must commit only one ready revision"),
    };
    assert_eq!(updated.revision_number, 4);
    assert!(updated.files.is_empty());
    assert_scope_guard(select(current.current_revision_id).await.unwrap_err());
    assert_eq!(pinned(p.pool(), clone, "attempt-caller").await, *expected);

    let stale_files = p
        .update_company(
            owner,
            clone.as_uuid(),
            current.id,
            updated.current_revision_id,
            write("Refused file change.", Some(expected.files.0.clone())),
        )
        .await;
    assert!(matches!(stale_files, Err(AppError::CloneOnlySetup)));
    let restore = p
        .restore_company(
            owner,
            clone.as_uuid(),
            current.id,
            updated.current_revision_id,
            expected.revision_id,
        )
        .await;
    assert!(matches!(restore, Err(AppError::CloneOnlySetup)));
    let same_files = p
        .restore_company(
            owner,
            clone.as_uuid(),
            current.id,
            updated.current_revision_id,
            current.current_revision_id,
        )
        .await
        .unwrap();
    assert_eq!(same_files.revision_number, 5);
    assert!(same_files.files.is_empty());
    let child: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND slug='skill-child'")
            .bind(clone.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    assert!(matches!(
        p.move_company(owner, clone.as_uuid(), current.id, child)
            .await,
        Err(AppError::CloneOnlySetup)
    ));
    assert!(matches!(
        p.delete_company(clone.as_uuid(), current.unit_id.unwrap(), current.id)
            .await,
        Err(AppError::CloneOnlySetup)
    ));
}

pub(super) async fn verify_production_and_delete(
    p: &PostgresPersistence,
    source: &Source,
    original: &Skill,
    current: &Skill,
    clone: CompanyId,
    attempt: CompanyId,
) {
    let selected = publish_current(p, source, "attempt-caller", "setup-ordinary-skill-pin").await;
    assert_eq!(
        selected.definition.skills[0].skill.revision_id,
        current.current_revision_id
    );
    let latest = verify_source_pin_refusals(p, source, current).await;
    let restored = p
        .restore_company(
            source.actor.user_id(),
            source.company.as_uuid(),
            current.id,
            latest.current_revision_id,
            original.current_revision_id,
        )
        .await
        .unwrap();
    assert_eq!(restored.files, original.files);
    let owning_constraints: bool = sqlx::query_scalar(
        "SELECT count(*) FILTER(WHERE confrelid='public.skills'::regclass AND confdeltype='c')=2
            AND count(*) FILTER(WHERE confrelid='public.companies'::regclass)=0
         FROM pg_constraint WHERE conrelid='public.skill_revisions'::regclass AND contype='f'",
    )
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert!(owning_constraints);
    for installed in [attempt, clone] {
        CompanyPersistence::delete(p, installed.as_uuid())
            .await
            .unwrap();
        let absent: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS(SELECT 1 FROM companies WHERE id=$1)
               AND NOT EXISTS(SELECT 1 FROM skills WHERE company_id=$1)
               AND NOT EXISTS(SELECT 1 FROM skill_revisions WHERE company_id=$1)
               AND NOT EXISTS(SELECT 1 FROM sandbox_setup_installs WHERE company_id=$1)
               AND NOT EXISTS(SELECT 1 FROM sandbox_setup_protections WHERE company_id=$1)",
        )
        .bind(installed.as_uuid())
        .fetch_one(p.pool())
        .await
        .unwrap();
        assert!(absent);
    }
    let retained = p
        .get_company(source.actor.user_id(), source.company.as_uuid(), current.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retained.current_revision_id, restored.current_revision_id);
    assert_eq!(retained.files, original.files);
}

#[test]
fn sandbox_clone_bounds_counts_every_distinct_selected_skill_bundle() {
    use crate::adapters::persistence::skill::SetupSkillRevision;
    use crate::domain::workflow::TypeName;
    let file =
        |path| SkillFile::from_bytes(path, &vec![0x71; MAX_SKILL_FILE_BYTES], false).unwrap();
    let files = vec![
        file("references/a.bin".into()),
        file("references/b.bin".into()),
    ];
    let historical = SetupSkillRevision {
        slug: TypeName::parse("call-playbook").unwrap(),
        name: "Bounded guide".into(),
        description: "Selected history".into(),
        instructions: "Read this.".into(),
        files: files.clone(),
        required_tools: Vec::new(),
    };
    let mut assets = vec![super::super::assets::SetupAttachments {
        skill: "call-playbook".into(),
        files,
        historical: vec![historical.clone(); 63],
    }];
    super::super::assets::validate_attachments(&assets).unwrap();
    assets[0].historical.push(historical);
    let refused = super::super::assets::validate_attachments(&assets).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("decoded skill attachment bytes")
    );
}

#[tokio::test]
async fn sandbox_instantiate_refuses_malformed_checksummed_skill_assets() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let persistence = PostgresPersistence::new(pool.clone());
    source_v1(&persistence, &source).await;
    let clone = source
        .service
        .clone_setup(source.command("malformed-asset-source"))
        .await
        .unwrap();
    let digest = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox: clone.company,
            actor: source.actor,
        })
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    let mut snapshot = read_snapshot(&mut tx, source.company, &digest, AccessLevel::MAX)
        .await
        .unwrap();
    // Insert a distinct test-only asset shape with valid outer checksums. The normal
    // freeze endpoint never generates it and the original snapshot remains immutable.
    let malformed = b"{}".to_vec();
    snapshot
        .document
        .assets
        .insert("skills".into(), document::asset_digest(&malformed));
    assert!(snapshot.assets.insert("skills".into(), malformed).is_some());
    let wrong = write_snapshot(&mut tx, snapshot).await.unwrap();
    assert_ne!(wrong, digest);
    tx.commit().await.unwrap();

    let run = Uuid::new_v4();
    let result = source
        .service
        .instantiate(simple_attempt(&source, &wrong, run))
        .await;
    assert!(matches!(
        result, Err(AppError::BadRequest(reason)) if reason.contains("invalid setup asset")
    ));
    let absent: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM sandbox_companies WHERE locked_by_eval_run_id=$1)
           AND NOT EXISTS(SELECT 1 FROM sandbox_setup_installs WHERE eval_run_id=$1)",
    )
    .bind(run)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(absent);
    let valid = source
        .service
        .instantiate(simple_attempt(&source, &digest, run))
        .await
        .unwrap();
    assert!(!valid.replayed);
}

#[tokio::test]
async fn sandbox_clone_readonly_skill_pin_stays_in_its_exact_creating_scope() {
    Box::pin(verify_skill_pin_scope()).await;
}

async fn verify_skill_pin_scope() {
    use crate::adapters::persistence::{
        company::SandboxBindingSetup,
        skill::{SetupSkillRevision, create_setup_skill_on},
    };
    use crate::domain::workflow::TypeName;

    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let mut tx = pool.begin().await.unwrap();
    let mut setup = SandboxBindingSetup::create(
        &mut tx,
        &CreateSandbox {
            source: source.company,
            creator: source.actor.user_id(),
            kind: SandboxKind::Interactive,
            label: "Private skill witness".into(),
            ttl: chrono::Duration::minutes(5),
            ceiling: AccessLevel::PUBLIC,
        },
    )
    .await
    .unwrap();
    let company = setup.company();
    let root = company::root_on(setup.transaction(), company)
        .await
        .unwrap();
    let (writer, proof) = setup.parts();
    let (skill, pins) = create_setup_skill_on(
        writer,
        proof,
        source.actor,
        company,
        root,
        &write("Current projection.", None),
        &[SetupSkillRevision {
            slug: TypeName::parse("call-playbook").unwrap(),
            name: "Old guide".into(),
            description: "Exact selection.".into(),
            instructions: "Earlier projection.".into(),
            files: Vec::new(),
            required_tools: Vec::new(),
        }],
    )
    .await
    .unwrap();
    let different = SkillWrite {
        slug: "unrelated-skill".into(),
        ..write("Unrelated.", None)
    };
    let (other, _) =
        create_setup_skill_on(writer, proof, source.actor, company, root, &different, &[])
            .await
            .unwrap();
    let pin = &pins[0];
    assert!(pin.load_on(writer, company, &skill).await.is_ok());
    assert!(pin.load_on(writer, company, &other).await.is_err());
    assert!(pin.load_on(writer, source.company, &skill).await.is_err());

    let scope = AgentPublicationScope {
        company,
        actor: source.actor,
        agent: AgentId::new(Uuid::new_v4()),
    };
    let history = super::super::super::SetupSkillSelections {
        scope,
        pins: vec![pin],
    };
    assert!(history.for_agent(scope).is_ok());
    assert!(
        history
            .for_agent(AgentPublicationScope {
                agent: AgentId::new(Uuid::new_v4()),
                ..scope
            })
            .is_err()
    );

    let mut concurrent = pool.begin().await.unwrap();
    assert!(pin.load_on(&mut concurrent, company, &skill).await.is_err());
    concurrent.rollback().await.unwrap();
    setup.publish().await.unwrap();
    assert!(pin.load_on(&mut tx, company, &skill).await.is_err());
    tx.commit().await.unwrap();
    let mut late = pool.begin().await.unwrap();
    assert!(pin.load_on(&mut late, company, &skill).await.is_err());
    late.rollback().await.unwrap();
}

pub(super) async fn verify_source_pin_refusals(
    p: &PostgresPersistence,
    source: &Source,
    current: &Skill,
) -> Skill {
    use crate::application::agent::AgentGrantIdentity;

    let owner = source.actor.user_id();
    let edit = |expected, proposed| {
        p.update_company(
            owner,
            source.company.as_uuid(),
            current.id,
            expected,
            proposed,
        )
    };
    let mut restricted = write("Restricted historical text.", None);
    restricted.access_level = Some(AccessLevel::MAX);
    let private = edit(current.current_revision_id, restricted).await.unwrap();
    let pinned = publish_current(p, source, "attempt-caller", "setup-private-skill-pin").await;
    assert_eq!(
        pinned.definition.skills[0].skill.revision_id,
        private.current_revision_id
    );
    let later = edit(
        private.current_revision_id,
        write("A public replacement.", None),
    )
    .await
    .unwrap();
    let refused = source
        .service
        .clone_setup(source.command("refuse-private-skill-pin"))
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::BadRequest(ref message)
        if message.contains("published skill revision is unavailable")));
    assert_eq!(
        pinned.definition.skills[0].skill.access_level,
        AccessLevel::MAX
    );
    let republished = publish_current(p, source, "attempt-caller", "setup-public-skill-pin").await;
    assert_eq!(
        republished.definition.skills[0].skill.revision_id,
        later.current_revision_id
    );

    let destination: Uuid =
        sqlx::query_scalar("SELECT id FROM departments WHERE company_id=$1 AND slug='skill-child'")
            .bind(source.company.as_uuid())
            .fetch_one(p.pool())
            .await
            .unwrap();
    p.move_company(owner, source.company.as_uuid(), current.id, destination)
        .await
        .unwrap();
    let outside = source
        .service
        .clone_setup(source.command("refuse-unreachable-skill-pin"))
        .await;
    assert!(matches!(
        outside,
        Err(AppError::ResourceOutsideUnit(problem)) if problem.resource == current.id
    ));
    p.move_company(
        owner,
        source.company.as_uuid(),
        current.id,
        source.root.as_uuid(),
    )
    .await
    .unwrap();

    let second = publish_current(p, source, "second-caller", "setup-current-second-pin").await;
    let second_scope = AgentPublicationScope {
        actor: source.actor,
        company: source.company,
        agent: second.definition.agent_id,
    };
    p.revoke_agent_grant(
        second_scope,
        AgentGrantIdentity::Skill(second.definition.skills[0].assignment_id),
    )
    .await
    .unwrap();
    let refused = source
        .service
        .clone_setup(source.command("refuse-revoked-skill-pin"))
        .await
        .unwrap_err();
    assert!(matches!(refused, AppError::BadRequest(ref message)
        if message.contains("published agent grant is no longer available")));
    let installs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_setup_installs WHERE source_company_id=$1",
    )
    .bind(source.company.as_uuid())
    .fetch_one(p.pool())
    .await
    .unwrap();
    assert_eq!(
        installs, 2,
        "private, unreachable and revoked exact pins must leave no install"
    );
    later
}
