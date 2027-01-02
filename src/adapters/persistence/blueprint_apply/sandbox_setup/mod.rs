//! Authorized clone, freeze and attempt setup under the shared Blueprint installer.
use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
    time::Instant,
};

use async_trait::async_trait;
use sqlx::{PgConnection, Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    adapters::persistence::company::{self, SandboxBindingSetup, sandbox::BindingSetupAuthority},
    app_error::{AppError, AppResult},
    application::{
        blueprint::{
            canonical,
            document::{Blueprint, UnitSpec},
            plan,
        },
        ports::{
            blueprint::{ApplyCommand, ApplyOrigin, ApplyRefusal, PlanInputs},
            department::DepartmentScope,
            sandbox::CreateSandbox,
            sandbox_setup::{
                CloneCompanySetup, CloneManifest, DeclareSandboxMemorySeed, FreezeSandboxSetup,
                InstantiateAttemptSetup, SandboxSetup, SandboxSetupResult,
            },
        },
        use_cases::agent::SpamScanning,
        workflow::WorkflowActor,
    },
    domain::workflow::CompanyId,
    entities::{
        access_level::AccessLevel, company::SandboxKind, department::DepartmentId,
        value_objects::DepartmentSlug,
    },
};

use self::document::{Capture, SetupDocument};
use super::{Bound, Context, Hold, PostgresBlueprintApply, record, run_on};

pub(super) mod assets;
mod attempt;
#[cfg(test)]
pub(in crate::adapters::persistence) use attempt::{
    ATTEMPT_ABORT_SETTLING, ATTEMPT_KEY_WAIT, ATTEMPT_QUEUE_WAIT, ATTEMPT_WRITE_START,
    AttemptAbortSettlement,
};
pub(super) mod binding_setup;
pub(super) mod capture;
#[cfg(test)]
mod cost;
pub(super) mod document;
mod learning;
mod mapping;
pub(super) mod responders;
mod seeds;
mod stubs;
pub(super) mod workflow_graph;
pub(in crate::adapters::persistence) use seeds::verify as verify_memory_seed;
pub(in crate::adapters::persistence) use workflow_graph::SetupToolSelection;
#[cfg(test)]
mod tests;

pub(super) async fn eligible_seat_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    principal: crate::entities::transport::PrincipalId,
    association: crate::application::workflow::RelatedAssociation,
) -> AppResult<bool> {
    match crate::adapters::persistence::workflow::check_sandbox_binding_seat_on(
        tx,
        company,
        principal,
        association,
    )
    .await
    {
        Ok(_) => Ok(true),
        Err(AppError::NotFound(_) | AppError::Forbidden(_)) => Ok(false),
        Err(error) => Err(error),
    }
}

pub(super) struct ApplySetup<'a> {
    pub authority: &'a BindingSetupAuthority,
    pub attachments: HashMap<String, assets::SetupAttachments>,
    pub agents: &'a BTreeMap<String, Option<document::ActiveAgent>>,
    pub workflow_graph: &'a workflow_graph::Graph,
    pub bindings: BTreeMap<(String, u8, String), binding_setup::BindingDetails>,
    pub people:
        HashMap<crate::entities::transport::PrincipalId, crate::entities::transport::PrincipalId>,
}

/// The configured setup owner issues all handles for a mounted application.
pub(crate) struct SandboxSetupOwner {
    blueprint: PostgresBlueprintApply,
    admission: Arc<tokio::sync::Semaphore>,
}

impl SandboxSetupOwner {
    pub(crate) fn new(blueprint: PostgresBlueprintApply) -> Self {
        let pool_size = blueprint.persistence.pool().options().get_max_connections();
        let limit = pool_size.saturating_sub(2).clamp(1, 2) as usize;
        Self {
            blueprint,
            admission: Arc::new(tokio::sync::Semaphore::new(limit)),
        }
    }

    pub(crate) fn service(&self, spam: SpamScanning) -> PostgresSandboxSetup {
        PostgresSandboxSetup {
            blueprint: self.blueprint.clone(),
            admission: Arc::clone(&self.admission),
            spam,
        }
    }
}

