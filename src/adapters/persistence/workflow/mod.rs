//! PostgreSQL is the sole owner of workflow authoring and runtime records.
//!
//! Authorized controls acquire company authority before the run.
//! Runtime transitions lock the run before its executions, jobs/attempts, waits
//! and events. Discovery reads grant no authority. Reacquiring an already-owned
//! run is safe. A parent's park or round transition creates its child run in its own
//! transaction (07-D1 §D1.2), and a cancel cascade locks parent then child, never the
//! reverse. Child terminal transitions append a child-owned wakeup fact; parent
//! consumption must use a separate transaction.
//! Foreign-key checks count as locks too: never insert a parent reference while
//! completing the child. Parent linkage is immutable and established at creation.
mod action_authority;
pub mod action_dispatch;
mod action_receipts;
pub mod action_reconciliation;
mod action_uncertainty;
mod actions;
mod activation;
mod admission;
mod admission_binding;
mod admission_history;
mod admission_refusal;
mod admission_replay;
mod admission_source;
mod admission_write;
pub(in crate::adapters::persistence) mod agent_authority;
mod agent_history;
mod agent_history_sessions;
pub(crate) mod agent_history_views;
mod agent_manifest;
mod agent_origin;
mod agent_preparation;
pub mod agent_publication;
pub(crate) mod association;
mod authoring_reads;
pub(crate) mod authority;
mod batch;
mod batch_commit;
pub(in crate::adapters::persistence) mod binding_rows;
mod bindings;
pub(in crate::adapters::persistence) use bindings::check_standin_association_on as check_sandbox_binding_seat_on;
pub(in crate::adapters::persistence) use bindings::save_setup_binding_on;
mod board_reads;
mod budget;
mod bundle_store;
mod calendar_runtime;
mod capacity;
pub(crate) mod change_watch_fetch;
mod change_watchers;
mod channel_call_dispatch;
mod channel_call_note;
mod channel_call_results;
mod channel_call_source;
mod channel_call_target;
mod channel_question_replies;
mod channel_reply;
pub(in crate::adapters::persistence) use channel_reply::validate_reviewers as validate_reply_reviewers;
pub(in crate::adapters::persistence) use channel_reply::{
    save_setup_response_on, save_setup_response_with_policy_on,
};
mod channel_reply_approvals;
mod channel_reply_binding_authority;
mod channel_reply_completion;
mod channel_reply_delivery;
mod channel_reply_proposals;
mod channel_reply_publication;
mod channel_reply_publish;
mod channel_reply_publish_authority;
mod channel_reply_publish_plan;
mod channel_reply_publish_read;
mod channel_reply_refusal;
mod channel_reply_resume;
pub(crate) mod channel_reply_views;
mod checkpoints;
pub mod child_publication;
mod child_waits;
mod children;
mod company_load;
mod company_templates;
mod completion;
mod completion_job;
pub(crate) mod decisions;
pub(in crate::adapters::persistence) mod definitions;
mod gmail_runtime;
pub(crate) mod google_selection;
mod sandbox_dispatch;
pub(in crate::adapters::persistence) use sandbox_dispatch::{
    sandbox_step_fixture_identity, validate_memory_result as validate_sandbox_memory_result,
};
mod sandbox_reply_policy;
pub(in crate::adapters::persistence) mod sandbox_run;
mod sheets_runtime;
pub(crate) mod triggers_admin;
pub(in crate::adapters::persistence) use definitions::selectable_version_on;
pub(in crate::adapters::persistence) use integration_cards::fail_recipient_card_waits_on;
mod escalation_handling;
pub(crate) mod escalation_tools;
pub(crate) mod escalations;
mod external_audience;
mod external_triggers;
mod fair_polling;
mod fairness;
pub(crate) mod follow_reviewers;
mod goal_status;
mod goals;
pub(in crate::adapters::persistence) mod google_card;
mod guard_failure;
mod history_reader;
pub mod http;
mod integration_cards;
pub mod jev;
mod jev_assets;
pub(crate) mod knowledge;
mod knowledge_release;
mod learning_signals;
pub(crate) mod learning_steps;
mod lease;
mod lease_claim;
pub mod local_agents;
pub(in crate::adapters::persistence) mod management;
pub mod mcp;
mod member_dependents;
mod memory_steps;
pub(in crate::adapters::persistence) use memory_steps::memory_seed_target_on;
mod run_scopes;
mod webhook_deliveries;
pub(crate) use member_dependents::{
    prelock_account_companies_on, refresh_account_dependents_on, refresh_member_dependents_on,
};
pub mod message;
pub(in crate::adapters::persistence) mod message_intents;
mod metrics;
pub(in crate::adapters::persistence) mod native_mcp;
mod people_resolutions;
mod persistence_bound;
pub mod provisioning;
mod reads;
pub(in crate::adapters::persistence) mod reply_waits;
mod resources;
mod reviewer_accounts;
pub(crate) mod role_binding;
mod role_views;
mod room_reply;
pub(crate) mod room_turns;
pub(in crate::adapters::persistence) mod row_locks;
mod rows;
mod run_failure_note;
mod run_provenance;
mod run_view_calls;
mod run_views;
#[cfg(test)]
pub(crate) mod schedule_test_support;
pub(in crate::adapters::persistence) mod schedules;
pub mod step_builtins;
#[cfg(test)]
pub(in crate::adapters::persistence) mod tests;
#[cfg(test)]
pub(crate) use tests::native_mcp_remote_fixture;
/// The uncertain HTTP action the reconciliation route tests start from (P08-D3).
#[cfg(test)]
pub(crate) use tests::reconciliation_fixture;
pub mod tool_publication;
mod wait_commit;
mod waits;
mod wakeups;
mod watch_skip;
mod work_limits;
mod workflow_tool_calls;
pub(in crate::adapters::persistence) mod workflow_tools;

