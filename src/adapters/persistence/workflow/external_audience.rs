//! Shared outsider-audience predicate for workflow runs
//! (`plan/.archive/feedback-learning/02-capturing-feedback.md` Batch A.2 and gate `AWC-P05-D1 F9`).
//!
//! Keeps `channel_call` discovery semantics intact (an internal run on a public desk is
//! not treated as answering an outsider by this helper; `learning_signals` additionally
//! checks `channel.access_mode == "public"`).
use sqlx::PgConnection;

use crate::{
    app_error::AppResult,
    domain::workflow::{CompanyId, RunId},
};

/// Whether the run can answer an external correspondent (gate AWC-P05-D1 F9): its root's trigger
/// message, its own or its root's thread, or its input's source message is not internal-only.
pub(in crate::adapters::persistence::workflow) async fn answers_external_on(
    db: &mut PgConnection,
    company: CompanyId,
    run: RunId,
) -> AppResult<bool> {
    Ok(sqlx::query_scalar(
        "WITH tree AS ( \
           SELECT run.id, run.thread_id, run.input FROM workflow_runs AS run \
           WHERE run.company_id=$1 AND run.id IN ($2, \
             (SELECT budget.root_run_id FROM workflow_run_budgets AS budget WHERE budget.company_id=$1 AND budget.run_id=$2))) \
         SELECT EXISTS(SELECT 1 FROM tree \
             JOIN workflow_message_intent_bindings AS outcome ON outcome.company_id=$1 AND outcome.run_id=tree.id \
             JOIN workflow_message_intents AS intent ON intent.company_id=outcome.company_id AND intent.id=outcome.intent_id \
             JOIN messages AS message ON message.company_id=intent.company_id AND message.id=intent.message_id \
             WHERE message.audience <> 'internal_only') \
           OR EXISTS(SELECT 1 FROM tree \
             JOIN thread_messages AS filed ON filed.company_id=$1 AND filed.thread_id=tree.thread_id \
             JOIN messages AS message ON message.company_id=filed.company_id AND message.id=filed.message_id \
             WHERE message.audience <> 'internal_only') \
           OR EXISTS(SELECT 1 FROM tree JOIN messages AS message \
             ON message.company_id=$1 AND message.id::text = tree.input->>'source_message' \
             WHERE message.audience <> 'internal_only')",
    )
    .bind(company.as_uuid())
    .bind(run.as_uuid())
    .fetch_one(db)
    .await?)
}
