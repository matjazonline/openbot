//! Capture the declarative managed pass and install it through the learning owner.
use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::{
        company::sandbox::BindingSetupAuthority,
        learning::pass::{ManagedPassSetup, install_setup_pass_on},
        workflow::provisioning::ProvisioningDeployment,
    },
    app_error::AppResult,
    application::{
        ports::{department::DepartmentScope, sandbox_setup::CloneManifest},
        workflow::{RelatedAssociation, RelatedChannelId},
    },
    domain::workflow::CompanyId,
    entities::{
        department::DepartmentId, learning::LearningMode, transport::PrincipalId,
        value_objects::DepartmentSlug,
    },
};

use super::document;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ManagedPass {
    pub unit: DepartmentSlug,
    pub desk: String,
    pub analyst: String,
    pub seat: Option<PrincipalId>,
    pub mode: LearningMode,
    pub desk_mode: Option<LearningMode>,
    pub interval: i64,
}

#[derive(sqlx::FromRow)]
struct PassRow {
    unit: Uuid,
    desk: String,
    analyst: String,
    seat: Option<Uuid>,
    mode: String,
    desk_mode: Option<String>,
    interval: i64,
}

pub(super) async fn capture(
    db: &mut PgConnection,
    company: CompanyId,
    units: &HashMap<Uuid, DepartmentSlug>,
) -> AppResult<Vec<ManagedPass>> {
    let ids: Vec<_> = units.keys().copied().collect();
    let rows = sqlx::query_as::<_, PassRow>(
        "SELECT unit.id AS unit,address.slug::text AS desk,analyst.slug::text AS analyst,
                COALESCE(standin.source_principal_id,person.id) AS seat,unit.learning_mode AS mode,
                desk.learning_mode AS desk_mode,schedule.interval_seconds AS interval
           FROM departments AS unit
           JOIN agents AS analyst ON (analyst.company_id,analyst.id)=(unit.company_id,unit.learning_analyst_agent_id)
           JOIN workflow_bindings AS binding ON (binding.company_id,binding.id)=(unit.company_id,unit.learning_pass_binding_id) AND binding.active
           JOIN workflow_binding_revisions AS config ON (config.company_id,config.binding_id,config.revision)=(binding.company_id,binding.id,binding.configuration_revision)
           JOIN channel_schedules AS schedule ON (schedule.company_id,schedule.id)=(unit.company_id,unit.learning_pass_schedule_id) AND schedule.enabled
           JOIN channels AS desk ON (desk.company_id,desk.id)=(binding.company_id,binding.channel_id)
           JOIN addresses AS address ON (address.company_id,address.channel_id)=(desk.company_id,desk.id) AND address.is_primary
           LEFT JOIN principals AS person ON (person.company_id,person.user_id)=(unit.company_id,config.run_as_user_id) AND person.kind='person'
           LEFT JOIN sandbox_standins AS standin ON (standin.company_id,standin.principal_id)=(unit.company_id,config.run_as_standin_principal_id)
           WHERE unit.company_id=$1 AND unit.id=ANY($2) ORDER BY unit.slug",
    ).bind(company.as_uuid()).bind(ids).fetch_all(db).await?;
    let mut passes = rows
        .into_iter()
        .map(|row| {
            let unit = units
                .get(&row.unit)
                .cloned()
                .ok_or_else(|| document::invalid("missing learning unit"))?;
            let mode = LearningMode::parse(&row.mode)
                .ok_or_else(|| document::invalid("invalid learning mode"))?;
            let desk_mode = row
                .desk_mode
                .as_deref()
                .map(|mode| {
                    LearningMode::parse(mode)
                        .ok_or_else(|| document::invalid("invalid desk learning mode"))
                })
                .transpose()?;
            Ok(ManagedPass {
                unit,
                desk: row.desk,
                analyst: row.analyst,
                seat: row.seat.map(PrincipalId::new),
                mode,
                desk_mode,
                interval: row.interval,
            })
        })
        .collect::<AppResult<Vec<_>>>()?;
    passes.sort_by(|left, right| left.unit.cmp(&right.unit));
    Ok(passes)
}

pub(super) async fn install(
    tx: &mut Transaction<'_, Postgres>,
    templates: &ProvisioningDeployment,
    proof: &BindingSetupAuthority,
    scope: DepartmentScope,
    department: DepartmentId,
    pass: ManagedPass,
    manifest: &mut CloneManifest,
) -> AppResult<()> {
    let DepartmentScope { company, actor } = scope;
    let standin = pass.seat.and_then(|source| {
        manifest
            .standins
            .iter()
            .find(|standin| standin.source_principal == source)
    });
    let Some(standin) = standin else {
        manifest.omissions.push(document::loss(
            &pass.desk,
            "No eligible mapped learning seat",
            true,
            1,
        ));
        return Ok(());
    };
    let desk: Option<Uuid> = sqlx::query_scalar(
        "SELECT desk.id FROM channels AS desk JOIN addresses AS address
         ON (address.company_id,address.channel_id)=(desk.company_id,desk.id)
         WHERE desk.company_id=$1 AND desk.department_id=$2 AND address.slug=$3 AND address.is_primary",
    ).bind(company.as_uuid()).bind(department.as_uuid()).bind(&pass.desk).fetch_optional(&mut **tx).await?;
    let analyst: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM agents WHERE company_id=$1 AND slug=$2")
            .bind(company.as_uuid())
            .bind(&pass.analyst)
            .fetch_optional(&mut **tx)
            .await?;
    let (Some(desk), Some(analyst)) = (desk, analyst) else {
        manifest.omissions.push(document::loss(
            &pass.desk,
            "The copied learning desk or analyst is missing",
            true,
            1,
        ));
        return Ok(());
    };
    if !super::eligible_seat_on(
        tx,
        company,
        standin.local_principal,
        RelatedAssociation::Channel(RelatedChannelId::new(desk)),
    )
    .await?
    {
        manifest.omissions.push(document::loss(
            &pass.desk,
            "No eligible mapped learning seat",
            true,
            1,
        ));
        return Ok(());
    }
    let workflow = install_setup_pass_on(
        tx,
        templates,
        proof,
        company,
        actor,
        ManagedPassSetup {
            department,
            desk,
            analyst,
            standin: standin.local_principal,
            mode: pass.mode,
            desk_mode: pass.desk_mode,
            interval: pass.interval,
        },
    )
    .await?;
    super::assets::protect(tx, company, "workflow", workflow.as_uuid()).await?;
    manifest
        .objects
        .push(crate::application::ports::sandbox_setup::SetupObject {
            kind: "managed_learning_pass".to_owned(),
            logical_name: pass.desk,
            class: crate::application::ports::sandbox_setup::SetupClass::CloneOnly,
        });
    Ok(())
}
