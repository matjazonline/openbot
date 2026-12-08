//! `export(state) -> Blueprint` (plan 10, 01C.3–5; gate 10B-P01-D1 r3 D1.6): pure and
//! deterministic, so one state gives one document and one byte string.
//!
//! The unit and its active descendants are written in full; an archived descendant is listed in
//! `omitted`. An agent is written once, under its home, the one unit it is a member of (plan 11
//! 02A). A skill owned in the subtree is written in full under its unit; an agent names every
//! skill by slug. People, outside agents, connections and models are names only. A root's document
//! states no `members` (company membership is the invite path).
//!
//! What export builds must re-import: it is checked by the parser's own validation and byte bound,
//! and a state the format cannot hold is refused with `blueprint.too_large`, never truncated.
use std::collections::{HashMap, HashSet};

use super::operation::LiveCadence;
use crate::app_error::{AppError, AppResult};
use crate::application::ports::blueprint::{
    AgentRecord, BindingRecord, ChannelRecord, LiveBindingForm, PlanBinding, PlanChangeWatcher,
    PlanSchedule, PlanWebhookTrigger, SkillRecord, UnitProcedure, UnitRecord, UnitState,
};
use crate::entities::agent_capability::{AgentBuiltinTool, AgentToolAlias};
use crate::entities::channel::{ChannelAccessMode, ChannelKind, PUBLIC_PARTICIPANT};
use crate::entities::department::{DepartmentId, DepartmentRole};
use crate::entities::transport::PrincipalId;
use crate::entities::value_objects::{ChannelSlug, DepartmentSlug, PrincipalSlug};

use super::canonical;
use super::document::{
    AgentModel, AgentSpec, BindingOmission, BindingSpec, Blueprint, BudgetSpec, BuiltinName,
    ChangeWatcherSpec, DeskAccess, DeskSpec, EscalationSpec, FormatVersion, GrantSource, Holder,
    HttpGrant, McpGrant, Omission, PinnedModel, ProcedureBindingSpec, RequestSpec, ResponderSpec,
    RolesSpec, RoomSpec, ScheduleSpec, SkillSpec, SponsorsSpec, TargetDate, TemplateBindingSpec,
    ToolGrant, UnitSpec, WebhookTriggerSpec,
};
use super::parse::{
    self, Encoding, MAX_AGENTS, MAX_CHANNELS, MAX_DOCUMENT_BYTES, MAX_PROCEDURES, MAX_SKILLS,
    MAX_UNIT_MEMBERS, MAX_UNITS, too_large,
};

/// A written binding's key: its form, then its agent, template or procedure.
fn written_key(spec: &BindingSpec) -> (u8, String) {
    match spec.form() {
        super::document::BindingForm::Responder(responder) => (0, responder.agent.to_string()),
        super::document::BindingForm::Template(template) => (1, template.name.clone()),
        super::document::BindingForm::Procedure(procedure) => (2, procedure.id.to_string()),
    }
}

/// `blueprint.unit_archived`: an archived unit admits no configuration, so it is not exported.
pub fn unit_archived(slug: &DepartmentSlug) -> AppError {
    AppError::Conflict(format!(
        "blueprint.unit_archived: the unit `{slug}` is archived; restore it to export it"
    ))
}

fn over(count: usize, bound: usize, what: &str) -> AppResult<()> {
    if count > bound {
        return Err(too_large(format!(
            "the subtree holds more than {bound} {what}; a document carries at most {bound}"
        )));
    }
    Ok(())
}

/// Build the document for the state's target unit.
pub fn export(state: &UnitState) -> AppResult<Blueprint> {
    let target = state
        .units
        .first()
        .ok_or_else(|| AppError::Internal("blueprint state has no target unit".into()))?;
    if target.department.is_archived() {
        return Err(unit_archived(&target.department.slug));
    }
    over(state.units.len(), MAX_UNITS, "units")?;
    over(state.agents.len(), MAX_AGENTS, "agents")?;
    over(state.skills.len(), MAX_SKILLS, "skills")?;
    over(state.channels.len(), MAX_CHANNELS, "desks and rooms")?;
    for unit in &state.units {
        over(unit.members.len(), MAX_UNIT_MEMBERS, "members in one unit")?;
    }

    // More procedures than a document holds, or a document past its bounds with them, exports
    // without them (B2-F4): the rest of the unit still travels.
    if state.procedures.len() <= MAX_PROCEDURES
        && let Ok(blueprint) = document(state, target, true)
    {
        return Ok(blueprint);
    }
    document(state, target, false)
}

