//! What a plan costs against [`MAX_PLAN_COST`] (plan 10 p05, gate `10B-P05-D1` D1.9 r7): each
//! operation's weight, and for an archive the contents of the subtree its owner walks, which the
//! weight alone cannot know.
use super::super::operation::{MAX_PLAN_COST, Operation, Step};
use crate::application::ports::blueprint::PlanInputs;

/// An archive's cost for each descendant unit, desk or room, and person or agent placed in its
/// subtree (about 5 ms for an agent with its desk in release).
const ARCHIVE_PER_CONTENT: u32 = 3;

/// The cost of applying `steps` read against `inputs`.
pub fn cost(steps: &[Step], inputs: &PlanInputs) -> u32 {
    steps
        .iter()
        .map(|step| step_cost(&step.operation, inputs))
        .fold(0, u32::saturating_add)
}

/// Whether one operation alone costs more than an apply holds: an archive of a unit this large is
/// done from the unit's own archive action.
pub(super) fn oversized_archive(steps: &[Step], inputs: &PlanInputs) -> bool {
    steps.iter().any(|step| {
        matches!(step.operation, Operation::ArchiveUnit { .. })
            && step_cost(&step.operation, inputs) > MAX_PLAN_COST
    })
}

fn step_cost(operation: &Operation, inputs: &PlanInputs) -> u32 {
    let surcharge = match operation {
        Operation::ArchiveUnit { unit } => {
            ARCHIVE_PER_CONTENT.saturating_mul(contents(*unit, inputs))
        }
        _ => 0,
    };
    operation.cost().saturating_add(surcharge)
}

/// What the read counted under `unit`: its descendant units, channels and placed principals.
fn contents(unit: uuid::Uuid, inputs: &PlanInputs) -> u32 {
    inputs
        .units
        .iter()
        .find(|named| named.department.id.as_uuid() == unit)
        .and_then(|named| named.contents)
        .unwrap_or(0)
}
