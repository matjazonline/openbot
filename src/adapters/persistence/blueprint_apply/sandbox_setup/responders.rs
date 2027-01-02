//! Selected direct and room responders. A logical address and pin preserve the actual selected
//! binding and its policy while the scoped setup owners resolve fresh tenant-local identities.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{Postgres, Transaction, types::Json};
use uuid::Uuid;

use crate::{
    adapters::persistence::workflow::{
        binding_rows, save_setup_binding_on, validate_reply_reviewers,
    },
    app_error::AppResult,
    application::{
        blueprint::document::TriggerSpec,
        ports::{blueprint::UnitState, department::DepartmentScope},
        workflow::{
            RelatedAssociation, WorkflowActor,
            binding::{BindingRunAs, ConfiguredBinding},
            channel_reply::{ChannelReplyContract, ConfigureChannelReply, ReplyApprovalPolicy},
            lifecycle::{BindingTarget, StatedConfiguration, prepared_setup_responder},
        },
    },
    domain::workflow::{CompanyId, ResourceName, RuntimeResourceId, WorkflowBindingId},
    entities::{
        address::AddressTarget, channel::ChannelKind, transport::PrincipalId,
        workflow_escalation::EscalationPolicy,
    },
};

use super::super::bindings::{SetupResponseTarget, select_setup_response};
use super::{
    ApplySetup,
    binding_setup::Selection,
    document,
    workflow_graph::{self, Pin, PinMap},
};

const MAX_RESPONDERS: i64 = 256;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Responder {
    target: Target,
    pub pin: Pin,
    pub seat: Option<PrincipalId>,
    params: Value,
    reviewer_paths: BTreeSet<String>,
    pub reviewers: BTreeSet<PrincipalId>,
    resources: BTreeMap<ResourceName, Resource>,
    trigger: TriggerSpec,
    escalation: Option<EscalationPolicy>,
    selected: Selection,
}

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    Direct {
        agent: String,
    },
    Room {
        slug: String,
        member: Option<String>,
    },
}

