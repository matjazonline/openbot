# p04 investigation: audience rules, publication locks, local agents, failure codes (Explore, 2026-11-26)

A. Audience = `audience_level()` lowest human reader (`domain/entities/access_level.rs:173-180`); readers of a thread
= `thread_principals` (`workflow/knowledge.rs:63-83`), NOT the room roster/grants; agents/system = no reader
(`knowledge.rs:21-36`). Run `knowledge_ceiling` frozen at admission (`knowledge.rs:125-174`). Live checks: agent
history/context (`agent_history/frozen.rs:126-159`, callers `checkpoints.rs:454,504`, `checkpoint_models.rs:81`),
memory recall `min(ceiling, live destination)` (`memory_steps.rs:209-231,307-313`, `recall.rs:430-435`); knowledge search
frozen ceiling (`knowledge_checkpoint.rs:244-250,286-289`, raise `:147`); files (jev image attachments) no level filter
(`jev_assets.rs:73-111`); publication `knowledge_release::evaluate_on` (`knowledge_release.rs:150-217`, called
`channel_reply_publish_authority.rs:91-101`); notifications live (`room_mention_notification_can_view` 20393-20411,
guard 20455-20484); UI live redaction (`use_cases/thread/reads.rs:38-50,98-123`).
GAP: room replies route `ReplyInternal` (`workflow/message.rs:595-614`); internal receiver ⇒ destination level =
content level (`knowledge_message.sql:33-37`, `knowledge_release.rs:100-101`) ⇒ publication release check never binds
for rooms. A lower-level member added after preparation is protected only by read-time redaction (the entry shows as
restricted). Removal is live (grants deleted 16584-16604, notices withdrawn 20490-20500, UI grant checks
`use_cases/channel.rs:169-180`, `fence_on` author tenure `room_reply.rs:208-260`).
B. Publication locks: users FOR SHARE → `authorize_person_with_locks` companies **FOR NO KEY UPDATE** →
department_members/principals FOR SHARE → channels FOR SHARE (`management.rs:67-100`) → threads FOR SHARE → run FOR
SHARE → decision FOR UPDATE → settings FOR SHARE → `recheck_routes_on` channels/thread_messages KEY SHARE → fence_on
(room_threads UPDATE, roster KEY SHARE, discussion UPDATE, turn UPDATE) → writes (`continue_on` re-locks). Archive:
companies NO KEY UPDATE → principals/department_members FOR UPDATE → departments FOR UPDATE → exclusive gates + UPDATE
channels. **Publication and archive serialize on the company row.** Publication never checks archived_at.
GAP: archive counts/cancels only runs with finished_at NULL (`archive.rs:62-79,133-145`); a succeeded room-turn run
awaiting publication is invisible; after archive its reply can publish and successors queue (refused later at admission).
C. local_agent.run: admission reachable workflows via `Closure::workflow_edges` (`agent_manifest/capture.rs:4-56`,
existing per-bundle refusal `:34-38`); `CaptureScope` (`agent_manifest/mod.rs:57-78`) lacks a room flag but
`command.admission_claim()` is `Some(AdmissionClaim::RoomTurn(_))` (`admission_write.rs:12-16`). Dispatch:
`LocalAgentHandler::execute` (`application/local_agents/workflow/mod.rs:110-172`) → `run_local_agent`
(`workflow/local_agents/mod.rs:62-92`) → `local_agents/admission.rs:6-104` (check before `prepare_on` :20 / `Dispatch::insert`
:94; retry path `resolution::resolve_on` mod.rs:85-89). BadRequest/Forbidden → `local_agent.refused` (mod.rs:162-168).
Room-turn root: `channel_reply_runs.owner_kind='room_turn'` for `workflow_run_budgets.root_run_id`.
D. No single run failure-code column: `task_attempts.workflow_failure_code` (join terminal_execution_id →
background_tasks.workflow_execution_id → task_attempts, latest), `workflow_waits.failure_code`, `workflow_run_events`.
Attempt rows are written before the run row (`recovery.rs:77-86`); events after. Reconstruction precedent
`workflow_escalation_run_source_valid` (18281-18338).
