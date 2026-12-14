//! Reading a document (plan 10, 01B): bounded before it is parsed, structurally pre-scanned so the
//! recursive parse is bounded too, then typed, tidied and validated. Synchronous throughout.
//!
//! Pipeline: raw byte bound → iterative nesting pre-scan (JSON byte scanner, or the YAML event
//! scan that also refuses aliases, anchors, tags and multiple documents) → typed deserialize with
//! unknown fields and `null` refused at every level → tidy (trim) → validate (shapes, bounds,
//! duplicates; paths name the input's positions) → canonical order → canonical byte bound.
use std::collections::BTreeSet;

use crate::app_error::{AppError, AppResult};
use crate::application::workflow::trigger_specs::{
    DEFAULT_TRIGGER_BOUNDED_ROWS, DEFAULT_TRIGGER_RETENTION_DAYS,
    DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE, DEFAULT_WATCHER_MAX_RUNS_PER_POLL,
    DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES, DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE, WatcherSpec,
    WebhookSpec, validate_watcher_spec, validate_webhook_spec,
};
use crate::entities::agent::MAX_AGENT_SKILLS;
use crate::entities::agent_capability::{AgentBuiltinTool, MAX_AGENT_BINDINGS};
use crate::entities::channel::MAX_ROOM_MEMBERS;
use crate::entities::department::{
    DepartmentKind, MAX_DEPARTMENT_CHARTER_BYTES, MAX_DEPARTMENT_DEPTH,
};
use crate::entities::skill::{
    MAX_SKILL_DESCRIPTION_CHARS, MAX_SKILL_INSTRUCTIONS_BYTES, MAX_SKILL_NAME_CHARS,
};
use crate::entities::value_objects::{ModelName, ModelProvider, SkillSlug};
use crate::use_cases::channel::{SlugKind, is_address_slug, validate_slug};

use super::canonical;
use super::document::{
    AgentModel, AgentSpec, BindingForm, BindingSpec, Blueprint, ConnectionRef, DeskSpec,
    GrantSource, Holder, PinnedModel, ProcedureOperationSpec, ProcedureOperationTarget,
    ProcedureSpec, RoomSpec, ScheduleSpec, SkillSpec, TargetDate, UnitSpec,
};
use super::yaml_scan::{self, YamlRefusal};

/// The serialized bound, raw input and canonical JSON alike: the bound authored workflow source
/// has (`MAX_SOURCE_BYTES`).
pub const MAX_DOCUMENT_BYTES: usize = crate::application::workflow::compiler::MAX_SOURCE_BYTES;
/// Structural nesting (objects and arrays). A depth-8 unit tree needs about 24; 48 leaves room and
/// stays far under serde's recursion limit of 128.
pub const MAX_DOCUMENT_NESTING: usize = 48;
pub const MAX_UNITS: usize = 32;
pub const MAX_AGENTS: usize = 64;
pub const MAX_SKILLS: usize = 64;
/// Desks (own desks included) and rooms together.
pub const MAX_CHANNELS: usize = 64;
pub const MAX_UNIT_MEMBERS: usize = 128;
pub const MAX_REVIEWERS: usize = MAX_UNIT_MEMBERS;
pub const MAX_SPONSORS: usize = 16;
/// Generous: the product has no alias bound, and a document that cannot hold a live desk would
/// make its whole unit unexportable. The byte bound limits the document as a whole.
pub const MAX_CHANNEL_ALIASES: usize = 64;
/// A responder's custom steps, as compact JSON, at most: the early check on the steps the
/// blueprint's provisioning record carries so the responder reads back (R1-F1). That record is
/// bounded at 4096 bytes of `jsonb` text, which adds a space after every `:` and `,` (at most
/// 1.5×, R2-F1) but also renders numbers in full (`1e300` is 303 bytes), so the write measures the
/// record as the database renders it and refuses one over the bound (R3-F1).
pub const MAX_RESPONDER_STEPS_BYTES: usize = 2048;
/// Schedules per binding (gate D1.1): the product has no per-binding bound; this keeps a plan
/// bounded.
pub const MAX_BINDING_SCHEDULES: usize = 32;
/// Carried procedures in one document; their sources share the document bound (C9).
pub const MAX_PROCEDURES: usize = 64;
/// Publish-time HTTP/MCP operation selections per carried procedure.
pub const MAX_PROCEDURE_OPERATIONS: usize = 32;
/// Runtime resource slot assignments per desk binding.
pub const MAX_BINDING_RESOURCES: usize = 16;
/// Distinct HTTP connections one document may name; the company cap is checked again at apply
/// (finding 02 #11).
pub const MAX_HTTP_CONNECTIONS: usize = 32;
/// The schedule use case's interval bounds (`validate_write`), so a parsed `every` is one apply
/// can write.
pub const MIN_SCHEDULE_INTERVAL_SECONDS: u64 =
    crate::application::use_cases::schedule::MIN_INTERVAL_SECONDS as u64;
pub const MAX_SCHEDULE_INTERVAL_SECONDS: u64 =
    crate::application::use_cases::schedule::MAX_INTERVAL_SECONDS as u64;
/// Generous for the same reason as [`MAX_CHANNEL_ALIASES`].
pub const MAX_ALLOWLIST: usize = 512;
pub const MAX_REQUIRED_TOOLS: usize = 32;
pub const MAX_OMITTED: usize = 256;
/// The agent prompt bound the agent definition already enforces.
pub const MAX_AGENT_PROMPT_BYTES: usize = crate::application::agent::MAX_AGENT_TEXT_BYTES;

/// The two encodings of one document. JSON is canonical; YAML is the same value for people.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Json,
    Yaml,
}

/// `blueprint.invalid`, naming the path of the first violation.
pub fn invalid(path: &str, message: impl std::fmt::Display) -> AppError {
    AppError::BadRequest(format!("blueprint.invalid: {path}: {message}"))
}

/// `blueprint.too_large`, naming the bound.
pub fn too_large(message: impl std::fmt::Display) -> AppError {
    AppError::BadRequest(format!("blueprint.too_large: {message}"))
}

