#[path = "responder_tests.rs"]
mod responder_tests;
#[path = "workflow_tool_tests.rs"]
mod workflow_tool_tests;

use super::*;
use crate::adapters::persistence::{
    PostgresPersistence,
    test_support::{insert_company_with_owner, provisioning_templates, test_pool},
};
use crate::application::workflow::IdempotencyKey;
use sqlx::PgPool;

struct Source {
    service: PostgresSandboxSetup,
    company: CompanyId,
    root: DepartmentId,
    actor: WorkflowActor,
}

impl Source {
    async fn create(pool: &PgPool) -> Self {
        let owner = Uuid::new_v4();
        let slug = format!("setup-{}", owner.simple());
        sqlx::query("INSERT INTO users (id,username,email) VALUES ($1,$2,$3)")
            .bind(owner)
            .bind(&slug)
            .bind(format!("{slug}@example.com"))
            .execute(pool)
            .await
            .unwrap();
        let company = CompanyId::new(Uuid::new_v4());
        insert_company_with_owner(pool, company.as_uuid(), "Source setup", &slug, owner).await;
        let root = company::root_on(&mut pool.acquire().await.unwrap(), company)
            .await
            .unwrap();
        let persistence = PostgresPersistence::new(pool.clone());
        let service = PostgresSandboxSetup::new(
            PostgresBlueprintApply::new(persistence, provisioning_templates()),
            SpamScanning::Available,
        );
        Self {
            service,
            company,
            root,
            actor: WorkflowActor::authenticated(owner).unwrap(),
        }
    }

    fn command(&self, key: &str) -> CloneCompanySetup {
        CloneCompanySetup {
            source: self.company,
            root: self.root,
            actor: self.actor,
            key: IdempotencyKey::parse(key.to_owned()).unwrap(),
            label: "Evaluation candidate".to_owned(),
            ttl: chrono::Duration::minutes(10),
            knowledge: Vec::new(),
        }
    }
}

#[tokio::test]
async fn sandbox_clone_blueprint_root_setup_replays_and_keeps_source_authority() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let stranger = Source::create(&pool).await;
    let clone = source
        .service
        .clone_setup(source.command("one-clone"))
        .await
        .unwrap();
    assert!(!clone.replayed);
    let result = source
        .service
        .clone_setup(source.command("one-clone"))
        .await
        .unwrap();
    assert_eq!(result.company, clone.company);
    assert_eq!(result.manifest, clone.manifest);
    assert!(result.replayed);
    let mut different = source.command("one-clone");
    different.label = "Another sandbox".to_owned();
    assert!(matches!(
        source.service.clone_setup(different).await,
        Err(AppError::Conflict(_))
    ));
    let row: (String, String, String, Uuid, i16) = sqlx::query_as(
        "SELECT lifecycle.status,root.slug::text,company.slug::text,company.user_id,lifecycle.access_level_ceiling::smallint
         FROM sandbox_companies AS lifecycle JOIN companies AS company ON company.id=lifecycle.company_id
         JOIN departments AS root ON root.company_id=company.id AND root.is_root WHERE company.id=$1",
    ).bind(clone.company.as_uuid()).fetch_one(&pool).await.unwrap();
    assert_eq!(row.0, "ready");
    assert_eq!(row.1, row.2);
    assert!(row.1.starts_with("sbx-"));
    assert_eq!(row.3, source.actor.user_id());
    assert_eq!(row.4, 0);
    assert!(
        source
            .service
            .manifest(source.company, clone.company, source.actor)
            .await
            .is_ok()
    );
    assert!(matches!(
        source
            .service
            .manifest(stranger.company, clone.company, stranger.actor)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        source
            .service
            .manifest(source.company, clone.company, stranger.actor)
            .await,
        Err(AppError::NotFound(_))
    ));
}

#[tokio::test]
async fn sandbox_snapshot_instantiate_source_owned_replay_has_distinct_physical_company() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let clone = source
        .service
        .clone_setup(source.command("candidate"))
        .await
        .unwrap();
    let freeze = || FreezeSandboxSetup {
        source: source.company,
        sandbox: clone.company,
        actor: source.actor,
    };
    let first = source.service.freeze(freeze()).await.unwrap();
    let second = source.service.freeze(freeze()).await.unwrap();
    assert_eq!(first, second);
    let run = Uuid::new_v4();
    let command = || InstantiateAttemptSetup {
        source: source.company,
        actor: source.actor,
        eval_run: run,
        snapshot_digest: first.clone(),
        label: "Attempt".to_owned(),
        ttl: chrono::Duration::minutes(5),
    };
    let attempt = source.service.instantiate(command()).await.unwrap();
    assert_ne!(attempt.company, clone.company);
    assert_eq!(attempt.base_blueprint_digest, clone.base_blueprint_digest);
    let replay = source.service.instantiate(command()).await.unwrap();
    assert_eq!(replay.company, attempt.company);
    assert!(replay.replayed);
    let row: (String, String, Uuid) = sqlx::query_as(
        "SELECT kind,setup_snapshot_digest,locked_by_eval_run_id FROM sandbox_companies WHERE company_id=$1",
    ).bind(attempt.company.as_uuid()).fetch_one(&pool).await.unwrap();
    assert_eq!(row, ("eval_attempt".to_owned(), first.clone(), run));
    let retargeted =
        sqlx::query("UPDATE sandbox_companies SET locked_by_eval_run_id=$2 WHERE company_id=$1")
            .bind(attempt.company.as_uuid())
            .bind(Uuid::new_v4())
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(
        retargeted
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("sandbox_setup_published_identity")
    );
    let correct = crate::application::workflow::sandbox_control::EvalAttemptControl::for_fixture(
        attempt.company,
        run,
    );
    assert_eq!(
        captured_attempt_digest(&source, attempt.company, &correct)
            .await
            .unwrap(),
        first
    );
    let unrelated = crate::application::workflow::sandbox_control::EvalAttemptControl::for_fixture(
        attempt.company,
        Uuid::new_v4(),
    );
    assert!(matches!(
        captured_attempt_digest(&source, attempt.company, &unrelated).await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        source
            .service
            .manifest(source.company, attempt.company, source.actor)
            .await,
        Err(AppError::NotFound(_))
    ));
    let interactive: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM membership_of($1,$2))")
        .bind(source.actor.user_id())
        .bind(attempt.company.as_uuid())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!interactive);
}

#[tokio::test]
async fn sandbox_clone_stubs_owns_keyless_local_rows_with_exact_provenance() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let key = format!("fixture-key-{}", Uuid::new_v4());
    let model: Uuid = sqlx::query_scalar(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit)
         VALUES ($1,$2,'openai',$3,ARRAY['gpt-4o'],true) RETURNING id",
    ).bind(source.company.as_uuid()).bind(source.root.as_uuid()).bind(&key)
        .fetch_one(&pool).await.unwrap();
    let http = Uuid::new_v4();
    sqlx::query("INSERT INTO workflow_http_connections(company_id,id,unit_id,slug,origin,bearer,access_level)
                 VALUES ($1,$2,$3,'safe-http','https://fixture.invalid',true,1)")
        .bind(source.company.as_uuid()).bind(http).bind(source.root.as_uuid()).execute(&pool).await.unwrap();
    let http_envelope = format!("enc:v2:setup-fixture-{}", Uuid::new_v4());
    sqlx::query(
        "INSERT INTO workflow_http_credentials(company_id,connection_id,envelope) VALUES($1,$2,$3)",
    )
    .bind(source.company.as_uuid())
    .bind(http)
    .bind(&http_envelope)
    .execute(&pool)
    .await
    .unwrap();
    let mcp = Uuid::new_v4();
    sqlx::query("INSERT INTO company_mcp_connections(company_id,id,unit_id,slug,endpoint_url,enabled,auth_type)
                 VALUES ($1,$2,$3,'catalog','https://fixture.invalid/mcp',true,'bearer')")
        .bind(source.company.as_uuid()).bind(mcp).bind(source.root.as_uuid()).execute(&pool).await.unwrap();
    let mcp_envelope = format!("enc:v2:setup-fixture-{}", Uuid::new_v4());
    sqlx::query(
        "INSERT INTO company_mcp_credentials(company_id,connection_id,envelope) VALUES($1,$2,$3)",
    )
    .bind(source.company.as_uuid())
    .bind(mcp)
    .bind(&mcp_envelope)
    .execute(&pool)
    .await
    .unwrap();
    let clone = source
        .service
        .clone_setup(source.command("stubs"))
        .await
        .unwrap();
    let frozen = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox: clone.company,
            actor: source.actor,
        })
        .await
        .unwrap();
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: Uuid::new_v4(),
            snapshot_digest: frozen.clone(),
            label: "Keyless attempt".to_owned(),
            ttl: chrono::Duration::minutes(5),
        })
        .await
        .unwrap();
    for tenant in [clone.company, attempt.company] {
        let local: Vec<(String, Uuid, Uuid, bool)> = sqlx::query_as(
            "SELECT stub.kind,stub.source_connection_id,stub.connection_id,unit.is_root
             FROM sandbox_connection_stubs AS stub JOIN departments AS unit ON (unit.company_id,unit.id)=(stub.company_id,stub.unit_id)
             WHERE stub.company_id=$1 AND stub.source_company_id=$2 ORDER BY stub.kind",
        ).bind(tenant.as_uuid()).bind(source.company.as_uuid()).fetch_all(&pool).await.unwrap();
        assert_eq!(
            local
                .iter()
                .map(|(kind, original, _, _)| (kind.as_str(), *original))
                .collect::<Vec<_>>(),
            [("http", http), ("mcp", mcp), ("model", model)]
        );
        assert!(
            local
                .iter()
                .all(|(_, original, local, root)| original != local && *root)
        );
        let used: (bool, bool, bool, i16) = sqlx::query_as(
            "SELECT EXISTS(SELECT 1 FROM company_model_connections WHERE company_id=$1 AND provider='openai'
                          AND models=ARRAY['gpt-4o'] AND default_for_unit AND sandbox_stub AND api_key IS NULL),
                    EXISTS(SELECT 1 FROM workflow_http_connections WHERE company_id=$1 AND slug='safe-http'
                          AND origin='https://fixture.invalid' AND enabled AND NOT bearer AND integration_grant_id IS NULL),
                    EXISTS(SELECT 1 FROM company_mcp_connections WHERE company_id=$1 AND slug='catalog'
                          AND endpoint_url='https://fixture.invalid/mcp' AND enabled AND auth_type='none' AND integration_grant_id IS NULL),
                    (SELECT access_level_ceiling::smallint FROM sandbox_companies WHERE company_id=$1)",
        ).bind(tenant.as_uuid()).fetch_one(&pool).await.unwrap();
        assert_eq!(used, (true, true, true, 1));
        let secret_rows: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM workflow_http_credentials WHERE company_id=$1)
                    +(SELECT count(*) FROM company_mcp_credentials WHERE company_id=$1)
                    +(SELECT count(*) FROM company_model_connections WHERE company_id=$1 AND api_key IS NOT NULL)",
        ).bind(tenant.as_uuid()).fetch_one(&pool).await.unwrap();
        assert_eq!(secret_rows, 0);
    }
    let retained: String = sqlx::query_scalar(
        "SELECT api_key FROM company_model_connections WHERE company_id=$1 AND id=$2",
    )
    .bind(source.company.as_uuid())
    .bind(model)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retained, key);
    let persisted: (String, String, Vec<u8>) = sqlx::query_as(
        "SELECT http.envelope,mcp.envelope,snapshot.setup_bytes FROM sandbox_setup_snapshots AS snapshot
         JOIN workflow_http_credentials AS http ON http.company_id=snapshot.source_company_id AND http.connection_id=$2
         JOIN company_mcp_credentials AS mcp ON mcp.company_id=snapshot.source_company_id AND mcp.connection_id=$3
         WHERE snapshot.source_company_id=$1 AND snapshot.digest=$4",
    )
    .bind(source.company.as_uuid()).bind(http).bind(mcp).bind(frozen).fetch_one(&pool).await.unwrap();
    assert!(persisted.0 == http_envelope && persisted.1 == mcp_envelope);
    let bytes = String::from_utf8(persisted.2).unwrap();
    for sentinel in [key, http_envelope, mcp_envelope] {
        assert!(
            !bytes.contains(&sentinel),
            "snapshot contains source credential bytes"
        );
    }
    crate::application::use_cases::company::CompanyPersistence::delete(
        &source.service.blueprint.persistence,
        attempt.company.as_uuid(),
    )
    .await
    .unwrap();
    let remaining: Vec<Uuid> = sqlx::query_scalar(
        "SELECT company_id FROM sandbox_connection_stubs
         WHERE company_id=ANY($1) ORDER BY kind",
    )
    .bind([clone.company.as_uuid(), attempt.company.as_uuid()])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(remaining, [clone.company.as_uuid(); 3]);
}

#[tokio::test]
async fn sandbox_clone_bounds_refuses_an_overwide_source_atomically() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let count = crate::application::blueprint::parse::MAX_UNITS;
    for index in 0..count {
        let slug = format!("unit-{index}");
        sqlx::query(
            "INSERT INTO departments(id,company_id,name,slug,parent_id,created_by)
                     VALUES ($1,$2,$3,$3,$4,$5)",
        )
        .bind(Uuid::new_v4())
        .bind(source.company.as_uuid())
        .bind(slug)
        .bind(source.root.as_uuid())
        .bind(sqlx::types::Json(
            crate::entities::creation::CreationProvenance::system(),
        ))
        .execute(&pool)
        .await
        .unwrap();
    }
    let error = source
        .service
        .clone_setup(source.command("over-limit"))
        .await
        .unwrap_err();
    let error = error.to_string();
    assert!(error.contains("32") && error.contains("unit"), "{error}");
    let persisted: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM sandbox_companies WHERE source_company_id=$1),
                (SELECT count(*) FROM sandbox_setup_installs WHERE source_company_id=$1)",
    )
    .bind(source.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted, (0, 0));
}

