//! Application-owned workflow boundaries. Admission atomically owns the run snapshot,
//! first execution and job; cancellation owns its compare-and-set invalidation.
//! Lifecycle authorization checks current membership and related visibility.
//! Resource/effect authorization, production persistence and workers follow.

pub mod actions;
pub mod activation;
pub mod agent;
pub(crate) mod agent_contract;
pub mod agent_history;
pub mod agent_history_views;
pub mod authoring;
mod authorization;
pub mod batch;
pub mod binding;
pub mod board;
pub mod budget;
mod canonical;
pub mod capacity;
pub mod change_diff;
pub mod change_watch;
pub mod change_watch_worker;
pub mod channel_call;
pub mod channel_call_listing;
pub mod channel_call_views;
pub mod channel_reply;
pub mod checkpoints;
pub mod children;
pub mod compiler;
pub mod completion;
pub mod connection_level;
mod contracts;
mod data_url;
pub mod decisions;
pub mod escalation;
pub mod exactness;
pub mod fixtures;
pub mod goal_status;
pub mod goals;
pub mod guard;
pub mod history;
pub mod http;
pub mod jev;
pub mod knowledge;
pub mod lease;
pub mod lifecycle;
pub mod manual;
pub mod mcp;
pub mod memory;
pub mod memory_recall;
pub mod memory_tools;
pub mod message;
pub mod message_admission;
pub mod metrics;
pub mod native_mcp;
pub(crate) mod people_resolution;
mod ports;
pub mod provisioning;
pub mod publication;
pub mod reads;
pub mod registry;
pub(crate) mod reviewer_assignment;
pub mod reviewers;
pub mod roles;
pub mod room_turns;
pub mod run_diagnostics;
pub mod run_failure_note;
pub mod run_views;
pub mod sample;
pub mod sample_capture;
pub mod schedule_admission;
pub mod scopes;
mod service;
pub mod storage;
pub mod supervise;
pub mod templates;
pub mod tools;
pub mod trigger_admission;
pub mod trigger_specs;
pub mod triggers;
pub mod triggers_admin;
pub mod waits;
pub mod wakeups;
pub mod watch_skip;
pub mod watcher_dry_run_limit;
pub mod webhook_trigger;
pub mod webhook_trigger_worker;
pub mod work_limits;

pub use authorization::*;
pub use contracts::*;
pub use ports::*;
pub use service::WorkflowService;

#[cfg(test)]
mod tests;

pub mod polling;
pub mod worker;