/// Two bindings of one key on one desk (04A.3).
pub(super) fn ambiguous(path: &str, message: impl std::fmt::Display) -> AppError {
    AppError::BadRequest(format!("blueprint.ambiguous_binding: {path}: {message}"))
}

/// Parse, validate and normalize one document.
pub fn parse(source: &[u8], encoding: Encoding) -> AppResult<Blueprint> {
    if source.len() > MAX_DOCUMENT_BYTES {
        return Err(too_large(format!(
            "the document is {} bytes; at most {MAX_DOCUMENT_BYTES} are accepted",
            source.len()
        )));
    }
    let mut blueprint = match encoding {
        Encoding::Json => {
            json_nesting(source)?;
            let mut decoder = serde_json::Deserializer::from_slice(source);
            let blueprint = serde_path_to_error::deserialize(&mut decoder).map_err(typed_error)?;
            decoder
                .end()
                .map_err(|error| invalid("$", format!("trailing content: {error}")))?;
            blueprint
        }
        Encoding::Yaml => {
            match yaml_scan::scan(source, MAX_DOCUMENT_NESTING) {
                Ok(()) => {}
                // libyaml's own message is private to it; `serde_yaml` reads the same events, and
                // everything before the error was scanned, so it reports the problem safely.
                Err(YamlRefusal::Syntax) => {
                    return Err(
                        match serde_yaml::from_slice::<serde::de::IgnoredAny>(source) {
                            Err(error) => invalid("$", error),
                            Ok(_) => invalid("$", "malformed YAML"),
                        },
                    );
                }
                Err(refusal) => return Err(invalid("$", refusal)),
            }
            serde_path_to_error::deserialize(serde_yaml::Deserializer::from_slice(source))
                .map_err(typed_error)?
        }
    };
    tidy(&mut blueprint);
    validate(&blueprint)?;
    canonical::normalize(&mut blueprint);
    let bytes = canonical::canonical_json(&blueprint)?.len();
    if bytes > MAX_DOCUMENT_BYTES {
        return Err(too_large(format!(
            "the canonical document is {bytes} bytes; at most {MAX_DOCUMENT_BYTES} are accepted"
        )));
    }
    Ok(blueprint)
}

fn typed_error<E: std::fmt::Display>(error: serde_path_to_error::Error<E>) -> AppError {
    let path = error.path().to_string();
    let path = if path == "." { "$".to_owned() } else { path };
    let inner = error.inner().to_string();
    match super::model_format::shape_hint(&path, &inner) {
        Some(hint) => invalid(&path, format!("{inner}; expected {hint}")),
        None => invalid(&path, inner),
    }
}