#[test]
fn sandbox_clone_blueprint_every_omission_has_an_explicit_outcome() {
    use crate::application::blueprint::document::Omission;
    use serde_json::json;
    let id = Uuid::new_v4();
    let cases = [
        (
            json!({"kind":"archived_unit","unit":"child"}),
            Some((false, 1)),
        ),
        (
            json!({"kind":"mcp_connection","unit":"child","connection":"tools"}),
            None,
        ),
        (
            json!({"kind":"http_connection","unit":"child","slug":"site","origin":"https://fixture.invalid"}),
            None,
        ),
        (
            json!({"kind":"model_connection","unit":"child","provider":"openai","default":true}),
            None,
        ),
        (
            json!({"kind":"knowledge_documents","unit":"child","count":4}),
            Some((false, 4)),
        ),
        (
            json!({"kind":"skill_files","skill":"playbook","count":3}),
            None,
        ),
        (
            json!({"kind":"workflow_tool","agent":"agent","aliases":["report"]}),
            None,
        ),
        (
            json!({"kind":"unaddressed_member","unit":"child","count":2}),
            Some((true, 2)),
        ),
        (
            json!({"kind":"ambiguous_bindings","desk":"triage"}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"binding","desk":"triage","binding":id,"reason":"edited_responder"}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"binding","desk":"triage","binding":id,"reason":"unaddressed_agent"}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"binding","desk":"triage","binding":id,"reason":"superseded_version"}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"binding_resources","desk":"triage","binding":id}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"binding_escalation","desk":"triage","binding":id}),
            None,
        ),
        (
            json!({"kind":"binding_run_as","desk":"triage","binding":id}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"procedure_draft","unit":"child","procedure":id}),
            Some((false, 1)),
        ),
        (
            json!({"kind":"procedure_operation","procedure":id,"operation":"missing"}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"schedules","desk":"triage","binding":id,"count":3}),
            Some((true, 3)),
        ),
        (
            json!({"kind":"ambiguous_schedules","desk":"triage","binding":id}),
            Some((true, 1)),
        ),
        (
            json!({"kind":"spent_schedule","desk":"triage","binding":id,"name":"spent"}),
            Some((false, 1)),
        ),
        (
            json!({"kind":"company_wide_schedule","desk":"triage","count":4}),
            Some((true, 4)),
        ),
    ];
    for (wire, expected) in cases {
        let omission: Omission = serde_json::from_value(wire.clone()).unwrap();
        let outcome = document::clone_omissions(&[omission]).unwrap();
        assert_eq!(
            outcome.first().map(|loss| (loss.unfaithful, loss.count)),
            expected,
            "{wire}"
        );
    }
    let omitted: Omission =
        serde_json::from_value(json!({"kind":"procedure_left_out","unit":"child","procedure":id}))
            .unwrap();
    let refusal = document::clone_omissions(&[omitted])
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("MAX_PROCEDURES") && refusal.contains("MAX_DOCUMENT_BYTES"));
}

mod reference_cost {
    use super::*;
    use crate::adapters::persistence::department::tests::blueprint_carried::{
        indented, schedulable,
    };
    use crate::adapters::persistence::test_support::insert_root_member;
    use crate::application::blueprint::{BlueprintUseCases, Encoding};
    use crate::application::use_cases::company::CompanyPersistence;
    use crate::application::use_cases::skill::{SkillManagementPersistence, SkillWrite};
    use crate::entities::{
        company_member::CompanyAccessRole, creation::CreationProvenance, skill_bundle::SkillFile,
    };
    use std::{sync::Arc, time::Instant};

    const ATTACHMENT_BYTES: usize = 4 * 1024 * 1024;
    // The rich I17 reference used 1,037 writes at most and 4,667 top-level statements.
    // Allow headroom for database bookkeeping while keeping both independent costs bounded.
    const MAX_REFERENCE_ROW_WRITES: i64 = 1200;
    const MAX_REFERENCE_STATEMENTS: i64 = 5400;

    pub(super) fn production_blueprints(source: &Source) -> BlueprintUseCases {
        let persistence = source.service.blueprint.persistence.clone();
        BlueprintUseCases::new(
            Arc::new(persistence.clone()),
            Arc::new(persistence),
            Arc::new(source.service.blueprint.clone()),
            SpamScanning::Available,
            provisioning_templates().blueprint(),
        )
    }

    pub(super) async fn apply_document(
        source: &Source,
        target: DepartmentId,
        yaml: &str,
        key: &str,
    ) {
        let blueprint = production_blueprints(source);
        let user = source.actor.user_id();
        let company = source.company.as_uuid();
        let preview = blueprint
            .preview(user, company, target, yaml.as_bytes(), Encoding::Yaml)
            .await
            .unwrap();
        assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
        blueprint
            .apply(
                user,
                company,
                target,
                yaml.as_bytes(),
                Encoding::Yaml,
                preview.plan_digest.unwrap(),
                key.to_owned(),
            )
            .await
            .unwrap()
            .unwrap();
    }

    async fn build_reference(pool: &PgPool) -> (Source, String) {
        let source = Source::create(pool).await;
        let administrator = Uuid::new_v4();
        let seat = format!("setup-admin-{}", administrator.simple());
        sqlx::query(
            "INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())",
        )
        .bind(administrator)
        .bind(&seat)
        .bind(format!("{seat}@example.com"))
        .execute(pool)
        .await
        .unwrap();
        let principal = insert_root_member(
            pool,
            source.company,
            administrator,
            CompanyAccessRole::Admin,
            AccessLevel::MAX,
        )
        .await;
        let address: String = sqlx::query_scalar(
            "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2",
        )
        .bind(source.company.as_uuid())
        .bind(principal.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit) VALUES($1,$2,'openai','test-key-not-for-egress',ARRAY['gpt-4o'],false)")
            .bind(source.company.as_uuid())
            .bind(source.root.as_uuid())
            .execute(pool)
            .await
            .unwrap();
        let root_slug: String = sqlx::query_scalar(
            "SELECT slug::text FROM departments WHERE company_id=$1 AND is_root",
        )
        .bind(source.company.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
        let mut structure = format!("format_version: 1\nunit:\n  slug: {root_slug}\n  units:\n");
        for index in 1..8 {
            structure.push_str(&format!(
                "    - {{slug: setup-unit-{index}, name: Reference unit {index}}}\n"
            ));
        }
        apply_document(&source, source.root, &structure, "reference-placement").await;
        let units = mapping::units_on(&mut pool.acquire().await.unwrap(), source.company)
            .await
            .unwrap();
        assert_eq!(units.len(), 8);
        let sample_bytes = vec![b'X'; ATTACHMENT_BYTES / 16];
        for index in 0..8 {
            let slug = if index == 0 {
                root_slug.clone()
            } else {
                format!("setup-unit-{index}")
            };
            let unit = units[&slug];
            let mut yaml = format!("format_version: 1\nunit:\n  slug: {slug}\n  agents:\n");
            for local in 0..3 {
                yaml.push_str(&format!("    - {{slug: agent-{index}-{local}, name: Agent {index}-{local}, model: {{provider: openai, model: gpt-4o}}}}\n"));
            }
            yaml.push_str("  procedures:\n");
            let workflows = [Uuid::new_v4(), Uuid::new_v4()];
            for workflow in workflows {
                let body = indented(&schedulable(workflow, "Received."), 8);
                yaml.push_str(&format!(
                    "    - id: {workflow}\n      title: Acknowledge\n      source: |\n{body}"
                ));
            }
            yaml.push_str("  desks:\n");
            for (local, workflow) in workflows.into_iter().enumerate() {
                yaml.push_str(&format!(
                    "    - slug: setup-desk-{index}-{local}\n      name: Reference desk {index}-{local}\n      access: public\n      bindings:\n        - procedure: {{id: {workflow}}}\n          run_as: {address}\n"
                ));
                if local == 0 {
                    yaml.push_str(
                        "          schedules: [{name: hourly, every: 3600, timezone: UTC}]\n",
                    );
                }
            }
            if index < 4 {
                yaml.push_str(&format!("  rooms: [{{slug: setup-room-{index}, name: Reference room {index}, roster: [{address}]}}]\n"));
            }
            apply_document(&source, unit, &yaml, &format!("reference-unit-{index}")).await;
            source
                .service
                .blueprint
                .persistence
                .create_company(
                    source.actor.user_id(),
                    source.company.as_uuid(),
                    unit.as_uuid(),
                    SkillWrite {
                        slug: format!("setup-skill-{index}"),
                        name: format!("Static skill {index}"),
                        description: "Setup fixture".to_owned(),
                        instructions: "Review the instructions.".to_owned(),
                        access_level: Some(AccessLevel::PUBLIC),
                        files: Some(vec![
                            SkillFile::from_bytes("first.txt".to_owned(), &sample_bytes, false)
                                .unwrap(),
                            SkillFile::from_bytes("second.txt".to_owned(), &sample_bytes, false)
                                .unwrap(),
                        ]),
                        required_tools: None,
                        created_by: Some(CreationProvenance::user(source.actor.user_id())),
                    },
                )
                .await
                .unwrap();
        }
        let clone = source
            .service
            .clone_setup(source.command("cost-author"))
            .await
            .unwrap();
        assert_census(pool, clone.company).await;
        verify_unchanged_source(pool, &source, clone.company).await;
        let digest = source
            .service
            .freeze(FreezeSandboxSetup {
                source: source.company,
                sandbox: clone.company,
                actor: source.actor,
            })
            .await
            .unwrap();
        (source, digest)
    }

    async fn verify_unchanged_source(pool: &PgPool, source: &Source, clone: CompanyId) {
        let command = FreezeSandboxSetup {
            source: source.company,
            sandbox: clone,
            actor: source.actor,
        };
        let mut tx = pool.begin().await.unwrap();
        capture::begin_read(&mut tx).await.unwrap();
        let authority = capture::source_level(&mut tx, source.company, source.actor)
            .await
            .unwrap();
        let captured = capture::sandbox(
            &mut tx,
            &source.service.blueprint.templates,
            &command,
            authority,
        )
        .await
        .unwrap();
        let mut projection = captured.document.blueprint;
        let mut original_addresses = BTreeMap::new();
        for person in captured.document.people {
            let original: String = sqlx::query_scalar(
                "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
            ).bind(source.company.as_uuid()).bind(person.original.as_uuid()).fetch_one(&mut *tx).await.unwrap();
            original_addresses.insert(person.address, original);
        }
        tx.rollback().await.unwrap();
        let root = projection.unit.slug.clone();
        mapping::rewrite_unit(
            &mut projection.unit,
            &root,
            &root,
            &original_addresses,
            &mut CloneManifest::default(),
            false,
        )
        .unwrap();
        let yaml =
            crate::application::blueprint::export::encode(&projection, Encoding::Yaml).unwrap();
        let preview = production_blueprints(source)
            .preview(
                source.actor.user_id(),
                source.company.as_uuid(),
                source.root,
                &yaml,
                Encoding::Yaml,
            )
            .await
            .unwrap();
        assert!(preview.refusals.is_empty(), "{:?}", preview.refusals);
        assert!(preview.operations.is_empty(), "{:?}", preview.operations);
    }

    async fn assert_census(pool: &PgPool, company: CompanyId) {
        let counts: Vec<i64> = sqlx::query_scalar(
            "SELECT total FROM (
                SELECT 1 AS ordinal,count(*) AS total FROM departments WHERE company_id=$1
                UNION ALL SELECT 2,count(*) FROM agent_active_revisions WHERE company_id=$1
                UNION ALL SELECT 3,count(*) FROM channels AS desk JOIN addresses AS address ON (address.company_id,address.channel_id)=(desk.company_id,desk.id) WHERE desk.company_id=$1 AND address.is_primary AND address.slug::text LIKE 'setup-desk-%' AND desk.kind='desk'
                UNION ALL SELECT 4,count(*) FROM channels WHERE company_id=$1 AND kind='room'
                UNION ALL SELECT 5,count(*) FROM sandbox_setup_workflows WHERE company_id=$1
                UNION ALL SELECT 6,count(*) FROM channel_schedules WHERE company_id=$1
                UNION ALL SELECT 7,count(*) FROM workflow_bindings WHERE company_id=$1
                UNION ALL SELECT 8,count(*) FROM sandbox_connection_stubs WHERE company_id=$1
                UNION ALL SELECT 9,coalesce(sum(octet_length(decode(asset->>'content_base64','base64'))),0)::bigint
                   FROM skills AS skill JOIN skill_revisions AS revision ON revision.id=skill.current_revision_id,
                   jsonb_array_elements(revision.files) AS asset WHERE skill.company_id=$1
             ) AS census ORDER BY ordinal",
        )
        .bind(company.as_uuid())
        .fetch_all(pool)
        .await
        .unwrap();
        assert_eq!(
            counts,
            [8, 24, 16, 4, 16, 8, 16, 1, ATTACHMENT_BYTES as i64]
        );
    }