/// The target's document, with its procedures or with each listed as left out, refused when it
/// does not re-import.
fn document(
    state: &UnitState,
    target: &UnitRecord,
    write_procedures: bool,
) -> AppResult<Blueprint> {
    let mut context = Context::new(state);
    context.write_procedures = write_procedures;
    let mut omitted = Vec::new();
    let mut written = HashSet::new();
    let unit = context.unit(target, &mut written, &mut omitted);
    let mut blueprint = Blueprint {
        format_version: FormatVersion,
        unit,
        omitted,
    };
    canonical::normalize(&mut blueprint);
    // Every export re-imports: the parser's own rules, then its byte bound.
    parse::validate(&blueprint).map_err(|error| {
        let detail = match error {
            AppError::BadRequest(detail) => detail,
            other => other.to_string(),
        };
        too_large(format!(
            "the unit's setup does not fit the document format ({detail})"
        ))
    })?;
    let bytes = canonical::canonical_json(&blueprint)?.len();
    if bytes > MAX_DOCUMENT_BYTES {
        return Err(too_large(format!(
            "the exported document would be {bytes} bytes; at most {MAX_DOCUMENT_BYTES} are accepted"
        )));
    }
    Ok(blueprint)
}

/// The bytes of one encoding: canonical JSON, or YAML rendered from the same value. Either is
/// refused over the byte bound, so whatever is returned re-imports.
pub fn encode(blueprint: &Blueprint, encoding: Encoding) -> AppResult<Vec<u8>> {
    let bytes = match encoding {
        Encoding::Json => canonical::canonical_json(blueprint)?,
        Encoding::Yaml => serde_yaml::to_string(blueprint)
            .map_err(|error| {
                AppError::Internal(format!("blueprint YAML rendering failed: {error}"))
            })?
            .into_bytes(),
    };
    if bytes.len() > MAX_DOCUMENT_BYTES {
        return Err(too_large(format!(
            "the exported document would be {} bytes; at most {MAX_DOCUMENT_BYTES} are accepted",
            bytes.len()
        )));
    }
    Ok(bytes)
}

struct Context<'a> {
    children: HashMap<DepartmentId, Vec<&'a UnitRecord>>,
    archived: HashMap<DepartmentId, Vec<&'a DepartmentSlug>>,
    addresses: HashMap<PrincipalId, Option<&'a PrincipalSlug>>,
    agents: HashMap<PrincipalId, &'a AgentRecord>,
    skills: HashMap<DepartmentId, Vec<&'a SkillRecord>>,
    channels: HashMap<DepartmentId, Vec<&'a ChannelRecord>>,
    /// Each desk's bindings, in id order.
    bindings: HashMap<uuid::Uuid, Vec<&'a PlanBinding>>,
    /// Each desk's schedules (B2).
    schedules: HashMap<uuid::Uuid, Vec<&'a PlanSchedule>>,
    /// Each desk's portable webhook triggers (zero secrets/endpoint keys).
    webhooks: HashMap<uuid::Uuid, Vec<&'a PlanWebhookTrigger>>,
    /// Each desk's portable change-watchers.
    watchers: HashMap<uuid::Uuid, Vec<&'a PlanChangeWatcher>>,
    /// Each unit's procedures (B2).
    procedures: HashMap<DepartmentId, Vec<&'a UnitProcedure>>,
    /// Each unit's generated OpenAPI/GraphQL HTTP operations (never credentials).
    http_operations: HashMap<
        DepartmentId,
        Vec<&'a crate::application::ports::blueprint::HttpConnectionOperationRecord>,
    >,
    /// Whether the procedures are written, or each is listed as left out (B2-F4).
    write_procedures: bool,
}

