//! Bind the portable identifiers to the new sandbox's physical identities.
use std::collections::{BTreeMap, HashMap};

use sqlx::{PgConnection, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    adapters::persistence::company::sandbox::{BindingSetupAuthority, create_setup_standin_on},
    app_error::AppResult,
    application::{
        blueprint::document::{BindingSpec, Blueprint, UnitSpec},
        ports::sandbox_setup::{CloneManifest, SetupClass, SetupObject, SetupStandIn},
        workflow::WorkflowActor,
    },
    domain::workflow::CompanyId,
    entities::{
        department::DepartmentId,
        value_objects::{DepartmentSlug, PrincipalSlug},
    },
};

use super::document::{self, Person, Stub};

pub(super) async fn units_on(
    db: &mut PgConnection,
    company: CompanyId,
) -> AppResult<HashMap<String, DepartmentId>> {
    let rows: Vec<(String, Uuid)> = sqlx::query_as(
        "SELECT slug::text,id FROM departments WHERE company_id=$1 AND archived_at IS NULL",
    )
    .bind(company.as_uuid())
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(slug, id)| (slug, DepartmentId::new(id)))
        .collect())
}

pub(super) async fn install_people(
    tx: &mut Transaction<'_, Postgres>,
    proof: &BindingSetupAuthority,
    company: CompanyId,
    actor: WorkflowActor,
    root: DepartmentId,
    people: &[Person],
    manifest: &mut CloneManifest,
) -> AppResult<BTreeMap<String, String>> {
    let mut addresses = BTreeMap::new();
    for person in people {
        let local =
            create_setup_standin_on(tx, proof, company, actor, person.original, &person.label)
                .await?;
        let uid = local.as_uuid();
        sqlx::query("INSERT INTO department_members(company_id,department_id,principal_id,access_level) VALUES ($1,$2,$3,$4)")
            .bind(company.as_uuid()).bind(root.as_uuid()).bind(uid).bind(person.root_level).execute(&mut **tx).await?;
        if person.root_admin {
            sqlx::query("INSERT INTO department_roles(company_id,department_id,principal_id,role) VALUES ($1,$2,$3,'admin')")
                .bind(company.as_uuid()).bind(root.as_uuid()).bind(uid).execute(&mut **tx).await?;
        }
        let local_address: String = sqlx::query_scalar(
            "SELECT address::text FROM sandbox_standins WHERE company_id=$1 AND principal_id=$2",
        )
        .bind(company.as_uuid())
        .bind(uid)
        .fetch_one(&mut **tx)
        .await?;
        if addresses
            .insert(person.address.clone(), local_address.clone())
            .is_some()
        {
            return Err(document::invalid("ambiguous original stand-in address"));
        }
        manifest.standins.push(SetupStandIn {
            source_principal: person.original,
            local_principal: local,
            local_address,
            label: person.label.clone(),
            source_root_owner: person.root_owner,
        });
    }
    Ok(addresses)
}

/// Rewrite only typed references. Agent slugs and user-authored prose retain their original bytes.
pub(super) fn rewrite(
    blueprint: &mut Blueprint,
    slug: DepartmentSlug,
    people: &BTreeMap<String, String>,
    manifest: &mut CloneManifest,
) -> AppResult<()> {
    let original = std::mem::replace(&mut blueprint.unit.slug, slug.clone());
    rewrite_unit(
        &mut blueprint.unit,
        &original,
        &slug,
        people,
        manifest,
        true,
    )
}