impl Target {
    fn name(&self) -> &str {
        match self {
            Self::Direct { agent } => agent,
            Self::Room { slug, .. } => slug,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Resource {
    kind: String,
    source: Uuid,
}

#[derive(sqlx::FromRow)]
struct SelectedRow {
    principal_id: Option<Uuid>,
    channel_id: Option<Uuid>,
    member_principal_id: Option<Uuid>,
    binding_id: Uuid,
    binding_revision: i64,
    contract: Json<ChannelReplyContract>,
    approval_policy: Option<Json<ReplyApprovalPolicy>>,
}

pub(super) async fn capture(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    actor: WorkflowActor,
    state: &UnitState,
    local: bool,
    lock: bool,
) -> AppResult<Vec<Responder>> {
    let agents: HashMap<_, _> = state
        .agents
        .iter()
        .map(|agent| (agent.principal.as_uuid(), agent.slug.as_str()))
        .collect();
    let rooms: HashMap<_, _> = state
        .channels
        .iter()
        .filter(|channel| channel.channel.kind == ChannelKind::Room)
        .map(|room| (room.channel.id, room))
        .collect();
    if agents.is_empty() && rooms.is_empty() {
        return Ok(Vec::new());
    }
    let rows=sqlx::query_as::<_,SelectedRow>(
        "SELECT principal_id,channel_id,member_principal_id,binding_id,binding_revision,contract,approval_policy
         FROM channel_reply_settings WHERE company_id=$1 AND binding_id IS NOT NULL
           AND (principal_id=ANY($2) OR channel_id=ANY($3))
         ORDER BY channel_id,principal_id,member_principal_id LIMIT $4",
    ).bind(company.as_uuid()).bind(agents.keys().copied().collect::<Vec<_>>())
        .bind(rooms.keys().copied().collect::<Vec<_>>()).bind(MAX_RESPONDERS+1)
        .fetch_all(&mut **tx).await?;
    if rows.len() > MAX_RESPONDERS as usize {
        return Err(document::bound(
            "selected direct and room responders",
            MAX_RESPONDERS as usize,
        ));
    }
    let identities = original_people(tx, company, local).await?;
    let mut result = Vec::with_capacity(rows.len());
    for row in rows {
        let address =
            AddressTarget::from_parts(row.channel_id, row.principal_id.map(PrincipalId::new))
                .ok_or_else(|| document::invalid("a selected responder target is invalid"))?;
        let target = match address {
            AddressTarget::Principal(agent) => Target::Direct {
                agent: agents
                    .get(&agent.as_uuid())
                    .ok_or_else(|| {
                        document::invalid("a selected responder target is outside the cloned tree")
                    })?
                    .to_string(),
            },
            AddressTarget::Desk(room) => {
                let selected = rooms.get(&room).ok_or_else(|| {
                    document::invalid("a selected responder target is outside the cloned tree")
                })?;
                let member = row
                    .member_principal_id
                    .map(|member| {
                        if !selected.roster.contains(&PrincipalId::new(member)) {
                            return Err(document::invalid(
                                "a selected room responder left its roster",
                            ));
                        }
                        agents
                            .get(&member)
                            .map(|name| name.to_string())
                            .ok_or_else(|| {
                                document::invalid(
                                    "a selected room responder has no active local agent",
                                )
                            })
                    })
                    .transpose()?;
                Target::Room {
                    slug: selected.channel.slug.to_string(),
                    member,
                }
            }
        };
        result.push(
            Box::pin(capture_selected(
                tx,
                CaptureScope {
                    company,
                    actor,
                    local,
                    lock,
                    identities: &identities,
                },
                address,
                target,
                row,
            ))
            .await?,
        );
    }
    result.sort_by(|left, right| left.target.cmp(&right.target));
    Ok(result)
}

#[derive(Clone, Copy)]
struct CaptureScope<'a> {
    company: CompanyId,
    actor: WorkflowActor,
    local: bool,
    lock: bool,
    identities: &'a HashMap<Uuid, Uuid>,
}

async fn capture_selected(
    tx: &mut Transaction<'_, Postgres>,
    scope: CaptureScope<'_>,
    address: AddressTarget,
    target: Target,
    row: SelectedRow,
) -> AppResult<Responder> {
    let binding =
        binding_rows::read_binding(tx, scope.company, WorkflowBindingId::new(row.binding_id))
            .await?
            .filter(|binding| {
                binding.active
                    && binding.association == RelatedAssociation::inbox(address)
                    && i64::try_from(binding.configuration.revision().get()).ok()
                        == Some(row.binding_revision)
            })
            .ok_or_else(|| document::invalid("a selected setup responder has a stale binding"))?;
    let configuration = binding.configuration;
    let definition = configuration.bundle().compiled().graph().definition();
    let pin = Pin {
        workflow: definition.workflow_id,
        version: definition.version_id,
    };
    let mut seat = match configuration.run_as() {
        BindingRunAs::User(actor) => sqlx::query_scalar(
            "SELECT id FROM principals WHERE company_id=$1 AND user_id=$2 AND kind='person'",
        )
        .bind(scope.company.as_uuid())
        .bind(actor.user_id())
        .fetch_optional(&mut **tx)
        .await?
        .map(PrincipalId::new),
        BindingRunAs::StandIn(principal) => scope
            .identities
            .get(&principal.as_uuid())
            .copied()
            .map(PrincipalId::new),
    };
    if !scope.local
        && let Some(original) = seat
        && !portable_run_as_on(tx, scope.company, address, original).await?
    {
        seat = None;
    }
    let policy = row.approval_policy.map(|Json(policy)| policy);
    if !scope.local && scope.lock && policy.is_some() {
        validate_reply_reviewers(
            tx,
            &ConfigureChannelReply {
                company: scope.company,
                target: address,
                actor: scope.actor,
                expected: None,
                responder: None,
                approval_policy: policy.clone(),
            },
        )
        .await?;
    }
    let policy = policy
        .map(|policy| {
            let people = policy
                .reviewers()
                .iter()
                .map(|reviewer| normalize_person(scope, *reviewer))
                .collect::<AppResult<_>>()?;
            ReplyApprovalPolicy::new(people, policy.timeout().seconds())
        })
        .transpose()?;
    let reviewer_paths = reviewer_parameters(&configuration);
    let mut params = configuration.params().clone();
    let mut reviewers = BTreeSet::new();
    map_reviewers(&mut params, &reviewer_paths, |id| {
        let original = normalize_person(scope, id)?;
        reviewers.insert(PrincipalId::new(original));
        Ok(original)
    })?;
    reviewers.extend(
        policy
            .iter()
            .flat_map(|policy| policy.reviewers())
            .copied()
            .map(PrincipalId::new),
    );
    let resources = capture_resources(tx, scope, &configuration).await?;
    let trigger = configuration
        .message_trigger()
        .ok_or_else(|| document::invalid("a selected responder lacks a message trigger"))?;
    Ok(Responder {
        target,
        pin: workflow_graph::normalized_pin(tx, scope.company, pin, scope.local).await?,
        seat,
        params,
        reviewer_paths,
        reviewers,
        resources,
        trigger: trigger.into(),
        escalation: configuration.escalation(),
        selected: Selection {
            contract: row.contract.0,
            policy,
        },
    })
}

/// A source person whose only authority is the physical owner seat cannot use that authority
/// after becoming a stand-in. The same unit-role resolver used by setup may still find an
/// explicit, copied manager role. Do this before scheduling an unexecutable responder pin.
async fn portable_run_as_on(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    address: AddressTarget,
    person: PrincipalId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "SELECT public.unit_management_role_for_principal(
             $1, COALESCE(
                (SELECT department_id FROM channels WHERE company_id=$1 AND id=$2),
                (SELECT department_id FROM department_members
                 WHERE company_id=$1 AND principal_id=$3 AND agent_id IS NOT NULL)),
             $4, (SELECT role FROM department_roles AS role
                   JOIN departments AS unit ON (unit.company_id,unit.id)=(role.company_id,role.department_id)
                   WHERE role.company_id=$1 AND role.principal_id=$4 AND unit.is_root AND role.role='admin')) IS NOT NULL",
    ).bind(company.as_uuid()).bind(address.desk_id())
        .bind(address.principal_id().map(PrincipalId::as_uuid)).bind(person.as_uuid()).fetch_one(&mut **tx).await?)
}