impl<'a> Context<'a> {
    fn new(state: &'a UnitState) -> Self {
        let mut children: HashMap<_, Vec<_>> = HashMap::new();
        for unit in state.units.iter().skip(1) {
            if let Some(parent) = unit.department.parent_id {
                children.entry(parent).or_default().push(unit);
            }
        }
        for siblings in children.values_mut() {
            siblings.sort_by(|a, b| a.department.slug.cmp(&b.department.slug));
        }
        let mut archived: HashMap<_, Vec<_>> = HashMap::new();
        for unit in &state.archived {
            archived.entry(unit.parent).or_default().push(&unit.slug);
        }
        let mut skills: HashMap<_, Vec<_>> = HashMap::new();
        for skill in &state.skills {
            skills.entry(skill.unit).or_default().push(skill);
        }
        let mut channels: HashMap<_, Vec<_>> = HashMap::new();
        for channel in &state.channels {
            channels
                .entry(channel.channel.department_id)
                .or_default()
                .push(channel);
        }
        let mut bindings: HashMap<_, Vec<_>> = HashMap::new();
        for binding in &state.bindings {
            bindings.entry(binding.desk).or_default().push(binding);
        }
        let mut schedules: HashMap<_, Vec<_>> = HashMap::new();
        for schedule in &state.schedules {
            schedules.entry(schedule.desk).or_default().push(schedule);
        }
        let mut webhooks: HashMap<_, Vec<_>> = HashMap::new();
        for webhook in &state.webhooks {
            webhooks.entry(webhook.desk).or_default().push(webhook);
        }
        let mut watchers: HashMap<_, Vec<_>> = HashMap::new();
        for watcher in &state.watchers {
            watchers.entry(watcher.desk).or_default().push(watcher);
        }
        let mut procedures: HashMap<_, Vec<_>> = HashMap::new();
        for procedure in &state.procedures {
            procedures
                .entry(procedure.unit)
                .or_default()
                .push(procedure);
        }
        let mut http_operations: HashMap<_, Vec<_>> = HashMap::new();
        for op in &state.http_connection_operations {
            http_operations.entry(op.unit).or_default().push(op);
        }
        Self {
            children,
            archived,
            addresses: state
                .principals
                .iter()
                .map(|principal| (principal.id, principal.slug.as_ref()))
                .collect(),
            agents: state
                .agents
                .iter()
                .map(|agent| (agent.principal, agent))
                .collect(),
            skills,
            channels,
            bindings,
            schedules,
            webhooks,
            watchers,
            procedures,
            http_operations,
            write_procedures: true,
        }
    }

