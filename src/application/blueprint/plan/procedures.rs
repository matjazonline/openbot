//! Procedures carried in the document (plan 10 p04, 04C; gate `10B-P04-D1` D1.3, D1.4, r2.6): a
//! stated source the company does not have is created under the stating unit; one that differs
//! from its publication is its next revision; one equal to it is no operation. The read compiled
//! each source, so a diagnostic refuses the plan and nothing is published from it.
//!
//! What a binding of a carried procedure binds is settled before the walk, because a desk the
//! walk visits first may bind a procedure a unit further down carries.
use uuid::Uuid;

use super::{Phase, Planner};
use crate::application::blueprint::document::{ProcedureSpec, UnitSpec};
use crate::application::blueprint::operation::{
    Authority, Change, Operation, Origin, ProcedureChanges, ProcedureContent, ProcedureVersion,
    RefusalCode, UnitRef,
};
use crate::application::ports::blueprint::{
    CarriedBundle, CarriedDiagnostic, CarriedProcedure, PlanProcedure, PublishedProcedure,
};
use crate::application::workflow::roles::RoleRequirement;
use crate::domain::workflow::ResourceRequirement;

/// Maximum number of created or updated carried procedures in one agent-authored blueprint apply.
pub const MAX_AGENT_PROCEDURES: usize = 4;
/// Maximum YAML source size (bytes) of one created or updated carried procedure in an
/// agent-authored blueprint apply, keeping every proposal reviewable in full on the decision page.
pub const MAX_AGENT_PROCEDURE_BYTES: usize = 16 * 1024;

/// What a binding of a carried procedure binds, and what that version needs of the desk's unit.
pub(super) struct Carried {
    pub(super) version: ProcedureVersion,
    pub(super) requirements: Vec<RoleRequirement>,
    pub(super) resource_requirements: Vec<ResourceRequirement>,
}