async fn original_people(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    local: bool,
) -> AppResult<HashMap<Uuid, Uuid>> {
    if !local {
        return Ok(HashMap::new());
    }
    let rows = sqlx::query_as::<_, (Uuid, Uuid)>(
        "SELECT principal_id,source_principal_id FROM sandbox_standins WHERE company_id=$1",
    )
    .bind(company.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.into_iter().collect())
}

fn normalize_person(scope: CaptureScope<'_>, person: Uuid) -> AppResult<Uuid> {
    if !scope.local {
        return Ok(person);
    }
    scope
        .identities
        .get(&person)
        .copied()
        .ok_or_else(|| document::invalid("a responder reviewer has no source mapping"))
}

fn reviewer_parameters(configuration: &ConfiguredBinding) -> BTreeSet<String> {
    reviewer_parameter_paths(configuration.bundle().compiled().graph().definition())
}

pub(super) use crate::application::workflow::compiler::setup_reviewer_parameter_paths as reviewer_parameter_paths;

pub(super) fn map_reviewers(
    params: &mut Value,
    paths: &BTreeSet<String>,
    mut map: impl FnMut(Uuid) -> AppResult<Uuid>,
) -> AppResult<()> {
    // A selector may be used both as a complete object and as its explicit ID. Map each
    // concrete leaf once, while keeping equal literal bytes in unrelated fields intact.
    let mut leaves = BTreeSet::new();
    for path in paths {
        let Some(value) = params.pointer(path) else {
            continue;
        };
        if value.is_string() {
            leaves.insert(path.clone());
        } else if let Some(selectors) = value.as_array() {
            for (index, selector) in selectors.iter().enumerate() {
                if selector["kind"] == "principal" {
                    leaves.insert(format!("{path}/{index}/id"));
                }
            }
        } else if value["kind"] == "principal" {
            leaves.insert(format!("{path}/id"));
        }
    }
    for path in leaves {
        if let Some(value) = params.pointer_mut(&path) {
            map_person(value, &mut map)?;
        }
    }
    Ok(())
}