    fn address(&self, principal: PrincipalId) -> Option<&'a PrincipalSlug> {
        self.addresses.get(&principal).copied().flatten()
    }

    /// Principals by address, counting the ones without one.
    fn named(
        &self,
        principals: impl Iterator<Item = PrincipalId>,
        unaddressed: &mut u64,
    ) -> Vec<PrincipalSlug> {
        principals
            .filter_map(|principal| {
                let slug = self.address(principal).cloned();
                if slug.is_none() {
                    *unaddressed += 1;
                }
                slug
            })
            .collect()
    }

    fn unit(
        &self,
        record: &UnitRecord,
        written: &mut HashSet<PrincipalId>,
        omitted: &mut Vec<Omission>,
    ) -> UnitSpec {
        let department = &record.department;
        let slug = department.slug.clone();
        let mut unit = UnitSpec::new(slug.clone());
        unit.name = Some(department.name.clone());
        unit.description = department.description.clone();
        unit.kind = Some(department.kind);
        unit.target_date = department.target_date.map(TargetDate::Date);
        unit.charter = department.charter.clone();
        unit.escalation = department.escalation.map(EscalationSpec::Policy);
        if !record.budgets.is_empty() {
            unit.budgets = Some(
                record
                    .budgets
                    .iter()
                    .map(|budget| BudgetSpec {
                        period: budget.period,
                        cap_micros: budget.cap_micros,
                    })
                    .collect(),
            );
        }

        if !record.requests.is_empty() {
            let mut requests: Vec<RequestSpec> = record
                .requests
                .iter()
                .map(|rule| RequestSpec {
                    from: rule.from_slug.clone(),
                    max_level: rule.max_level,
                })
                .collect();
            requests.sort_by(|left, right| left.from.cmp(&right.from));
            unit.requests = Some(requests);
        }

        let mut unaddressed = 0u64;
        unit.roles = self.roles(record, &mut unaddressed);
        if !department.is_root {
            let members = self.named(record.members.iter().copied(), &mut unaddressed);
            if !members.is_empty() {
                unit.members = Some(members);
            }
        }
        if unaddressed > 0 {
            omitted.push(Omission::UnaddressedMember {
                unit: slug.clone(),
                count: unaddressed,
            });
        }

        self.skills_of(department.id, &mut unit, omitted);
        self.procedures_of(department.id, &mut unit, omitted);
        if let Some(ops) = self.http_operations.get(&department.id) {
            unit.http_operations = ops.iter().map(|row| row.spec.clone()).collect();
        }

        for member in &record.members {
            if let Some(agent) = self.agents.get(member)
                && written.insert(agent.principal)
            {
                unit.agents.push(agent_spec(agent, omitted));
            }
        }

        for channel in self.channels.get(&department.id).into_iter().flatten() {
            match channel.channel.kind {
                ChannelKind::Room => unit.rooms.push(self.room(channel, &slug, omitted)),
                ChannelKind::Desk if record.own_desk == Some(channel.channel.id) => {
                    unit.desk = Some(self.desk_spec(channel, omitted));
                }
                ChannelKind::Desk => unit.desks.push(self.desk_spec(channel, omitted)),
            }
        }

        self.omissions(record, &slug, omitted);

        for child in self.children.get(&department.id).into_iter().flatten() {
            let child = self.unit(child, written, omitted);
            unit.units.push(child);
        }
        unit
    }

    /// A desk's settings and its bindings (plan 10 p04 D1.6).
    fn desk_spec(&self, record: &ChannelRecord, omitted: &mut Vec<Omission>) -> DeskSpec {
        let mut spec = desk(record);
        spec.bindings = self.bindings(record, omitted);
        self.unwritten_schedules(record, omitted);
        spec
    }

    /// The desk's schedules no written binding carries: a company-wide binding's (r2.5), and
    /// those of a binding the document does not state (D1.6).
    fn unwritten_schedules(&self, record: &ChannelRecord, omitted: &mut Vec<Omission>) {
        let desk = &record.channel.slug;
        let schedules = self.schedules.get(&record.channel.id);
        let company_wide = schedules
            .into_iter()
            .flatten()
            .filter(|schedule| schedule.company_wide)
            .count();
        if company_wide > 0 {
            omitted.push(Omission::CompanyWideSchedule {
                desk: desk.clone(),
                count: company_wide as u64,
            });
        }
        let mut unwritten: std::collections::BTreeMap<uuid::Uuid, u64> = Default::default();
        for schedule in schedules.into_iter().flatten() {
            if !schedule.company_wide && !self.written_binding(record, schedule.binding) {
                *unwritten.entry(schedule.binding).or_default() += 1;
            }
        }
        for (binding, count) in unwritten {
            omitted.push(Omission::Schedules {
                desk: desk.clone(),
                binding,
                count,
            });
        }
    }

    /// Whether `binding` is one the desk's export writes (`binding` would return it).
    fn written_binding(&self, record: &ChannelRecord, binding: uuid::Uuid) -> bool {
        let Some(live) = self.bindings.get(&record.channel.id) else {
            return false;
        };
        let mut keys = HashSet::new();
        if !live
            .iter()
            .all(|binding| keys.insert(BindingKey::of(binding)))
        {
            return false;
        }
        live.iter().any(|candidate| {
            candidate.id == binding
                && match &candidate.form {
                    LiveBindingForm::EditedResponder { .. } => false,
                    LiveBindingForm::Responder { agent, .. } => self.address(*agent).is_some(),
                    LiveBindingForm::Template { .. } => true,
                    LiveBindingForm::Procedure => !candidate.superseded,
                }
        })
    }

    /// A written binding's schedules (r2.5): a spent one-off is omitted, and two of one name
    /// leave them all out, since a document could name neither.
    fn binding_schedules(
        &self,
        desk: &ChannelSlug,
        desk_id: uuid::Uuid,
        binding: uuid::Uuid,
        omitted: &mut Vec<Omission>,
    ) -> Option<Vec<ScheduleSpec>> {
        let live: Vec<&PlanSchedule> = self
            .schedules
            .get(&desk_id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|schedule| !schedule.company_wide && schedule.binding == binding)
            .collect();
        let mut names = HashSet::new();
        if !live
            .iter()
            .all(|schedule| names.insert(schedule.name.as_str()))
        {
            omitted.push(Omission::AmbiguousSchedules {
                desk: desk.clone(),
                binding,
            });
            return None;
        }
        let specs: Vec<ScheduleSpec> = live
            .into_iter()
            .filter_map(|schedule| {
                let (every, at) = match schedule.cadence {
                    LiveCadence::Every(seconds) => (Some(seconds), None),
                    LiveCadence::At(at) => (None, Some(at)),
                    LiveCadence::Spent => {
                        omitted.push(Omission::SpentSchedule {
                            desk: desk.clone(),
                            binding,
                            name: schedule.name.clone(),
                        });
                        return None;
                    }
                };
                Some(ScheduleSpec {
                    name: schedule.name.clone(),
                    every,
                    at,
                    timezone: schedule.timezone,
                    enabled: Some(schedule.enabled),
                })
            })
            .collect();
        (!specs.is_empty()).then_some(specs)
    }

    fn binding_webhooks(
        &self,
        desk_id: uuid::Uuid,
        binding: uuid::Uuid,
    ) -> Option<Vec<WebhookTriggerSpec>> {
        let mut specs: Vec<WebhookTriggerSpec> = self
            .webhooks
            .get(&desk_id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|trigger| trigger.binding == binding)
            .map(|trigger| WebhookTriggerSpec {
                slug: trigger.slug.clone(),
                verifier: trigger.verifier,
                verifier_config: Some(trigger.verifier_config.clone()),
                filter_rules: Some(trigger.filter_rules.clone()),
                input_mapping: Some(trigger.input_mapping.clone()),
                idempotency_key_path: trigger.idempotency_key_path.clone(),
                max_payload_bytes: Some(trigger.max_payload_bytes),
                max_runs_per_minute: Some(trigger.max_runs_per_minute),
                retention_days: Some(trigger.retention_days),
                max_dedup_rows: Some(trigger.max_dedup_rows),
            })
            .collect();
        specs.sort_by(|a, b| a.slug.cmp(&b.slug));
        (!specs.is_empty()).then_some(specs)
    }

    fn binding_watchers(
        &self,
        desk_id: uuid::Uuid,
        binding: uuid::Uuid,
    ) -> Option<Vec<ChangeWatcherSpec>> {
        let mut specs: Vec<ChangeWatcherSpec> = self
            .watchers
            .get(&desk_id)
            .into_iter()
            .flatten()
            .copied()
            .filter(|watcher| watcher.binding == binding)
            .map(|watcher| ChangeWatcherSpec {
                slug: watcher.slug.clone(),
                source_kind: watcher.source_kind,
                connection_slug: watcher.connection_slug.clone(),
                operation_name: watcher.operation_name.clone(),
                query_template: Some(watcher.query_template.clone()),
                timezone: watcher.timezone,
                check_interval_seconds: watcher.check_interval_seconds,
                diff_mode: watcher.diff_mode,
                diff_config: Some(watcher.diff_config.clone()),
                seed_without_firing: Some(watcher.seed_without_firing),
                emit_on_no_change: Some(watcher.emit_on_no_change),
                max_runs_per_poll: Some(watcher.max_runs_per_poll),
                max_runs_per_minute: Some(watcher.max_runs_per_minute),
                retention_days: Some(watcher.retention_days),
                max_seen_items: Some(watcher.max_seen_items),
                enabled: Some(watcher.enabled),
            })
            .collect();
        specs.sort_by(|a, b| a.slug.cmp(&b.slug));
        (!specs.is_empty()).then_some(specs)
    }

    /// The procedures the unit manages, each with its current publication (04C.5); one with a
    /// newer draft, or none published, goes to `omitted`.
    fn procedures_of(
        &self,
        unit_id: DepartmentId,
        unit: &mut UnitSpec,
        omitted: &mut Vec<Omission>,
    ) {
        for procedure in self.procedures.get(&unit_id).into_iter().flatten() {
            if !procedure.missing_operations.is_empty() {
                for missing in &procedure.missing_operations {
                    omitted.push(Omission::ProcedureOperation {
                        procedure: procedure.id,
                        slot: missing.slot.clone(),
                        operation: missing.operation.clone(),
                    });
                }
                continue;
            }
            match &procedure.published {
                Some(_) if !self.write_procedures => omitted.push(Omission::ProcedureLeftOut {
                    unit: unit.slug.clone(),
                    procedure: procedure.id,
                }),
                Some(spec) => unit.procedures.push(spec.clone()),
                None => omitted.push(Omission::ProcedureDraft {
                    unit: unit.slug.clone(),
                    procedure: procedure.id,
                }),
            }
        }
    }

    /// The desk's bindings the format can state, the rest in `omitted`. Two of one key leave the
    /// desk's bindings out whole: a document could name neither (D1.2).
    fn bindings(
        &self,
        record: &ChannelRecord,
        omitted: &mut Vec<Omission>,
    ) -> Option<Vec<BindingSpec>> {
        let live = self.bindings.get(&record.channel.id)?;
        let desk = &record.channel.slug;
        let mut keys = HashSet::new();
        if !live
            .iter()
            .all(|binding| keys.insert(BindingKey::of(binding)))
        {
            omitted.push(Omission::AmbiguousBindings { desk: desk.clone() });
            return None;
        }
        let mut specs: Vec<_> = live
            .iter()
            .filter_map(|binding| self.binding(desk, binding, omitted))
            .collect();
        // One binding per key (D1.2), so the key orders them the same in every company.
        specs.sort_by_cached_key(written_key);
        (!specs.is_empty()).then_some(specs)
    }

    fn binding(
        &self,
        desk: &ChannelSlug,
        binding: &PlanBinding,
        omitted: &mut Vec<Omission>,
    ) -> Option<BindingSpec> {
        let omission = |reason| Omission::Binding {
            desk: desk.clone(),
            binding: binding.id,
            reason,
        };
        let parameters = binding
            .params
            .as_object()
            .filter(|params| !params.is_empty())
            .cloned();
        let trigger = binding.trigger.map(Into::into);
        let mut spec = BindingSpec {
            responder: None,
            template: None,
            procedure: None,
            active: Some(binding.active),
            run_as: None,
            schedules: None,
            resources: None,
            webhooks: None,
            watchers: None,
        };
        match &binding.form {
            LiveBindingForm::EditedResponder { .. } => {
                omitted.push(omission(BindingOmission::EditedResponder));
                return None;
            }
            LiveBindingForm::Responder {
                agent,
                reply,
                steps,
            } => {
                let Some(agent) = self.address(*agent) else {
                    omitted.push(omission(BindingOmission::UnaddressedAgent));
                    return None;
                };
                spec.responder = Some(ResponderSpec {
                    agent: agent.clone(),
                    reply: *reply,
                    steps: (!steps.is_empty()).then(|| steps.clone()),
                });
            }
            LiveBindingForm::Template { name } => {
                spec.template = Some(TemplateBindingSpec {
                    name: name.clone(),
                    parameters,
                    trigger,
                });
            }
            LiveBindingForm::Procedure if binding.superseded => {
                omitted.push(omission(BindingOmission::SupersededVersion));
                return None;
            }
            LiveBindingForm::Procedure => {
                spec.procedure = Some(ProcedureBindingSpec {
                    id: binding.definition,
                    parameters,
                    trigger,
                });
            }
        }
        spec.schedules = self.binding_schedules(desk, binding.desk, binding.id, omitted);
        spec.webhooks = self.binding_webhooks(binding.desk, binding.id);
        spec.watchers = self.binding_watchers(binding.desk, binding.id);
        spec.run_as = self.address(binding.run_as).cloned();
        let mut resources = std::collections::BTreeMap::new();
        let mut has_opaque_resources = false;
        for (slot, resource) in &binding.resources {
            match resource {
                crate::application::ports::blueprint::LiveBindingResource::Http {
                    slug, ..
                } => {
                    resources.insert(
                        slot.clone(),
                        super::document::ConnectionRef::Http(slug.clone()),
                    );
                }
                crate::application::ports::blueprint::LiveBindingResource::Mcp { slug, .. } => {
                    resources.insert(
                        slot.clone(),
                        super::document::ConnectionRef::Mcp(slug.clone()),
                    );
                }
                crate::application::ports::blueprint::LiveBindingResource::Opaque { .. } => {
                    has_opaque_resources = true;
                }
            }
        }
        spec.resources = (!has_opaque_resources && !resources.is_empty()).then_some(resources);
        held_settings(
            desk,
            binding,
            spec.run_as.is_none(),
            has_opaque_resources,
            omitted,
        );
        Some(spec)
    }

    /// The skills the unit owns, in full; their attached files go to `omitted`.
    fn skills_of(&self, unit_id: DepartmentId, unit: &mut UnitSpec, omitted: &mut Vec<Omission>) {
        for skill in self.skills.get(&unit_id).into_iter().flatten() {
            if skill.files > 0 {
                omitted.push(Omission::SkillFiles {
                    skill: skill.slug.clone(),
                    count: skill.files,
                });
            }
            unit.skills.push(SkillSpec {
                slug: skill.slug.clone(),
                name: Some(skill.name.clone()),
                description: Some(skill.description.clone()),
                instructions: Some(skill.instructions.clone()),
                required_tools: (!skill.required_tools.is_empty())
                    .then(|| skill.required_tools.clone()),
            });
        }
    }

    /// What the unit holds that a document does not carry.
    fn omissions(&self, record: &UnitRecord, slug: &DepartmentSlug, omitted: &mut Vec<Omission>) {
        let department = &record.department;
        for connection in &record.mcp_connections {
            omitted.push(Omission::McpConnection {
                unit: slug.clone(),
                connection: connection.clone(),
            });
        }
        for connection in &record.http_connections {
            omitted.push(Omission::HttpConnection {
                unit: slug.clone(),
                slug: connection.slug.clone(),
                origin: connection.origin.clone(),
            });
        }
        for connection in &record.model_connections {
            omitted.push(Omission::ModelConnection {
                unit: slug.clone(),
                provider: connection.provider.clone(),
                default: connection.default,
            });
        }
        if record.knowledge_documents > 0 {
            omitted.push(Omission::KnowledgeDocuments {
                unit: slug.clone(),
                count: record.knowledge_documents,
            });
        }
        for archived in self.archived.get(&department.id).into_iter().flatten() {
            omitted.push(Omission::ArchivedUnit {
                unit: (*archived).clone(),
            });
        }
    }

    fn roles(&self, record: &UnitRecord, unaddressed: &mut u64) -> Option<RolesSpec> {
        let holders = |role: DepartmentRole, decider: Option<bool>| {
            record
                .roles
                .iter()
                .filter(move |held| {
                    held.role == role && decider.is_none_or(|decider| held.decider == decider)
                })
                .map(|held| held.principal)
        };
        let mut single = |role, decider| {
            let mut named = self.named(holders(role, decider), unaddressed);
            named.sort();
            named.into_iter().next().map(|slug| Holder(Some(slug)))
        };
        let lead = single(DepartmentRole::Lead, None);
        let decider = single(DepartmentRole::Sponsor, Some(true));
        let reviewers = self.named(holders(DepartmentRole::Reviewer, None), unaddressed);
        let informed = self.named(holders(DepartmentRole::Sponsor, Some(false)), unaddressed);
        let sponsors = (decider.is_some() || !informed.is_empty()).then(|| SponsorsSpec {
            decider,
            informed: (!informed.is_empty()).then_some(informed),
        });
        let roles = RolesSpec {
            lead,
            reviewers: (!reviewers.is_empty()).then_some(reviewers),
            sponsors,
        };
        (roles.lead.is_some() || roles.reviewers.is_some() || roles.sponsors.is_some())
            .then_some(roles)
    }

    fn room(
        &self,
        record: &ChannelRecord,
        unit: &DepartmentSlug,
        omitted: &mut Vec<Omission>,
    ) -> RoomSpec {
        let channel = &record.channel;
        let mut unaddressed = 0;
        let roster = self.named(record.roster.iter().copied(), &mut unaddressed);
        if unaddressed > 0 {
            omitted.push(Omission::UnaddressedMember {
                unit: unit.clone(),
                count: unaddressed,
            });
        }
        RoomSpec {
            slug: channel.slug.clone(),
            aliases: (!channel.alias_slugs.is_empty()).then(|| channel.alias_slugs.clone()),
            name: Some(channel.name.clone()),
            description: channel.description.clone(),
            enabled: Some(channel.enabled),
            roster: (!roster.is_empty()).then_some(roster),
        }
    }
}