    fn command(source: &Source, digest: &str) -> InstantiateAttemptSetup {
        InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: Uuid::new_v4(),
            snapshot_digest: digest.to_owned(),
            label: "Reference attempt".to_owned(),
            ttl: chrono::Duration::minutes(10),
        }
    }

    async fn delete_attempt(source: &Source, company: CompanyId) -> AppResult<()> {
        let persistence = &source.service.blueprint.persistence;
        CompanyPersistence::delete(persistence, company.as_uuid()).await
    }

    async fn verify_absent(pool: &PgPool, company: CompanyId) -> AppResult<()> {
        let remains: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM companies WHERE id=$1)
                    OR EXISTS(SELECT 1 FROM sandbox_companies WHERE company_id=$1)
                    OR EXISTS(SELECT 1 FROM departments WHERE company_id=$1)
                    OR EXISTS(SELECT 1 FROM principals WHERE company_id=$1)
                    OR EXISTS(SELECT 1 FROM workflow_definitions WHERE company_id=$1)
                    OR EXISTS(SELECT 1 FROM sandbox_connection_stubs WHERE company_id=$1)
                    OR EXISTS(SELECT 1 FROM sandbox_setup_protections WHERE company_id=$1)
                    OR EXISTS(SELECT 1 FROM sandbox_setup_installs WHERE company_id=$1)",
        )
        .bind(company.as_uuid())
        .fetch_one(pool)
        .await?;
        if remains {
            return Err(document::invalid(
                "reference attempt teardown left owned rows",
            ));
        }
        Ok(())
    }

    async fn sample(pool: &PgPool, source: &Source, digest: &str) -> Option<super::cost::Pair> {
        let result = async {
            let input = command(source, digest);
            let start = Instant::now();
            let attempt = source.service.instantiate(input).await?;
            let instantiate = start.elapsed();
            let start = Instant::now();
            delete_attempt(source, attempt.company).await?;
            let teardown = start.elapsed();
            verify_absent(pool, attempt.company).await?;
            Ok::<_, AppError>(super::cost::Pair {
                instantiate,
                teardown,
            })
        }
        .await;
        match result {
            Ok(timing) => Some(timing),
            Err(error) => {
                eprintln!("reference attempt pair failed: {error}");
                None
            }
        }
    }

    async fn statements(pool: &PgPool) -> (i64, i64) {
        sqlx::query_as(
            "SELECT coalesce(sum(calls),0)::bigint,
                    (SELECT dealloc FROM pg_stat_statements_info)
               FROM pg_stat_statements
              WHERE dbid=(SELECT oid FROM pg_database WHERE datname=current_database())
                AND toplevel
                AND query NOT LIKE '%FROM pg_stat_statements%'
                AND query NOT LIKE '%FROM pg_stat_xact_user_tables%'",
        )
        .fetch_one(pool)
        .await
        .unwrap()
    }

    #[tokio::test]
    #[ignore = "database-wide counters require a serial run on a quiet dedicated fixture"]
    async fn sandbox_instantiate_cost_reference_statement_and_row_bounds() {
        let database = crate::adapters::persistence::test_support::own_database()
            .await
            .expect("a private reference database");
        let pool = database.pool.clone();
        let settings: (String, String, String) = sqlx::query_as(
            "SELECT current_setting('pg_stat_statements.track'),
                    current_setting('pg_stat_statements.track_utility'),
                    current_setting('compute_query_id')",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(settings, ("top".into(), "off".into(), "on".into()));
        let (source, digest) = Box::pin(build_reference(&pool)).await;
        assert!(Box::pin(sample(&pool, &source, &digest)).await.is_some());
        for index in 1..=3 {
            let input = command(&source, &digest);
            let before = statements(&pool).await;
            let (attempt, rows) = Box::pin(super::cost::measured_rows(
                source.service.instantiate(input),
            ))
            .await;
            let after = statements(&pool).await;
            let attempt = attempt.unwrap();
            assert_eq!(before.1, after.1, "query statistics deallocated entries");
            let statements = after.0 - before.0;
            let row_writes = rows.inserted + rows.updated + rows.deleted;
            eprintln!(
                "reference install {index}: {rows:?}, {row_writes} row writes, {statements} top-level application statements"
            );
            assert!(rows.inserted >= 1 && rows.updated >= 1 && statements >= 1);
            assert!(
                row_writes <= MAX_REFERENCE_ROW_WRITES,
                "reference install used {row_writes} row writes, limit {MAX_REFERENCE_ROW_WRITES}"
            );
            assert!(
                statements <= MAX_REFERENCE_STATEMENTS,
                "reference install issued {statements} statements, limit {MAX_REFERENCE_STATEMENTS}"
            );
            assert_census(&pool, attempt.company).await;
            delete_attempt(&source, attempt.company).await.unwrap();
            verify_absent(&pool, attempt.company).await.unwrap();
        }
    }

    #[tokio::test]
    #[ignore = "dedicated quiet PostgreSQL CI-class timing run"]
    async fn sandbox_instantiate_cost_reference_timing() {
        let pool = test_pool().await.expect("a private reference database");
        let (mut source, digest) = Box::pin(build_reference(&pool)).await;
        source.service.blueprint.templates = source
            .service
            .blueprint
            .templates
            .clone()
            .with_hold(crate::adapters::persistence::blueprint_apply::HoldLimits::PRODUCTION);
        let warm = Box::pin(sample(&pool, &source, &digest)).await;
        eprintln!("discarded warmup: {warm:?}");
        let mut solo = Vec::new();
        for _ in 0..32 {
            solo.push(Box::pin(sample(&pool, &source, &digest)).await);
        }
        let mut parallel = Vec::new();
        for _ in 0..4 {
            let wave = (0..8).map(|_| Box::pin(sample(&pool, &source, &digest)));
            parallel.extend(futures::future::join_all(wave).await);
        }
        for (label, pairs) in [("solo", &solo), ("eight concurrent", &parallel)] {
            let failed = pairs.iter().filter(|sample| sample.is_none()).count();
            eprintln!(
                "{label}: {} successful, {failed} failed",
                pairs.len() - failed
            );
            for (index, pair) in pairs.iter().enumerate() {
                eprintln!("{label} pair {}: {pair:?}", index + 1);
            }
            eprintln!(
                "{label} nearest-rank distributions: {:?}",
                super::cost::distribution(pairs)
            );
        }
        let choice = super::cost::granularity(&solo, &parallel);
        eprintln!("paired p95 threshold classification for this environment: {choice:?}");
        assert!(choice.is_some(), "all measured pairs must complete");
    }
}

#[tokio::test]
async fn sandbox_clone_selected_knowledge_preserves_stored_index_and_freeze_excludes_later_source_write()
 {
    use crate::application::knowledge::{
        EmbeddedKnowledgeChunk, KnowledgeChunk, KnowledgeDocuments, KnowledgeScope,
        KnowledgeUploadFile, KnowledgeUploadTarget, PreparedKnowledgeDocument,
    };

    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let persistence = &source.service.blueprint.persistence;
    let scope = |company| KnowledgeScope {
        company,
        actor_id: source.actor.user_id(),
    };
    let prepare = |name: &str, body: &str| {
        let mut embedding = [0.0; 384];
        embedding[27] = 1.0;
        PreparedKnowledgeDocument {
            file: KnowledgeUploadFile::from_upload(name, body.as_bytes().to_vec()).unwrap(),
            embedding_model: "fixture-persisted-vector-only".into(),
            chunks: vec![EmbeddedKnowledgeChunk {
                chunk: KnowledgeChunk {
                    heading: Some("Indexed heading".to_owned()),
                    body: body.to_owned(),
                },
                embedding,
            }],
        }
    };
    let target = KnowledgeUploadTarget {
        scope: scope(source.company),
        unit: source.root,
    };
    let source_docs = persistence
        .replace(
            target,
            &[
                prepare("3_reference.md", "Frozen bounded document."),
                prepare("0_unselected.md", "Keep only in production."),
            ],
        )
        .await
        .unwrap();
    let selected = source_docs
        .into_iter()
        .find(|row| row.access_level.as_i16() == 3)
        .unwrap()
        .id;
    let baseline = source
        .service
        .clone_setup(source.command("default-knowledge-omission"))
        .await
        .unwrap();
    let default_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM knowledge_documents WHERE company_id=$1")
            .bind(baseline.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(default_count, 0);

    let mut command = source.command("copy-explicit-knowledge");
    command.knowledge.push(selected);
    let clone = source.service.clone_setup(command).await.unwrap();
    assert!(
        clone
            .manifest
            .objects
            .iter()
            .any(|entry| entry.kind == "knowledge"
                && entry.class == crate::application::ports::sandbox_setup::SetupClass::CloneOnly)
    );
    assert_eq!(
        clone
            .manifest
            .omissions
            .iter()
            .filter(|entry| entry.reason == "Knowledge excluded by default")
            .map(|entry| entry.count)
            .sum::<u64>(),
        1
    );
    let freeze = FreezeSandboxSetup {
        source: source.company,
        sandbox: clone.company,
        actor: source.actor,
    };
    let digest = source.service.freeze(freeze).await.unwrap();
    let clone_root = company::root_on(&mut pool.acquire().await.unwrap(), clone.company)
        .await
        .unwrap();
    assert!(matches!(
        persistence
            .replace(
                KnowledgeUploadTarget {
                    scope: scope(clone.company),
                    unit: clone_root
                },
                &[prepare(
                    "3_reference.md",
                    "Forbidden clone-only replacement."
                )]
            )
            .await,
        Err(AppError::CloneOnlySetup)
    ));
    assert!(
        persistence
            .replace(
                KnowledgeUploadTarget {
                    scope: scope(clone.company),
                    unit: clone_root
                },
                &[prepare(
                    "4_exceeds_ceiling.md",
                    "Forbidden high classification."
                )]
            )
            .await
            .is_err()
    );
    let production_update = persistence
        .replace(
            target,
            &[prepare(
                "3_reference.md",
                "Updated production independently.",
            )],
        )
        .await
        .unwrap()
        .remove(0);
    assert_eq!(production_update.id, selected);
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: Uuid::new_v4(),
            snapshot_digest: digest,
            label: "Attempt with frozen knowledge".to_owned(),
            ttl: chrono::Duration::minutes(5),
        })
        .await
        .unwrap();
    let mut identities = std::collections::BTreeSet::from([selected]);
    for company in [clone.company, attempt.company] {
        let row: (Uuid, String, String, String, i16, String, f64, bool) = sqlx::query_as(
            "SELECT document.id,document.content,chunk.body,chunk.heading,document.access_level::smallint,
                    chunk.embedding_model,(chunk.embedding::real[])[28]::double precision,
                    document.content_sha256=sha256(convert_to(document.content,'UTF8'))
             FROM knowledge_documents AS document JOIN knowledge_chunks AS chunk
               ON (chunk.company_id,chunk.document_id,chunk.unit_id)=(document.company_id,document.id,document.unit_id)
             WHERE document.company_id=$1",
        ).bind(company.as_uuid()).fetch_one(&pool).await.unwrap();
        assert!(
            identities.insert(row.0),
            "copied document identity was reused"
        );
        assert_eq!(row.1, "Frozen bounded document.");
        assert_eq!(row.2, row.1);
        assert_eq!(row.3, "Indexed heading");
        assert_eq!(row.4, 3);
        assert_eq!(row.5, "fixture-persisted-vector-only");
        assert_eq!(row.6, 1.0);
        assert!(row.7);
    }

    let mut wrong = source.command("foreign-selection");
    wrong.knowledge.push(Uuid::new_v4());
    assert!(matches!(
        source.service.clone_setup(wrong).await,
        Err(AppError::NotFound(_))
    ));
    let totals: (i64, i64) = sqlx::query_as(
        "SELECT count(*) FILTER(WHERE kind='eval_sandbox'),count(*) FILTER(WHERE kind='eval_attempt')
         FROM sandbox_companies WHERE source_company_id=$1 AND access_level_ceiling=3",
    ).bind(source.company.as_uuid()).fetch_one(&pool).await.unwrap();
    assert_eq!(totals, (1, 1));
}

#[tokio::test]
async fn sandbox_clone_concurrent_same_key_has_one_commit_and_one_replay() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let (left, right) = tokio::join!(
        Box::pin(
            source
                .service
                .clone_setup(source.command("concurrent-equal"))
        ),
        Box::pin(
            source
                .service
                .clone_setup(source.command("concurrent-equal"))
        ),
    );
    let (left, right) = (left.unwrap(), right.unwrap());
    assert_eq!(left.company, right.company);
    assert_eq!(left.manifest, right.manifest);
    assert_ne!(left.replayed, right.replayed);
    let first = left.company;
    let same_key: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM sandbox_setup_installs WHERE source_company_id=$1",
    )
    .bind(source.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(same_key, 1);

    let left = source.command("concurrent-conflict");
    let mut right = source.command("concurrent-conflict");
    right.label = "Different descriptor".to_owned();
    let (left, right) = tokio::join!(
        Box::pin(source.service.clone_setup(left)),
        Box::pin(source.service.clone_setup(right)),
    );
    let winner = match (left, right) {
        (Ok(winner), Err(AppError::Conflict(_))) | (Err(AppError::Conflict(_)), Ok(winner)) => {
            winner
        }
        other => panic!("expected one publication and an idempotency conflict, got {other:?}"),
    };
    assert!(!winner.replayed);
    assert_ne!(winner.company, first);
}

async fn captured_attempt_digest(
    source: &Source,
    attempt: CompanyId,
    capability: &crate::application::workflow::sandbox_control::EvalAttemptControl,
) -> AppResult<String> {
    use crate::adapters::persistence::sandbox_control::{Controller, lock_controller_on};
    use crate::application::workflow::sandbox_control::SandboxController;

    let mut tx = source.service.blueprint.persistence.pool().begin().await?;
    begin_write(&mut tx).await?;
    let controller = Controller::from_command(SandboxController::Attempt(capability), attempt)?;
    let checked = lock_controller_on(&mut tx, attempt, controller).await?;
    if checked != source.company.as_uuid() {
        return Err(capture::missing());
    }
    let ceiling = sqlx::query_scalar(
        "SELECT access_level_ceiling::smallint FROM sandbox_companies WHERE company_id=$1",
    )
    .bind(attempt.as_uuid())
    .fetch_one(&mut *tx)
    .await?;
    let captured = capture::sandbox_authorized(
        &mut tx,
        &source.service.blueprint.templates,
        &FreezeSandboxSetup {
            source: source.company,
            sandbox: attempt,
            actor: source.actor,
        },
        ceiling,
    )
    .await?;
    tx.rollback().await?;
    Ok(document::setup_digest(&captured.bytes()?))
}

#[tokio::test]
async fn sandbox_final_reply_installed_policy_is_controlled_through_mounted_operator_and_attempt() {
    Box::pin(verify_installed_final_reply_policy()).await;
}