#[derive(Clone)]
pub struct PostgresSandboxSetup {
    blueprint: PostgresBlueprintApply,
    admission: Arc<tokio::sync::Semaphore>,
    spam: SpamScanning,
}

#[cfg(test)]
impl PostgresSandboxSetup {
    pub(crate) fn new(blueprint: PostgresBlueprintApply, spam: SpamScanning) -> Self {
        SandboxSetupOwner::new(blueprint).service(spam)
    }
}

#[derive(sqlx::FromRow)]
struct Installation {
    company_id: Option<Uuid>,
    result_company_id: Uuid,
    fingerprint: String,
    base_digest: String,
    manifest: Json<CloneManifest>,
    ceiling: i16,
}

struct InstallRequest<'a> {
    command: CreateSandbox,
    key: &'a str,
    fingerprint: String,
    snapshot: Option<&'a str>,
    eval_run: Option<Uuid>,
}

struct PreparedInstall {
    capture: Capture,
    attachments: Vec<assets::SetupAttachments>,
}

impl PreparedInstall {
    fn new(mut capture: Capture) -> AppResult<Self> {
        let encoded = capture.assets.remove("skills");
        let attachments = assets::decode::<assets::SetupAttachments>(encoded.as_ref())?;
        assets::validate_attachments(&attachments)?;
        Ok(Self {
            capture,
            attachments,
        })
    }
}

async fn stored_install(
    db: &mut PgConnection,
    source: CompanyId,
    key: &str,
) -> AppResult<Option<Installation>> {
    sqlx::query_as(
        "SELECT CASE WHEN setup.status='ready' AND setup.expires_at>clock_timestamp()
                         THEN install.company_id END AS company_id,install.result_company_id,install.fingerprint,
                         install.base_digest,install.manifest,install.ceiling::smallint
                    FROM sandbox_setup_installs AS install LEFT JOIN sandbox_companies AS setup
                      ON (setup.company_id,setup.source_company_id)=(install.company_id,install.source_company_id)
                    WHERE install.source_company_id=$1 AND install.request_key=$2",
    )
    .bind(source.as_uuid())
    .bind(key)
    .fetch_optional(db)
    .await
    .map_err(Into::into)
}

impl Installation {
    fn result(self, limit: AccessLevel, replay: Option<&str>) -> AppResult<SandboxSetupResult> {
        if self.company_id != Some(self.result_company_id) || self.ceiling > limit.as_i16() {
            return Err(capture::missing());
        }
        if replay.is_some_and(|expected| self.fingerprint != expected) {
            return Err(AppError::Conflict(
                "This setup request key belongs to a different request".into(),
            ));
        }
        Ok(SandboxSetupResult {
            company: CompanyId::new(self.result_company_id),
            base_blueprint_digest: self.base_digest,
            manifest: self.manifest.0,
            replayed: replay.is_some(),
        })
    }
}

fn ceiling(level: i16) -> AppResult<AccessLevel> {
    AccessLevel::try_from(level).map_err(|_| document::invalid("invalid content ceiling"))
}

async fn begin_write(tx: &mut Transaction<'_, Postgres>) -> AppResult<()> {
    sqlx::query("SELECT set_config('lock_timeout','5000ms',true),set_config('statement_timeout','5000ms',true)")
        .execute(&mut **tx).await?;
    Ok(())
}