pub(super) fn desk(record: &ChannelRecord) -> DeskSpec {
    let channel = &record.channel;
    let allowlist: Vec<_> = channel
        .participant_emails
        .iter()
        .flatten()
        .filter(|email| email.as_str() != PUBLIC_PARTICIPANT)
        .cloned()
        .collect();
    DeskSpec {
        slug: Some(channel.slug.clone()),
        aliases: (!channel.alias_slugs.is_empty()).then(|| channel.alias_slugs.clone()),
        name: Some(channel.name.clone()),
        description: channel.description.clone(),
        access: Some(match channel.access_mode {
            ChannelAccessMode::Members => DeskAccess::Members,
            ChannelAccessMode::Public => DeskAccess::Public,
        }),
        allowlist: (!allowlist.is_empty()).then_some(allowlist),
        enabled: Some(channel.enabled),
        third_parties: Some(channel.add_3rd_party),
        bindings: None,
    }
}

fn agent_spec(agent: &AgentRecord, omitted: &mut Vec<Omission>) -> AgentSpec {
    let mut kept_workflows: Vec<AgentToolAlias> = Vec::new();
    let tools: Vec<ToolGrant> = agent
        .bindings
        .iter()
        .map(|binding| match binding {
            BindingRecord::Builtin { alias, tool } => ToolGrant {
                source: GrantSource::Builtin(BuiltinName(*tool)),
                alias: default_alias(alias, *tool),
            },
            BindingRecord::Mcp {
                alias,
                connection,
                operation,
                ..
            } => ToolGrant {
                source: GrantSource::Mcp(McpGrant {
                    connection: connection.clone(),
                    operation: operation.clone(),
                }),
                alias: Some(alias.clone()),
            },
            BindingRecord::Http {
                alias,
                connection,
                operation,
                ..
            } => ToolGrant {
                source: GrantSource::Http(HttpGrant {
                    connection: connection.clone(),
                    operation: operation.clone(),
                }),
                alias: Some(alias.clone()),
            },
            BindingRecord::Workflow { alias, .. } => {
                kept_workflows.push(alias.clone());
                ToolGrant {
                    source: GrantSource::Existing(alias.clone()),
                    alias: None,
                }
            }
        })
        .collect();
    if !kept_workflows.is_empty() {
        omitted.push(Omission::WorkflowTool {
            agent: agent.slug.clone(),
            aliases: kept_workflows,
        });
    }
    AgentSpec {
        slug: agent.slug.clone(),
        name: Some(agent.name.clone()),
        description: agent.description.clone(),
        prompt: agent.system_prompt.clone(),
        model: agent.model.as_ref().map(|(provider, model)| {
            AgentModel::Pinned(PinnedModel {
                provider: provider.clone(),
                model: model.clone(),
            })
        }),
        tools: (!tools.is_empty()).then_some(tools),
        skills: (!agent.skills.is_empty()).then(|| agent.skills.clone()),
        open_to_public: Some(agent.open_to_public),
        native_permissions: Some(agent.native_permissions),
    }
}