/// How a carried procedure meets the company.
enum Disposition<'i> {
    Create(&'i CarriedBundle, ProcedureContent),
    Update {
        bundle: &'i CarriedBundle,
        live: &'i PlanProcedure,
        published: &'i PublishedProcedure,
        changes: ProcedureChanges,
    },
    Unchanged(&'i PublishedProcedure),
    Refused {
        code: RefusalCode,
        /// Below the entry's path.
        field: String,
        message: String,
    },
}

/// A source or operation selection the read's compile refused, with its diagnostic.
fn invalid_source<'i>(diagnostic: &CarriedDiagnostic) -> Disposition<'i> {
    let place = diagnostic
        .path
        .as_deref()
        .map_or_else(String::new, |path| format!(" (at {path})"));
    Disposition::Refused {
        code: RefusalCode::Invalid,
        field: diagnostic
            .field
            .clone()
            .unwrap_or_else(|| ".source".to_owned()),
        message: format!("{}: {}{place}", diagnostic.code, diagnostic.message),
    }
}

fn refused<'i>(code: RefusalCode, field: &str, message: &str) -> Disposition<'i> {
    Disposition::Refused {
        code,
        field: field.to_owned(),
        message: message.to_owned(),
    }
}

impl<'a> Planner<'a> {
    /// Settle what each carried procedure's bindings bind, for every unit the walk will plan: an
    /// archived unit the document leaves archived plans nothing (r2.4), and neither do its units.
    pub(super) fn carry_procedures(&mut self, spec: &UnitSpec, origin: &Origin) {
        self.agent_origin = matches!(origin, Origin::Agent { .. });
        let skipped = self
            .index
            .units
            .get(spec.slug.as_str())
            .is_some_and(|live| live.department.is_archived() && spec.archived != Some(false));
        if skipped {
            return;
        }
        for procedure in &spec.procedures {
            let carried = match self.disposition(procedure) {
                Disposition::Create(bundle, _) | Disposition::Update { bundle, .. } => Carried {
                    version: ProcedureVersion::Carried,
                    requirements: bundle.requirements.clone(),
                    resource_requirements: bundle.resource_requirements.clone(),
                },
                Disposition::Unchanged(published) => Carried {
                    version: ProcedureVersion::Published(published.version),
                    requirements: published.requirements.clone(),
                    resource_requirements: published.resource_requirements.clone(),
                },
                Disposition::Refused { .. } => continue,
            };
            self.carried.insert(procedure.id, carried);
        }
        for child in &spec.units {
            self.carry_procedures(child, origin);
        }
    }

    /// One carried procedure of `unit`, at `path`.
    pub(super) fn procedure(&mut self, spec: &ProcedureSpec, unit: &UnitRef, path: &str) {
        match self.disposition(spec) {
            Disposition::Refused {
                code,
                field,
                message,
            } => self.refuse(code, format!("{path}{field}"), message),
            Disposition::Unchanged(_) => {}
            Disposition::Create(_, content) => {
                if self.agent_origin {
                    self.agent_procedures_changed += 1;
                    if self.agent_procedures_changed > MAX_AGENT_PROCEDURES {
                        self.refuse(
                            RefusalCode::TooLarge,
                            path,
                            format!(
                                "an agent's blueprint may create or update at most \
                                 {MAX_AGENT_PROCEDURES} procedures per apply"
                            ),
                        );
                        return;
                    }
                }
                self.push(
                    Phase::Procedure,
                    Operation::CreateProcedure {
                        unit: unit.clone(),
                        id: spec.id,
                        content,
                    },
                    Authority::Unit(unit.clone()),
                );
            }
            Disposition::Update {
                live,
                published,
                changes,
                ..
            } => {
                if self.agent_origin {
                    self.agent_procedures_changed += 1;
                    if self.agent_procedures_changed > MAX_AGENT_PROCEDURES {
                        self.refuse(
                            RefusalCode::TooLarge,
                            path,
                            format!(
                                "an agent's blueprint may create or update at most \
                                 {MAX_AGENT_PROCEDURES} procedures per apply"
                            ),
                        );
                        return;
                    }
                }
                self.push(
                    Phase::Procedure,
                    Operation::UpdateProcedure {
                        procedure: spec.id,
                        revision: live.revision,
                        version: published.version,
                        content_hash: published.content_hash.clone(),
                        changes,
                    },
                    // An existing definition's authority follows its live management set (r2.3).
                    Authority::Definition(spec.id),
                );
            }
        }
    }

    /// An entry equal to its live publication is unchanged before its compile is consulted
    /// (B2-F1): what the company already runs needs no compile the plan read cannot make.
    fn disposition(&self, spec: &ProcedureSpec) -> Disposition<'a> {
        if self.inputs.managed_learning_procedures.contains(&spec.id) {
            return refused(
                RefusalCode::ManagedLearningPass,
                ".id",
                crate::application::learning::MANAGED_PASS_MESSAGE,
            );
        }
        if self.agent_origin && !self.inputs.allow_agent_procedures {
            return refused(
                RefusalCode::ProcedureSource,
                "",
                "an agent's document binds existing procedures and does not carry one unless \
                 agent-authored procedures are enabled in Company Settings",
            );
        }
        let inputs = self.inputs;
        let Some(carried) = inputs.carried.iter().find(|carried| carried.id == spec.id) else {
            return refused(
                RefusalCode::Invalid,
                "",
                "the procedure was not read; plan again",
            );
        };
        let mut operations = spec.operations.clone().unwrap_or_default();
        operations.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
        let content = ProcedureContent {
            title: spec.title.clone(),
            description: spec.description.clone(),
            source: carried.source.clone(),
            operations,
        };
        let source_bytes = spec.source.len().max(carried.source.len());
        match inputs
            .procedures
            .iter()
            .find(|procedure| procedure.id == spec.id)
        {
            Some(live) => self.live_disposition(live, carried, content, source_bytes),
            None => {
                if self.agent_origin && source_bytes > MAX_AGENT_PROCEDURE_BYTES {
                    return refused(
                        RefusalCode::TooLarge,
                        ".source",
                        &format!(
                            "an agent-authored procedure source is {source_bytes} bytes, over the \
                             {MAX_AGENT_PROCEDURE_BYTES}-byte per-procedure limit"
                        ),
                    );
                }
                match &carried.compiled {
                    Ok(bundle) => Disposition::Create(bundle, content),
                    Err(diagnostic) => invalid_source(diagnostic),
                }
            }
        }
    }

    /// A carried procedure the company has: refused, unchanged, or its next revision.
    fn live_disposition(
        &self,
        live: &'a PlanProcedure,
        carried: &'a CarriedProcedure,
        content: ProcedureContent,
        source_bytes: usize,
    ) -> Disposition<'a> {
        if live.archived {
            return refused(
                RefusalCode::Conflict,
                ".id",
                "this procedure is archived; restore it in the editor",
            );
        }
        let outside = live.agent_owned
            || !live
                .managing_units
                .iter()
                .all(|unit| self.index.inside_target(*unit));
        if outside {
            return refused(
                RefusalCode::OutsideTarget,
                ".id",
                "this procedure is managed outside the target unit",
            );
        }
        let Some(published) = live.published.as_ref().filter(|_| !live.unpublished_draft) else {
            return refused(
                RefusalCode::ProcedureDraft,
                ".id",
                "this procedure has a draft that is not published; publish or discard it in the \
                 editor first",
            );
        };
        let changes = ProcedureChanges {
            title: Change::of(published.title.clone(), content.title),
            description: Change::of(published.description.clone(), content.description),
            source: Change::of(published.source.clone(), content.source),
            operations: Change::of(published.operations.clone(), Some(content.operations)),
        };
        if changes.is_empty() {
            return Disposition::Unchanged(published);
        }
        if self.agent_origin && source_bytes > MAX_AGENT_PROCEDURE_BYTES {
            return refused(
                RefusalCode::TooLarge,
                ".source",
                &format!(
                    "an agent-authored procedure source is {source_bytes} bytes, over the \
                     {MAX_AGENT_PROCEDURE_BYTES}-byte per-procedure limit"
                ),
            );
        }
        match &carried.compiled {
            Ok(bundle) => Disposition::Update {
                bundle,
                live,
                published,
                changes,
            },
            Err(diagnostic) => invalid_source(diagnostic),
        }
    }

    /// What a `procedure` binding of `id` binds when the document carries it.
    pub(super) fn carried_procedure(&self, id: Uuid) -> Option<&Carried> {
        self.carried.get(&id)
    }
}