pub(super) fn rewrite_unit(
    unit: &mut UnitSpec,
    old_root: &DepartmentSlug,
    new_root: &DepartmentSlug,
    people: &BTreeMap<String, String>,
    manifest: &mut CloneManifest,
    require_seat: bool,
) -> AppResult<()> {
    let rename = |principal: &mut PrincipalSlug| {
        if let Some(local) = people.get(principal.as_str()) {
            *principal = PrincipalSlug::from(local.clone());
        }
    };
    for request in unit.requests.iter_mut().flatten() {
        if request.from == *old_root {
            request.from = new_root.clone();
        }
    }
    for principal in unit.members.iter_mut().flatten() {
        rename(principal);
    }
    if let Some(roles) = &mut unit.roles {
        if let Some(lead) = roles.lead.as_mut().and_then(|holder| holder.0.as_mut()) {
            rename(lead);
        }
        for reviewer in roles.reviewers.iter_mut().flatten() {
            rename(reviewer);
        }
        if let Some(sponsors) = &mut roles.sponsors {
            if let Some(decider) = sponsors
                .decider
                .as_mut()
                .and_then(|holder| holder.0.as_mut())
            {
                rename(decider);
            }
            for sponsor in sponsors.informed.iter_mut().flatten() {
                rename(sponsor);
            }
        }
    }
    for room in &mut unit.rooms {
        for member in room.roster.iter_mut().flatten() {
            rename(member);
        }
    }
    for desk in unit.desk.iter_mut().chain(unit.desks.iter_mut()) {
        let Some(bindings) = desk.bindings.as_mut() else {
            continue;
        };
        let desk_name = desk
            .slug
            .as_ref()
            .map(ToString::to_string)
            .unwrap_or_else(|| unit.slug.to_string());
        bindings
            .retain_mut(|binding| map_binding(binding, people, require_seat, manifest, &desk_name));
    }
    for child in &mut unit.units {
        rewrite_unit(child, old_root, new_root, people, manifest, require_seat)?;
    }
    Ok(())
}

pub(super) fn rebase_procedure_reviewers(
    unit: &mut UnitSpec,
    map: &impl Fn(Uuid) -> Option<Uuid>,
) -> AppResult<()> {
    for procedure in &mut unit.procedures {
        procedure.source = rebase_reviewer_source(&procedure.source, map)?;
    }
    for child in &mut unit.units {
        rebase_procedure_reviewers(child, map)?;
    }
    Ok(())
}

pub(super) fn rebase_reviewer_source(
    source: &str,
    map: impl Fn(Uuid) -> Option<Uuid>,
) -> AppResult<String> {
    crate::application::workflow::compiler::rebase_setup_reviewers(
        &crate::adapters::workflow_source::WorkflowSourceDecoder,
        source,
        map,
    )
    .map_err(|error| document::invalid(&error.message))
}

fn map_binding(
    binding: &mut BindingSpec,
    people: &BTreeMap<String, String>,
    require_seat: bool,
    manifest: &mut CloneManifest,
    desk_name: &str,
) -> bool {
    if let Some(run_as) = binding.run_as.as_mut()
        && let Some(local) = people.get(run_as.as_str())
    {
        *run_as = PrincipalSlug::from(local.clone());
        return true;
    }
    if require_seat {
        unavailable_binding(binding, desk_name, manifest);
    }
    !require_seat
}

fn unavailable_binding(binding: &BindingSpec, desk_name: &str, manifest: &mut CloneManifest) {
    manifest.omissions.push(document::loss(
        &desk_name,
        document::UNAVAILABLE_BINDING_SEAT,
        true,
        1,
    ));
    for (count, reason) in [
        (
            binding.schedules.as_ref().map_or(0, Vec::len),
            document::UNAVAILABLE_SCHEDULE_BINDING,
        ),
        (
            binding.webhooks.as_ref().map_or(0, Vec::len),
            document::UNAVAILABLE_WEBHOOK_BINDING,
        ),
        (
            binding.watchers.as_ref().map_or(0, Vec::len),
            document::UNAVAILABLE_WATCHER_BINDING,
        ),
    ] {
        if count > 0 {
            manifest
                .omissions
                .push(document::loss(&desk_name, reason, true, count as u64));
        }
    }
}