async fn verify_installed_final_reply_policy() {
    use crate::adapters::http::routes::SandboxControlHarness;
    use crate::adapters::persistence::{
        department::tests::blueprint_carried::{indented, schedulable},
        test_support::{insert_root_member, own_database, thread_use_cases},
    };
    use crate::application::workflow::{
        channel_reply::{
            ChannelReplies, ConfigureChannelReply, ConfigureResponder, ReplyApprovalPolicy,
        },
        decisions::{DecisionCommandKey, DecisionDisposition, DecisionId},
        sandbox_control::{
            EvalAttemptControl, SandboxController, SandboxDecision, SandboxDecisionStore,
            SandboxInject, inject,
        },
    };
    use crate::domain::workflow::WorkflowBindingId;
    use crate::entities::{
        address::AddressTarget, company_member::CompanyAccessRole, transport::PrincipalId,
    };
    use crate::infra::workflow::WorkflowEngine;
    use axum::http::StatusCode;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    let Some(database) = own_database().await else {
        return;
    };
    let pool = &database.pool;
    let source = Source::create(pool).await;
    let persistence = source.service.blueprint.persistence.clone();
    let mut original = Vec::new();
    let mut seat_slug = String::new();
    for _ in 0..2 {
        let user = Uuid::new_v4();
        let name = format!("reply-admin-{}", user.simple());
        sqlx::query(
            "INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())",
        )
        .bind(user)
        .bind(&name)
        .bind(format!("{name}@example.test"))
        .execute(pool)
        .await
        .unwrap();
        let principal = insert_root_member(
            pool,
            source.company,
            user,
            CompanyAccessRole::Admin,
            AccessLevel::MAX,
        )
        .await;
        seat_slug = sqlx::query_scalar("SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary")
            .bind(source.company.as_uuid()).bind(principal.as_uuid()).fetch_one(pool).await.unwrap();
        original.push(principal);
    }
    let workflow = Uuid::new_v4();
    let root: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    let body = indented(&schedulable(workflow, "Reviewed answer."), 8);
    let yaml = format!(
        "format_version: 1\nunit:\n  slug: {root}\n  procedures:\n    - id: {workflow}\n      title: Controlled reply\n      source: |\n{body}  desks:\n    - slug: protected-reply\n      name: Controlled reply\n      access: public\n      bindings:\n        - procedure: {{id: {workflow}}}\n          run_as: {seat_slug}\n"
    );
    reference_cost::apply_document(
        &source,
        source.root,
        &yaml,
        "final-policy-production-source",
    )
    .await;
    let (desk, binding): (Uuid, Uuid) = sqlx::query_as(
        "SELECT binding.channel_id,binding.id FROM workflow_bindings AS binding
         JOIN addresses AS address ON (address.company_id,address.channel_id)=(binding.company_id,binding.channel_id)
         WHERE binding.company_id=$1 AND address.slug='protected-reply'",
    ).bind(source.company.as_uuid()).fetch_one(pool).await.unwrap();
    let binding = WorkflowBindingId::new(binding);
    let state = crate::adapters::persistence::workflow::provisioning::binding_state_on(
        &mut pool.begin().await.unwrap(),
        source.company,
        binding,
    )
    .await
    .unwrap();
    let policy = ReplyApprovalPolicy::new(
        original
            .iter()
            .map(|principal| principal.as_uuid())
            .collect(),
        60,
    )
    .unwrap();
    let contract = crate::application::workflow::channel_reply::examples::response_examples()
        .remove(0)
        .contract;
    persistence
        .configure_channel_reply(ConfigureChannelReply {
            company: source.company,
            target: AddressTarget::Desk(desk),
            actor: source.actor,
            expected: None,
            responder: Some(ConfigureResponder {
                binding,
                expected_binding_revision: state.revision,
                contract,
            }),
            approval_policy: Some(policy.clone()),
        })
        .await
        .unwrap();
    let clone = source
        .service
        .clone_setup(source.command("protected-reply-candidate"))
        .await
        .unwrap();
    assert!(
        clone
            .manifest
            .objects
            .iter()
            .any(|object| object.kind == "reply approval policy"
                && object.class == crate::application::ports::sandbox_setup::SetupClass::CloneOnly)
    );
    let clone_target: Uuid = sqlx::query_scalar(
        "SELECT channel_id FROM addresses WHERE company_id=$1 AND slug='protected-reply'",
    )
    .bind(clone.company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let settings = persistence
        .channel_reply_settings(
            clone.company,
            AddressTarget::Desk(clone_target),
            source.actor,
        )
        .await
        .unwrap()
        .unwrap();
    let responder = settings.responder.unwrap();
    let reviewer_ids: Vec<_> = original
        .iter()
        .map(|original| {
            clone
                .manifest
                .standins
                .iter()
                .find(|seat| seat.source_principal == *original)
                .unwrap()
                .local_principal
                .as_uuid()
        })
        .collect();
    assert_eq!(
        settings.approval_policy.as_ref().unwrap().reviewers(),
        reviewer_ids
    );
    let state = crate::adapters::persistence::workflow::provisioning::binding_state_on(
        &mut pool.begin().await.unwrap(),
        clone.company,
        responder.binding,
    )
    .await
    .unwrap();
    assert!(matches!(
        persistence
            .configure_channel_reply(ConfigureChannelReply {
                company: clone.company,
                target: AddressTarget::Desk(clone_target),
                actor: source.actor,
                expected: Some(settings.revision),
                approval_policy: None,
                responder: Some(ConfigureResponder {
                    binding: responder.binding,
                    expected_binding_revision: state.revision,
                    contract: responder.contract,
                }),
            })
            .await,
        Err(AppError::CloneOnlySetup)
    ));
    let digest = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox: clone.company,
            actor: source.actor,
        })
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: eval,
            snapshot_digest: digest,
            label: "Protected reply attempt".to_owned(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let persisted = persistence
        .channel_reply_settings(source.company, AddressTarget::Desk(desk), source.actor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.approval_policy, Some(policy));
    let engine = WorkflowEngine::for_tests(persistence.clone());
    let router = SandboxControlHarness::new(&persistence, engine.services());
    let stop = CancellationToken::new();
    let workers = engine.spawn(&stop);
    let threads = thread_use_cases(&persistence, "agents.test");
    let result = tokio::time::timeout(std::time::Duration::from_secs(30), async {
        for (setup, eval_run, choice, input_key) in [
            (&clone, None, "approve", "protected-reply-input"),
            (&attempt, Some(eval), "approve", "protected-reply-input"),
            (&attempt, Some(eval), "reject", "protected-reply-reject-input"),
        ] {
            let company = setup.company;
            let (author, reviewer) = (setup.manifest.standins[0].local_principal, setup.manifest.standins.iter()
                .find(|seat| seat.source_principal == original[0]).unwrap().local_principal);
            let target: Uuid = sqlx::query_scalar("SELECT channel_id FROM addresses WHERE company_id=$1 AND slug='protected-reply'")
                .bind(company.as_uuid()).fetch_one(pool).await.unwrap();
            let capability = eval_run.map(|eval| EvalAttemptControl::for_fixture(company, eval));
            let controller = || match &capability {
                Some(capability) => SandboxController::Attempt(capability),
                None => SandboxController::Operator(source.actor),
            };
            let input = inject(&persistence, &threads, controller(), SandboxInject {
                company, target: AddressTarget::Desk(target), author, target_thread_id: None, reply_to: None,
                subject: Some("Review fixture".to_owned()), body: "Answer in the sandbox".to_owned(),
                content_level:AccessLevel::PUBLIC, mentions: Vec::new(),
                key: IdempotencyKey::parse(input_key).unwrap(),
            }).await.unwrap();
            assert!(input.accepted);
            let (decision, revision, artifact, run, wait): (Uuid, i64, String, Uuid, Uuid) = loop {
                let found = sqlx::query_as(
                    "SELECT decision.id,decision.revision,decision.proposal_digest,decision.run_id,decision.wait_id
                     FROM workflow_decisions AS decision JOIN workflow_runs AS run
                       ON (run.company_id,run.id)=(decision.company_id,decision.run_id)
                     JOIN sandbox_control_receipts AS receipt
                       ON (receipt.company_id,receipt.id)=(run.company_id,run.origin_sandbox_control_id)
                     WHERE decision.company_id=$1 AND decision.subject_kind='action_approval'
                       AND decision.reply_proposal_id IS NOT NULL AND receipt.logical_key=$2",
                ).bind(company.as_uuid()).bind(input_key).fetch_optional(pool).await.unwrap();
                if let Some(found) = found { break found }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            };
            let parked: (bool, bool, i64, bool) = sqlx::query_as(
                "SELECT wait.state='waiting',run.waiting_reason='decision',
                        (SELECT count(*) FROM workflow_decision_reviewers AS reviewer
                         WHERE (reviewer.company_id,reviewer.decision_id)=(decision.company_id,decision.id)
                           AND reviewer.sandbox_standin AND reviewer.sandbox_membership_id IS NOT NULL),
                        NOT EXISTS (SELECT 1 FROM channel_reply_decisions AS final
                        WHERE (final.company_id,final.run_id)=(run.company_id,run.id) AND final.state='published')
                 FROM workflow_decisions AS decision JOIN workflow_runs AS run
                   ON (run.company_id,run.id)=(decision.company_id,decision.run_id)
                 JOIN workflow_waits AS wait ON (wait.company_id,wait.id)=(decision.company_id,decision.wait_id)
                 WHERE decision.company_id=$1 AND decision.id=$2 AND run.id=$3 AND wait.id=$4",
            ).bind(company.as_uuid()).bind(decision).bind(run).bind(wait).fetch_one(pool).await.unwrap();
            assert_eq!(parked, (true, true, 2, true));
            let unrelated_receipt: Uuid = sqlx::query_scalar(
                "SELECT origin_sandbox_control_id FROM workflow_runs WHERE company_id=$1 AND id=$2",
            ).bind(company.as_uuid()).bind(run).fetch_one(pool).await.unwrap();
            for receipt in [None, Some(unrelated_receipt)] {
                let refused = sqlx::query(
                    "UPDATE workflow_decisions SET submitted_at=statement_timestamp(),submitted_by=$3,
                         choice='approve',feedback='',data='{}'::jsonb,revision=revision+1,
                         command_key='raw-approval',command_fingerprint=repeat('0',64),sandbox_control_id=$4
                      WHERE company_id=$1 AND id=$2",
                ).bind(company.as_uuid()).bind(decision).bind(reviewer.as_uuid()).bind(receipt)
                    .execute(pool).await.unwrap_err();
                assert_eq!(refused.as_database_error().and_then(|error| error.constraint()),
                    Some("workflow_guard:workflow_decision_submit_identity"));
            }
            let choice_key = format!("final-reply-{choice}");
            let command = |reviewer| SandboxDecision {
                company, decision: DecisionId(decision), reviewer, key: DecisionCommandKey::parse(&choice_key).unwrap(),
                revision, artifact: artifact.clone(), choice: choice.to_owned(), feedback: String::new(),
                data: json!({}), content_level: AccessLevel::PUBLIC,
            };
            assert!(matches!(persistence.submit_sandbox_decision(controller(), command(PrincipalId::new(Uuid::new_v4()))).await, Err(AppError::NotFound(_))));
            let mut stale = command(reviewer);
            stale.revision += 1;
            assert!(matches!(persistence.submit_sandbox_decision(controller(), stale).await, Err(AppError::Conflict(_))));
            let mut changed = command(reviewer);
            changed.artifact = "0".repeat(64);
            assert!(matches!(persistence.submit_sandbox_decision(controller(), changed).await, Err(AppError::Conflict(_))));
            if eval_run.is_some() {
                let unrelated = EvalAttemptControl::for_fixture(company, Uuid::new_v4());
                assert!(matches!(persistence.submit_sandbox_decision(SandboxController::Attempt(&unrelated), command(reviewer)).await, Err(AppError::NotFound(_))));
                let applied = persistence.submit_sandbox_decision(controller(), command(reviewer)).await.unwrap();
                assert_eq!(applied.disposition, DecisionDisposition::Applied);
                let replay = persistence.submit_sandbox_decision(controller(), command(reviewer)).await.unwrap();
                assert_eq!(replay.disposition, DecisionDisposition::Replayed);
            } else {
                let path = format!("/api/companies/{}/sandbox/decisions/{decision}", company.as_uuid());
                let payload = json!({
                    "reviewer":reviewer.as_uuid(),"command_key":choice_key,"revision":revision,
                    "artifact":artifact,"choice":choice,"feedback":"","data":{},"content_level":0
                });
                assert_eq!(router.submit(&path,None,payload.clone()).await.0, StatusCode::UNAUTHORIZED);
                let mut excess = payload.clone();
                excess["content_level"] = json!(9);
                assert_ne!(router.submit(&path,Some(source.actor.user_id()),excess).await.0,StatusCode::OK);
                let response = router.submit(&path,Some(source.actor.user_id()),payload.clone()).await;
                assert_eq!(response.0,StatusCode::OK,"{}",response.1);
                assert_eq!(response.1["replayed"], false);
                let replay = router.submit(&path,Some(source.actor.user_id()),payload).await;
                assert_eq!(replay.0,StatusCode::OK,"{}",replay.1);
                assert_eq!(replay.1["replayed"], true);
            }
            let recorded: (Uuid, Option<Uuid>, Option<Uuid>, String) = sqlx::query_as(
                "SELECT receipt.author_principal_id,receipt.operator_user_id,receipt.eval_run_id,decision.choice
                 FROM workflow_decisions AS decision JOIN sandbox_control_receipts AS receipt
                 ON (receipt.company_id,receipt.id)=(decision.company_id,decision.sandbox_control_id)
                 WHERE decision.company_id=$1 AND decision.id=$2",
            ).bind(company.as_uuid()).bind(decision).fetch_one(pool).await.unwrap();
            assert_eq!(recorded, (reviewer.as_uuid(), eval_run.is_none().then(|| source.actor.user_id()), eval_run, choice.to_owned()));
            let delivered_notices: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM workflow_decision_reviewers
                 WHERE company_id=$1 AND decision_id=$2 AND notice_event_id IS NOT NULL",
            ).bind(company.as_uuid()).bind(decision).fetch_one(pool).await.unwrap();
            assert_eq!(delivered_notices, 0);
            loop {
                let (run_state, reply_state, delivery_id): (String, Option<String>, Option<Uuid>) = sqlx::query_as(
                    "SELECT run.state,release.state,release.delivery_id FROM workflow_runs AS run
                     LEFT JOIN channel_reply_decisions AS release ON (release.company_id,release.run_id)=(run.company_id,run.id)
                     WHERE run.company_id=$1 AND run.id=$2",
                ).bind(company.as_uuid()).bind(run).fetch_one(pool).await.unwrap();
                if choice == "reject" && run_state == "failed" {
                    assert_ne!(reply_state.as_deref(), Some("published"));
                    assert!(delivery_id.is_none());
                    break;
                }
                if let Some(state) = reply_state && matches!(state.as_str(),"published"|"suppressed"|"failed") {
                    assert_eq!(choice,"approve");
                    assert_eq!(state,"published");
                    assert!(delivery_id.is_none());
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        }
    }).await;
    stop.cancel();
    for (_, worker) in workers {
        worker.await.unwrap()
    }
    result.expect("controlled final replies publish locally");
}

#[tokio::test]
async fn sandbox_attempt_installed_hosted_agent_calls_the_local_desk_with_exact_seats() {
    Box::pin(verify_installed_hosted_agent_call()).await;
}

async fn verify_installed_hosted_agent_call() {
    use crate::adapters::persistence::{
        department::tests::blueprint_carried::{indented, schedulable},
        test_support::{insert_root_member, own_database, thread_use_cases},
    };
    use crate::application::services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER};
    use crate::application::workflow::{
        channel_reply::{ChannelReplies, ConfigureChannelReply, ConfigureResponder},
        message_admission::{MessageAdmissions, MessageIntentWorkerId},
        sandbox_control::{
            EvalAttemptControl, SandboxController, SandboxFixtureScope, SandboxFixtureStore,
            SandboxInject, inject,
        },
        triggers::MessageTriggerInput,
    };
    use crate::domain::workflow::{ExecutionId, RunId, WorkflowBindingId};
    use crate::entities::{address::AddressTarget, company_member::CompanyAccessRole};
    use crate::infra::workflow::WorkflowEngine;
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    let Some(database) = own_database().await else {
        return;
    };
    let pool = &database.pool;
    let source = Source::create(pool).await;
    let p = source.service.blueprint.persistence.clone();
    let mut seats = Vec::new();
    for _ in 0..3 {
        let user = Uuid::new_v4();
        let name = format!("call-seat-{}", user.simple());
        sqlx::query(
            "INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())",
        )
        .bind(user)
        .bind(&name)
        .bind(format!("{name}@example.test"))
        .execute(pool)
        .await
        .unwrap();
        let principal = insert_root_member(
            pool,
            source.company,
            user,
            CompanyAccessRole::Admin,
            AccessLevel::MAX,
        )
        .await;
        let address: String = sqlx::query_scalar("SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary")
            .bind(source.company.as_uuid()).bind(principal.as_uuid()).fetch_one(pool).await.unwrap();
        seats.push((principal, address));
    }
    let [
        (original_author, author_slug),
        (original_caller, caller_slug),
        (original_responder, responder_slug),
    ] = <[_; 3]>::try_from(seats).unwrap();
    let root: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit)
         VALUES($1,$2,$3,'fixture-key-never-routed',ARRAY[$4],true)",
    ).bind(source.company.as_uuid()).bind(source.root.as_uuid()).bind(SCRIPTED_PROVIDER)
        .bind(SCRIPTED_MODEL).execute(pool).await.unwrap();
    let caller_workflow = Uuid::new_v4();
    let responder_workflow = Uuid::new_v4();
    let mut caller: serde_json::Value = serde_json::from_str(
        &crate::application::workflow::registry::example("agent.run")
            .unwrap()
            .source,
    )
    .unwrap();
    caller["input_schema"] = MessageTriggerInput::schema();
    caller["workflow_id"] = json!(caller_workflow.to_string());
    caller["steps"]["start"]["with"]["agent"] = json!({"literal":"attempt-caller"});
    let caller_source = indented(&serde_json::to_string_pretty(&caller).unwrap(), 8);
    let response_source = indented(&schedulable(responder_workflow, "An answer."), 8);
    let blueprint = format!(
        "format_version: 1\nunit:\n  slug: {root}\n  agents:\n    - slug: attempt-caller\n      name: Attempt caller\n      model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}\n      tools: [{{builtin: channel.call}}]\n  procedures:\n    - id: {caller_workflow}\n      title: Call a local desk\n      source: |\n{caller_source}    - id: {responder_workflow}\n      title: Return a local result\n      source: |\n{response_source}  desks:\n    - slug: local-caller\n      name: Caller\n      access: public\n      bindings:\n        - procedure: {{id: {caller_workflow}}}\n          run_as: {caller_slug}\n    - slug: local-responder\n      name: Responder\n      access: public\n      bindings:\n        - procedure: {{id: {responder_workflow}}}\n          run_as: {responder_slug}\n  rooms: [{{slug: caller-authors, name: Authors, roster: [{author_slug}]}}]\n"
    );
    reference_cost::apply_document(&source, source.root, &blueprint, "real-call-source").await;
    let (destination, responder): (Uuid, Uuid) = sqlx::query_as(
        "SELECT binding.channel_id,binding.id FROM workflow_bindings AS binding
         JOIN addresses AS address ON (address.company_id,address.channel_id)=(binding.company_id,binding.channel_id)
         WHERE binding.company_id=$1 AND address.slug='local-responder'",
    ).bind(source.company.as_uuid()).fetch_one(pool).await.unwrap();
    let responder = WorkflowBindingId::new(responder);
    let current = crate::adapters::persistence::workflow::provisioning::binding_state_on(
        &mut pool.begin().await.unwrap(),
        source.company,
        responder,
    )
    .await
    .unwrap();
    let contract = crate::application::workflow::channel_reply::examples::response_examples()
        .remove(0)
        .contract;
    p.configure_channel_reply(ConfigureChannelReply {
        company: source.company,
        target: AddressTarget::Desk(destination),
        actor: source.actor,
        expected: None,
        responder: Some(ConfigureResponder {
            binding: responder,
            expected_binding_revision: current.revision,
            contract,
        }),
        approval_policy: None,
    })
    .await
    .unwrap();
    let clone = source
        .service
        .clone_setup(source.command("real-call-candidate"))
        .await
        .unwrap();
    let frozen = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox: clone.company,
            actor: source.actor,
        })
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: eval,
            snapshot_digest: frozen,
            label: "Real installed call".to_owned(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let company = attempt.company;
    let mapped = |original| {
        attempt
            .manifest
            .standins
            .iter()
            .find(|seat| seat.source_principal == original)
            .unwrap()
            .local_principal
    };
    let (author, caller, responder) = (
        mapped(original_author),
        mapped(original_caller),
        mapped(original_responder),
    );
    let native: (Uuid, Uuid, i64) = sqlx::query_as(
        "SELECT revision.agent_id,revision.id,
                (SELECT count(*) FROM agent_binding_grants WHERE company_id=revision.company_id AND agent_id=revision.agent_id AND revoked_at IS NULL)
         FROM agent_active_revisions AS active JOIN agent_revisions AS revision
           ON (revision.company_id,revision.agent_id,revision.id)=(active.company_id,active.agent_id,active.revision_id)
         WHERE active.company_id=$1",
    ).bind(company.as_uuid()).fetch_one(pool).await.unwrap();
    assert_eq!(
        native.2, 1,
        "installed hosted revision has the current channel-call grant"
    );
    let destinations: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT slug::text,channel_id FROM addresses WHERE company_id=$1 AND slug IN ('local-caller','local-responder') ORDER BY slug",
    ).bind(company.as_uuid()).fetch_all(pool).await.unwrap();
    let origin = destinations[0].1;
    let destination = destinations[1].1;
    let capability = EvalAttemptControl::for_fixture(company, eval);
    let input = inject(
        &p,
        &thread_use_cases(&p, "agents.test"),
        SandboxController::Attempt(&capability),
        SandboxInject {
            company,
            target: AddressTarget::Desk(origin),
            author,
            target_thread_id: None,
            reply_to: None,
            subject: Some("Attempt call".to_owned()),
            body: "Ask the local desk".to_owned(),
            content_level: AccessLevel::PUBLIC,
            mentions: vec![],
            key: IdempotencyKey::parse("actual-attempt-call").unwrap(),
        },
    )
    .await
    .unwrap();
    assert!(input.accepted);
    let engine = WorkflowEngine::for_tests(p.clone());
    let messages = MessageAdmissions::new(p.clone(), engine.services().service(), p.clone());
    let mut claimed = messages
        .claim(MessageIntentWorkerId(Uuid::new_v4()), 8)
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    messages.process(claimed.pop().unwrap()).await.unwrap();
    let (run, execution): (Uuid, Uuid) = sqlx::query_as(
        "SELECT run.id,execution.id FROM workflow_runs AS run JOIN workflow_executions AS execution
           ON execution.company_id=run.company_id AND execution.run_id=run.id AND execution.step_id='start'
         WHERE run.company_id=$1 AND run.channel_id=$2",
    ).bind(company.as_uuid()).bind(origin).fetch_one(pool).await.unwrap();
    p.attach_model_script(
        SandboxController::Attempt(&capability),
        SandboxFixtureScope {
            company,
            run: RunId::new(run),
            execution: ExecutionId::new(execution),
            level: AccessLevel::PUBLIC,
        },
        json!({"turns":[{"kind":"tool_calls","calls":[{"tool":"channel__call","arguments":{
        "channel_id":destination,"content":{"body":"Answer this call"}}}]},
        {"kind":"text","text":"\"The installed desk answered\""}]}),
    )
    .await
    .unwrap();
    let stop = CancellationToken::new();
    let workers = engine.spawn(&stop);
    let completed = tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            let state: String =
                sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
                    .bind(company.as_uuid())
                    .bind(run)
                    .fetch_one(pool)
                    .await
                    .unwrap();
            if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                break state;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await;
    stop.cancel();
    for (_, worker) in workers {
        worker.await.unwrap()
    }
    assert_eq!(completed.unwrap(), "succeeded");
    let record: (Uuid, Uuid, Uuid, Uuid, bool, bool, String) = sqlx::query_as(
        "SELECT receipt.author_principal_id,parent.actor_standin_principal_id,child.actor_standin_principal_id,receipt.eval_run_id,
            call.sandbox_control_id=parent.origin_sandbox_control_id AND call.sandbox_control_id=child.origin_sandbox_control_id,
            call.run_as_standin_membership_id=child.actor_standin_membership_id, child.state
         FROM workflow_channel_calls AS call JOIN workflow_runs AS child ON (child.company_id,child.id)=(call.company_id,call.child_run_id)
         JOIN workflow_runs AS parent ON (parent.company_id,parent.id)=(call.company_id,call.run_id)
         JOIN sandbox_control_receipts AS receipt ON (receipt.company_id,receipt.id)=(call.company_id,call.sandbox_control_id)
         WHERE parent.company_id=$1 AND parent.id=$2",
    ).bind(company.as_uuid()).bind(run).fetch_one(pool).await.unwrap();
    assert_eq!(
        record,
        (
            author.as_uuid(),
            caller.as_uuid(),
            responder.as_uuid(),
            eval,
            true,
            true,
            "succeeded".to_owned()
        )
    );
    let output: serde_json::Value = sqlx::query_scalar(
        "SELECT committed_output FROM workflow_executions WHERE company_id=$1 AND id=$2",
    )
    .bind(company.as_uuid())
    .bind(execution)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(output, json!("The installed desk answered"));
}