/// Bound object and array nesting without recursion, before any recursive parse runs. Strings
/// and their escapes are skipped, so brackets inside text do not count.
pub(super) fn json_nesting(source: &[u8]) -> AppResult<()> {
    let mut depth = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, byte) in source.iter().enumerate() {
        if in_string {
            match (escaped, byte) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match byte {
            b'"' => in_string = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_DOCUMENT_NESTING {
                    return Err(invalid(
                        "$",
                        format!(
                            "byte {offset}: nesting deeper than {MAX_DOCUMENT_NESTING} levels is refused"
                        ),
                    ));
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    Ok(())
}

/// Trim text as the write normalizers do. Skill instructions are a file body and stay as written.
fn tidy(blueprint: &mut Blueprint) {
    tidy_unit(&mut blueprint.unit);
}

fn trim(value: &mut Option<String>) {
    if let Some(text) = value.as_mut() {
        let trimmed = text.trim();
        if trimmed.len() != text.len() {
            *text = trimmed.to_owned();
        }
    }
}

fn trim_slug<T: From<String> + AsRef<str>>(value: &mut T) {
    let folded = value.as_ref().trim().to_ascii_lowercase();
    if folded != value.as_ref() {
        *value = T::from(folded);
    }
}

fn trim_slugs<T: From<String> + AsRef<str>>(values: &mut Option<Vec<T>>) {
    for value in values.iter_mut().flatten() {
        trim_slug(value);
    }
}

/// The origin and method as they are stored, so the plan compares like with like: a trailing
/// slash, upper-case host, `:443` or lower-case method is not a change (finding 02 #10). A
/// value that does not parse is left for validation to refuse.
fn tidy_http_operation(op: &mut super::document::HttpConnectionOperationSpec) {
    if let Ok(origin) = crate::application::workflow::http::HttpOrigin::parse(op.origin.trim()) {
        op.origin = origin.as_str().to_owned();
    }
    if let Ok(method) =
        crate::application::integrations::destinations::HttpMethodPolicy::parse(&op.method)
    {
        op.method = method.as_str().to_owned();
    }
}

fn tidy_unit(unit: &mut UnitSpec) {
    trim_slug(&mut unit.slug);
    trim(&mut unit.name);
    trim(&mut unit.description);
    trim(&mut unit.charter);
    trim_slugs(&mut unit.members);
    if let Some(roles) = unit.roles.as_mut() {
        if let Some(Holder(Some(lead))) = roles.lead.as_mut() {
            trim_slug(lead);
        }
        trim_slugs(&mut roles.reviewers);
        if let Some(sponsors) = roles.sponsors.as_mut() {
            if let Some(Holder(Some(decider))) = sponsors.decider.as_mut() {
                trim_slug(decider);
            }
            trim_slugs(&mut sponsors.informed);
        }
    }
    for skill in &mut unit.skills {
        trim_slug(&mut skill.slug);
        trim(&mut skill.name);
        trim(&mut skill.description);
    }
    for agent in &mut unit.agents {
        trim_slug(&mut agent.slug);
        trim(&mut agent.name);
        trim(&mut agent.description);
        trim(&mut agent.prompt);
        trim_slugs(&mut agent.skills);
        if let Some(AgentModel::Pinned(pinned)) = agent.model.as_mut() {
            *pinned = PinnedModel {
                provider: ModelProvider::canonical(&pinned.provider),
                model: ModelName::canonical(&pinned.model),
            };
        }
    }
    for desk in unit.desk.iter_mut().chain(unit.desks.iter_mut()) {
        if let Some(slug) = desk.slug.as_mut() {
            trim_slug(slug);
        }
        trim_slugs(&mut desk.aliases);
        trim(&mut desk.name);
        trim(&mut desk.description);
        trim_slugs(&mut desk.allowlist);
    }
    for binding in unit
        .desk
        .iter_mut()
        .chain(unit.desks.iter_mut())
        .flat_map(|desk| desk.bindings.iter_mut().flatten())
    {
        for schedule in binding.schedules.iter_mut().flatten() {
            let trimmed = schedule.name.trim();
            if trimmed.len() != schedule.name.len() {
                schedule.name = trimmed.to_owned();
            }
        }
    }
    for procedure in &mut unit.procedures {
        let title = procedure.title.trim();
        if title.len() != procedure.title.len() {
            procedure.title = title.to_owned();
        }
    }
    for op in &mut unit.http_operations {
        tidy_http_operation(op);
    }
    for room in &mut unit.rooms {
        trim_slug(&mut room.slug);
        trim_slugs(&mut room.aliases);
        trim(&mut room.name);
        trim(&mut room.description);
        trim_slugs(&mut room.roster);
    }
    for child in &mut unit.units {
        tidy_unit(child);
    }
}

/// Counts and namespaces across the whole document.
#[derive(Default)]
struct Totals {
    units: usize,
    agents: usize,
    skills: usize,
    channels: usize,
    unit_slugs: BTreeSet<String>,
    procedures: BTreeSet<uuid::Uuid>,
    skill_slugs: BTreeSet<String>,
    /// Desks, rooms, their aliases and agents: one company address namespace (plan 03).
    addresses: BTreeSet<String>,
    /// Generated HTTP operations by `(connection_slug, operation_slug)`.
    http_operations: BTreeSet<(String, String)>,
    /// Count of generated HTTP operations per connection slug.
    http_operations_per_connection: std::collections::BTreeMap<String, usize>,
    /// Company-unique webhook trigger slugs across all desks/bindings in this document.
    webhook_slugs: BTreeSet<String>,
    /// Company-unique change-watcher slugs across all desks/bindings in this document.
    watcher_slugs: BTreeSet<String>,
}

/// Validate the tidied document; the first violation is refused with its path.
pub(super) fn validate(blueprint: &Blueprint) -> AppResult<()> {
    if blueprint.omitted.len() > MAX_OMITTED {
        return Err(invalid(
            "omitted",
            format!("at most {MAX_OMITTED} entries are accepted"),
        ));
    }
    let mut totals = Totals::default();
    validate_unit(&blueprint.unit, "unit", 1, &mut totals)
}

fn validate_unit(unit: &UnitSpec, path: &str, depth: usize, totals: &mut Totals) -> AppResult<()> {
    if depth > MAX_DEPARTMENT_DEPTH {
        return Err(invalid(
            path,
            format!("units nest at most {MAX_DEPARTMENT_DEPTH} deep"),
        ));
    }
    totals.units += 1;
    if totals.units > MAX_UNITS {
        return Err(invalid(
            path,
            format!("at most {MAX_UNITS} units are accepted"),
        ));
    }
    address(
        &format!("{path}.slug"),
        &unit.slug,
        SlugKind::DepartmentAddress,
    )?;
    if !totals.unit_slugs.insert(unit.slug.to_string()) {
        return Err(invalid(
            &format!("{path}.slug"),
            "this unit slug is stated twice",
        ));
    }
    required_text(&format!("{path}.name"), unit.name.as_deref())?;
    if unit
        .charter
        .as_ref()
        .is_some_and(|charter| charter.len() > MAX_DEPARTMENT_CHARTER_BYTES)
    {
        return Err(invalid(
            &format!("{path}.charter"),
            format!("at most {MAX_DEPARTMENT_CHARTER_BYTES} bytes"),
        ));
    }
    if unit.kind == Some(DepartmentKind::Standing)
        && matches!(unit.target_date, Some(TargetDate::Date(_)))
    {
        return Err(invalid(
            &format!("{path}.target_date"),
            "only a goal has a target date",
        ));
    }
    if let Some(budgets) = &unit.budgets {
        validate_budgets(budgets, path)?;
    }
    if let Some(requests) = &unit.requests {
        validate_requests(requests, &unit.slug, path)?;
    }
    if let Some(roles) = &unit.roles {
        validate_roles(roles, path)?;
    }
    if let Some(members) = &unit.members {
        principal_set(&format!("{path}.members"), members, MAX_UNIT_MEMBERS)?;
    }
    validate_contents(unit, path, totals)?;
    for (index, child) in unit.units.iter().enumerate() {
        validate_unit(child, &format!("{path}.units[{index}]"), depth + 1, totals)?;
    }
    Ok(())
}

fn validate_budgets(budgets: &[super::document::BudgetSpec], path: &str) -> AppResult<()> {
    let mut periods = BTreeSet::new();
    for (index, budget) in budgets.iter().enumerate() {
        let at = format!("{path}.budgets[{index}]");
        if !periods.insert(budget.period) {
            return Err(invalid(&at, "one budget per period"));
        }
        if budget.cap_micros == 0 || budget.cap_micros > i64::MAX as u64 {
            return Err(invalid(
                &format!("{at}.cap_micros"),
                "a cap is a positive amount of micros",
            ));
        }
    }
    Ok(())
}

/// One rule per asking unit, never the unit itself, at most as many as a unit may hold.
fn validate_requests(
    requests: &[super::document::RequestSpec],
    unit: &crate::entities::value_objects::DepartmentSlug,
    path: &str,
) -> AppResult<()> {
    let limit = crate::application::ports::department::MAX_REQUEST_RULES;
    if requests.len() > limit {
        return Err(invalid(
            &format!("{path}.requests"),
            format!("at most {limit} request rules"),
        ));
    }
    let mut from = BTreeSet::new();
    for (index, request) in requests.iter().enumerate() {
        let at = format!("{path}.requests[{index}]");
        if !from.insert(&request.from) {
            return Err(invalid(&at, "one request rule per unit"));
        }
        if request.from == *unit {
            return Err(invalid(
                &format!("{at}.from"),
                "a unit's request rules name other units",
            ));
        }
    }
    Ok(())
}

fn validate_roles(roles: &super::document::RolesSpec, path: &str) -> AppResult<()> {
    if let Some(lead) = roles.lead.as_ref().and_then(|holder| holder.0.as_ref()) {
        principal(&format!("{path}.roles.lead"), lead)?;
    }
    if let Some(reviewers) = &roles.reviewers {
        principal_set(&format!("{path}.roles.reviewers"), reviewers, MAX_REVIEWERS)?;
    }
    if let Some(sponsors) = &roles.sponsors {
        let at = format!("{path}.roles.sponsors");
        let decider = sponsors
            .decider
            .as_ref()
            .and_then(|holder| holder.0.as_ref());
        if let Some(decider) = decider {
            principal(&format!("{at}.decider"), decider)?;
        }
        if let Some(informed) = &sponsors.informed {
            principal_set(&format!("{at}.informed"), informed, MAX_SPONSORS)?;
            if decider.is_some_and(|decider| informed.contains(decider)) {
                return Err(invalid(
                    &format!("{at}.informed"),
                    "the deciding sponsor is not also an informed one",
                ));
            }
            if informed.len() + usize::from(decider.is_some()) > MAX_SPONSORS {
                return Err(invalid(&at, format!("at most {MAX_SPONSORS} sponsors")));
            }
        }
    }
    Ok(())
}

/// The skills, agents, desks and rooms a unit states.
fn validate_contents(unit: &UnitSpec, path: &str, totals: &mut Totals) -> AppResult<()> {
    for (index, skill) in unit.skills.iter().enumerate() {
        validate_skill(skill, &format!("{path}.skills[{index}]"), totals)?;
    }
    for (index, agent) in unit.agents.iter().enumerate() {
        validate_agent(agent, &format!("{path}.agents[{index}]"), totals)?;
    }
    if let Some(desk) = &unit.desk {
        // A unit the document creates gets its desk at the unit's slug.
        let own = desk
            .slug
            .as_ref()
            .map_or(unit.slug.as_str(), |slug| slug.as_str());
        validate_desk(desk, own, &format!("{path}.desk"), totals)?;
    }
    for (index, desk) in unit.desks.iter().enumerate() {
        let at = format!("{path}.desks[{index}]");
        let Some(slug) = &desk.slug else {
            return Err(invalid(&at, "a desk states its `slug`"));
        };
        validate_desk(desk, slug.as_str(), &at, totals)?;
    }
    for (index, room) in unit.rooms.iter().enumerate() {
        validate_room(room, &format!("{path}.rooms[{index}]"), totals)?;
    }
    for (index, procedure) in unit.procedures.iter().enumerate() {
        validate_procedure(procedure, &format!("{path}.procedures[{index}]"), totals)?;
    }
    for (index, op) in unit.http_operations.iter().enumerate() {
        validate_http_operation(op, &format!("{path}.http_operations[{index}]"), totals)?;
    }
    Ok(())
}

fn validate_http_operation(
    op: &super::document::HttpConnectionOperationSpec,
    path: &str,
    totals: &mut Totals,
) -> AppResult<()> {
    use crate::application::integrations::{
        catalog::mcp_directory::validate_https_public_origin,
        spec_import::MAX_SPEC_OPERATIONS_PER_CONNECTION,
    };
    use crate::application::workflow::http::HttpOrigin;
    let parsed_origin = HttpOrigin::parse(&op.origin).map_err(|_| {
        invalid(
            &format!("{path}.origin"),
            "must be a pinned public HTTPS origin without credentials, path, or query",
        )
    })?;
    if !parsed_origin.as_str().starts_with("https://")
        || validate_https_public_origin(parsed_origin.as_str()).is_err()
    {
        return Err(invalid(
            &format!("{path}.origin"),
            "must be a pinned public HTTPS origin without credentials, path, or query",
        ));
    }
    op.to_generated()
        .map_err(|err| invalid(path, format!("invalid generated HTTP operation: {err}")))?;
    let key = (
        op.connection.as_str().to_owned(),
        op.operation_slug.as_str().to_owned(),
    );
    if !totals.http_operations.insert(key.clone()) {
        return Err(invalid(
            path,
            format!(
                "duplicate HTTP operation `{}` on connection `{}`",
                op.operation_slug, op.connection
            ),
        ));
    }
    if !totals.http_operations_per_connection.contains_key(&key.0)
        && totals.http_operations_per_connection.len() >= MAX_HTTP_CONNECTIONS
    {
        return Err(invalid(
            path,
            format!("at most {MAX_HTTP_CONNECTIONS} HTTP connections per document"),
        ));
    }
    let count = totals
        .http_operations_per_connection
        .entry(key.0)
        .or_default();
    *count += 1;
    if *count > MAX_SPEC_OPERATIONS_PER_CONNECTION {
        return Err(invalid(
            path,
            format!(
                "at most {MAX_SPEC_OPERATIONS_PER_CONNECTION} generated HTTP operations per connection"
            ),
        ));
    }
    Ok(())
}

/// A carried procedure (04C.1): the editor's draft bounds (`DraftContent::check`), one entry per
/// id across the document.
fn validate_procedure(procedure: &ProcedureSpec, path: &str, totals: &mut Totals) -> AppResult<()> {
    use crate::application::workflow::templates::{MAX_DESCRIPTION_BYTES, MAX_TITLE_BYTES};
    if procedure.id.is_nil() {
        return Err(invalid(&format!("{path}.id"), "a procedure id is not nil"));
    }
    if !totals.procedures.insert(procedure.id) {
        return Err(invalid(
            &format!("{path}.id"),
            "this procedure is stated twice",
        ));
    }
    if totals.procedures.len() > MAX_PROCEDURES {
        return Err(invalid(
            path,
            format!("at most {MAX_PROCEDURES} procedures are accepted"),
        ));
    }
    if procedure.title.is_empty() || procedure.title.len() > MAX_TITLE_BYTES {
        return Err(invalid(
            &format!("{path}.title"),
            format!("a title of 1 to {MAX_TITLE_BYTES} bytes"),
        ));
    }
    if procedure.description.len() > MAX_DESCRIPTION_BYTES {
        return Err(invalid(
            &format!("{path}.description"),
            format!("at most {MAX_DESCRIPTION_BYTES} bytes"),
        ));
    }
    let bound = crate::application::workflow::compiler::MAX_SOURCE_BYTES;
    if procedure.source.trim().is_empty() || procedure.source.len() > bound {
        return Err(invalid(
            &format!("{path}.source"),
            format!("workflow source of 1 to {bound} bytes"),
        ));
    }
    if let Some(operations) = &procedure.operations {
        validate_procedure_operations(operations, &format!("{path}.operations"))?;
    }
    Ok(())
}

fn validate_procedure_operations(
    operations: &[ProcedureOperationSpec],
    path: &str,
) -> AppResult<()> {
    if operations.len() > MAX_PROCEDURE_OPERATIONS {
        return Err(invalid(
            path,
            format!("at most {MAX_PROCEDURE_OPERATIONS} operations on a procedure"),
        ));
    }
    let mut seen = BTreeSet::new();
    for (index, operation) in operations.iter().enumerate() {
        let at = format!("{path}[{index}]");
        if let ProcedureOperationTarget::Http(http) = &operation.target {
            crate::entities::value_objects::HttpConnectionSlug::parse(http.connection.as_str())
                .map_err(|error| invalid(&format!("{at}.http.connection"), error))?;
        }
        let key = (
            operation.slot.as_ref().map(|slot| slot.as_str()),
            operation.operation().as_str(),
        );
        if !seen.insert(key) {
            return Err(invalid(
                &at,
                "this procedure already states that slot and operation pair",
            ));
        }
    }
    Ok(())
}

/// A binding's schedules (04B, gate D1.1, r2.8): the schedule use case's shapes refused early,
/// unique names, and the per-binding bound.
fn validate_schedules(schedules: &[ScheduleSpec], path: &str) -> AppResult<()> {
    if schedules.len() > MAX_BINDING_SCHEDULES {
        return Err(invalid(
            path,
            format!("at most {MAX_BINDING_SCHEDULES} schedules on a binding"),
        ));
    }
    let mut names = BTreeSet::new();
    for (index, schedule) in schedules.iter().enumerate() {
        let at = format!("{path}[{index}]");
        if schedule.name.is_empty() {
            return Err(invalid(&format!("{at}.name"), "cannot be empty"));
        }
        if !names.insert(schedule.name.as_str()) {
            return Err(invalid(
                &format!("{at}.name"),
                "this binding already states a schedule of this name",
            ));
        }
        match (schedule.every, schedule.at) {
            (Some(seconds), None) => {
                if !(MIN_SCHEDULE_INTERVAL_SECONDS..=MAX_SCHEDULE_INTERVAL_SECONDS)
                    .contains(&seconds)
                {
                    return Err(invalid(
                        &format!("{at}.every"),
                        format!(
                            "from {MIN_SCHEDULE_INTERVAL_SECONDS} to \
                             {MAX_SCHEDULE_INTERVAL_SECONDS} seconds"
                        ),
                    ));
                }
            }
            (None, Some(_)) => {}
            _ => return Err(invalid(&at, "exactly one of `every` and `at`")),
        }
    }
    Ok(())
}

fn required_text(path: &str, value: Option<&str>) -> AppResult<()> {
    if value.is_some_and(str::is_empty) {
        return Err(invalid(path, "cannot be empty"));
    }
    Ok(())
}

/// A slug of the address namespace: the `addresses_slug_format` shape and no reserved suffix.
fn address(path: &str, slug: &str, kind: SlugKind) -> AppResult<()> {
    if !is_address_slug(slug) {
        return Err(invalid(
            path,
            format!("`{slug}` is not an address: use lowercase letters, digits and inner hyphens"),
        ));
    }
    validate_slug(slug, kind).map_err(|error| invalid(path, error))
}

fn principal(path: &str, slug: &str) -> AppResult<()> {
    address(path, slug, SlugKind::PersonAddress)
}

fn principal_set(path: &str, slugs: &[impl AsRef<str>], bound: usize) -> AppResult<()> {
    if slugs.len() > bound {
        return Err(invalid(path, format!("at most {bound} entries")));
    }
    let mut seen = BTreeSet::new();
    for (index, slug) in slugs.iter().enumerate() {
        let at = format!("{path}[{index}]");
        principal(&at, slug.as_ref())?;
        if !seen.insert(slug.as_ref()) {
            return Err(invalid(&at, "stated twice in a set"));
        }
    }
    Ok(())
}

fn claim_address(path: &str, slug: &str, totals: &mut Totals) -> AppResult<()> {
    if !totals.addresses.insert(slug.to_owned()) {
        return Err(invalid(
            path,
            format!(
                "`{slug}` names two things; desks, rooms, aliases and agents share one address namespace"
            ),
        ));
    }
    Ok(())
}

fn validate_skill(skill: &SkillSpec, path: &str, totals: &mut Totals) -> AppResult<()> {
    totals.skills += 1;
    if totals.skills > MAX_SKILLS {
        return Err(invalid(
            path,
            format!("at most {MAX_SKILLS} skills are accepted"),
        ));
    }
    SkillSlug::parse(skill.slug.as_str())
        .map_err(|error| invalid(&format!("{path}.slug"), error))?;
    if !totals.skill_slugs.insert(skill.slug.to_string()) {
        return Err(invalid(
            &format!("{path}.slug"),
            "this skill slug is stated twice",
        ));
    }
    if let Some(name) = &skill.name {
        required_text(&format!("{path}.name"), Some(name))?;
        if name.chars().count() > MAX_SKILL_NAME_CHARS {
            return Err(invalid(
                &format!("{path}.name"),
                format!("at most {MAX_SKILL_NAME_CHARS} characters"),
            ));
        }
    }
    if let Some(description) = &skill.description {
        required_text(&format!("{path}.description"), Some(description))?;
        if description.chars().count() > MAX_SKILL_DESCRIPTION_CHARS {
            return Err(invalid(
                &format!("{path}.description"),
                format!("at most {MAX_SKILL_DESCRIPTION_CHARS} characters"),
            ));
        }
    }
    if let Some(instructions) = &skill.instructions {
        if instructions.trim().is_empty() {
            return Err(invalid(&format!("{path}.instructions"), "cannot be empty"));
        }
        if instructions.len() > MAX_SKILL_INSTRUCTIONS_BYTES {
            return Err(invalid(
                &format!("{path}.instructions"),
                format!("at most {MAX_SKILL_INSTRUCTIONS_BYTES} bytes"),
            ));
        }
    }
    if let Some(tools) = &skill.required_tools {
        let at = format!("{path}.required_tools");
        if tools.len() > MAX_REQUIRED_TOOLS {
            return Err(invalid(
                &at,
                format!("at most {MAX_REQUIRED_TOOLS} entries"),
            ));
        }
        let mut seen = BTreeSet::new();
        for (index, tool) in tools.iter().enumerate() {
            if !seen.insert(tool) {
                return Err(invalid(&format!("{at}[{index}]"), "stated twice in a set"));
            }
        }
    }
    Ok(())
}

fn validate_agent(agent: &AgentSpec, path: &str, totals: &mut Totals) -> AppResult<()> {
    totals.agents += 1;
    if totals.agents > MAX_AGENTS {
        return Err(invalid(
            path,
            format!("at most {MAX_AGENTS} agents are accepted"),
        ));
    }
    let slug_path = format!("{path}.slug");
    address(&slug_path, agent.slug.as_str(), SlugKind::AgentSlug)?;
    claim_address(&slug_path, agent.slug.as_str(), totals)?;
    required_text(&format!("{path}.name"), agent.name.as_deref())?;
    if agent
        .prompt
        .as_ref()
        .is_some_and(|prompt| prompt.len() > MAX_AGENT_PROMPT_BYTES)
    {
        return Err(invalid(
            &format!("{path}.prompt"),
            format!("at most {MAX_AGENT_PROMPT_BYTES} bytes"),
        ));
    }
    if let Some(AgentModel::Pinned(pinned)) = &agent.model
        && (pinned.provider.is_empty() || pinned.model.is_empty())
    {
        return Err(invalid(
            &format!("{path}.model"),
            "a model states a provider and a model name",
        ));
    }
    if let Some(tools) = &agent.tools {
        let at = format!("{path}.tools");
        if tools.len() > MAX_AGENT_BINDINGS {
            return Err(invalid(&at, format!("at most {MAX_AGENT_BINDINGS} tools")));
        }
        let mut aliases = BTreeSet::new();
        for (index, grant) in tools.iter().enumerate() {
            let at = format!("{at}[{index}]");
            if let GrantSource::Http(http) = &grant.source {
                crate::entities::value_objects::HttpConnectionSlug::parse(http.connection.as_str())
                    .map_err(|error| invalid(&format!("{at}.connection"), error))?;
            }
            if let Some(alias) = &grant.alias {
                // The rule `AgentToolBinding::validate` applies: a reserved alias names exactly
                // its own built-in.
                let reserved = alias.as_str().starts_with("message.")
                    || AgentBuiltinTool::parse(alias.as_str()).is_some();
                let own = matches!(&grant.source,
                    GrantSource::Builtin(tool) if tool.0.name() == alias.as_str());
                if reserved && !own {
                    return Err(invalid(
                        &format!("{at}.alias"),
                        "a reserved alias names exactly its own built-in",
                    ));
                }
            }
            if let Some(alias) = grant.stated_alias()
                && !aliases.insert(alias.to_owned())
            {
                return Err(invalid(&at, format!("the alias `{alias}` is stated twice")));
            }
        }
    }
    if let Some(skills) = &agent.skills {
        let at = format!("{path}.skills");
        if skills.len() > MAX_AGENT_SKILLS {
            return Err(invalid(&at, format!("at most {MAX_AGENT_SKILLS} skills")));
        }
        let mut seen = BTreeSet::new();
        for (index, skill) in skills.iter().enumerate() {
            let at = format!("{at}[{index}]");
            SkillSlug::parse(skill.as_str()).map_err(|error| invalid(&at, error))?;
            if !seen.insert(skill.as_str()) {
                return Err(invalid(&at, "stated twice"));
            }
        }
    }
    Ok(())
}

fn count_channel(path: &str, totals: &mut Totals) -> AppResult<()> {
    totals.channels += 1;
    if totals.channels > MAX_CHANNELS {
        return Err(invalid(
            path,
            format!("at most {MAX_CHANNELS} desks and rooms are accepted"),
        ));
    }
    Ok(())
}

fn aliases(
    path: &str,
    primary: &str,
    aliases: Option<&[impl AsRef<str>]>,
    kind: SlugKind,
    totals: &mut Totals,
) -> AppResult<()> {
    let Some(aliases) = aliases else {
        return Ok(());
    };
    if aliases.len() > MAX_CHANNEL_ALIASES {
        return Err(invalid(
            path,
            format!("at most {MAX_CHANNEL_ALIASES} aliases"),
        ));
    }
    for (index, alias) in aliases.iter().enumerate() {
        let at = format!("{path}[{index}]");
        address(&at, alias.as_ref(), kind)?;
        if alias.as_ref() == primary {
            return Err(invalid(&at, "an alias repeats the primary address"));
        }
        claim_address(&at, alias.as_ref(), totals)?;
    }
    Ok(())
}

fn validate_desk(desk: &DeskSpec, own: &str, path: &str, totals: &mut Totals) -> AppResult<()> {
    count_channel(path, totals)?;
    let slug_path = format!("{path}.slug");
    address(&slug_path, own, SlugKind::ChannelAddress)?;
    claim_address(&slug_path, own, totals)?;
    aliases(
        &format!("{path}.aliases"),
        own,
        desk.aliases.as_deref(),
        SlugKind::ChannelAlias,
        totals,
    )?;
    required_text(&format!("{path}.name"), desk.name.as_deref())?;
    if let Some(allowlist) = &desk.allowlist {
        let at = format!("{path}.allowlist");
        if allowlist.len() > MAX_ALLOWLIST {
            return Err(invalid(&at, format!("at most {MAX_ALLOWLIST} addresses")));
        }
        let mut seen = BTreeSet::new();
        for (index, email) in allowlist.iter().enumerate() {
            let at = format!("{at}[{index}]");
            let email = email.as_str();
            if email == "@public" || !email.contains('@') || email.starts_with('@') {
                return Err(invalid(
                    &at,
                    "an email address (public access is `access: public`)",
                ));
            }
            if !seen.insert(email) {
                return Err(invalid(&at, "stated twice in a set"));
            }
        }
    }
    if let Some(bindings) = &desk.bindings {
        validate_bindings(bindings, &format!("{path}.bindings"), totals)?;
    }
    Ok(())
}

/// A desk's bindings (04A, gate 10B-P04-D1 D1.1): one form each, the builder's step types and
/// count, the per-desk binding cap, and no key stated twice.
fn validate_bindings(bindings: &[BindingSpec], path: &str, totals: &mut Totals) -> AppResult<()> {
    use crate::application::workflow::provisioning::BUILDER_STEP_TYPES;
    use crate::application::workflow::templates::MAX_CUSTOM_STEPS;
    if bindings.len() > crate::domain::workflow::MAX_MESSAGE_BINDINGS_PER_CHANNEL as usize {
        return Err(invalid(
            path,
            format!(
                "at most {} bindings on a desk",
                crate::domain::workflow::MAX_MESSAGE_BINDINGS_PER_CHANNEL
            ),
        ));
    }
    let mut keys = BTreeSet::new();
    for (index, binding) in bindings.iter().enumerate() {
        let at = format!("{path}[{index}]");
        let forms = [
            binding.responder.is_some(),
            binding.template.is_some(),
            binding.procedure.is_some(),
        ];
        if forms.iter().filter(|stated| **stated).count() != 1 {
            return Err(invalid(
                &at,
                format!(
                    "exactly one of `responder`, `template` and `procedure`; expected {}",
                    super::model_format::BINDING_SHAPE
                ),
            ));
        }
        let key = match binding.form() {
            BindingForm::Responder(responder) => {
                let steps = responder.steps.as_deref().unwrap_or_default();
                if steps.len() > MAX_CUSTOM_STEPS {
                    return Err(invalid(
                        &format!("{at}.responder.steps"),
                        format!("at most {MAX_CUSTOM_STEPS} steps"),
                    ));
                }
                let bytes = serde_json::to_vec(steps).map_or(usize::MAX, |bytes| bytes.len());
                if bytes > MAX_RESPONDER_STEPS_BYTES {
                    return Err(invalid(
                        &format!("{at}.responder.steps"),
                        format!("at most {MAX_RESPONDER_STEPS_BYTES} bytes of steps"),
                    ));
                }
                for (number, step) in steps.iter().enumerate() {
                    let kind = step.definition.get("type").and_then(|kind| kind.as_str());
                    if !kind.is_some_and(|kind| BUILDER_STEP_TYPES.contains(&kind)) {
                        return Err(invalid(
                            &format!("{at}.responder.steps[{number}].type"),
                            format!("one of {}", BUILDER_STEP_TYPES.join(", ")),
                        ));
                    }
                }
                format!("responder:{}", responder.agent)
            }
            BindingForm::Template(template) => {
                required_text(&format!("{at}.template.name"), Some(template.name.as_str()))?;
                format!("template:{}", template.name)
            }
            BindingForm::Procedure(procedure) => format!("procedure:{}", procedure.id),
        };
        if let Some(schedules) = &binding.schedules {
            validate_schedules(schedules, &format!("{at}.schedules"))?;
        }
        if let Some(resources) = &binding.resources {
            validate_binding_resources(resources, &format!("{at}.resources"))?;
        }
        if let Some(webhooks) = &binding.webhooks {
            validate_webhooks(webhooks, &format!("{at}.webhooks"), totals)?;
        }
        if let Some(watchers) = &binding.watchers {
            validate_watchers(watchers, &format!("{at}.watchers"), totals)?;
        }
        if !keys.insert(key) {
            return Err(ambiguous(
                &at,
                "this desk already states a binding of the same agent, template or procedure",
            ));
        }
    }
    Ok(())
}

fn validate_binding_resources(
    resources: &std::collections::BTreeMap<crate::domain::workflow::ResourceName, ConnectionRef>,
    path: &str,
) -> AppResult<()> {
    if resources.len() > MAX_BINDING_RESOURCES {
        return Err(invalid(
            path,
            format!("at most {MAX_BINDING_RESOURCES} resource slots on a binding"),
        ));
    }
    for (slot, target) in resources {
        if let ConnectionRef::Http(slug) = target {
            crate::entities::value_objects::HttpConnectionSlug::parse(slug.as_str())
                .map_err(|error| invalid(&format!("{path}.{slot}.http"), error))?;
        }
    }
    Ok(())
}

const MAX_BINDING_EXTERNAL_TRIGGERS: usize = 32;

fn validate_json_object_bound(
    value: &serde_json::Value,
    max_bytes: usize,
    path: &str,
) -> AppResult<()> {
    if !value.is_object() {
        return Err(invalid(path, "must be a JSON object"));
    }
    let bytes = serde_json::to_vec(value).map_or(usize::MAX, |encoded| encoded.len());
    if bytes > max_bytes {
        return Err(invalid(path, format!("at most {max_bytes} bytes")));
    }
    Ok(())
}

fn validate_webhooks(
    webhooks: &[super::document::WebhookTriggerSpec],
    path: &str,
    totals: &mut Totals,
) -> AppResult<()> {
    if webhooks.len() > MAX_BINDING_EXTERNAL_TRIGGERS {
        return Err(invalid(
            path,
            format!("at most {MAX_BINDING_EXTERNAL_TRIGGERS} webhook triggers on a binding"),
        ));
    }
    for (index, webhook) in webhooks.iter().enumerate() {
        let at = format!("{path}[{index}]");
        if !totals
            .webhook_slugs
            .insert(webhook.slug.as_str().to_owned())
        {
            return Err(invalid(
                &format!("{at}.slug"),
                "duplicate webhook trigger slug in blueprint (slugs are unique per company)",
            ));
        }
        if let Some(cfg) = &webhook.verifier_config {
            validate_json_object_bound(cfg, 4096, &format!("{at}.verifier_config"))?;
        }
        if let Some(rules) = &webhook.filter_rules {
            let bytes = serde_json::to_vec(rules).map_or(usize::MAX, |encoded| encoded.len());
            if bytes > 16_384 {
                return Err(invalid(
                    &format!("{at}.filter_rules"),
                    "at most 16384 bytes",
                ));
            }
        }
        if let Some(mapping) = &webhook.input_mapping {
            validate_json_object_bound(mapping, 16_384, &format!("{at}.input_mapping"))?;
        }
        if let Some(days) = webhook.retention_days
            && !(1..=365).contains(&days)
        {
            return Err(invalid(
                &format!("{at}.retention_days"),
                "must be between 1 and 365",
            ));
        }
        if let Some(rows) = webhook.max_dedup_rows
            && !(100..=100_000).contains(&rows)
        {
            return Err(invalid(
                &format!("{at}.max_dedup_rows"),
                "must be between 100 and 100000",
            ));
        }
        // Finding 03 #10: the rules the UI applies, over the values the plan will store.
        let empty = serde_json::json!({});
        let filter_rules =
            serde_json::Value::Array(webhook.filter_rules.clone().unwrap_or_default());
        validate_webhook_spec(WebhookSpec {
            verifier_kind: webhook.verifier,
            verifier_config: webhook.verifier_config.as_ref().unwrap_or(&empty),
            filter_rules: &filter_rules,
            input_mapping: webhook.input_mapping.as_ref().unwrap_or(&empty),
            idempotency_key_path: webhook.idempotency_key_path.as_deref(),
            max_payload_bytes: webhook
                .max_payload_bytes
                .unwrap_or(DEFAULT_WEBHOOK_MAX_PAYLOAD_BYTES),
            max_runs_per_minute: webhook
                .max_runs_per_minute
                .unwrap_or(DEFAULT_WEBHOOK_MAX_RUNS_PER_MINUTE),
        })
        .map_err(|err| invalid(&format!("{at}.{}", err.field), err.message))?;
    }
    Ok(())
}

fn validate_watchers(
    watchers: &[super::document::ChangeWatcherSpec],
    path: &str,
    totals: &mut Totals,
) -> AppResult<()> {
    if watchers.len() > MAX_BINDING_EXTERNAL_TRIGGERS {
        return Err(invalid(
            path,
            format!("at most {MAX_BINDING_EXTERNAL_TRIGGERS} change-watchers on a binding"),
        ));
    }
    for (index, watcher) in watchers.iter().enumerate() {
        let at = format!("{path}[{index}]");
        if !totals
            .watcher_slugs
            .insert(watcher.slug.as_str().to_owned())
        {
            return Err(invalid(
                &format!("{at}.slug"),
                "duplicate change-watcher slug in blueprint (slugs are unique per company)",
            ));
        }
        if let Some(template) = &watcher.query_template {
            validate_json_object_bound(template, 16_384, &format!("{at}.query_template"))?;
        }
        if let Some(diff) = &watcher.diff_config {
            validate_json_object_bound(diff, 16_384, &format!("{at}.diff_config"))?;
        }
        // Finding 03 #10: the rules the UI applies, over the values the plan will store.
        let empty = serde_json::json!({});
        validate_watcher_spec(
            WatcherSpec {
                timezone: watcher.timezone,
                check_interval_seconds: watcher.check_interval_seconds,
                query_template: watcher.query_template.as_ref().unwrap_or(&empty),
                diff_mode: watcher.diff_mode,
                diff_config: watcher.diff_config.as_ref().unwrap_or(&empty),
                max_runs_per_poll: watcher
                    .max_runs_per_poll
                    .unwrap_or(DEFAULT_WATCHER_MAX_RUNS_PER_POLL),
                max_runs_per_minute: watcher
                    .max_runs_per_minute
                    .unwrap_or(DEFAULT_WATCHER_MAX_RUNS_PER_MINUTE),
                retention_days: watcher
                    .retention_days
                    .unwrap_or(DEFAULT_TRIGGER_RETENTION_DAYS),
                max_seen_items: watcher
                    .max_seen_items
                    .unwrap_or(DEFAULT_TRIGGER_BOUNDED_ROWS),
            },
            chrono::Utc::now(),
        )
        .map_err(|err| invalid(&format!("{at}.{}", err.field), err.message))?;
    }
    Ok(())
}

fn validate_room(room: &RoomSpec, path: &str, totals: &mut Totals) -> AppResult<()> {
    count_channel(path, totals)?;
    let slug_path = format!("{path}.slug");
    address(&slug_path, room.slug.as_str(), SlugKind::RoomAddress)?;
    claim_address(&slug_path, room.slug.as_str(), totals)?;
    aliases(
        &format!("{path}.aliases"),
        room.slug.as_str(),
        room.aliases.as_deref(),
        SlugKind::RoomAlias,
        totals,
    )?;
    required_text(&format!("{path}.name"), room.name.as_deref())?;
    if let Some(roster) = &room.roster {
        principal_set(&format!("{path}.roster"), roster, MAX_ROOM_MEMBERS)?;
    }
    Ok(())
}
