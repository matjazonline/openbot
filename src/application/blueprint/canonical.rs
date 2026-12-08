//! One meaning, one byte string (plan 10, 01B.3): set-valued lists and entity lists are sorted,
//! ordered lists (an agent's tools and skills) keep their order, and object keys are ordered by
//! going through `serde_json::Value`, whose map is a `BTreeMap` (the crate does not enable
//! `preserve_order`). [`document_digest`] is SHA-256 over those bytes without `omitted`; it is
//! never taken over YAML.
use sha2::{Digest, Sha256};

use crate::app_error::{AppError, AppResult};

use super::document::{Blueprint, Omission, UnitSpec};

/// Sort every set and entity list in place.
pub fn normalize(blueprint: &mut Blueprint) {
    normalize_unit(&mut blueprint.unit);
    for omission in &mut blueprint.omitted {
        if let Omission::WorkflowTool { aliases, .. } = omission {
            aliases.sort();
        }
    }
    blueprint.omitted.sort();
}

fn sort<T: Ord>(values: &mut Option<Vec<T>>) {
    if let Some(values) = values.as_mut() {
        values.sort();
    }
}

fn normalize_unit(unit: &mut UnitSpec) {
    if let Some(requests) = unit.requests.as_mut() {
        requests.sort_by(|left, right| left.from.cmp(&right.from));
    }
    if let Some(budgets) = unit.budgets.as_mut() {
        budgets.sort_by_key(|budget| budget.period);
    }
    sort(&mut unit.members);
    if let Some(roles) = unit.roles.as_mut() {
        sort(&mut roles.reviewers);
        if let Some(sponsors) = roles.sponsors.as_mut() {
            sort(&mut sponsors.informed);
        }
    }
    for skill in &mut unit.skills {
        sort(&mut skill.required_tools);
    }
    unit.skills.sort_by(|a, b| a.slug.cmp(&b.slug));
    unit.agents.sort_by(|a, b| a.slug.cmp(&b.slug));
    for desk in unit.desk.iter_mut().chain(unit.desks.iter_mut()) {
        sort(&mut desk.aliases);
        sort(&mut desk.allowlist);
        for binding in desk.bindings.iter_mut().flatten() {
            if let Some(schedules) = binding.schedules.as_mut() {
                schedules.sort_by(|a, b| a.name.cmp(&b.name));
            }
            if let Some(webhooks) = binding.webhooks.as_mut() {
                webhooks.sort_by(|a, b| a.slug.cmp(&b.slug));
            }
            if let Some(watchers) = binding.watchers.as_mut() {
                watchers.sort_by(|a, b| a.slug.cmp(&b.slug));
            }
        }
    }
    for procedure in &mut unit.procedures {
        if let Some(operations) = procedure.operations.as_mut() {
            operations.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
        }
    }
    unit.procedures.sort_by_key(|procedure| procedure.id);
    unit.http_operations.sort_by(|left, right| {
        left.connection
            .cmp(&right.connection)
            .then_with(|| left.operation_slug.cmp(&right.operation_slug))
    });
    unit.desks.sort_by(|a, b| a.slug.cmp(&b.slug));
    for room in &mut unit.rooms {
        sort(&mut room.aliases);
        sort(&mut room.roster);
    }
    unit.rooms.sort_by(|a, b| a.slug.cmp(&b.slug));
    for child in &mut unit.units {
        normalize_unit(child);
    }
    unit.units.sort_by(|a, b| a.slug.cmp(&b.slug));
}

fn value(blueprint: &Blueprint) -> AppResult<serde_json::Value> {
    serde_json::to_value(blueprint)
        .map_err(|error| AppError::Internal(format!("blueprint serialization failed: {error}")))
}

fn bytes(value: &serde_json::Value) -> AppResult<Vec<u8>> {
    serde_json::to_vec(value)
        .map_err(|error| AppError::Internal(format!("blueprint serialization failed: {error}")))
}

/// Compact JSON with ordered keys, `omitted` included: the bytes the size bound is taken over and
/// the JSON encoding export returns. The caller has normalized the document.
pub fn canonical_json(blueprint: &Blueprint) -> AppResult<Vec<u8>> {
    bytes(&value(blueprint)?)
}

/// Hex SHA-256 over the canonical JSON of the normalized document without `omitted`. Normalizes
/// a copy, so a document in any list order has the digest of its meaning.
pub fn document_digest(blueprint: &Blueprint) -> AppResult<String> {
    let mut normalized = blueprint.clone();
    normalize(&mut normalized);
    let mut value = value(&normalized)?;
    if let Some(object) = value.as_object_mut() {
        object.remove("omitted");
    }
    Ok(format!("{:x}", Sha256::digest(bytes(&value)?)))
}

/// Hex SHA-256 over the canonical JSON (ordered keys) of any serializable value: the plan digest
/// (02B.7) is taken this way.
pub fn digest_of(value: &impl serde::Serialize) -> AppResult<String> {
    let value = serde_json::to_value(value)
        .map_err(|error| AppError::Internal(format!("blueprint serialization failed: {error}")))?;
    Ok(format!("{:x}", Sha256::digest(bytes(&value)?)))
}
