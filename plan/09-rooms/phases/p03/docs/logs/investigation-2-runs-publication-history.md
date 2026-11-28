# p03 investigation 2 — runs, publication, waits, history, recovery, cancellation (Explore agent, 2026-11-25; root to verify)

1. Publication is NOT in the run's terminal transaction. Run completion (batch_commit.rs:34-112: check_deadline,
   execution committed_output, run state, completion_job::finish, channel_reply_completion::commit_on :110 inserting
   channel_reply_decisions 'suppressed'|'pending' channel_reply_completion.rs:481). Decisions (schema :13378):
   disposition automatic|suppressed, state suppressed|pending|claimed|published|failed, ≤ 8 attempts, (published) =
   (message_id NOT NULL), UNIQUE (company, owner_id). Staging prepare_on :159 / stage_on :321 → immutable
   channel_reply_proposals (:13259). Review: channel_reply_approvals::park_on (:103-118) workflow_waits reason
   'decision' + workflow_decisions → PreparedFinal::Parked. Publisher: ChannelReplyPublisher::run (publisher.rs:141;
   concurrency 2, 1 s poll, 20 s/attempt); claim CTE channel_reply_publication.rs:45-63 (SKIP LOCKED, 30 s lease,
   generation; attempt 8 → failed/attempts_exhausted); settle_on :121 backoff LEAST(300, 2^n); CLAIM_FILTER :101.
   publish_final_reply (channel_reply_publish.rs:61-117; run must be succeeded with terminal execution
   channel_reply_publish_authority.rs:26; recheck_routes_on :108); write_publication (:120-162) →
   write_destination_on (message_writer.rs:15; message, record_workflow_message_on, delivery) → decision published.
2. Waits: park_on (waits.rs:230-297; workflow_waits reason 'event'; deadline min(spec, run)); correlation via
   intent.reply_to_message_id (thread/inbound.rs:939-960); MessageAdmissions::process → correlate :288, offer_reply
   :338 → reply_waits::deliver_on (reply_waits.rs:65-191; expected_responder :215; advisory lock per run);
   finish_on (message_intents.rs:434) outcome 'matched' + matched_run_id; REPLY_PARK_GRACE 5 min. Channel questions
   (:13838). Deadline sweeper select_due (waits.rs:394) → expire (wait_commit.rs:445) fails run workflow.wait_deadline.
3. History: thread transcript frozen at ADMISSION by admission_history::capture_for (admission_history.rs:18-68;
   workflow_history_members newest 256 ≤ knowledge_ceiling, notes excluded; eligible_count); reader read_rows
   (history_reader.rs:145) with display_label authors; budget history::select (history.rs:82-105; omitted count).
   Private agent history: agent_history_conversations (:14501; scope thread|private_session|child_branch), exchanges
   (:14636, frozen_preparation); selection only own exchanges. prepare_on (preparation.rs:106-154) → freeze_on
   (frozen.rs:70-113) / restore_on (15-68).
4. Worker: WorkflowWorker::run (worker.rs:88-136); claim_on (lease_claim.rs:6-96, refuses if a proposal exists :28;
   install :176); supervise_io (supervise.rs:25-119); fence matches_fence (lease.rs:366); complete_on
   (completion.rs:130-205); recovery recover_expired (lease_claim.rs:151) → retire_on (recovery.rs:21) → same run
   reclaimed; retire_exhausted_work (lease.rs:421). Retained output: SavedModelTurn checkpoint
   (services/harness/runs/mod.rs:98), frozen agent preparation, channel_reply_proposals (channel_reply_resume.rs).
5. Cancellation: controls.rs control :71-151; cancel_tree_on :230 → cancel_run_on :264-291 (retire_jobs, cancel
   waits, cancel deliveries, run cancelled; triggers settle agent exchanges :15231). Cancellation is synchronous in
   the DB; in-flight worker learns at next renew/fenced completion. cancel_for_archive_on (controls.rs:199). No
   thread/room pause; [[quiet]] → intent admissible=false.
6. No one-active-run-per-thread today (workflow_runs_by_thread :7876 plain index). Per agent+thread:
   agent_history_conversations.active_exchange_id + agent_history_take_turn (:15385) + agent_history_turn_ready
   (:15404) + 'agent_turn' waits (turn_waits.rs:52) + release trigger (:15415) + guard (:15360); caps 32/256
   (agent_history_admit :15306). exceeds_turn_limit 60/thread/hour (policy.rs:222). No discussion records.

Reuse: copy the agent-turn slot pattern keyed by room thread; admission tx already does claim fence + run + history
+ outcome + link_run; history cutoff = admission when the turn activates; slot release must hook publication
(write_publication), suppressed commit_on, decision failure/exhaustion, run failed/cancelled; successors written in
write_publication (where the canonical message exists); pause fence beside lock_run_on; a succeeded run with a
pending decision must be settled by failing the decision; "await real cancellation" has no general equivalent.