/// Match publication after earlier skill operations have been applied. Read facts hold only
/// instruction sizes, including skills the planner may use without being able to display.
pub(super) fn check_step_skill_bytes(
    steps: &[super::Step],
    inputs: &super::PlanInputs,
    refusals: &mut super::Refusals,
) {
    use crate::entities::skill::model_only_step_skill_limit;
    let changes: std::collections::HashMap<_, _> = steps
        .iter()
        .filter_map(|step| {
            let Operation::UpdateSkill { skill, changes } = &step.operation else {
                return None;
            };
            changes
                .instructions
                .as_ref()
                .map(|change| (*skill, change.to.len()))
        })
        .collect();
    for step in steps {
        let id = match &step.operation {
            Operation::CreateProcedure { id, .. } => id,
            Operation::UpdateProcedure { procedure, .. } => procedure,
            _ => continue,
        };
        let Some(bundle) = inputs
            .carried
            .iter()
            .find(|carried| carried.id == *id)
            .and_then(|carried| carried.compiled.as_ref().ok())
        else {
            continue;
        };
        for (step_key, skills) in &bundle.step_skill_bytes {
            let bytes = skills
                .iter()
                .map(|(id, size)| changes.get(id).unwrap_or(size))
                .sum();
            if let Some(message) = model_only_step_skill_limit(step_key, bytes) {
                refusals.push(
                    RefusalCode::ModelOnlyStepSkillsTooLarge,
                    format!("unit.procedures[{id}].source.steps.{step_key}"),
                    message,
                );
            }
        }
    }
}