#[tokio::test]
async fn sandbox_snapshot_instantiate_retains_old_projection_after_ordinary_sandbox_edit() {
    Box::pin(verify_snapshot_after_ordinary_edit()).await;
}

async fn verify_snapshot_after_ordinary_edit() {
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let unrelated = Source::create(&pool).await;
    let clone = source
        .service
        .clone_setup(source.command("snapshot-before-edit"))
        .await
        .unwrap();
    let freeze = || FreezeSandboxSetup {
        source: source.company,
        sandbox: clone.company,
        actor: source.actor,
    };
    let first = source.service.freeze(freeze()).await.unwrap();
    let (root, slug): (Uuid, String) =
        sqlx::query_as("SELECT id,slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(clone.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    let editor = Source {
        company: clone.company,
        root: DepartmentId::new(root),
        actor: source.actor,
        service: source.service.clone(),
    };
    reference_cost::apply_document(
        &editor,
        editor.root,
        &format!("format_version: 1\nunit: {{slug: {slug}, charter: New local setup}}\n"),
        "snapshot-ordinary-edit",
    )
    .await;
    let second = source.service.freeze(freeze()).await.unwrap();
    assert_ne!(first, second);
    assert!(matches!(
        source
            .service
            .freeze(FreezeSandboxSetup {
                actor: unrelated.actor,
                ..freeze()
            })
            .await,
        Err(AppError::NotFound(_))
    ));
    let eval = Uuid::new_v4();
    let instantiate = || InstantiateAttemptSetup {
        source: source.company,
        actor: source.actor,
        eval_run: eval,
        snapshot_digest: first.clone(),
        label: "Frozen before edit".to_owned(),
        ttl: chrono::Duration::minutes(10),
    };
    assert!(matches!(
        source
            .service
            .instantiate(InstantiateAttemptSetup {
                source: unrelated.company,
                actor: unrelated.actor,
                ..instantiate()
            })
            .await,
        Err(AppError::NotFound(_))
    ));
    let attempt = source.service.instantiate(instantiate()).await.unwrap();
    let charter: Option<String> =
        sqlx::query_scalar("SELECT charter FROM departments WHERE company_id=$1 AND is_root")
            .bind(attempt.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_ne!(charter.as_deref(), Some("New local setup"));
    let capability = crate::application::workflow::sandbox_control::EvalAttemptControl::for_fixture(
        attempt.company,
        eval,
    );
    assert_eq!(
        captured_attempt_digest(&source, attempt.company, &capability)
            .await
            .unwrap(),
        first
    );
    assert_eq!(source.service.freeze(freeze()).await.unwrap(), second);
}

#[tokio::test]
async fn sandbox_clone_stubs_preserves_pending_google_origin_without_google_or_live_selectors() {
    Box::pin(verify_pending_google_stub()).await;
}

async fn verify_pending_google_stub() {
    use crate::{
        application::integrations::manifests::GMAIL_MCP_ENDPOINT,
        domain::integrations::AppId,
        entities::{
            mcp::{McpAuth, McpEndpoint},
            value_objects::McpConnectionSlug,
        },
        use_cases::mcp::{McpConnectionWrite, McpPersistence},
    };
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let p = &source.service.blueprint.persistence;
    let write = McpConnectionWrite {
        slug: McpConnectionSlug::new("pending-gmail"),
        endpoint: McpEndpoint::try_from(GMAIL_MCP_ENDPOINT.to_owned()).unwrap(),
        enabled: false,
        auth: McpAuth::None,
        discovered_tools: Vec::new(),
        tool_grants: Vec::new(),
    };
    assert!(
        p.create_mcp_connection(
            source.company.as_uuid(),
            source.root.as_uuid(),
            write.clone()
        )
        .await
        .is_err()
    );
    let registered = p
        .create_google_mcp_connection(
            source.actor.user_id(),
            source.company.as_uuid(),
            source.root.as_uuid(),
            AppId::parse("gmail_mcp-read_only").unwrap(),
            write,
        )
        .await
        .unwrap();
    let clone = source
        .service
        .clone_setup(source.command("pending-google-stub"))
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
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: Uuid::new_v4(),
            snapshot_digest: digest,
            label: "Pending Google attempt".to_owned(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let proof = "SELECT connection.id,stub.source_connection_id,
             connection.endpoint_url=$2 AND NOT connection.enabled AND connection.sandbox_integration_stub
             AND connection.auth_type='none' AND NOT connection.google_discovery_started
             AND num_nonnulls(connection.google_app_id,connection.google_setup_phase,connection.google_proposal_id,
               connection.integration_account_id,connection.integration_grant_id,connection.integration_authorization,
               connection.integration_grant_revision)=0 AND connection.discovery_json='[]'::jsonb
             AND NOT EXISTS (SELECT 1 FROM workflow_mcp_operations AS operation
               WHERE (operation.company_id,operation.connection_id)=(connection.company_id,connection.id))
             AND NOT EXISTS (SELECT 1 FROM company_mcp_credentials AS credential
               WHERE (credential.company_id,credential.connection_id)=(connection.company_id,connection.id))
         FROM company_mcp_connections AS connection JOIN sandbox_connection_stubs AS stub
           ON (stub.company_id,stub.connection_id)=(connection.company_id,connection.id)
         WHERE connection.company_id=$1 AND connection.slug='pending-gmail' AND stub.kind='mcp'";
    let mut ids = Vec::new();
    for tenant in [clone.company, attempt.company] {
        let (id, original, inert): (Uuid, Uuid, bool) = sqlx::query_as(proof)
            .bind(tenant.as_uuid())
            .bind(GMAIL_MCP_ENDPOINT)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(original, registered.id);
        assert_ne!(id, original);
        assert!(inert);
        ids.push(id);
    }
    assert_ne!(ids[0], ids[1]);
    let phase: String = sqlx::query_scalar(
        "SELECT google_setup_phase FROM company_mcp_connections WHERE company_id=$1 AND id=$2",
    )
    .bind(source.company.as_uuid())
    .bind(registered.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(phase, "pending");
}

#[tokio::test]
async fn sandbox_clone_principals_inherited_unit_lead_seats_stay_distinct_from_the_operator() {
    Box::pin(verify_unit_lead_seat()).await;
}

async fn verify_unit_lead_seat() {
    use crate::adapters::persistence::{
        department::tests::blueprint_carried::{indented, schedulable},
        test_support::insert_root_member,
    };
    use crate::entities::company_member::CompanyAccessRole;

    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let user = Uuid::new_v4();
    let label = format!("setup-lead-{}", user.simple());
    sqlx::query("INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())")
        .bind(user)
        .bind(&label)
        .bind(format!("{label}@example.test"))
        .execute(&pool)
        .await
        .unwrap();
    let principal = insert_root_member(
        &pool,
        source.company,
        user,
        CompanyAccessRole::Member,
        AccessLevel::MAX,
    )
    .await;
    let address: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
    )
    .bind(source.company.as_uuid())
    .bind(principal.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let root: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    reference_cost::apply_document(
        &source, source.root,
        &format!("format_version: 1\nunit:\n  slug: {root}\n  units:\n    - slug: setup-lead-team\n      name: Lead team\n      members: [{address}]\n      roles: {{lead: {address}}}\n      units: [{{slug: setup-lead-child, name: Lead child}}]\n"),
        "source-lead-and-child",
    ).await;
    let child: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id=$1 AND slug='setup-lead-child'",
    )
    .bind(source.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let workflow = Uuid::new_v4();
    let body = indented(&schedulable(workflow, "Lead setup."), 8);
    reference_cost::apply_document(
        &source, DepartmentId::new(child),
        &format!("format_version: 1\nunit:\n  slug: setup-lead-child\n  procedures:\n    - id: {workflow}\n      title: Lead setup\n      source: |\n{body}  desks:\n    - slug: setup-lead-desk\n      name: Lead desk\n      access: public\n      bindings:\n        - procedure: {{id: {workflow}}}\n          run_as: {address}\n"),
        "source-lead-child-binding",
    ).await;
    let clone = source
        .service
        .clone_setup(source.command("clone-inherited-lead"))
        .await
        .unwrap();
    let local = clone
        .manifest
        .standins
        .iter()
        .find(|standin| standin.source_principal == principal)
        .unwrap()
        .local_principal
        .as_uuid();
    let row: (Option<Uuid>, Uuid, i16, bool) = sqlx::query_as(
        "SELECT config.run_as_user_id,config.run_as_standin_principal_id,member.access_level::smallint,
                EXISTS (SELECT 1 FROM department_roles AS role JOIN departments AS unit
                 ON (unit.company_id,unit.id)=(role.company_id,role.department_id)
                 WHERE role.company_id=binding.company_id AND role.principal_id=member.principal_id
                   AND role.role='lead' AND unit.slug='setup-lead-team')
         FROM workflow_bindings AS binding
         JOIN workflow_binding_revisions AS config ON (config.company_id,config.binding_id,config.revision)=
              (binding.company_id,binding.id,binding.configuration_revision)
         JOIN department_members AS member ON (member.company_id,member.id)=
              (config.company_id,config.run_as_standin_membership_id)
         JOIN addresses AS desk ON (desk.company_id,desk.channel_id)=(binding.company_id,binding.channel_id)
         WHERE binding.company_id=$1 AND desk.slug='setup-lead-desk' AND binding.active",
    ).bind(clone.company.as_uuid()).fetch_one(&pool).await.unwrap();
    assert_eq!(row, (None, local, AccessLevel::MAX.as_i16(), true));
    assert!(
        clone
            .manifest
            .omissions
            .iter()
            .all(|omission| omission.object != "setup-lead-desk")
    );
}

#[tokio::test]
async fn sandbox_clone_bounds_refuses_oversize_skill_assets_before_install() {
    Box::pin(verify_attachment_budget()).await;
}

async fn verify_attachment_budget() {
    use crate::{
        application::use_cases::skill::{SkillManagementPersistence, SkillWrite},
        entities::{
            creation::CreationProvenance,
            skill_bundle::{MAX_SKILL_FILE_BYTES, SkillFile},
        },
    };
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let files = vec![
        SkillFile::from_bytes(
            "one.txt".to_owned(),
            &vec![b'a'; MAX_SKILL_FILE_BYTES],
            false,
        )
        .unwrap(),
        SkillFile::from_bytes(
            "two.txt".to_owned(),
            &vec![b'b'; MAX_SKILL_FILE_BYTES],
            false,
        )
        .unwrap(),
    ];
    let skills_at_budget = document::MAX_ATTACHMENT_BYTES / (MAX_SKILL_FILE_BYTES * files.len());
    assert_eq!(
        skills_at_budget,
        crate::application::blueprint::parse::MAX_SKILLS
    );
    let samples = skills_at_budget + 1;
    for index in 0..samples {
        source
            .service
            .blueprint
            .persistence
            .create_company(
                source.actor.user_id(),
                source.company.as_uuid(),
                source.root.as_uuid(),
                SkillWrite {
                    slug: format!("large-skill-{index}"),
                    name: format!("Large skill {index}"),
                    description: "Attachment cap fixture".to_owned(),
                    instructions: "Review the attachment.".to_owned(),
                    access_level: Some(AccessLevel::PUBLIC),
                    files: Some(files.clone()),
                    required_tools: None,
                    created_by: Some(CreationProvenance::user(source.actor.user_id())),
                },
            )
            .await
            .unwrap();
    }
    let refused = source
        .service
        .clone_setup(source.command("attachments-over-bound"))
        .await
        .unwrap_err();
    assert!(
        matches!(refused, AppError::BadRequest(reason) if reason.contains("skills") && reason.contains("64"))
    );
    let committed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sandbox_companies WHERE source_company_id=$1)
              OR EXISTS(SELECT 1 FROM sandbox_setup_installs WHERE source_company_id=$1)",
    )
    .bind(source.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(!committed);
}

#[tokio::test]
async fn sandbox_snapshot_installs_only_declared_memory_seeds_from_current_operators() {
    Box::pin(verify_declared_memory_seeds()).await;
}

async fn verify_declared_memory_seeds() {
    use crate::{
        adapters::persistence::test_support::{insert_root_member, thread_use_cases},
        application::{
            memory::MemoryDetail,
            ports::sandbox_setup::DeclareSandboxMemorySeed,
            workflow::sandbox_control::{
                EvalAttemptControl, SandboxController, SandboxInject, inject,
            },
        },
        entities::{address::AddressTarget, company_member::CompanyAccessRole},
        use_cases::company_invite::{CompanyInvitePersistence, RemoveCompanyMember},
    };
    let Some(pool) = test_pool().await else {
        return;
    };
    let source = Source::create(&pool).await;
    let p = &source.service.blueprint.persistence;
    let admin_user = Uuid::new_v4();
    let label = format!("seed-operator-{}", admin_user.simple());
    sqlx::query("INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())")
        .bind(admin_user)
        .bind(&label)
        .bind(format!("{label}@example.test"))
        .execute(&pool)
        .await
        .unwrap();
    let original = insert_root_member(
        &pool,
        source.company,
        admin_user,
        CompanyAccessRole::Admin,
        AccessLevel::MAX,
    )
    .await;
    let address: String = sqlx::query_scalar(
        "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
    )
    .bind(source.company.as_uuid())
    .bind(original.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let root_slug: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(&pool)
            .await
            .unwrap();
    reference_cost::apply_document(
        &source, source.root,
        &format!("format_version: 1\nunit:\n  slug: {root_slug}\n  desks: [{{slug: seed-noise, name: Seed noise, access: public}}]\n  rooms: [{{slug: seed-authors, name: Authors, roster: [{address}]}}]\n"),
        "seed-source-desk",
    ).await;
    let sandbox = source
        .service
        .clone_setup(source.command("seed-candidate"))
        .await
        .unwrap();
    let root = company::root_on(&mut pool.acquire().await.unwrap(), sandbox.company)
        .await
        .unwrap();
    let other = WorkflowActor::authenticated(admin_user).unwrap();
    let item_id = Uuid::new_v4();
    let instant = chrono::Utc::now();
    let declaration = |actor, key: &str, body: &str| DeclareSandboxMemorySeed {
        source: source.company,
        sandbox: sandbox.company,
        actor,
        unit: root,
        key: IdempotencyKey::parse(key).unwrap(),
        level: AccessLevel::PUBLIC,
        exposed_level: AccessLevel::PUBLIC,
        items: vec![MemoryDetail {
            observation_id: item_id,
            title: "Synthetic seed".to_owned(),
            body: body.to_owned(),
            kind: "fact".to_owned(),
            occurred_at: instant,
            access_level: 0,
            revision: 1,
            content_sha256: document::asset_digest(body.as_bytes()),
        }],
    };
    assert!(matches!(
        source
            .service
            .declare_memory_seed(declaration(other, "second", "Synthetic only"))
            .await,
        Err(AppError::NotFound(_))
    ));
    crate::adapters::persistence::company::sandbox::enter_operator(
        p,
        admin_user,
        sandbox.company.as_uuid(),
    )
    .await
    .unwrap();
    let creator_digest = source
        .service
        .declare_memory_seed(declaration(
            source.actor,
            "creator",
            "Creator synthetic seed",
        ))
        .await
        .unwrap();
    let digest = source
        .service
        .declare_memory_seed(declaration(other, "second", "Synthetic only"))
        .await
        .unwrap();
    assert_ne!(creator_digest, digest);
    assert_eq!(
        source
            .service
            .declare_memory_seed(declaration(other, "second", "Synthetic only"))
            .await
            .unwrap(),
        digest
    );
    assert!(matches!(
        source
            .service
            .declare_memory_seed(declaration(other, "second", "Different fixture"))
            .await,
        Err(AppError::Conflict(_))
    ));
    let mut above = declaration(other, "too-high", "Synthetic only");
    above.level = AccessLevel::L2;
    assert!(matches!(
        source.service.declare_memory_seed(above).await,
        Err(AppError::RequestAboveLevel { .. })
    ));
    let evidence: (Uuid, String, Vec<u8>) = sqlx::query_as(
        "SELECT seed.declared_by,member.role,seed.result FROM sandbox_setup_memory_seeds AS seed
         JOIN LATERAL membership_of(seed.declared_by,seed.company_id) AS member ON true
         WHERE seed.company_id=$1 AND seed.key='second' AND seed.digest=$2",
    )
    .bind(sandbox.company.as_uuid())
    .bind(&digest)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((evidence.0, evidence.1.as_str()), (admin_user, "admin"));
    let raw = "INSERT INTO sandbox_setup_memory_seeds(company_id,source_company_id,unit_id,key,content_level,digest,result,declared_by)
         SELECT company_id,source_company_id,unit_id,'raw-guard',content_level,digest,result,declared_by
         FROM sandbox_setup_memory_seeds WHERE company_id=$1 AND key='second'";
    let mut probe = pool.begin().await.unwrap();
    sqlx::query(raw)
        .bind(sandbox.company.as_uuid())
        .execute(&mut *probe)
        .await
        .unwrap();
    probe.rollback().await.unwrap();

    let standin = sandbox
        .manifest
        .standins
        .iter()
        .find(|standin| standin.source_principal == original)
        .unwrap()
        .local_principal;
    let desk: Uuid = sqlx::query_scalar(
        "SELECT channel_id FROM addresses WHERE company_id=$1 AND slug='seed-noise'",
    )
    .bind(sandbox.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    let noise = inject(
        p,
        &thread_use_cases(p, "agents.test"),
        SandboxController::Operator(source.actor),
        SandboxInject {
            company: sandbox.company,
            target: AddressTarget::Desk(desk),
            author: standin,
            target_thread_id: None,
            reply_to: None,
            subject: Some("Runtime noise".into()),
            body: "Noise outside the frozen setup".into(),
            content_level: AccessLevel::PUBLIC,
            mentions: Vec::new(),
            key: IdempotencyKey::parse("seed-source-runtime").unwrap(),
        },
    )
    .await
    .unwrap();
    assert!(noise.accepted);
    let freeze = || FreezeSandboxSetup {
        source: source.company,
        sandbox: sandbox.company,
        actor: source.actor,
    };
    let first = source.service.freeze(freeze()).await.unwrap();
    let eval = Uuid::new_v4();
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: eval,
            snapshot_digest: first.clone(),
            label: "Seed attempt".into(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let restored: (Vec<u8>, Option<Uuid>, String) = sqlx::query_as(
        "SELECT result,declared_by,restored_snapshot_digest FROM sandbox_setup_memory_seeds
         WHERE company_id=$1 AND key='second' AND digest=$2",
    )
    .bind(attempt.company.as_uuid())
    .bind(&digest)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(restored, (evidence.2.clone(), None, first.clone()));
    assert!(
        attempt
            .manifest
            .objects
            .iter()
            .any(|entry| entry.kind == "synthetic memory seed"
                && entry.logical_name == "second"
                && entry.class == crate::application::ports::sandbox_setup::SetupClass::CloneOnly)
    );
    let no_history: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM threads WHERE company_id=$1)
          AND NOT EXISTS(SELECT 1 FROM sandbox_control_receipts WHERE company_id=$1)
          AND NOT EXISTS(SELECT 1 FROM sandbox_effect_fixtures WHERE company_id=$1)",
    )
    .bind(attempt.company.as_uuid())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(no_history);
    assert_eq!(
        captured_attempt_digest(
            &source,
            attempt.company,
            &EvalAttemptControl::for_fixture(attempt.company, eval)
        )
        .await
        .unwrap(),
        first
    );

    p.remove_member(RemoveCompanyMember {
        actor_id: source.actor.user_id(),
        company_id: source.company.as_uuid(),
        member_user_id: admin_user,
    })
    .await
    .unwrap();
    let stale_local: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM root_membership_fact($1,$2)) AND NOT EXISTS(SELECT 1 FROM membership_of($1,$2))")
        .bind(admin_user).bind(sandbox.company.as_uuid()).fetch_one(&pool).await.unwrap();
    assert!(stale_local);
    for key in ["second", "new-after-revocation"] {
        assert!(matches!(
            source
                .service
                .declare_memory_seed(declaration(other, key, "Synthetic only"))
                .await,
            Err(AppError::NotFound(_))
        ));
    }
    let denied = sqlx::query(raw)
        .bind(sandbox.company.as_uuid())
        .execute(&pool)
        .await
        .unwrap_err();
    assert_eq!(
        denied
            .as_database_error()
            .and_then(|error| error.constraint()),
        Some("sandbox_setup_memory_seed_scope")
    );
    let after: (i64, Vec<u8>, Uuid, i16) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM sandbox_setup_memory_seeds WHERE company_id=$1),seed.result,seed.declared_by,sandbox.access_level_ceiling::smallint
         FROM sandbox_setup_memory_seeds AS seed JOIN sandbox_companies AS sandbox ON sandbox.company_id=seed.company_id
         WHERE seed.company_id=$1 AND seed.key='second' AND seed.digest=$2",
    ).bind(sandbox.company.as_uuid()).bind(&digest).fetch_one(&pool).await.unwrap();
    assert_eq!(after, (2, evidence.2, admin_user, 0));
    assert_eq!(
        source
            .service
            .declare_memory_seed(declaration(
                source.actor,
                "creator",
                "Creator synthetic seed"
            ))
            .await
            .unwrap(),
        creator_digest
    );
}