#[async_trait]
impl SandboxSetup for PostgresSandboxSetup {
    async fn can_clone(
        &self,
        source: CompanyId,
        root: DepartmentId,
        actor: WorkflowActor,
    ) -> AppResult<bool> {
        let mut db = self.blueprint.persistence.pool().acquire().await?;
        let permitted: bool = sqlx::query_scalar(
            "SELECT public.company_is_production($1) AND EXISTS(
               SELECT 1 FROM departments WHERE company_id=$1 AND id=$2 AND is_root
             ) AND EXISTS(SELECT 1 FROM membership_of($3,$1) WHERE role IN ('owner','admin'))",
        )
        .bind(source.as_uuid())
        .bind(root.as_uuid())
        .bind(actor.user_id())
        .fetch_one(&mut *db)
        .await?;
        Ok(permitted)
    }

    async fn clone_setup(&self, mut command: CloneCompanySetup) -> AppResult<SandboxSetupResult> {
        command.knowledge.sort_unstable();
        command.knowledge.dedup();
        let pool = self.blueprint.persistence.pool();
        let mut read = pool.begin().await?;
        capture::begin_read(&mut read).await?;
        capture::source_level(&mut read, command.source, command.actor).await?;
        if company::root_on(&mut read, command.source).await? != command.root {
            return Err(capture::missing());
        }
        let key = format!(
            "clone:{}",
            document::asset_digest(command.key.as_str().as_bytes())
        );
        let fingerprint = canonical::digest_of(&(
            command.root.as_uuid(),
            command.actor.user_id(),
            command.label.trim(),
            command.ttl.num_milliseconds(),
            &command.knowledge,
        ))?;
        if stored_install(&mut read, command.source, &key)
            .await?
            .is_some()
        {
            read.rollback().await?;
            let mut tx = pool.begin().await?;
            begin_write(&mut tx).await?;
            let allowed = capture::lock_source(&mut tx, command.source, command.actor).await?;
            let result = stored_install(&mut tx, command.source, &key)
                .await?
                .ok_or_else(capture::missing)?;
            tx.rollback().await?;
            return result.result(allowed, Some(&fingerprint));
        }
        let captured = capture::production(
            &mut read,
            &self.blueprint.templates,
            command.source,
            command.root,
            command.actor,
            &command.knowledge,
            false,
        )
        .await?;
        read.rollback().await?;
        let bytes = captured.bytes()?;
        let prepared = PreparedInstall::new(captured);
        let mut tx = pool.begin().await?;
        begin_write(&mut tx).await?;
        let allowed = capture::lock_source(&mut tx, command.source, command.actor).await?;
        if let Some(record) = stored_install(&mut tx, command.source, &key).await? {
            tx.rollback().await?;
            return record.result(allowed, Some(&fingerprint));
        }
        let current = capture::production(
            &mut tx,
            &self.blueprint.templates,
            command.source,
            command.root,
            command.actor,
            &command.knowledge,
            true,
        )
        .await?;
        if current.bytes()? != bytes {
            return Err(AppError::Conflict(
                "The source setup changed. Clone it again to capture the current setup.".into(),
            ));
        }
        let prepared = prepared?;
        let request = InstallRequest {
            key: &key,
            fingerprint,
            snapshot: None,
            eval_run: None,
            command: CreateSandbox {
                source: command.source,
                creator: command.actor.user_id(),
                kind: SandboxKind::Interactive,
                label: command.label,
                ttl: command.ttl,
                ceiling: ceiling(prepared.capture.document.ceiling)?,
            },
        };
        let installed = Box::pin(self.install(&mut tx, &request, prepared, None)).await?;
        tx.commit().await?;
        Ok(installed)
    }

    async fn manifest(
        &self,
        source: CompanyId,
        sandbox: CompanyId,
        actor: WorkflowActor,
    ) -> AppResult<SandboxSetupResult> {
        let pool = self.blueprint.persistence.pool();
        let mut tx = pool.begin().await?;
        begin_write(&mut tx).await?;
        let allowed = capture::lock_source(&mut tx, source, actor).await?;
        let record = sqlx::query_as::<_, Installation>(
            "SELECT install.company_id,install.result_company_id,install.fingerprint,install.base_digest,install.manifest,install.ceiling::smallint
             FROM sandbox_setup_installs AS install JOIN sandbox_companies AS setup
               ON (setup.company_id,setup.source_company_id)=(install.company_id,install.source_company_id)
             WHERE setup.source_company_id=$1 AND setup.company_id=$2 AND setup.kind='eval_sandbox'
               AND setup.status='ready' AND setup.expires_at>clock_timestamp()",
        ).bind(source.as_uuid()).bind(sandbox.as_uuid()).fetch_optional(&mut *tx).await?.ok_or_else(capture::missing)?;
        let result = record.result(allowed, None)?;
        tx.rollback().await?;
        Ok(result)
    }

    async fn declare_memory_seed(&self, command: DeclareSandboxMemorySeed) -> AppResult<String> {
        let mut tx = self.blueprint.persistence.pool().begin().await?;
        begin_write(&mut tx).await?;
        let digest = seeds::declare(&mut tx, command).await?;
        tx.commit().await?;
        Ok(digest)
    }

    async fn freeze(&self, command: FreezeSandboxSetup) -> AppResult<String> {
        let pool = self.blueprint.persistence.pool();
        let mut read = pool.begin().await?;
        capture::begin_read(&mut read).await?;
        let level = capture::source_level(&mut read, command.source, command.actor).await?;
        let captured =
            capture::sandbox(&mut read, &self.blueprint.templates, &command, level).await?;
        read.rollback().await?;
        let mut tx = pool.begin().await?;
        begin_write(&mut tx).await?;
        let current = capture::lock_source(&mut tx, command.source, command.actor).await?;
        capture::interactive_ceiling_on(&mut tx, &command, current).await?;
        let digest = write_snapshot(&mut tx, captured).await?;
        tx.commit().await?;
        Ok(digest)
    }

    async fn instantiate(&self, command: InstantiateAttemptSetup) -> AppResult<SandboxSetupResult> {
        attempt::instantiate(self, command).await
    }
}

