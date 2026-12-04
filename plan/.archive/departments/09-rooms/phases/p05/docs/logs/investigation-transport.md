# p05 investigation: room transport and API surfaces (Explore, 2026-11-27)

1. JSON/API: router `routes/channel.rs:54-106` (`list_channels_json` 765-774, `create_channel_json` 795-834,
   `update_channel_json` 851-896 — defaults `add_3rd_party` true at 880, so a room PUT fails unless it sends false,
   `delete_channel_json` 899-909). No JSON message/thread post; product posts via `/ui/compose`, `/ui/reply`
   (`ui.rs:940-1030, 1080-1180`, `ingest_canonical`, `TrustedApplication`). `Channel` serializes `kind` and grants;
   roster only via `room_members`. Kind can't change: no kind in `ChannelWrite`; `check_room_settings`
   (`use_cases/channel.rs:96-119`, called 471-473); DB `channels_room_access` (schema 932), `guard_channel_kind`
   (16504-16520). No product idempotency: `canonical_email_headers` mints a nonce per post
   (`ingest/canonical.rs:162-165`). `_help`: `answer_system_addresses` (`ingest/routing.rs:916-952`) →
   `writable_address_directory` (840-909) → `format_help_email_body` (`thread/notices.rs:245-291`);
   `AddressDirectoryEntry` (`notices.rs:67-74`) has no kind; copy "participant of any desk".
2. Inbound: SMTP `smtp/server.rs:549-644` (SPF/DKIM/DMARC, `EmailIngressAdapter::accept`, preflight, commit). Resend
   `routes/webhooks/resend_api.rs:105-195` (Svix), decoder `resend_api/inbound.rs:140-206` (authserv_id 228,
   `received_for` 232-237), worker commit `inbound.rs:1004`. SendGrid `routes/webhooks/sendgrid.rs:35-116`, decoder
   `sendgrid/inbound.rs:60-108` (provider auth fields ignored 186-188). `guard_ingress` (`ingest/policy.rs:183-206`:
   DMARC pass required for ExternalTransport). Sender → principal: `parsed.sender` (`email/ingress.rs:364`) →
   `access_context_for_identity` (`persistence/participant.rs:644-682`); display name never an identity; Observed →
   external. Room auth: owner or roster participate + team (`channel.rs:236-245`); rooms don't fall back to thread
   parties (`routing.rs:395-413`). `authorize_thread_injection` (`routing.rs:719-755`, from `prepare_channel`
   629-635): thread party, or explicit target/reply_to (forced off for external mail, `email/ingress.rs:402-407`) —
   roster membership gives no standing by email (C003.6). `TooManyAddressees` (`ingest/room_addressing.rs:72-81`):
   SMTP 550 (`smtp/server.rs:815-843`); Resend → `NotMessage`, no bounce (`resend_api/inbound.rs:178-188, 303-316`);
   SendGrid `processed:false`, no bounce (`sendgrid.rs:93-115`); bounces via `IngestRejection::bounce()`
   (`policy.rs:105-111`) and `handle_bounce_dispatch` (`notices.rs`). Quiet: suffixes/headers/prefixes
   (`email/ingress.rs:333-340,374-378`, `email/parser.rs:259-262,441-455`, `relay.rs:66-71`) → `admissible=false`
   (`commit.rs:136`) → `room_enqueue_turns` returns early (schema 22239-22241); quiet mail still records addressing
   (`inbound.rs:183`) → may raise mention notices (open point). Email mentions: `mention_body`
   (`email/parser.rs:79-109`), `explicit_mentions` (`room_addressing.rs:87-111`), `authored_mention_tokens`
   (`domain/entities/room_addressing.rs:102-145`), `address_human_message` (386-428) against the roster; implicit
   reply addressee via In-Reply-To parent (`room_addressing.rs:46-71`, `direct_parent` `routing.rs:760-788`).
3. Outbound: desk `reply_target_on` (`persistence/workflow/message.rs:558-635`) → To source sender only, In-Reply-To/
   References; `EmailPlan`/`plan_email` (`message_planner.rs:93-136,245-279`, from channel address, from_name = channel
   name, no CC); renderer `protocols/email/egress.rs:393-462` (Message-ID `message_id_for` 237-245, `thread_headers`
   270-291, `copied_addresses` 449-467). **Room: no outbound** — `reply_target_on` returns `ReplyInternal` for rooms
   (`message.rs:595-614`), `plan_internal_reply` (`message_planner.rs:378-416`); inbound commits make no deliveries.
   Release: `knowledge_message.sql` `in_room` internal clearance; delivery/egress re-check no levels (C004.4 needs a
   new check). Read-time guard precedent `room_mention_notification_can_view` (schema 20412-20431). Notification
   email link-only, `should_email` (`notification.rs:295-300`).
4. Relay: `relay_internal` (`ingest/relay.rs:7-45`), `authorize_relay` (145-198) — no kind check; loop
   `routing.rs:387-391`; relayed room message gets `RoomAddressing::none()` (agent/system header); `room_enqueue_turns`
   needs `origin='human'` (schema 22253-22256) so relays never open turns. `channel.call`
   (`channel_call_target.rs:162-320`): `desk_state_on` (426-466) reads no kind; room refused only incidentally
   (`decide_target`, `application/workflow/channel_call.rs:445-462` → NoResponder / TARGET_UNAVAILABLE); help filters
   public (659-715). `message.send` to a room: `send_target_on` (`message.rs:481-503`) → `plan_channel` (new thread,
   no delivery, header addressing nobody, no intent) — non-admitting.
5. Tests to mirror: `room_addressing_tests.rs:140-230` helpers (`mail`, `mail_reply`, `mail_message_with`), tests 820,
   681, 848, 764; `room_addressing_reply_tests.rs:315,219`; `room_tests.rs:908,974`;
   `workflow/relay_identity_tests.rs:221`. SMTP e2e `public_desk_private_agent_smtp_tests.rs:150` (`LocalEmailDns`,
   `SmtpServer::for_test(...).with_resolver_for_test` 72, `submit` 58). Resend e2e
   `public_desk_private_agent_webhook_tests.rs:267` (`FakeResendApi`, `InboundEventWorker`, Svix `post` 103-166).
   Outbound fake `channel_reply_e2e_support.rs:68-132` (`Delivery::start`, recording Provider); `RecordingTransport`
   (`protocols/email/test_support.rs:15-45`). Unit: `smtp/server.rs:875-983`, Resend `inbound_tests.rs:139`,
   `resend_api_tests.rs:344`, SendGrid `signature.rs:98`, `sendgrid/inbound.rs:345` (no DB e2e for SendGrid). Quiet
   `use_cases/thread/tests.rs:3962`.
Gaps: room wait answered by email needs room outbound with RFC ids mapped (`direct_parent` →
`message_for_external_key`); `room+desk@`/Cc pipelines into rooms not refused (`routing.rs:168-236`); quiet room
mail still writes addressing.