pub(in crate::adapters::persistence::blueprint_apply) async fn rebase_binding_reviewers_on(
    db: &mut sqlx::PgConnection,
    company: CompanyId,
    version: crate::domain::workflow::VersionId,
    params: &mut Value,
    map: impl FnMut(Uuid) -> AppResult<Uuid>,
) -> AppResult<()> {
    if params.as_object().is_none_or(serde_json::Map::is_empty) {
        return Ok(());
    }
    let bundle =
        crate::adapters::persistence::workflow::selectable_version_on(db, company, version)
            .await?
            .ok_or_else(|| document::invalid("a binding configuration has no scoped version"))?;
    let paths = reviewer_parameter_paths(bundle.compiled().graph().definition());
    map_reviewers(params, &paths, map)
}

fn map_person(value: &mut Value, map: &mut impl FnMut(Uuid) -> AppResult<Uuid>) -> AppResult<()> {
    let id = value
        .as_str()
        .and_then(|id| Uuid::parse_str(id).ok())
        .ok_or_else(|| document::invalid("a typed responder reviewer is invalid"))?;
    *value = Value::String(map(id)?.to_string());
    Ok(())
}

async fn capture_resources(
    tx: &mut Transaction<'_, Postgres>,
    scope: CaptureScope<'_>,
    configuration: &ConfiguredBinding,
) -> AppResult<BTreeMap<ResourceName, Resource>> {
    let mut resources = BTreeMap::new();
    let definitions = &configuration
        .bundle()
        .compiled()
        .graph()
        .definition()
        .resources;
    for (slot, id) in configuration.resources() {
        let kind = definitions
            .iter()
            .find(|required| &required.slot == slot)
            .map(|required| required.kind.as_str())
            .filter(|kind| matches!(*kind, "http" | "mcp"))
            .ok_or_else(|| {
                document::invalid("a selected responder has an unsupported resource kind")
            })?;
        let source = if scope.local {
            sqlx::query_scalar(
            "SELECT source_connection_id FROM sandbox_connection_stubs WHERE company_id=$1 AND kind=$2 AND connection_id=$3",
        ).bind(scope.company.as_uuid()).bind(kind).bind(id.as_uuid()).fetch_optional(&mut **tx).await?
            .ok_or_else(||document::invalid("a selected responder resource has no source mapping"))?
        } else {
            id.as_uuid()
        };
        resources.insert(
            slot.clone(),
            Resource {
                kind: kind.to_owned(),
                source,
            },
        );
    }
    Ok(resources)
}

pub(super) async fn install(
    tx: &mut Transaction<'_, Postgres>,
    setup: &ApplySetup<'_>,
    scope: DepartmentScope,
    responders: Vec<Responder>,
    pins: &PinMap,
    bound: &super::Bound,
    manifest: &mut crate::application::ports::sandbox_setup::CloneManifest,
) -> AppResult<()> {
    let mut room_seats = BTreeMap::new();
    for responder in &responders {
        if let Target::Room { slug, .. } = &responder.target
            && let Some(seat) = responder.seat
            && room_seats
                .insert(slug, seat)
                .is_some_and(|prior| prior != seat)
        {
            return Err(document::invalid(
                "selected room responders disagree on the canonical setup seat",
            ));
        }
    }
    for responder in responders {
        let name = responder.target.name().to_owned();
        let installed = Box::pin(install_selected(
            tx,
            setup,
            scope.company,
            scope.actor,
            responder,
            pins,
            bound,
        ))
        .await?;
        if installed {
            super::mapping::add_object(
                manifest,
                "selected responder",
                &name,
                crate::application::ports::sandbox_setup::SetupClass::CloneOnly,
            );
        } else {
            manifest.omissions.push(document::loss(
                &name,
                "No eligible mapped responder run-as seat",
                true,
                1,
            ));
        }
    }
    Ok(())
}

