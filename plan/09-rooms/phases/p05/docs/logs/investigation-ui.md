# p05 investigation: room UI surfaces (Explore, 2026-11-26)

No room-specific HTTP code yet: no `/rooms` routes, `ChannelKind` unread in pages; `create_room`,
`change_room_roster`, `set_room_thread_paused`, `room_discussions`, `room_members` have no HTTP caller. Only
`send_reply` (`routes/ui.rs:1131-1142`, no latest-message fallback for rooms), `mentions` form field, test
`routes/ui_direct_tests.rs:528-627` (harness `Harness::isolated/member/selection/create_room`).

1. Nav: rail `pages/mailbox.rs` `icon_rail` 1575-1607, `rail_destinations` 1609-1678 ("Desks" → `/ui/channels`),
   `UiSection` 69-88, visibility 1704-1720; legacy `pages/layout.rs:118`. Mailbox sidebar `mailbox/inbox.rs:21-52`
   (`("Desks", false), ("Direct", true)`); rooms fall under Desks because `ReadableInbox::Desk` wraps any channel
   (`use_cases/thread/inbox.rs:58-111`). `channel_sidebar` 1793-1829, `compact_mailbox_header` 1841-1902,
   `channel_menu_item` 1977-2008, `channel_actions` 1910-1935. Handler `mailbox_page` `routes/ui.rs:333-450`.
   Config list `/ui/channels` `routes/ui_channels.rs:47-56`, `channels_page` 157-209, `ChannelSettingsView` 353-496,
   `list_workspace_channels` (`use_cases/channel.rs:317-370`, no kind filter); markup `pages/channel_settings.rs`
   (`channel_settings_page` 144-184, list 191-230, `grouped_by_department` 235-266, entry 268-297, `read_only_entry`
   300-318). Unit filters: `pages/attention.rs:33-64` (`department_filter`), `pages/dashboard.rs:1064-1100`.
   Kind: `domain/entities/channel.rs:84-118`, `is_room` 166-169, `MAX_ROOM_MEMBERS=64` 164, access 236-263.
2. Create/settings: `ui_channels.rs` `create_pane` 213-223, `edit_pane` 241-252, `create_channel` 256-288,
   `update_channel` 292-334 (never `create_room`); `SubmittedChannel` 502-557. Forms `channel_edit_pane` 342-423,
   `channel_create_pane` 425-467, `channel_fields` 518-610 — a room saved through it fails `check_room_settings`
   (`use_cases/channel.rs:96-119`: refuses `participant_emails`, `add_3rd_party` default checked). Unit picker:
   desk `department_fields` `channel_settings.rs:481-516` (`department_id`), plan07 `unit_picker`
   `pages/unit_resources.rs:26-55`. People/agents: `DepartmentUseCases::principal_choices`
   (`use_cases/department.rs:657-670`, cap 500, `DepartmentPrincipal{principal_id,kind,name,detail}`), rendering
   `company_departments.rs` `principal_options` 484-503, `principal_label` 505-516, `members_card` 1161-1241; only
   multi-select is checkbox `agent_library_multi_select.rs`. Roster read `ChannelUseCases::room_members`
   (`use_cases/channel.rs:655-683`, no name/handle); handles `ThreadPersistence::room_roster_handles`
   (`ports/thread/mod.rs:114`, SQL `persistence/room_addressing.rs:25-52`). Errors: `form_error_banner`
   (`mailbox.rs:2777-2785`), toast `REQUEST_ERROR_TOAST` 125-134, `ui_error_page` 182-212; JSON codes
   `app_error_impl.rs:40-80`. Missing: history/owner copy, readiness, roster editing UI, `set_room_agent_actor` route.
3. Thread/composer: routes `ui.rs:68-80`; `render_message_pane` 290-325; `create_thread` 945-1027, `send_reply`
   1080-1180, `form_mentions` 165-174; forms 134-161 carry `mentions` + `reply_to_message_id`. Pane `message_pane`
   `mailbox.rs:2286-2394` (SSE `/ui/events`, `sse-swap="message"`, `activity`, history notice 2347; Simulator/Run
   locally show for rooms 2273-2284, 2362-2373). Bubbles 2492-2638, author `message.author.display()`;
   `AuthorView` `message_view.rs:44-74`; `ThreadMessageView` 83-123 has no reply parent/mentions/turn state. Composer
   `thread_composer` 2418-2451 (no mentions/reply_to inputs), `reply_pane` 2874-2921, `compose_pane` 2820-2868.
   Mention rules `domain/entities/room_addressing.rs` (`MentionSpan` 243-247, resolve 255-291, sanitized 297-332,
   `RosterHandle` 341-345, `address_human_message` 386-443; 16 addressees, 64 candidates). JS: vanilla + htmx 2.0.4 +
   SSE 2.2.3; `application_javascript()` `mailbox.rs:862-888`, `/assets/app.js`; delegation
   `EVENT_DELEGATION_SCRIPT` 890-1067 (`data-action/input/keydown/submit`); no combobox/listbox anywhere; prior art
   team autocomplete (`scripts/tests/team-autocomplete-browser.mjs`).
4. Live: `thread_message_stream` `ui.rs:604-729` (re-checks `readable_inbox` per batch), `thread_column_stream`
   742-899, wake-ups `routes/live_updates.rs:42-79`, `MailboxEvent` `infra/events.rs:105-114`. Activity read model
   `application/thread_activity.rs:10-50`, `ThreadActivity` `domain/entities/thread_activity.rs:8-35`, strip
   `pages/thread_activity.rs:5-90`, `run_chip`/`message_run_attribution` `pages/workflow_runs/mod.rs:583-650`.
   `RoomDiscussionTurn` (`channel.rs:130-160`) has no run id; no read of `room_threads.paused`. No NOTIFY triggers on
   `room_turns`/`room_discussions` (thread_activity notifications from runs/decisions only, schema 9520-9523,
   14445-14465).
5. Browser tests: node:test + @playwright/test 1.55.1, `scripts/tests/*-browser.mjs`; ignored Rust
   `dump_*_browser_fixtures` producers write rendered HTML to `$X_BROWSER_FIXTURES`; exports `scripts/check.sh:58-70`,
   producer list `scripts/check-support.sh:50-64`, suite `check.sh:190-197`, `scripts/tests/check-runner.py` rejects
   unregistered `*-browser.mjs`. Examples: `agent-authoring-browser.mjs:113-117`, `session-revocation-browser.mjs`,
   `sse-navigation.mjs`; producers `pages/tests.rs:4930-4975`, `routes/ui_profile_session_tests.rs:427`. Vocabulary
   rule `src/adapters/http/pages/AGENTS.md:4` ("The product word for a channel is desk; identifiers keep channel.");
   wording tests `pages/desk_wording_tests.rs` (12-51 nav; 274-330 scan of text nodes/attributes for "channel").
6. Decision UI: `pages/workflow_decision.rs:28-103`, forms `workflow_decision/forms.rs:20`, routes
   `routes/workflows/mod.rs:49,101-113`; reached from run detail, calls, Work queue (`attention.rs:236-260`), strip.
7. Archive copy: `company_departments.rs` `lifecycle_card` 850-922 (confirm 863, button 864, help 870);
   `routes/ui_departments.rs` `open_work_refusal` 738-760, handler 688-736; tests
   `pages/department_archive_ui_tests.rs:167-171`, `routes/ui_departments_tests.rs:1209`. Desks card
   `company_departments.rs:1243-1287` lists rooms as desks (`DepartmentDesk` no kind).