#[tokio::test]
async fn sandbox_snapshot_installs_declared_seed_used_by_actual_local_memory_load() {
    Box::pin(verify_restored_memory_seed_dispatch()).await;
}

async fn verify_restored_memory_seed_dispatch() {
    use crate::{
        adapters::{
            memory_service::MemoryServiceHttp, persistence::test_support::insert_root_member,
        },
        application::{
            memory::{MemoryDetail, MemorySettingsStore},
            ports::sandbox_setup::DeclareSandboxMemorySeed,
            workflow::{
                RelatedAssociation, RelatedChannelId,
                activation::{ActivationRequest, WorkflowActivation, WorkflowJobId},
                lifecycle::{
                    BindingTarget, ConfigureBinding, DefinitionTarget, DraftContent, PublishDraft,
                    SaveDraft, SetBindingActivity,
                },
                sandbox_control::{
                    EvalAttemptControl, SandboxController, SandboxFixtureScope,
                    SandboxFixtureStore, SandboxScheduleFire,
                },
            },
        },
        domain::workflow::{
            DraftRevision, ExecutionId, RunId, VersionId, WorkflowBindingId, WorkflowId,
        },
        entities::{
            company_member::CompanyAccessRole,
            schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite},
        },
        infra::{
            memory_config::{MemoryServiceConfig, ProvisionerToken},
            workflow::WorkflowEngine,
        },
        use_cases::schedule::SchedulePersistence,
    };
    use serde_json::json;
    use std::{sync::Arc, time::Duration};
    use tokio_util::sync::CancellationToken;

    let Some(database) = crate::adapters::persistence::test_support::own_database().await else {
        return;
    };
    let pool = &database.pool;
    let mut source = Source::create(pool).await;
    let p = source.service.blueprint.persistence.clone();
    let deployment =
        crate::adapters::persistence::workflow::provisioning::ProvisioningDeployment::new(
            crate::adapters::persistence::test_support::shipped_catalogue(),
            crate::infra::workflow::UNHANDLED_STEP_KINDS,
            "agents.test",
        )
        .with_suite_hold();
    source.service = PostgresSandboxSetup::new(
        PostgresBlueprintApply::new(p.clone(), deployment),
        SpamScanning::Available,
    );
    let socket = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let memory = MemoryServiceConfig {
        base_url: format!("http://{}", socket.local_addr().unwrap()),
        provisioner: ProvisionerToken::parse(secrecy::SecretString::from(concat!(
            "msk_adm_0190f1a2b3c44d5e8f9a0b1c2d3e4f50_",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        )))
        .unwrap(),
        request_timeout: Duration::from_secs(1),
        recall_deadline: Duration::from_millis(500),
        interactive_in_flight: 1,
        background_in_flight: 1,
    };
    p.enable_memory(
        source.company,
        source.actor,
        0,
        memory.provisioner.credential_id(),
    )
    .await
    .unwrap();
    let client = Arc::new(MemoryServiceHttp::new(&memory).unwrap());
    let engine = WorkflowEngine::for_tests(p.clone()).with_memory(
        client.clone(),
        client,
        memory.provisioner.credential_id(),
        1,
    );
    let services = engine.services();
    let root_slug: String =
        sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND is_root")
            .bind(source.company.as_uuid())
            .fetch_one(pool)
            .await
            .unwrap();
    reference_cost::apply_document(&source,source.root,
        &format!("format_version: 1\nunit:\n  slug: {root_slug}\n  desks: [{{slug: seed-memory-desk, name: Memory fixture, access: public}}]\n  units: [{{slug: seed-other-unit, name: Other unit}}]\n"),
        "seed-memory-setup").await;
    let desk: Uuid = sqlx::query_scalar(
        "SELECT channel_id FROM addresses WHERE company_id=$1 AND slug='seed-memory-desk'",
    )
    .bind(source.company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let user = Uuid::new_v4();
    let name = format!("seed-runner-{}", user.simple());
    sqlx::query("INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())")
        .bind(user)
        .bind(&name)
        .bind(format!("{name}@example.test"))
        .execute(pool)
        .await
        .unwrap();
    insert_root_member(
        pool,
        source.company,
        user,
        CompanyAccessRole::Admin,
        AccessLevel::MAX,
    )
    .await;
    let seat = WorkflowActor::authenticated(user).unwrap();
    let workflow = WorkflowId::new(Uuid::new_v4());
    let mut definition: serde_json::Value = serde_json::from_str(
        &crate::application::workflow::registry::example("memory.load")
            .unwrap()
            .source,
    )
    .unwrap();
    definition["workflow_id"] = json!(workflow.as_uuid());
    let body = crate::adapters::persistence::department::tests::blueprint_carried::indented(
        &definition.to_string(),
        8,
    );
    let document = format!(
        "format_version: 1\nunit:\n  slug: {root_slug}\n  procedures:\n    - id: {}\n      title: Controlled memory load\n      source: |\n{body}",
        workflow.as_uuid(),
    );
    let ordinary = reference_cost::production_blueprints(&source)
        .preview(
            source.actor.user_id(),
            source.company.as_uuid(),
            source.root,
            document.as_bytes(),
            crate::application::blueprint::Encoding::Yaml,
        )
        .await
        .unwrap();
    assert!(ordinary.plan_digest.is_none());
    assert!(format!("{:?}", ordinary.refusals).contains("memory.load"));
    let target = DefinitionTarget {
        company: source.company,
        actor: source.actor,
        workflow,
    };
    let definitions = services.definitions(vec![], vec![]);
    definitions
        .save(SaveDraft {
            target,
            expected: None,
            content: DraftContent {
                title: "Controlled memory load".into(),
                description: String::new(),
                source: definition.to_string(),
            },
        })
        .await
        .unwrap();
    let version = VersionId::new(Uuid::new_v4());
    definitions
        .publish(PublishDraft {
            target,
            expected: DraftRevision::new(1).unwrap(),
            version,
            key: IdempotencyKey::parse("production-memory-load").unwrap(),
            practice_moves: Vec::new(),
        })
        .await
        .unwrap();
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let binding_target = BindingTarget {
        company: source.company,
        actor: source.actor,
        binding,
    };
    let bindings = services.bindings();
    let configured = bindings
        .configure(ConfigureBinding {
            target: binding_target,
            expected: None,
            association: RelatedAssociation::Channel(RelatedChannelId::new(desk)),
            version,
            params: json!({}),
            resources: Default::default(),
            run_as: Some(seat),
            message_trigger: None,
            escalation: None,
        })
        .await
        .unwrap();
    bindings
        .activate(SetBindingActivity {
            target: binding_target,
            expected: configured.revision,
        })
        .await
        .unwrap();
    SchedulePersistence::create(
        &p,
        seat,
        source.company,
        desk,
        ScheduleWrite {
            name: "Declared memory load".into(),
            schedule_type: ScheduleType::Interval,
            interval_seconds: Some(3600),
            scheduled_at: None,
            timezone: ScheduleTimezone::utc(),
            binding_id: binding.as_uuid(),
            enabled: true,
        },
    )
    .await
    .unwrap();
    let clone = source
        .service
        .clone_setup(source.command("seed-memory-candidate"))
        .await
        .unwrap();
    let root = company::root_on(&mut pool.acquire().await.unwrap(), clone.company)
        .await
        .unwrap();
    let other: Uuid = sqlx::query_scalar(
        "SELECT id FROM departments WHERE company_id=$1 AND slug='seed-other-unit'",
    )
    .bind(clone.company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let seed_id = Uuid::new_v4();
    for (unit, key) in [
        (root, "memory-seed"),
        (DepartmentId::new(other), "other-unit"),
    ] {
        source
            .service
            .declare_memory_seed(DeclareSandboxMemorySeed {
                source: source.company,
                sandbox: clone.company,
                actor: source.actor,
                unit,
                key: IdempotencyKey::parse(key).unwrap(),
                level: AccessLevel::PUBLIC,
                exposed_level: AccessLevel::PUBLIC,
                items: vec![MemoryDetail {
                    observation_id: seed_id,
                    kind: "fact".into(),
                    title: "Local memory".into(),
                    body: "Declared synthetic memory".into(),
                    occurred_at: chrono::Utc::now(),
                    access_level: 0,
                    revision: 1,
                    content_sha256: document::asset_digest(b"Declared synthetic memory"),
                }],
            })
            .await
            .unwrap();
    }
    let snapshot = source
        .service
        .freeze(FreezeSandboxSetup {
            source: source.company,
            sandbox: clone.company,
            actor: source.actor,
        })
        .await
        .unwrap();
    let eval = Uuid::new_v4();
    let attempt = source
        .service
        .instantiate(InstantiateAttemptSetup {
            source: source.company,
            actor: source.actor,
            eval_run: eval,
            snapshot_digest: snapshot,
            label: "Seed execution".into(),
            ttl: chrono::Duration::minutes(10),
        })
        .await
        .unwrap();
    let company = attempt.company;
    let capability = EvalAttemptControl::for_fixture(company, eval);
    let controller = || SandboxController::Attempt(&capability);
    let schedule: Uuid = sqlx::query_scalar(
        "SELECT id FROM channel_schedules WHERE company_id=$1 AND name='Declared memory load'",
    )
    .bind(company.as_uuid())
    .fetch_one(pool)
    .await
    .unwrap();
    let occurrence = services
        .fire_sandbox_schedule(
            controller(),
            &SandboxScheduleFire {
                company,
                schedule,
                key: IdempotencyKey::parse("first-declared-memory-load").unwrap(),
            },
        )
        .await
        .unwrap();
    let (run,execution,job): (Uuid,Uuid,Uuid) = sqlx::query_as(
        "SELECT occurrence.run_id,execution.id,job.id FROM schedule_runs AS occurrence
         JOIN workflow_executions AS execution ON (execution.company_id,execution.run_id)=(occurrence.company_id,occurrence.run_id)
         JOIN background_tasks AS job ON (job.company_id,job.workflow_execution_id)=(execution.company_id,execution.id)
         WHERE occurrence.company_id=$1 AND occurrence.id=$2",
    ).bind(company.as_uuid()).bind(occurrence).fetch_one(pool).await.unwrap();
    let scope = SandboxFixtureScope {
        company,
        run: RunId::new(run),
        execution: ExecutionId::new(execution),
        level: AccessLevel::PUBLIC,
    };
    p.activate(ActivationRequest {
        company,
        run: scope.run,
        execution: scope.execution,
        job: WorkflowJobId(job),
    })
    .await
    .unwrap();
    let key = IdempotencyKey::parse("memory-seed").unwrap();
    let wrong = IdempotencyKey::parse("other-unit").unwrap();
    let unrelated = EvalAttemptControl::for_fixture(company, Uuid::new_v4());
    assert!(matches!(
        p.attach_declared_memory_seed(SandboxController::Attempt(&unrelated), scope, &key)
            .await,
        Err(AppError::NotFound(_))
    ));
    assert!(matches!(
        p.attach_declared_memory_seed(controller(), scope, &wrong)
            .await,
        Err(AppError::NotFound(_))
    ));
    p.attach_declared_memory_seed(controller(), scope, &key)
        .await
        .unwrap();
    p.attach_declared_memory_seed(controller(), scope, &key)
        .await
        .unwrap();
    let stop = CancellationToken::new();
    let workers = engine.spawn(&stop);
    let state = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let state: String =
                sqlx::query_scalar("SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2")
                    .bind(company.as_uuid())
                    .bind(run)
                    .fetch_one(pool)
                    .await
                    .unwrap();
            if matches!(state.as_str(), "succeeded" | "failed" | "cancelled") {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    stop.cancel();
    for (_, worker) in workers {
        worker.await.unwrap();
    }
    assert_eq!(state.unwrap(), "succeeded");
    let captured: (serde_json::Value, String) = sqlx::query_as(
        "SELECT payload->'result',payload->>'outcome' FROM sandbox_intercepted_effects
         WHERE company_id=$1 AND source_execution_id=$2 AND kind='memory' AND operation='memory.load'",
    ).bind(company.as_uuid()).bind(execution).fetch_one(pool).await.unwrap();
    assert_eq!(captured.0["items"][0]["id"], json!(seed_id));
    assert_eq!(
        captured.0["items"][0]["content"],
        "Declared synthetic memory"
    );
    assert_eq!(captured.1, "fixture");
    assert!(
        tokio::time::timeout(Duration::from_millis(50), socket.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sandbox_attempt_installed_managed_learning_reviews_an_actual_local_signal() {
    Box::pin(installed_learning::verify()).await;
}

mod installed_learning {
    use super::*;
    use crate::{
        adapters::persistence::test_support::{insert_root_member, own_database},
        application::{
            learning::{ConfigureLearningPass, LearningPersistence, SetDepartmentMode},
            workflow::{
                activation::{ActivationRequest, WorkflowJobId},
                lease::{LeasePolicy, WorkflowWorkerId},
                polling::{PollCandidate, PollPolicy, PollWork},
                sandbox_control::{
                    EvalAttemptControl, SandboxController, SandboxDecision, SandboxDecisionStore,
                    SandboxFixtureScope, SandboxFixtureStore, SandboxScheduleFire,
                },
                worker::WorkflowWorker,
            },
        },
        domain::workflow::{ExecutionId, RunId},
        entities::{
            company_member::CompanyAccessRole,
            learning::{LearningMode, LearningSignalAuthor},
            transport::PrincipalId,
        },
        infra::workflow::WorkflowEngine,
    };
    use serde_json::json;
    use std::time::Duration;
    use tokio_util::sync::CancellationToken;

    async fn manager(pool: &PgPool, company: CompanyId) -> (Uuid, PrincipalId, String) {
        let user = Uuid::new_v4();
        let name = format!("learning-seat-{}", user.simple());
        sqlx::query(
            "INSERT INTO users (id,username,email,email_verified_at) VALUES($1,$2,$3,now())",
        )
        .bind(user)
        .bind(&name)
        .bind(format!("{name}@example.test"))
        .execute(pool)
        .await
        .unwrap();
        let principal = insert_root_member(
            pool,
            company,
            user,
            CompanyAccessRole::Admin,
            AccessLevel::MAX,
        )
        .await;
        let address: String = sqlx::query_scalar(
            "SELECT slug::text FROM addresses WHERE company_id=$1 AND principal_id=$2 AND is_primary",
        ).bind(company.as_uuid()).bind(principal.as_uuid()).fetch_one(pool).await.unwrap();
        (user, principal, address)
    }

    async fn configure_source(pool: &PgPool, source: &Source, manager: Uuid, seat: &str) {
        use crate::adapters::persistence::department::tests::blueprint_carried::indented;
        use crate::application::services::test_support::{SCRIPTED_MODEL, SCRIPTED_PROVIDER};
        let root: String = sqlx::query_scalar(
            "SELECT slug::text FROM departments WHERE company_id=$1 AND is_root",
        )
        .bind(source.company.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
        sqlx::query("INSERT INTO company_model_connections(company_id,unit_id,provider,api_key,models,default_for_unit)
                    VALUES($1,$2,$3,'learning-source-fixture',ARRAY[$4],true)")
            .bind(source.company.as_uuid()).bind(source.root.as_uuid()).bind(SCRIPTED_PROVIDER)
            .bind(SCRIPTED_MODEL).execute(pool).await.unwrap();
        let workflow = Uuid::new_v4();
        let mut definition: serde_json::Value = serde_json::from_str(
            &crate::application::workflow::registry::example("data.map")
                .unwrap()
                .source,
        )
        .unwrap();
        definition["workflow_id"] = json!(workflow);
        let body = indented(&definition.to_string(), 8);
        let yaml = format!(
            "format_version: 1\nunit:\n  slug: {root}\n  agents:\n    - slug: setup-analyst\n      name: Setup analyst\n      model: {{provider: {SCRIPTED_PROVIDER}, model: {SCRIPTED_MODEL}}}\n  procedures:\n    - id: {workflow}\n      title: Learning evidence source\n      source: |\n{body}  desks:\n    - slug: setup-learning\n      name: Learning evidence\n      access: members\n      bindings:\n        - procedure: {{id: {workflow}}}\n          run_as: {seat}\n          schedules: [{{name: Evidence source, every: 3600, timezone: UTC}}]\n"
        );
        reference_cost::apply_document(source, source.root, &yaml, "managed-learning-source").await;
        let analyst: Uuid = sqlx::query_scalar(
            "SELECT id FROM agents WHERE company_id=$1 AND slug='setup-analyst'",
        )
        .bind(source.company.as_uuid())
        .fetch_one(pool)
        .await
        .unwrap();
        let p = &source.service.blueprint.persistence;
        p.configure_pass(
            manager,
            source.company,
            source.root,
            ConfigureLearningPass {
                interval_seconds: None,
                analyst_agent_id: Some(analyst),
            },
        )
        .await
        .unwrap();
        p.set_department_mode(
            manager,
            source.company,
            source.root,
            SetDepartmentMode {
                mode: LearningMode::Review,
                expected_revision: 0,
                reason: "Enable reviewed setup learning".into(),
            },
        )
        .await
        .unwrap();
    }

    struct Runtime<'a> {
        company: CompanyId,
        pool: &'a PgPool,
        persistence: &'a PostgresPersistence,
        engine: &'a WorkflowEngine,
        capability: EvalAttemptControl,
    }

    impl Runtime<'_> {
        fn controller(&self) -> SandboxController<'_> {
            SandboxController::Attempt(&self.capability)
        }

        async fn fire(&self, schedule: Uuid, key: &str) -> RunId {
            let occurrence = self
                .engine
                .services()
                .fire_sandbox_schedule(
                    self.controller(),
                    &SandboxScheduleFire {
                        company: self.company,
                        schedule,
                        key: IdempotencyKey::parse(key).unwrap(),
                    },
                )
                .await
                .unwrap();
            let id: Uuid = sqlx::query_scalar(
                "SELECT run_id FROM schedule_runs WHERE company_id=$1 AND id=$2",
            )
            .bind(self.company.as_uuid())
            .bind(occurrence)
            .fetch_one(self.pool)
            .await
            .unwrap();
            RunId::new(id)
        }

        async fn drive(
            &self,
            run: RunId,
            stop_step: Option<&str>,
            stop_state: &str,
        ) -> Option<ExecutionId> {
            let worker = WorkflowWorker {
                port: self.persistence,
                handler: self.engine.handler(),
                notices: None,
                worker: WorkflowWorkerId(Uuid::new_v4()),
                lease: LeasePolicy::new(Duration::from_secs(30)).unwrap(),
                poll: PollPolicy::new(Duration::from_millis(50), 8).unwrap(),
                active_jobs: None,
                monitoring: None,
            };
            for _ in 0..10 {
                let state: String = sqlx::query_scalar(
                    "SELECT state FROM workflow_runs WHERE company_id=$1 AND id=$2",
                )
                .bind(self.company.as_uuid())
                .bind(run.as_uuid())
                .fetch_one(self.pool)
                .await
                .unwrap();
                if state == stop_state {
                    return None;
                }
                assert!(!matches!(state.as_str(), "failed" | "cancelled"));
                let job: (String, Uuid, Uuid) = sqlx::query_as(
                    "SELECT execution.step_id,execution.id,job.id FROM workflow_executions AS execution
                     JOIN background_tasks AS job ON (job.company_id,job.workflow_execution_id)=(execution.company_id,execution.id)
                     WHERE execution.company_id=$1 AND execution.run_id=$2 AND execution.completed_at IS NULL
                     ORDER BY execution.activation DESC LIMIT 1",
                ).bind(self.company.as_uuid()).bind(run.as_uuid()).fetch_one(self.pool).await.unwrap();
                let execution = ExecutionId::new(job.1);
                if stop_step.is_some_and(|step| step == job.0) {
                    return Some(execution);
                }
                worker
                    .process(
                        PollCandidate {
                            work: PollWork::Job,
                            scope: ActivationRequest {
                                company: self.company,
                                run,
                                execution,
                                job: WorkflowJobId(job.2),
                            },
                        },
                        &CancellationToken::new(),
                    )
                    .await
                    .unwrap();
            }
            panic!("expected learning run transition did not occur");
        }
    }

    pub(super) async fn verify() {
        let Some(database) = own_database().await else {
            return;
        };
        let pool = &database.pool;
        let source = Source::create(pool).await;
        let (manager_id, manager_original, manager_address) = manager(pool, source.company).await;
        let (_, reviewer_original, _) = manager(pool, source.company).await;
        configure_source(pool, &source, manager_id, &manager_address).await;
        let clone = source
            .service
            .clone_setup(source.command("managed-learning"))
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
        let eval = Uuid::new_v4();
        let attempt = source
            .service
            .instantiate(InstantiateAttemptSetup {
                source: source.company,
                actor: source.actor,
                eval_run: eval,
                snapshot_digest: digest,
                label: "Reviewed learning exercise".into(),
                ttl: chrono::Duration::minutes(10),
            })
            .await
            .unwrap();
        let company = attempt.company;
        let p = &source.service.blueprint.persistence;
        let engine = WorkflowEngine::for_tests(p.clone());
        let runtime = Runtime {
            company,
            pool,
            persistence: p,
            engine: &engine,
            capability: EvalAttemptControl::for_fixture(company, eval),
        };
        let (department, pass_schedule, analyst, active, seat, reviewer): (Uuid,Uuid,Uuid,Uuid,Uuid,Uuid) = sqlx::query_as(
            "SELECT unit.id,unit.learning_pass_schedule_id,unit.learning_analyst_agent_id,active.revision_id,
                    configuration.run_as_standin_principal_id,reviewer.principal_id
             FROM departments AS unit
             JOIN agent_active_revisions AS active ON (active.company_id,active.agent_id)=(unit.company_id,unit.learning_analyst_agent_id)
             JOIN workflow_bindings AS binding ON (binding.company_id,binding.id)=(unit.company_id,unit.learning_pass_binding_id)
             JOIN workflow_binding_revisions AS configuration ON (configuration.company_id,configuration.binding_id,configuration.revision)=
                 (binding.company_id,binding.id,binding.configuration_revision)
             JOIN sandbox_standins AS runner ON (runner.company_id,runner.principal_id)=(unit.company_id,configuration.run_as_standin_principal_id)
             JOIN sandbox_standins AS reviewer ON reviewer.company_id=unit.company_id AND reviewer.source_principal_id=$3
             WHERE unit.company_id=$1 AND unit.is_root AND unit.learning_mode='review' AND runner.source_principal_id=$2",
        ).bind(company.as_uuid()).bind(manager_original.as_uuid()).bind(reviewer_original.as_uuid()).fetch_one(pool).await.unwrap();
        assert_ne!(seat, reviewer);
        use crate::application::services::test_support::{
            register_scripted_agent_base_url, scripted_llm,
        };
        let external = scripted_llm(Vec::new()).await;
        register_scripted_agent_base_url(analyst, &external.base_url);
        let (evidence_schedule,desk):(Uuid,Uuid) = sqlx::query_as(
            "SELECT id,channel_id FROM channel_schedules WHERE company_id=$1 AND name='Evidence source'",
        ).bind(company.as_uuid()).fetch_one(pool).await.unwrap();
        let evidence = runtime.fire(evidence_schedule, "learning-evidence").await;
        runtime.drive(evidence, None, "succeeded").await;
        let signal = Uuid::new_v4();
        sqlx::query("INSERT INTO learning_signals(company_id,id,department_id,channel_id,run_id,kind,text,reason,author,external,access_level,state,scope_hint)
                     VALUES($1,$2,$3,$4,$5,'suggestion','Synthetic setup evidence','Controlled example',$6,false,0,'pending','department')")
            .bind(company.as_uuid()).bind(signal).bind(department).bind(desk).bind(evidence.as_uuid())
            .bind(serde_json::to_value(LearningSignalAuthor::system()).unwrap()).execute(pool).await.unwrap();
        let pass = runtime.fire(pass_schedule, "learning-installed-pass").await;
        let propose = runtime
            .drive(pass, Some("propose"), "succeeded")
            .await
            .unwrap();
        let change = json!({"op":"add","scope":{"kind":"department","department_id":department},
            "kind":"rule","text":"Keep the local setup evidence","level":0,"sources":[signal],"rationale":"Record the controlled exercise"});
        let proposal = json!({"choice":"propose_changes","data":{"changes":[change],"folds":[],"handled":[],"notes":[]}});
        p.attach_model_script(
            runtime.controller(),
            SandboxFixtureScope {
                company,
                run: pass,
                execution: propose,
                level: AccessLevel::PUBLIC,
            },
            json!({"turns":[{"kind":"text","text":proposal.to_string()}]}),
        )
        .await
        .unwrap();
        runtime.drive(pass, None, "waiting").await;
        let (decision, revision, artifact):(Uuid,i64,String) = sqlx::query_as(
            "SELECT id,revision,proposal_digest FROM workflow_decisions WHERE company_id=$1 AND run_id=$2 AND submitted_at IS NULL AND subject_kind='business'",
        ).bind(company.as_uuid()).bind(pass.as_uuid()).fetch_one(pool).await.unwrap();
        let accepted = p
            .submit_sandbox_decision(
                runtime.controller(),
                SandboxDecision {
                    company,
                    decision: crate::application::workflow::decisions::DecisionId(decision),
                    reviewer: PrincipalId::new(reviewer),
                    key: crate::application::workflow::decisions::DecisionCommandKey::parse(
                        "approve-installed-learning",
                    )
                    .unwrap(),
                    revision,
                    artifact,
                    choice: "approve".into(),
                    feedback: String::new(),
                    data: json!({"items":[change],"folds":[]}),
                    content_level: AccessLevel::PUBLIC,
                },
            )
            .await
            .unwrap();
        assert!(accepted.successor.is_some());
        runtime.drive(pass, None, "succeeded").await;
        let outcome:(Uuid,Uuid,bool) = sqlx::query_as(
            "SELECT run.actor_standin_principal_id,receipt.author_principal_id,
                    EXISTS(SELECT 1 FROM sandbox_intercepted_effects WHERE company_id=$1 AND source_execution_id=$4 AND kind='model')
             FROM learnings AS learning JOIN workflow_runs AS run ON (run.company_id,run.id)=(learning.company_id,learning.pass_run_id)
             JOIN workflow_decisions AS decision ON (decision.company_id,decision.id)=(learning.company_id,learning.decision_id)
             JOIN sandbox_control_receipts AS receipt ON (receipt.company_id,receipt.id)=(decision.company_id,decision.sandbox_control_id)
             WHERE learning.company_id=$1 AND run.id=$2 AND decision.id=$3 AND learning.text='Keep the local setup evidence'",
        ).bind(company.as_uuid()).bind(pass.as_uuid()).bind(decision).bind(propose.as_uuid()).fetch_one(pool).await.unwrap();
        assert_eq!(outcome, (seat, reviewer, true));
        let pinned: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM run_dependency_manifests AS run
            JOIN agent_manifest_revisions AS agent ON (agent.company_id,agent.manifest_id)=(run.company_id,run.manifest_id)
            WHERE run.company_id=$1 AND run.run_id=$2 AND agent.agent_id=$3 AND agent.revision_id=$4)")
            .bind(company.as_uuid()).bind(pass.as_uuid()).bind(analyst).bind(active).fetch_one(pool).await.unwrap();
        assert!(pinned);
        assert_eq!(external.finish().await.unwrap(), 0);
    }
}