async fn install_selected(
    tx: &mut Transaction<'_, Postgres>,
    setup: &ApplySetup<'_>,
    company: CompanyId,
    actor: WorkflowActor,
    mut responder: Responder,
    pins: &PinMap,
    bound: &super::Bound,
) -> AppResult<bool> {
    let Some(seat) = responder
        .seat
        .and_then(|original| setup.people.get(&original))
        .copied()
    else {
        return Ok(false);
    };
    let (address, member) = local_target(&responder.target, bound)?;
    let association = RelatedAssociation::inbox(address);
    if !super::eligible_seat_on(tx, company, seat, association).await? {
        return Ok(false);
    }
    let pin = pins
        .get(&responder.pin)
        .ok_or_else(|| document::invalid("a selected responder pin was not allocated"))?;
    let bundle =
        crate::adapters::persistence::workflow::selectable_version_on(tx, company, pin.version)
            .await?
            .ok_or_else(|| document::invalid("a selected responder pin did not publish"))?;
    map_reviewers(&mut responder.params, &responder.reviewer_paths, |id| {
        setup
            .people
            .get(&PrincipalId::new(id))
            .map(|principal| principal.as_uuid())
            .ok_or_else(|| {
                document::invalid("a responder parameter reviewer has no eligible local seat")
            })
    })?;
    let resources = local_resources(tx, company, responder.resources).await?;
    let binding = WorkflowBindingId::new(Uuid::new_v4());
    let prepared = prepared_setup_responder(
        BindingTarget {
            company,
            actor,
            binding,
        },
        association,
        member,
        bundle,
        StatedConfiguration {
            params: responder.params,
            resources: Some(resources),
            run_as: BindingRunAs::StandIn(seat),
            message_trigger: Some(responder.trigger.into()),
        },
        responder.escalation,
    )
    .map_err(crate::adapters::persistence::workflow::provisioning::lifecycle_error)?;
    for change in &prepared {
        save_setup_binding_on(tx, change, setup.authority).await?;
    }
    select_setup_response(
        tx,
        setup,
        SetupResponseTarget {
            company,
            actor,
            address,
            member,
        },
        binding,
        &responder.selected,
    )
    .await?;
    if responder.escalation.is_some() {
        super::assets::protect(tx, company, "escalation", binding.as_uuid()).await?;
    }
    Ok(true)
}

fn local_target(
    target: &Target,
    bound: &super::Bound,
) -> AppResult<(AddressTarget, Option<PrincipalId>)> {
    let agent = |slug: &str| {
        bound
            .agents
            .get(slug)
            .map(|(_, principal)| *principal)
            .ok_or_else(|| document::invalid("a selected responder agent has no local identity"))
    };
    match target {
        Target::Direct { agent: slug } => Ok((AddressTarget::Principal(agent(slug)?), None)),
        Target::Room { slug, member } => {
            let room = bound.channels.get(slug).copied().ok_or_else(|| {
                document::invalid("a selected responder room has no local identity")
            })?;
            Ok((
                AddressTarget::Desk(room),
                member.as_deref().map(agent).transpose()?,
            ))
        }
    }
}

async fn local_resources(
    tx: &mut Transaction<'_, Postgres>,
    company: CompanyId,
    resources: BTreeMap<ResourceName, Resource>,
) -> AppResult<BTreeMap<ResourceName, RuntimeResourceId>> {
    let mut result = BTreeMap::new();
    for (name, resource) in resources {
        let id:Uuid=sqlx::query_scalar(
            "SELECT connection_id FROM sandbox_connection_stubs WHERE company_id=$1 AND kind=$2 AND source_connection_id=$3",
        ).bind(company.as_uuid()).bind(resource.kind).bind(resource.source).fetch_optional(&mut **tx).await?
            .ok_or_else(||document::invalid("a selected responder resource has no local stub"))?;
        result.insert(name, RuntimeResourceId::new(id));
    }
    Ok(result)
}