use super::PostgresPersistence;
use crate::app_error::{AppError, AppResult};
use crate::application::workflow::{lifecycle::*, publication::*, templates::*, *};
use crate::domain::workflow::*;
use crate::entities::address::AddressTarget;
use association::{association_columns, association_from_columns};
use async_trait::async_trait;
use sqlx::{PgConnection, Postgres, Transaction};
use std::sync::Arc;
use uuid::Uuid;

/// The most continuations one workflow job may take, mirroring the SQL
/// `workflow_job_continuation_limit()` that the job guards and the CHECK use. A database test
/// asserts the two are equal. Every park that needs its job reopened refuses at this count.
pub(crate) const WORKFLOW_JOB_CONTINUATION_LIMIT: i16 = 63;

fn conflict() -> AppError {
    AppError::Conflict("Workflow lifecycle revision or command conflict".into())
}
fn missing() -> AppError {
    AppError::NotFound("Workflow resource".into())
}
fn invalid() -> AppError {
    AppError::Database("Invalid stored workflow record".into())
}
fn revision(value: u64) -> AppResult<i64> {
    i64::try_from(value).map_err(|_| conflict())
}
fn write_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .is_some_and(|error| error.is_unique_violation())
    {
        conflict()
    } else {
        error.into()
    }
}

/// Locking discipline for publish-time HTTP/MCP capture: `ReadOnly` omits `FOR SHARE` so
/// blueprint planning can run inside its `REPEATABLE READ, READ ONLY` transaction, while
/// `ForShare` row-locks connections and operations during real publications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::adapters::persistence::workflow) enum CaptureLockMode {
    ReadOnly,
    ForShare,
}

mod polling;

mod recovery;

mod pending_recovery;

mod maintenance;

mod control_retry;
mod controls;
pub(crate) use controls::cancel_for_archive_on;
mod inspection;
mod message_outcomes;

#[cfg(test)]
mod room_reason_coverage_tests;
mod token_budget;

mod jev_runtime;

#[cfg(test)]
mod agent_history_race_fixture;
mod agent_history_retention;
#[cfg(test)]
mod agent_history_retention_fixture;
pub(in crate::adapters::persistence) mod source_metadata;
mod storage;
mod storage_retention;

mod sample_capture;
pub use sample_capture::SampleCapture;

pub(crate) mod integration_authority;

mod reviewer_resolution;

mod approval_accounts;

mod decision_information;
mod run_diagnostics;
