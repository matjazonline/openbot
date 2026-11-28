# p04 investigation: goals, archive, lifecycle for rooms (Explore, 2026-11-26)

Goals: only `workflow_runs.goal_unit_id` and `threads.goal_unit_id` (migration 21750-21796; immutable, live-goal
insert guard). Thread goal set only by channel-call threads (`channel_call_source.rs:44-60`, `message_writer.rs:88-95`);
inbound/room threads have NULL (`inbound.rs:661-679`). Run goal chosen once at admission by `goal_of`
(`application/workflow/goals.rs:38-44`, fall-through `live` 19-21; persistence `goals.rs:44-115` `resolve_on`):
rerun original → parent → thread goal → nearest live goal up the desk unit chain. Room-turn runs get the nearest live
goal at/above the room unit, recomputed per turn — no discussion lineage (gap 04C.1). Mentions carry no goal.
Admission goal: `admission_write.rs:18-26,172-199`; room request `room_turns.rs:229-260` (application).

Archive: `open_work_on` (`department/archive.rs:62-79`) counts unfinished workflow_runs on channels in the subtree
(rooms included) + goal-recorded runs; CANCEL_SET 133-145; `uncovered_goal_runs_on` 151-176; `archive_department_on`
186-282; `supersede_routing_on` 81-127 (exclusive channel gate on every subtree channel incl. rooms, settings_revision
bump). Gate: company FOR NO KEY UPDATE → subtree departments FOR UPDATE → channel gates exclusive. Admission (incl.
room turns): company FOR NO KEY UPDATE, unit FOR KEY SHARE. Inbound human enqueue: channel gate shared + settings
revision recheck (`inbound.rs:148,191-197,215-285`). **Successor enqueue (`room_reply.rs:280-313` `continue_on`, from
`channel_reply_publish.rs:157`) takes none of the archive's locks.** Not counted by archive: queued/claimed turns,
open discussions, active turns whose run finished but reply not yet published. Cancel-and-archive cancels runs in the
archive tx (`controls.rs:199-312`), re-runs open_work, refuses on >64 roots / native MCP / uncovered goal runs; room
run trigger moves active/cancelling turns to cancelled; queued turns stay queued, discussion stays open.
**Restore risk:** queued turns left by an archive could be admitted after restore (replay).

Refusals (covered): room messages via routing/`takes_traffic` (`channel.rs:137-140`, `routing.rs:862,1077-1079`);
roster/room create/actor via `prelock_room_owner_on` (`department_desks.rs:78-108`; callers `room.rs:161,251,331`);
settings `channel_edit.rs:140-146`; member reply config `channel_reply.rs:222-225`; bindings `bindings.rs:75`; turn
admission `admission.rs:146-167,230-232,364-379` (`refuse_archived_desk_on`) + DB `guard_run_unit_active`
(16353-16374), `classify` UnitArchived → `unit.archived` (`message_admission.rs:478-480`).
Not covered: `room_enqueue_turns` (no unit check), successor path, pause/resume, room deletion (allowed, as desks),
`room_members` no active-unit trigger (principal retirement deletes directly, by design).
Restore: `archive.rs:286-328` (no turns/pause touched). Delete: `department/lifecycle.rs:264-359`, room/channel delete
retained check `channel.rs:527-545`, company teardown `company.rs:111-144`.
Tests to mirror: `unit_archive_runs_tests.rs:185,208,348,385,663,715`; `goal_trail_tests.rs:123,252,405`;
`goal_budget_tests.rs:526,597`; `department_archive_tests.rs:184,757,794`; `inbound_tests.rs:1522,1570`;
`unit_archive_ingress_tests.rs:10`; goal rollups `goal_rollup_counts_waits_calls_and_spend_match_the_rows`,
`room_goal_visibility_not_from_room_roster`.
