//! Declarative integration adapters, distinct from login OAuth.
pub(crate) mod catalog;
pub(crate) mod execution;
pub(crate) mod gateways;
pub(crate) mod meeting_calendar;
pub(crate) mod oauth_engine;
pub(crate) mod oauth_state;
pub(crate) mod owner;
pub(crate) mod renewal_lock;
pub(crate) mod spec_import;
pub(crate) mod workflow_dispatch;
