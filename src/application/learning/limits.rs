//! Caps and payload bounds for feedback learnings
//! (`plan/.archive/feedback-learning/01-learning-records-and-prompt-layers.md`).
//!
//! Raising any cap here must first trip the worst-case prompt budget test in
//! `src/application/workflow/agent_practices.rs` (see `AGENTS.md`: "A raised limit...").

/// Maximum active rules stored directly on a single department.
pub const MAX_DEPARTMENT_RULES: usize = 12;

/// Maximum active rules stored on a single desk.
pub const MAX_DESK_RULES: usize = 20;

/// Maximum active rules stored on a single workflow step.
pub const MAX_STEP_RULES: usize = 10;

/// Maximum active corrected examples stored on a single classifier/decision step.
pub const MAX_STEP_EXAMPLES: usize = 20;

/// Maximum cumulative active department rules along any path from root to a desk.
pub const MAX_DEPARTMENT_CHAIN_RULES: usize = 24;

/// Maximum UTF-8 byte length of a single learning rule or example input after trimming.
pub const MAX_LEARNING_TEXT_BYTES: usize = 512;

/// Maximum UTF-8 byte length of an example's target label after trimming.
pub const MAX_EXAMPLE_LABEL_BYTES: usize = 140;

/// Maximum UTF-8 byte length of a workflow step key after trimming.
pub const MAX_STEP_KEY_BYTES: usize = 128;

/// Maximum character count of a learning-mode change reason after trimming.
pub const MAX_MODE_REASON_CHARS: usize = 500;

/// Tight worst-case rendered practices byte ceiling for `agent.run`
/// (24 department rules + 20 desk rules + 10 step rules of 512 bytes each plus headings).
pub const MAX_AGENT_RUN_PRACTICES_BYTES: usize = 28_200;

/// Tight worst-case rendered practices byte ceiling for `ai.classify` / `decision.agent`
/// (10 step rules of 512 bytes + 20 corrected examples of 512 bytes + 140-byte labels plus headings).
pub const MAX_CLASSIFIER_PRACTICES_BYTES: usize = 19_000;

/// Minimum token headroom reserved for conversation history in `agent.run` after worst-case
/// practices, baseline preamble, and reserved output tokens within `request_input_tokens` (131,072).
pub const MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS: u64 = 48_000;

/// Maximum pending captured feedback signals queued per department (`02-capturing-feedback.md`).
pub const MAX_PENDING_SIGNALS_PER_DEPARTMENT: i64 = 500;
/// Reserve half of the department queue for internal feedback.
pub const MAX_PENDING_OUTSIDER_SIGNALS: i64 = MAX_PENDING_SIGNALS_PER_DEPARTMENT / 2;

/// Maximum `propose_learning` suggestions accepted from a single workflow run.
pub const MAX_SUGGESTIONS_PER_RUN: i64 = 3;

/// Maximum UTF-8 byte length of a captured signal's text payload.
pub const MAX_SIGNAL_TEXT_BYTES: usize = 4096;

/// Maximum character count of a `propose_learning` reason after trimming.
pub const MAX_SUGGESTION_REASON_CHARS: usize = 500;

/// Maximum UTF-8 byte length of a `TeachMark.note` after trimming.
pub const MAX_TEACH_NOTE_BYTES: usize = 1024;

/// Maximum UTF-8 byte length of an accounted tool error summary included in a `run_failure` signal.
pub const MAX_FAILURE_TOOL_ERROR_BYTES: usize = 1024;

/// Retention window (in days) for handled or dropped feedback signals.
pub const SIGNAL_RETENTION_DAYS: i64 = 90;

/// Maximum signals a single `learning.gather` step may claim (`03-analysis-review-and-auto-apply.md`).
pub const MAX_GATHER_SIGNALS: usize = 25;

/// Maximum UTF-8 bytes per signal text returned in `learning.gather` output.
pub const MAX_GATHER_SIGNAL_TEXT_BYTES: usize = 2048;

/// Independent list ceilings for the serialized gather contract.
pub const MAX_GATHER_DESKS: usize = 200;
pub const MAX_GATHER_STEPS: usize = 100;
pub const MAX_GATHER_LEARNINGS: usize = 512;
pub const MAX_GATHER_FOLD_SKILLS: usize = 128;
pub const MAX_GATHER_STEP_LABELS: usize = 128;

/// Maximum changes proposed in one `learning.apply` call or `propose` output.
pub const MAX_PROPOSED_CHANGES: usize = 20;

/// Maximum structural observations (`notes`) in one `propose` output.
pub const MAX_PROPOSED_NOTES: usize = 5;

/// Maximum signal IDs marked handled in one `learning.apply` call.
pub const MAX_HANDLED_SIGNALS: usize = 50;

/// Maximum deferrals before a previously claimed signal is dropped.
pub const MAX_SIGNAL_DEFERRALS: i16 = 2;

/// Allowed department learning-pass intervals in seconds (1h default, 6h, 24h).
pub const PASS_INTERVAL_1H_SECONDS: i64 = 3600;
pub const PASS_INTERVAL_6H_SECONDS: i64 = 21_600;
pub const PASS_INTERVAL_24H_SECONDS: i64 = 86_400;
pub const ALLOWED_PASS_INTERVALS: [i64; 3] = [
    PASS_INTERVAL_1H_SECONDS,
    PASS_INTERVAL_6H_SECONDS,
    PASS_INTERVAL_24H_SECONDS,
];

/// Returns true iff `seconds` is one of the three supported pass intervals (1h, 6h, 24h).
pub fn is_supported_pass_interval(seconds: i64) -> bool {
    ALLOWED_PASS_INTERVALS.contains(&seconds)
}

/// Maximum UTF-8 bytes of a skill revision produced by folding learnings (`05` Batch B #2).
pub const MAX_FOLD_INSTRUCTIONS_BYTES: usize = 16_384;

/// Maximum folds proposed by a single analysis pass (`05` Batch B #2).
pub const MAX_FOLDS_PER_PASS: usize = 2;

/// Maximum active learnings absorbed into a single fold (`05` Batch B #2).
pub const MAX_FOLD_ABSORBS: usize = 20;

/// Rolling effectiveness window in days for `runs_with` (`05` Batch C #1).
pub const EFFECTIVENESS_WINDOW_DAYS: i64 = 30;

/// Age threshold in days before a learning in a zero-run scope is marked `idle` (`05` Batch C #2).
pub const IDLE_LEARNING_DAYS: i64 = 90;

/// Exact integer check for `used >= 75% of cap` (`05` Batch B #1).
pub const fn is_fold_due(used: usize, cap: usize) -> bool {
    cap > 0 && used.saturating_mul(4) >= cap.saturating_mul(3)
}