async fn write_snapshot(tx: &mut Transaction<'_, Postgres>, capture: Capture) -> AppResult<String> {
    let source = capture.document.source;
    let bytes = capture.bytes()?;
    let digest = document::setup_digest(&bytes);
    let existing = sqlx::query(
        "INSERT INTO sandbox_setup_snapshots(source_company_id,digest,ceiling,setup_bytes)
                               VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
    )
    .bind(source.as_uuid())
    .bind(&digest)
    .bind(capture.document.ceiling)
    .bind(&bytes)
    .execute(&mut **tx)
    .await?
    .rows_affected()
        == 0;
    if existing {
        let found = read_snapshot(tx, source, &digest, ceiling(capture.document.ceiling)?).await?;
        if found.bytes()? != bytes || found.assets != capture.assets {
            return Err(document::invalid("conflicting frozen snapshot content"));
        }
    } else {
        for (kind, content) in capture.assets {
            sqlx::query("INSERT INTO sandbox_setup_assets(source_company_id,snapshot_digest,kind,content_digest,content_bytes)
                         VALUES ($1,$2,$3,$4,$5)")
                .bind(source.as_uuid()).bind(&digest).bind(kind).bind(document::asset_digest(&content)).bind(content)
                .execute(&mut **tx).await?;
        }
    }
    Ok(digest)
}

async fn read_snapshot(
    tx: &mut Transaction<'_, Postgres>,
    source: CompanyId,
    digest: &str,
    allowed: AccessLevel,
) -> AppResult<Capture> {
    let (ceiling, bytes): (i16, Vec<u8>) = sqlx::query_as(
        "SELECT ceiling::smallint,setup_bytes FROM sandbox_setup_snapshots WHERE source_company_id=$1 AND digest=$2 AND ceiling<=$3",
    ).bind(source.as_uuid()).bind(digest).bind(allowed.as_i16()).fetch_optional(&mut **tx).await?.ok_or_else(capture::missing)?;
    if bytes.len() > document::MAX_SETUP_BYTES || document::setup_digest(&bytes) != digest {
        return Err(document::invalid("invalid setup snapshot checksum"));
    }
    let document: SetupDocument = serde_json::from_slice(&bytes)
        .map_err(|_| document::invalid("unsupported setup snapshot"))?;
    if document.source != source || document.ceiling != ceiling {
        return Err(capture::missing());
    }
    let assets: BTreeMap<_, _> = sqlx::query_as::<_, (String, Vec<u8>)>(
        "SELECT kind,content_bytes FROM sandbox_setup_assets WHERE source_company_id=$1 AND snapshot_digest=$2 LIMIT $3",
    ).bind(source.as_uuid()).bind(digest).bind((document::MAX_ASSETS + 1) as i64)
        .fetch_all(&mut **tx).await?.into_iter().collect();
    let capture = Capture { document, assets };
    capture.validate()?;
    Ok(capture)
}

impl PostgresSandboxSetup {
    async fn install(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        request: &InstallRequest<'_>,
        prepared: PreparedInstall,
        attempt_hold: Option<Hold>,
    ) -> AppResult<SandboxSetupResult> {
        // Both capture paths check the snapshot and decoded skill attachments before installation.
        let mut setup = if attempt_hold.is_some() {
            SandboxBindingSetup::stage_attempt(tx, &request.command).await?
        } else {
            SandboxBindingSetup::create(tx, &request.command).await?
        };
        let company = setup.company();
        let (tx, proof) = setup.parts();
        let actor = WorkflowActor::authenticated(request.command.creator)?;
        sqlx::query("UPDATE sandbox_companies SET base_blueprint_digest=$2,setup_snapshot_digest=$3,locked_by_eval_run_id=$4 WHERE company_id=$1")
            .bind(company.as_uuid()).bind(&prepared.capture.document.base_blueprint_digest).bind(request.snapshot)
            .bind(request.eval_run).execute(&mut **tx).await?;
        let (base, manifest, original_root) = if let Some(hold) = attempt_hold {
            Box::pin(self.apply(tx, proof, company, actor, prepared, hold)).await?
        } else {
            let hold = Hold::from(Instant::now(), self.blueprint.templates.hold_limits());
            let backend = super::hold::Backend::of(tx).await?;
            match tokio::time::timeout_at(
                hold.end_instant(),
                Box::pin(self.apply(tx, proof, company, actor, prepared, hold)),
            )
            .await
            {
                Ok(result) => result?,
                Err(_) => {
                    backend
                        .stop_on(tx, self.blueprint.persistence.pool())
                        .await?;
                    return Err(attempt::deadline());
                }
            }
        };
        if let Some(hold) = attempt_hold {
            if hold.past_deadline() || !hold.bound_statements_on(setup.transaction()).await? {
                return Err(attempt::deadline());
            }
            let snapshot = request.snapshot.ok_or_else(capture::missing)?;
            let eval_run = request.eval_run.ok_or_else(capture::missing)?;
            setup.admit_staged_attempt(snapshot, eval_run).await?;
        }
        let tx = setup.transaction();
        sqlx::query("INSERT INTO sandbox_setup_installs(source_company_id,request_key,fingerprint,company_id,result_company_id,kind,base_digest,snapshot_digest,eval_run_id,ceiling,manifest,original_root_slug)
                     VALUES ($1,$2,$3,$4,$4,$5,$6,$7,$8,$9,$10,$11)")
            .bind(request.command.source.as_uuid()).bind(request.key).bind(&request.fingerprint)
            .bind(company.as_uuid()).bind(request.command.kind.company_kind().as_str()).bind(&base)
            .bind(request.snapshot).bind(request.eval_run).bind(request.command.ceiling.as_i16())
            .bind(Json(&manifest)).bind(original_root.as_str()).execute(&mut **tx).await?;
        setup.publish().await?;
        Ok(SandboxSetupResult {
            company,
            base_blueprint_digest: base,
            manifest,
            replayed: false,
        })
    }

    async fn apply(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        proof: &BindingSetupAuthority,
        company: CompanyId,
        actor: WorkflowActor,
        prepared: PreparedInstall,
        hold: Hold,
    ) -> AppResult<(String, CloneManifest, DepartmentSlug)> {
        let PreparedInstall {
            capture: mut captured,
            attachments,
        } = prepared;
        let root = company::root_on(tx, company).await?;
        let actual_slug: String =
            sqlx::query_scalar("SELECT slug::text FROM departments WHERE company_id=$1 AND id=$2")
                .bind(company.as_uuid())
                .bind(root.as_uuid())
                .fetch_one(&mut **tx)
                .await?;
        let original_root = captured.document.blueprint.unit.slug.clone();
        let mut manifest = CloneManifest {
            omissions: document::clone_omissions(&captured.document.blueprint.omitted)?,
            ..CloneManifest::default()
        };
        let standins = mapping::install_people(
            tx,
            proof,
            company,
            actor,
            root,
            &captured.document.people,
            &mut manifest,
        )
        .await?;
        if let Some(owner) = captured
            .document
            .people
            .iter()
            .find(|person| person.root_owner)
        {
            mapping::omit_owner_only_bindings(
                &mut captured.document.blueprint.unit,
                owner,
                false,
                &mut manifest,
            );
        }
        mapping::rewrite(
            &mut captured.document.blueprint,
            actual_slug.into(),
            &standins,
            &mut manifest,
        )?;
        let mut bound = Bound::default();
        let mut remaining = plan::MAX_SETUP_PLAN_COST;
        for entry in &attachments {
            if entry.has_files() {
                mapping::add_object(
                    &mut manifest,
                    "skill attachments",
                    &entry.skill,
                    crate::application::ports::sandbox_setup::SetupClass::CloneOnly,
                );
            }
            if !entry.historical.is_empty() {
                mapping::add_object(
                    &mut manifest,
                    "selected skill revisions",
                    &entry.skill,
                    crate::application::ports::sandbox_setup::SetupClass::CloneOnly,
                );
            }
        }
        let mut workflow_ids = BTreeMap::new();
        mapping::allocate_workflows(&captured.document.blueprint.unit, &mut workflow_ids);
        let version_ids = captured.document.workflow_graph.allocate(&mut workflow_ids);
        mapping::rewrite_workflows(&mut captured.document.blueprint.unit, &workflow_ids)?;
        workflow_graph::rebase_children(&mut captured.document.blueprint.unit, &version_ids)?;
        let people: HashMap<_, _> = manifest
            .standins
            .iter()
            .map(|person| (person.source_principal, person.local_principal))
            .collect();
        mapping::rebase_procedure_reviewers(&mut captured.document.blueprint.unit, &|id| {
            people
                .get(&crate::entities::transport::PrincipalId::new(id))
                .map(|person| person.as_uuid())
        })?;
        let setup = ApplySetup {
            authority: proof,
            attachments: attachments
                .into_iter()
                .map(|entry| (entry.skill.clone(), entry))
                .collect(),
            agents: &captured.document.agents,
            workflow_graph: &captured.document.workflow_graph,
            bindings: binding_setup::indexed(
                std::mem::take(&mut captured.document.bindings),
                &workflow_ids,
            ),
            people,
        };
        let mapped_addresses = standins.values().map(String::as_str).collect();
        let mut structural = captured.document.blueprint.clone();
        structural.unit = structural_unit(&structural.unit, &mapped_addresses);
        let placement = self.read_plan(tx, company, actor, root, structural).await?;
        self.run(
            tx,
            (&placement.0, &placement.1),
            &setup,
            hold,
            &mut bound,
            &mut remaining,
        )
        .await?;
        let units = mapping::units_on(tx, company).await?;
        for stub in &captured.document.stubs {
            let slug = if stub.unit == original_root {
                &captured.document.blueprint.unit.slug
            } else {
                &stub.unit
            };
            let unit = units
                .get(slug.as_str())
                .copied()
                .ok_or_else(|| document::invalid("missing stub unit mapping"))?;
            stubs::install(tx, proof, company, actor, unit, stub).await?;
            mapping::collect_stub(stub, &mut manifest);
        }
        for entry in assets::decode::<assets::KnowledgeAsset>(captured.assets.get("knowledge"))? {
            let slug = if entry.unit == original_root {
                &captured.document.blueprint.unit.slug
            } else {
                &entry.unit
            };
            let unit = units
                .get(slug.as_str())
                .copied()
                .ok_or_else(|| document::invalid("missing knowledge unit mapping"))?;
            let logical_name = entry.document.name.clone();
            let document = crate::adapters::persistence::knowledge::setup::install(
                tx,
                proof,
                company,
                actor,
                unit,
                entry.document,
            )
            .await?;
            assets::protect(tx, company, "knowledge", document).await?;
            mapping::add_object(
                &mut manifest,
                "knowledge",
                &logical_name,
                crate::application::ports::sandbox_setup::SetupClass::CloneOnly,
            );
            if let Some(omission) = manifest.omissions.iter_mut().find(|omission| {
                omission.object == entry.unit.as_str()
                    && omission.reason == "Knowledge excluded by default"
            }) {
                omission.count = omission.count.saturating_sub(1);
            }
        }
        manifest.omissions.retain(|omission| omission.count > 0);
        mapping::collect_objects(&captured.document.blueprint.unit, &mut manifest);
        let local_root = captured.document.blueprint.unit.slug.clone();
        seeds::restore(
            tx,
            proof,
            company,
            actor,
            &captured,
            (&original_root, &local_root),
            &mut manifest,
        )
        .await?;
        Box::pin(workflow_graph::install(
            tx,
            self,
            &setup,
            workflow_graph::InstallPlan {
                placement: workflow_graph::VersionPlacement {
                    company,
                    actor,
                    units: &units,
                    original_root: &original_root,
                    local_root: &local_root,
                    refused_kinds:
                        crate::application::workflow::lifecycle::RefusedStepKinds::sandbox_setup(
                            self.blueprint.templates.refused_kinds(),
                        ),
                },
                root,
                blueprint: &captured.document.blueprint,
                mapped: &version_ids,
                hold,
            },
            &mut bound,
            &mut remaining,
        ))
        .await?;
        for selection in &captured.document.workflow_graph.registrations {
            mapping::add_object(
                &mut manifest,
                "workflow tool",
                selection.name.as_str(),
                crate::application::ports::sandbox_setup::SetupClass::CloneOnly,
            );
        }
        let applied = self
            .read_plan(tx, company, actor, root, captured.document.blueprint)
            .await?;
        self.run(
            tx,
            (&applied.0, &applied.1),
            &setup,
            hold,
            &mut bound,
            &mut remaining,
        )
        .await?;
        manifest.omissions.append(&mut bound.setup_losses);
        let scope = DepartmentScope { company, actor };
        Box::pin(responders::install(
            tx,
            &setup,
            scope,
            captured.document.responders,
            &version_ids,
            &bound,
            &mut manifest,
        ))
        .await?;
        for (original, local) in workflow_ids {
            if !bound.procedures.contains_key(&local) {
                return Err(document::invalid("a planned workflow did not publish"));
            }
            if !captured
                .document
                .workflow_graph
                .versions
                .iter()
                .any(|entry| entry.pin.workflow.as_uuid() == original)
            {
                sqlx::query("INSERT INTO sandbox_setup_workflows(company_id,workflow_id,logical_workflow_id) VALUES ($1,$2,$3)")
                    .bind(company.as_uuid()).bind(local).bind(original).execute(&mut **tx).await?;
            }
        }
        for pass in captured.document.learning {
            let slug = if pass.unit == original_root {
                &local_root
            } else {
                &pass.unit
            };
            let unit = units
                .get(slug.as_str())
                .copied()
                .ok_or_else(|| document::invalid("missing learning unit mapping"))?;
            learning::install(
                tx,
                &self.blueprint.templates,
                proof,
                scope,
                unit,
                pass,
                &mut manifest,
            )
            .await?;
        }
        mapping::collect_binding_objects_on(tx, company, &bound.bindings, &mut manifest).await?;
        manifest.omissions =
            document::carry_losses(manifest.omissions, captured.document.inherited_losses);
        Ok((
            captured.document.base_blueprint_digest,
            manifest,
            original_root,
        ))
    }

    async fn read_plan(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        company: CompanyId,
        actor: WorkflowActor,
        target: DepartmentId,
        blueprint: Blueprint,
    ) -> AppResult<(ApplyCommand, PlanInputs)> {
        let scope = super::super::blueprint_plan::Scope {
            company: company.as_uuid(),
            target,
            actor: actor.user_id(),
            catalogue: self.blueprint.templates.catalogue(),
            refused_kinds: self.blueprint.templates.refused_kinds(),
            agent_origin: false,
            setup: true,
        };
        let names = plan::names(&blueprint);
        let inputs = super::super::blueprint_plan::read(tx, &scope, &names).await?;
        Ok((
            ApplyCommand {
                company,
                actor,
                target,
                blueprint,
                document_digest: String::new(),
                plan_digest: String::new(),
                key: String::new(),
                spam: self.spam,
                origin: ApplyOrigin::Person,
            },
            inputs,
        ))
    }

    async fn run(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        (command, inputs): (&ApplyCommand, &PlanInputs),
        setup: &ApplySetup<'_>,
        hold: Hold,
        bound: &mut Bound,
        remaining: &mut u32,
    ) -> AppResult<()> {
        let templates = &self.blueprint.templates;
        let plan = plan::plan_setup(&command.blueprint, inputs, templates.catalogue(), remaining)?
            .map_err(|refusals| {
                AppError::BadRequest(format!("Blueprint setup refused: {refusals:?}"))
            })?;
        let context = Context {
            templates,
            command,
            inputs,
            application: Uuid::new_v4(),
            hold,
            setup: Some(setup),
        };
        record::set_operation_on(tx, &context.application.to_string()).await?;
        run_on(tx, &context, &plan, bound)
            .await?
            .map_err(|refusal| match refusal {
                ApplyRefusal::Operation { error, .. } => error,
                ApplyRefusal::Deadline => {
                    document::invalid("the setup exceeded the installation hold")
                }
                _ => document::invalid("the Blueprint setup plan changed"),
            })
    }
}

/// Commit the unit tree and mapped human managers to the creating transaction before resolving
/// binding seats. The shared planner handles any agent-dependent roles in the remaining plan.
fn structural_unit(
    unit: &UnitSpec,
    mapped_addresses: &std::collections::HashSet<&str>,
) -> UnitSpec {
    use crate::application::blueprint::document::{Holder, RolesSpec, SponsorsSpec};

    let mapped_holder = |holder: Option<&Holder>| {
        holder
            .filter(|holder| {
                holder
                    .0
                    .as_ref()
                    .is_some_and(|slug| mapped_addresses.contains(slug.as_str()))
            })
            .cloned()
    };
    let mut structure = UnitSpec::new(unit.slug.clone());
    structure.name = unit.name.clone();
    structure.description = unit.description.clone();
    structure.kind = unit.kind;
    structure.target_date = unit.target_date;
    structure.charter = unit.charter.clone();
    structure.members = unit.members.as_ref().map(|members| {
        members
            .iter()
            .filter(|member| mapped_addresses.contains(member.as_str()))
            .cloned()
            .collect()
    });
    if let Some(roles) = &unit.roles {
        let lead = mapped_holder(roles.lead.as_ref());
        let decider = mapped_holder(
            roles
                .sponsors
                .as_ref()
                .and_then(|sponsors| sponsors.decider.as_ref()),
        );
        if lead.is_some() || decider.is_some() {
            structure.roles = Some(RolesSpec {
                lead,
                reviewers: None,
                sponsors: decider.map(|decider| SponsorsSpec {
                    decider: Some(decider),
                    informed: None,
                }),
            });
        }
    }
    structure.units = unit
        .units
        .iter()
        .map(|child| structural_unit(child, mapped_addresses))
        .collect();
    structure
}