pub(super) fn collect_objects(unit: &UnitSpec, manifest: &mut CloneManifest) {
    add_object(manifest, "unit", unit.slug.as_str(), SetupClass::Promotable);
    if let Some(desk) = &unit.desk {
        add_object(
            manifest,
            "desk",
            desk.slug
                .as_ref()
                .map_or_else(|| unit.slug.as_str(), |slug| slug.as_str()),
            SetupClass::Promotable,
        );
    }
    for desk in &unit.desks {
        if let Some(slug) = &desk.slug {
            add_object(manifest, "desk", slug.as_str(), SetupClass::Promotable);
        }
    }
    for room in &unit.rooms {
        add_object(manifest, "room", room.slug.as_str(), SetupClass::Promotable);
    }
    for agent in &unit.agents {
        add_object(
            manifest,
            "agent",
            agent.slug.as_str(),
            SetupClass::Promotable,
        );
    }
    for skill in &unit.skills {
        add_object(
            manifest,
            "skill",
            skill.slug.as_str(),
            SetupClass::Promotable,
        );
    }
    for procedure in &unit.procedures {
        add_object(
            manifest,
            "procedure",
            &procedure.id.to_string(),
            if super::super::procedures::has_local_memory(&procedure.source).unwrap_or_default() {
                SetupClass::CloneOnly
            } else {
                SetupClass::Promotable
            },
        );
    }
    for child in &unit.units {
        collect_objects(child, manifest);
    }
}

pub(super) fn collect_stub(stub: &Stub, manifest: &mut CloneManifest) {
    add_object(
        manifest,
        stub.connection.kind(),
        stub.connection.name(),
        SetupClass::CloneOnly,
    );
}

pub(super) async fn collect_binding_objects_on(
    db: &mut PgConnection,
    company: CompanyId,
    slots: &[super::super::BoundBinding],
    manifest: &mut CloneManifest,
) -> AppResult<()> {
    let portable: Vec<Uuid> = slots
        .iter()
        .filter_map(|slot| match slot {
            super::super::BoundBinding::Installed(binding, _) => Some(*binding),
            super::super::BoundBinding::Omitted(_) => None,
        })
        .collect();
    let objects: Vec<(String, String, bool)> = sqlx::query_as(
        "WITH protected_binding AS (
             SELECT binding_id,'reply approval policy' AS kind
               FROM sandbox_setup_reply_policies WHERE company_id=$1
             UNION ALL
             SELECT object_id,'binding escalation'
               FROM sandbox_setup_protections WHERE company_id=$1 AND kind='escalation'
         ), installed_objects AS (
             SELECT 'binding' AS kind,binding.id::text AS name,false AS clone_only
               FROM workflow_bindings AS binding WHERE binding.company_id=$1 AND binding.id=ANY($2)
             UNION ALL
             SELECT 'schedule',schedule.name,unit.id IS NOT NULL
               FROM channel_schedules AS schedule
               LEFT JOIN departments AS unit ON (unit.company_id,unit.learning_pass_schedule_id)=(schedule.company_id,schedule.id)
              WHERE schedule.company_id=$1
             UNION ALL
             SELECT 'webhook',webhook.slug,false FROM workflow_webhook_triggers AS webhook WHERE webhook.company_id=$1
             UNION ALL
             SELECT 'change watcher',watcher.slug,false FROM workflow_change_watchers AS watcher WHERE watcher.company_id=$1
             UNION ALL
             SELECT protected.kind,COALESCE(address.slug::text,binding.id::text),true
               FROM protected_binding AS protected
               JOIN workflow_bindings AS binding ON binding.company_id=$1 AND binding.id=protected.binding_id
               LEFT JOIN addresses AS address ON address.company_id=binding.company_id AND address.is_primary
                 AND (address.channel_id=binding.channel_id OR address.principal_id=binding.principal_id)
         )
         SELECT kind,name,clone_only FROM installed_objects ORDER BY kind,name,clone_only",
    ).bind(company.as_uuid()).bind(&portable).fetch_all(db).await?;
    for (kind, name, clone_only) in objects {
        let class = if clone_only {
            SetupClass::CloneOnly
        } else {
            SetupClass::Promotable
        };
        add_object(manifest, &kind, &name, class);
    }
    Ok(())
}

