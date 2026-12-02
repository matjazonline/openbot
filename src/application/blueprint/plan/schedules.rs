//! Binding schedules (plan 10 p04, 04B; gate `10B-P04-D1` D1.1, r2.5, r2.8): each stated schedule
//! is matched by name to its binding's live schedule, created when there is none and changed
//! field by field when there is. A schedule the list does not name is left as it is, and none is
//! deleted. A one-off created or moved to an instant that is not in the future is refused.
use super::{Phase, Planner};
use crate::application::blueprint::document::{BindingSpec, Cadence, ScheduleSpec};
use crate::application::blueprint::operation::{
    Authority, BindingRef, Change, LiveCadence, NewSchedule, Operation, RefusalCode,
    ScheduleChanges, UnitRef,
};
use crate::application::ports::blueprint::PlanSchedule;

impl<'a> Planner<'a> {
    pub(super) fn schedules(
        &mut self,
        spec: &BindingSpec,
        binding: BindingRef,
        unit: &UnitRef,
        at: &str,
    ) {
        let Some(schedules) = &spec.schedules else {
            return;
        };
        let inputs = self.inputs;
        let live: Vec<&PlanSchedule> = match binding {
            BindingRef::Existing(id) => inputs
                .schedules
                .iter()
                .filter(|schedule| schedule.binding == id)
                .collect(),
            BindingRef::New(_) => Vec::new(),
        };
        for schedule in schedules {
            let at = format!("{at}.schedules[{}]", schedule.name);
            self.schedule(schedule, binding, unit, &live, &at);
        }
    }

    fn schedule(
        &mut self,
        spec: &ScheduleSpec,
        binding: BindingRef,
        unit: &UnitRef,
        live: &[&PlanSchedule],
        at: &str,
    ) {
        let named: Vec<&PlanSchedule> = live
            .iter()
            .copied()
            .filter(|schedule| schedule.name == spec.name)
            .collect();
        let cadence = spec.cadence();
        let live = match named.as_slice() {
            [] => {
                if self.in_future(cadence, at) {
                    self.push(
                        Phase::Schedule,
                        Operation::CreateSchedule {
                            binding,
                            schedule: NewSchedule {
                                name: spec.name.clone(),
                                cadence,
                                timezone: spec.timezone,
                                enabled: spec.enabled.unwrap_or(true),
                            },
                        },
                        Authority::Unit(unit.clone()),
                    );
                }
                return;
            }
            [live] => *live,
            _ => {
                self.refuse(
                    RefusalCode::AmbiguousBinding,
                    at,
                    "this binding has more than one schedule of this name; change them in the \
                     product",
                );
                return;
            }
        };
        let changes = ScheduleChanges {
            cadence: Change::of(live.cadence, LiveCadence::from(cadence)),
            timezone: Change::of(live.timezone, spec.timezone),
        };
        if changes.cadence.is_some() && !self.in_future(cadence, at) {
            return;
        }
        if !changes.is_empty() {
            self.push(
                Phase::Schedule,
                Operation::UpdateSchedule {
                    schedule: live.id,
                    changes,
                },
                Authority::Unit(unit.clone()),
            );
        }
        if let Some(enabled) = spec.enabled.filter(|enabled| *enabled != live.enabled) {
            self.push(
                Phase::Schedule,
                Operation::SetScheduleEnabled {
                    schedule: live.id,
                    enabled,
                },
                Authority::Unit(unit.clone()),
            );
        }
    }

    /// r2.8: a one-off runs after the plan's clock, so apply never creates one that fires at
    /// once. Apply plans again under the lock with its own clock.
    fn in_future(&mut self, cadence: Cadence, at: &str) -> bool {
        match cadence {
            Cadence::At(when) if when <= self.inputs.now => {
                self.refuse(
                    RefusalCode::Invalid,
                    format!("{at}.at"),
                    "a one-off runs at an instant in the future",
                );
                false
            }
            _ => true,
        }
    }
}