/// A built-in bound under its own name states no alias.
pub(super) fn default_alias(
    alias: &AgentToolAlias,
    tool: AgentBuiltinTool,
) -> Option<AgentToolAlias> {
    (alias.as_str() != tool.name()).then(|| alias.clone())
}

/// A live binding's key on its desk (D1.2): its agent, its template, or its definition.
#[derive(PartialEq, Eq, Hash)]
enum BindingKey<'a> {
    Agent(PrincipalId),
    Template(&'a str),
    Definition(uuid::Uuid),
}

impl<'a> BindingKey<'a> {
    fn of(binding: &'a PlanBinding) -> Self {
        match &binding.form {
            LiveBindingForm::Responder { agent, .. }
            | LiveBindingForm::EditedResponder { agent } => Self::Agent(*agent),
            LiveBindingForm::Template { name } => Self::Template(name),
            LiveBindingForm::Procedure => Self::Definition(binding.definition),
        }
    }
}

/// What a written binding holds that the format does not carry: an unaddressed `run_as`, its
/// resource grants and its escalation settings.
fn held_settings(
    desk: &ChannelSlug,
    binding: &PlanBinding,
    unaddressed_run_as: bool,
    has_opaque_resources: bool,
    omitted: &mut Vec<Omission>,
) {
    let held = |make: fn(ChannelSlug, uuid::Uuid) -> Omission| make(desk.clone(), binding.id);
    if unaddressed_run_as {
        omitted.push(held(|desk, binding| Omission::BindingRunAs {
            desk,
            binding,
        }));
    }
    if has_opaque_resources {
        omitted.push(held(|desk, binding| Omission::BindingResources {
            desk,
            binding,
        }));
    }
    if binding.escalation {
        omitted.push(held(|desk, binding| Omission::BindingEscalation {
            desk,
            binding,
        }));
    }
}