pub(super) fn add_object(manifest: &mut CloneManifest, kind: &str, name: &str, class: SetupClass) {
    manifest.objects.push(SetupObject {
        kind: kind.to_owned(),
        logical_name: name.to_owned(),
        class,
    });
}

pub(super) fn allocate_workflows(unit: &UnitSpec, out: &mut BTreeMap<Uuid, Uuid>) {
    for procedure in &unit.procedures {
        out.entry(procedure.id).or_insert_with(Uuid::new_v4);
    }
    for child in &unit.units {
        allocate_workflows(child, out);
    }
}

/// The ordinary compiler rewriter changes the located workflow identity while preserving
/// identical UUIDs in author text or comments. Binding targets are typed document fields.
pub(super) fn rewrite_workflows(unit: &mut UnitSpec, ids: &BTreeMap<Uuid, Uuid>) -> AppResult<()> {
    use crate::{
        adapters::workflow_source::WorkflowSourceDecoder,
        application::workflow::compiler::rebase_workflow_id, domain::workflow::WorkflowId,
    };
    for procedure in &mut unit.procedures {
        if let Some(id) = ids.get(&procedure.id)
            && *id != procedure.id
        {
            procedure.source = rebase_workflow_id(
                &WorkflowSourceDecoder,
                &procedure.source,
                WorkflowId::new(*id),
            )
            .map_err(|error| crate::app_error::AppError::BadRequest(error.message.to_string()))?;
            procedure.id = *id;
        }
    }
    for desk in unit.desk.iter_mut().chain(unit.desks.iter_mut()) {
        for binding in desk.bindings.iter_mut().flatten() {
            if let Some(procedure) = &mut binding.procedure
                && let Some(local) = ids.get(&procedure.id)
            {
                procedure.id = *local;
            }
        }
    }
    for child in &mut unit.units {
        rewrite_workflows(child, ids)?;
    }
    Ok(())
}

pub(super) async fn installed_workflow_ids(
    db: &mut PgConnection,
    company: CompanyId,
) -> AppResult<BTreeMap<Uuid, Uuid>> {
    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT workflow_id,logical_workflow_id FROM sandbox_setup_workflows WHERE company_id=$1",
    )
    .bind(company.as_uuid())
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().collect())
}

/// The clone keeps the physical root owner separately. A desk using only that original
/// authority must not be rebound to the operator or given a new local admin role.
pub(super) fn omit_owner_only_bindings(
    unit: &mut UnitSpec,
    owner: &Person,
    manages_parent: bool,
    manifest: &mut CloneManifest,
) {
    let manages_here = manages_parent
        || owner.root_admin
        || unit.roles.as_ref().is_some_and(|roles| {
            let lead = roles.lead.as_ref();
            let decider = roles
                .sponsors
                .as_ref()
                .and_then(|sponsors| sponsors.decider.as_ref());
            [lead, decider]
                .into_iter()
                .flatten()
                .filter_map(|holder| holder.0.as_ref())
                .any(|holder| holder.as_str() == owner.address)
        });
    if !manages_here {
        for desk in unit.desk.iter_mut().chain(&mut unit.desks) {
            let key = desk
                .slug
                .as_ref()
                .map(ToString::to_string)
                .unwrap_or_else(|| unit.slug.to_string());
            for bindings in desk.bindings.iter_mut() {
                bindings.retain(|binding| {
                    let owner_only = binding
                        .run_as
                        .as_ref()
                        .is_some_and(|seat| seat.as_str() == owner.address);
                    if owner_only {
                        unavailable_binding(binding, &key, manifest);
                    }
                    !owner_only
                });
            }
        }
    }
    for child in &mut unit.units {
        omit_owner_only_bindings(child, owner, manages_here, manifest);
    }
}
