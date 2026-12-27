//! Binding schedule steps (plan 10 p04 B2, gate `10B-P04-D1` D1.4, r2.8): each through the
//! schedule owners the product's create, update and pause use, after the use case's own shape
//! check. Apply deletes no schedule.
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use super::{Bound, Context, unbound};
use crate::adapters::persistence::workflow::schedules::{
    create_on, schedule_on, set_enabled_on, update_on,
};
use crate::app_error::AppResult;
use crate::application::blueprint::operation::{
    BindingRef, LiveCadence, NewSchedule, ScheduleChanges,
};
use crate::application::use_cases::schedule::ScheduleUseCases;
use crate::domain::entities::schedule::{ScheduleTimezone, ScheduleType, ScheduleWrite};

pub(super) async fn create(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    bound: &Bound,
    binding: BindingRef,
    schedule: &NewSchedule,
) -> AppResult<()> {
    let (binding, desk) = match binding {
        BindingRef::Existing(id) => {
            let live = context
                .inputs
                .bindings
                .iter()
                .find(|candidate| candidate.id == id)
                .ok_or_else(unbound)?;
            (id, live.desk)
        }
        BindingRef::New(index) => *bound.bindings.get(index as usize).ok_or_else(unbound)?,
    };
    let write = write(
        &schedule.name,
        schedule.cadence.into(),
        schedule.timezone,
        binding,
        schedule.enabled,
    );
    ScheduleUseCases::validate_write(&write)?;
    if let Some(setup) = context.setup {
        return crate::adapters::persistence::workflow::schedules::create_setup_schedule_on(
            tx,
            setup.authority,
            context.company(),
            context.actor(),
            desk,
            &write,
        )
        .await
        .map(drop);
    }
    create_on(tx, context.company(), context.actor(), desk, &write)
        .await
        .map(drop)
}

/// The live schedule with the plan's changes over it; `enabled` is left to its own step.
pub(super) async fn update(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    schedule: Uuid,
    changes: &ScheduleChanges,
) -> AppResult<()> {
    let live = context
        .inputs
        .schedules
        .iter()
        .find(|candidate| candidate.id == schedule)
        .ok_or_else(unbound)?;
    let current = schedule_on(tx, context.company(), schedule)
        .await?
        .ok_or_else(unbound)?;
    let cadence = changes
        .cadence
        .as_ref()
        .map_or(live.cadence, |change| change.to);
    let timezone = changes
        .timezone
        .as_ref()
        .map_or(live.timezone, |change| change.to);
    let write = write(&live.name, cadence, timezone, live.binding, current.enabled);
    ScheduleUseCases::validate_write(&write)?;
    update_on(
        tx,
        context.company(),
        context.actor(),
        schedule,
        live.desk,
        &write,
    )
    .await
    .map(drop)
}

pub(super) async fn set_enabled(
    tx: &mut Transaction<'_, Postgres>,
    context: &Context<'_>,
    schedule: Uuid,
    enabled: bool,
) -> AppResult<()> {
    set_enabled_on(tx, context.company(), context.actor(), schedule, enabled).await
}

/// The schedule form's write for a cadence the document states.
fn write(
    name: &str,
    cadence: LiveCadence,
    timezone: ScheduleTimezone,
    binding: Uuid,
    enabled: bool,
) -> ScheduleWrite {
    let (schedule_type, interval_seconds, scheduled_at) = match cadence {
        LiveCadence::Every(seconds) => (
            ScheduleType::Interval,
            Some(i64::try_from(seconds).unwrap_or(i64::MAX)),
            None,
        ),
        LiveCadence::At(at) => (ScheduleType::OneOff, None, Some(at)),
        // Never a stated cadence: the use case's check refuses a one-off without its time.
        LiveCadence::Spent => (ScheduleType::OneOff, None, None),
    };
    ScheduleWrite {
        name: name.to_owned(),
        schedule_type,
        interval_seconds,
        scheduled_at,
        timezone,
        binding_id: binding,
        enabled,
    }
}
