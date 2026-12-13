//! Retention cannot erase evidence within an admitted delivery/refund horizon.
use super::{
    commerce::CommercePolicy,
    identity::{Failure, Result},
};
#[derive(Clone, Copy)]
pub struct RetentionPolicy {
    pub clicks: u32,
    pub observations: u32,
    pub financial: u32,
    pub events: u32,
    pub audit: u32,
    /// Days an activity is kept (D3). Plan 02 enforces it when an activity is
    /// written (`occurred_at` no older) and prunes activities and stage history
    /// past it (plan 06, G8).
    pub activities: u32,
    /// Days a profile without a sign of life (`active_at`) is kept (D3, plan 06 G7).
    /// Never below `activities`, so an idle profile's activities are already expired.
    pub profiles_idle: u32,
}
impl RetentionPolicy {
    /// One lifetime per kind of fact, each in days; see the field documentation.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        commerce: CommercePolicy,
        clicks: u32,
        observations: u32,
        financial: u32,
        events: u32,
        audit: u32,
        activities: u32,
        profiles_idle: u32,
    ) -> Result<Self> {
        if [
            clicks,
            observations,
            financial,
            events,
            audit,
            activities,
            profiles_idle,
        ]
        .iter()
        .any(|v| !(1..=10000).contains(v))
            || clicks < 31 + commerce.event_max_age_days
            || observations < 2
            || financial < commerce.refund_window_days + commerce.event_max_age_days + 1
            || events < commerce.event_max_age_days + 1
            || profiles_idle < activities
        {
            return Err(Failure::Invalid);
        }
        Ok(Self {
            clicks,
            observations,
            financial,
            events,
            audit,
            activities,
            profiles_idle,
        })
    }
}
