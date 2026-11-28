# 09R-P02 reviewer findings (B)

Common context unless stated: date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase p02 (`09R-P02`), batches
B1 (02A + 02B) and B2 (02C); stage **architecture gate 09R-P02-D1, decision revision r1** (no p02 code); round note
`09R-P02-D1-R1-N1` (`agent-review-notes.md`); reviewer Fable 5.2 (assigned medium); worktree
`/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d`, artifact = p01's accepted
working tree, digest `9de20481aebb23d6d94dc00f17275d50a9fa6d9cf2d706c078f6d3eccdcaca6e` (exclusions
`plan/09-rooms/phases/p02/docs plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`).
Records: `TASK.md` ("Investigation", "Gate 09R-P02-D1 r1"; pinned `logs/09R-P02-D1-r1-decision-text.md`), `REVIEW.md`.
All findings originate in the gated decision.

---

## 09R-P02-D1-F1 — The "header required" trigger would break room writers the decision does not name

- **Classification:** actionable defect; severity **medium**; category correctness / architecture.
- **Evidence:** D1.1 puts a deferred constraint trigger on `thread_messages` requiring a header for "every association
  on a room channel", and D1.2 names two callers of `record_on`: `commit_as_on` and the workflow message writer.
  The single production `INSERT INTO thread_messages` is `insert_thread_association`
  (`src/adapters/persistence/thread/message.rs:904-925`), reached from three sites: `inbound.rs:777` (named),
  `message.rs:557` inside `insert_message_on`, and `message.rs:672` (`associate_message_on`). `insert_message_on`
  is called by the workflow writer (`workflow/message_writer.rs:21`, named) and also by
  `thread/internal_note.rs:193` (entry kind `note`), `workflow/channel_call_note.rs:70` (a platform note on the
  caller's thread) and `thread/mod.rs:592` (`create_message` port); `associate_message_on` backs the
  `associate_message` port (`thread/mod.rs:630`).
  An internal note on a room thread is reachable today by any room member (`require_note_target` admits whoever
  `viewer_access` admits, p01), so with the trigger as written that note fails at commit with
  `room_message_addressing_required`. The call note becomes reachable once p03 runs exist in rooms.
- **Needed in r2:** state the trigger's scope (e.g. `entry_kind='conversation'` only, with notes/system events
  exempt) or write the header at the one choke point (`insert_thread_association` / `insert_message_on`) so every
  writer is covered by construction; give each of the five paths a disposition; add a check that an internal note
  on a room thread still commits (and what header, if any, it gets).
- **Instruction lesson:** observation — the investigation came from a search pass that listed two writers; an
  exhaustive literal search for the table's INSERT and its callers finds five. Existing guidance
  (verification-contracts "exhaustive literal searches for stored fields") covers it.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P02-D1-R2-N1` (decision r2, `logs/09R-P02-D1-r2-decision-text.md`): **fixed in the decision.** Trigger scoped to `entry_kind='conversation'`; five-path table given; the claim that the `create_message`/`associate_message` ports have no production caller is confirmed by grep (`save_message` and the use-case `associate_message` have no callers outside tests); note-on-room check planned.

## 09R-P02-D1-F2 — Text exclusion rests on a wrong premise about the normalized body

- **Classification:** actionable defect; severity **medium**; category requirements (02A.3) / verification.
- **Evidence:** D1.4 says "HTML bodies arrive as Markdown, so HTML code and blockquotes map to" fenced/inline code and
  `>` lines. `EmailParser` (`src/adapters/protocols/email/parser.rs:202-214`) uses the `text/plain` part whenever it
  is non-empty and converts HTML to Markdown only when the text part is missing or blank. Ordinary mail is
  `multipart/alternative`, so `body_text` is the client's plain rendering: an HTML `<code>`/`<pre>` there is bare
  text with no fence or backtick, and `@slug` inside it would be resolved as a mention. 02A.3 requires excluding
  "Markdown code, HTML code/quotes … using the adapter's normalized body representation" and, when authored content
  cannot be separated safely, accepting the message "without automatic mentions".
  The planned `room_mention_parse_` case "HTML-as-Markdown blockquote/code" feeds Markdown to the domain function and
  would pass while multipart mail bypasses the exclusion.
- **Needed in r2:** decide the rule for a message that has an HTML part alongside text (for example: derive
  candidates from the HTML-as-Markdown rendering, which the adapter must then expose; or mark `text_unseparable`
  when the HTML part contains code/pre/blockquote), and plan a case through the real email parser with a
  multipart message, not only the domain function.
- **Instruction lesson:** cause: an unverified claim from the search pass. No new guidance.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P02-D1-R2-N1` (decision r2, `logs/09R-P02-D1-r2-decision-text.md`): **fixed in the decision.** The parser produces the mention source: HTML part rendered by `htmd` with `skip_tags` (available in the locked `htmd` 0.1.6, `lib.rs:153`), text part only for text-only mail, conversion error → unseparable; multipart cases through `EmailParser` planned. Remaining known limit (quotes with neither a blockquote, a marker line nor `>`) is recorded under S1.

## 09R-P02-D1-F3 — Notification reuse is incomplete: membership column check, level recheck, deleted source

- **Classification:** actionable defect; severity **medium**; category correctness / requirements (02C.1).
- **Evidence** (`migrations/20260817000000_init_schema.sql`):
  1. D1.8 reuses `notification_events.direct_membership_id` as the captured membership. The table has
     `notification_events_direct_membership_check CHECK ((source_kind='direct_message') = (direct_membership_id IS
     NOT NULL))` (`:4224-4225`), so a `room_mention` event with that column set is refused. D1.8 lists only the
     source/action kind CHECKs.
  2. Withdrawal on a level change: `notification_recheck_membership` (`:1049-1071`, fired on
     `department_members` `UPDATE OF access_level`) withdraws when `notification_target_can_view` fails **or**
     `source_kind='direct_message' AND NOT direct_message_notification_can_view(…)` (`:1066`). A room mention whose
     message level exceeds the recipient's lowered level passes the channel check and is skipped by the literal.
     D1.8 evaluates `message.access_level <= membership.access_level` in `room_mention::source_on`, i.e. when the
     event is projected, and names only `withdraw_unauthorized_notifications` (channel view) for later revocation.
     02C.1 requires reusing "live view/level rechecks"; the plan's own `room_notification_` list promises
     "revocation by … level … change". Human-origin messages are level 0 (`messages_human_public`), so this bites
     once agent-origin addressees exist (the typed field of D1.6), which is the storage p02 ships.
  3. Source removal: direct notices are resolved when their association is deleted
     (`thread_messages_direct_notification_deleted`, `:20171-20178`). Addressee rows cascade away with the
     association; D1.8 does not say what happens to their notices.
  4. Other `'direct_message'` discriminators a new sibling must be checked against: generated column
     `notifications.member_recipient_user_id` (`:4260-4261`), `:18490-18497`, `:18592-18598`,
     `guard_direct_message_notification` (`:20126-20154`), and in Rust `notification/projection_lock.rs:43`,
     `notification/projection.rs:52,159`, `domain/entities/notification.rs:114,401`.
- **Needed in r2:** amend or replace the membership-column CHECK explicitly; add a
  `room_mention_notification_can_view` (or equivalent) to the membership recheck so a level drop withdraws; state the
  deleted-source rule; list the dispositions for item 4; keep the planned revocation tests and make the level case
  use an above-level message.
- **Instruction lesson:** `.trail/learnings/2026-11-24-a-new-stored-code-or-column-…` (sweep the nearest sibling
  literal) applies directly; no new guidance.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P02-D1-R2-N1` (decision r2, `logs/09R-P02-D1-r2-decision-text.md`): **fixed in the decision.** CHECK amended for both kinds; `room_mention_notification_can_view` used by projection and by `notification_recheck_membership`; deleted source → resolved; each discriminator dispositioned, including `member_recipient_user_id` NULL (lifecycle through the captured membership; a membership delete then withdraws through the recheck trigger rather than cascading).

## 09R-P02-D1-F4 — Lock-order claim for addressee principals does not hold as written

- **Classification:** actionable defect; severity **low**; category concurrency.
- **Evidence:** "Invariants and failure modes" adds "principals `FOR KEY SHARE` (id order) after the channel gates —
  same as `hold_principal_settings`; … no cycle". `hold_principal_settings`
  (`src/adapters/persistence/thread/inbound_target.rs:93-102`) takes direct-target and relay principals in **one**
  ordered statement ("One ordered acquisition, before binding/provider/thread locks"). A second ordered statement
  for addressees is not globally ordered with the first: a commit can hold B (direct target or relay author) and
  then ask for A < B. A writer that locks several principals `FOR UPDATE` in id order exists — the address
  trigger's loop (`init_schema.sql:19894-19898`, `ORDER BY company_id, id FOR UPDATE OF principal`) — and can hold A
  while waiting for B. That is a deadlock (detected, one side aborted), for a message sent to a room and a direct
  inbox while several addresses change.
- **Needed in r2:** take the addressee principals in the same single ordered acquisition as the targets (extend
  `hold_principal_settings`'s id list), and say so; then the "same as" claim is true.
- **Instruction lesson:** none new.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P02-D1-R2-N1` (decision r2, `logs/09R-P02-D1-r2-decision-text.md`): **partly fixed; superseded by `09R-P02-D1-F6`.** Addressees now join the single ordered acquisition, which removes the ordering defect. The statement's lock mode is wrong, see F6.

## 09R-P02-D1-F5 — Rules left undefined or stated two ways

- **Classification:** actionable defect; severity **low**; category requirements clarity (decision text).
- **Evidence:**
  1. D1.3: an `Observed` author resolves to "a person → `human`, anything else … refused on a room by p01's policy
     anyway". p01's check runs at routing; the origin is computed in the commit. p01 accepted a window in which a
     retirement commits between routing and commit (`09R-P01-D1-F3`), so the commit can see an `external` author and
     the header CHECK admits only human|agent|system. State the commit-time outcome (refuse as `Superseded`).
  2. D1.3 says only `human` origin may carry text or structured mentions and agent/system headers carry
     `mention_source='none'`; D1.6 says `RoomAddressing` accepts agent-origin structured recipients. State which
     `mention_source` an agent header with recipients carries and whether a CHECK ties origin to it.
  3. D1.5: the parent "must be a canonical message in this room thread … otherwise the write is refused (existing
     unresolved-reply rejection…)". For product writes that rejection exists (`ingest/canonical.rs:140-144`). For
     email, `direct_parent` (`ingest/routing.rs:737-761`) returns `None` for an unknown or other-thread
     `In-Reply-To` and the message is accepted as a plain one. Say per transport whether an unresolved, foreign or
     above-level parent refuses the message or just yields no implicit addressee.
  4. "guard refusal → transaction aborts": name the error the caller sees for `room_message_addressees_member`
     (a retryable `Superseded`, not an internal error), since a roster row can vanish outside the gate.
  5. 09R-C003 is described in D1.6/D1.7 but is not in `COORDINATION.md` revision 7. Publish it as proposed with its
     full content: recipients on the existing response contract, no prose/tool output as a source, room turn
     admission skips `matched` intents, and — because D1.5 removes the `/ui/reply` latest-message fallback for
     rooms — how a product reply in a room is correlated to a parked wait until p05's composer supplies it.
- **Needed in r2:** one sentence each.
- **Instruction lesson:** none new.
- **Resolution history:** 2026-11-25 open (gate r1).
  - 2026-11-25 recheck `09R-P02-D1-R2-N1` (decision r2, `logs/09R-P02-D1-r2-decision-text.md`): **fixed in the decision.** One rule each for items 1–4; 09R-C003 r1 is published as proposed in coordination revision 8 with the recipients contract, `matched` intents, wait correlation and the room-run wait test (targets p03 and p05).

## 09R-P02-D1-S1 — Optional: name what the authored-text cut does not recognise

- **Classification:** optional suggestion; category requirements clarity.
- **Evidence:** D1.4 excludes `-- ` signatures, fenced code and inline backticks. Signatures without the delimiter,
  indented (four-space) code and `~~~` fences are not covered. Either add them or list them as known limits so the
  `room_mention_parse_` cases pin the intended behavior.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P02-D1-R2-N1` (decision r2, `logs/09R-P02-D1-r2-decision-text.md`): adopted; limits listed and to be pinned by tests.

---

## 09R-P02-D1-F6 — The single principal acquisition must keep `FOR SHARE`, not `FOR KEY SHARE`

- **Context:** raised at the correction recheck `09R-P02-D1-R2-N1` against decision revision **r2** (F4 text); same
  worktree, HEAD and digest as above; coordination revision 8.
- **Classification:** actionable defect; severity **low** (one word, but a concurrency protocol); category concurrency.
  Originates in the gated decision (r1 said `KEY SHARE` for addressees; r2 extends it to the whole statement).
- **Evidence:** r2 F4: addressees join `hold_principal_settings`'s id list, "taken in one ordered `FOR KEY SHARE`
  statement …; their `settings_revision` is compared there". The existing statement is `… ORDER BY id FOR SHARE`
  (`src/adapters/persistence/thread/inbound_target.rs:96-98`), and the direct-target revision check after it relies
  on that mode. A principal's revision is moved by non-key updates: the agent rename is a plain
  `UPDATE principals … settings_revision = … + CASE WHEN agent.slug <> $5 …` (`src/adapters/persistence/agent.rs:310-316`),
  as are pause/public changes. A non-key update takes `FOR NO KEY UPDATE`, which does **not** conflict with
  `FOR KEY SHARE`. So under `KEY SHARE` (a) the existing direct-routing check loses its protection — settings can
  move between the comparison and the commit — and (b) the addressee revision comparison, the mechanism D1.4 names
  for the rename race, does not hold the revision still either.
- **Needed in r3:** keep the statement `FOR SHARE` for the whole id list (targets, relay principals, addressees).
  The p01 roster guard's own `KEY SHARE` is unaffected.
- **Instruction lesson:** none new; observation — a lock mode was restated from memory rather than from the code
  it extends.
- **Resolution history:** 2026-11-25 open (gate r2 recheck).
  - 2026-11-25 recheck `09R-P02-D1-R3-N1` (decision r3, `logs/09R-P02-D1-r3-decision-text.md`): **fixed in the decision.** The single ordered acquisition stays `FOR SHARE` for targets, relay principals and addressees; every principal `FOR KEY SHARE` in r1/r2's commit text is to be read as `FOR SHARE`; the addressee guard's `room_members` row lock stays `FOR KEY SHARE`, which is enough for row existence. `09R-P02-D1-F4` is thereby fully resolved.

## 09R-P02-B1-R1-F1 — Agent/system origin, origin refusals and the sender recheck are built but not asserted

- **Context:** batch review `09R-P02-B1-R1-N1`, p02 B1; HEAD `a2884c8d`, digest `c4d95481…d92c`; coordination
  revision 9. Requirements 02B.2/02B.3, gate D1 r1 verification plan (`room_origin_`, `room_addressed_write_`),
  gate r2 F5.1.
- **Classification:** actionable; severity **medium**; category verification (missing decisive assertions for
  implemented rules, one of them a concurrency rule). Originates in the batch, not the decision. No production
  defect was found by inspection.
- **Evidence:**
  1. The gate plan promised `room_origin_`: "relay agent → agent header; agent notice → system; structured spans on
     a relay/agent or external transport refused" and `room_addressed_write_`: "header for every room association
     incl. workflow-writer path". The only `room_origin_` test,
     `room_origin_person_messages_are_human_and_structured_mentions_need_the_product`
     (`src/adapters/persistence/room_addressing_tests.rs:937`), asserts two `human` headers and nothing else; its
     name claims a refusal it does not exercise.
  2. Unasserted branches: `record_room_addressing` `Relay(Some)` → agent, `Relay(None)`/`AgentNotice` → system and
     its non-human `Forbidden` (`thread/inbound.rs:820-853`); `address_room`'s two "Only a person's product message
     carries structured mentions" refusals for internal and external origins (`ingest/routing.rs:734-767`);
     `record_workflow_message_on` (`room_addressing.rs:113`), called from `write_destination_on`. The schema guard
     test covers the CHECK with raw inserts, not these writers.
  3. If any of these writers missed its header, every such room commit would fail at COMMIT with the unmapped
     `room_message_addressing_required`. The TASK defers this to "p03 under 09R-C003", but 09R-C003 items 1–4 do
     not include it, and the stated reason ("no room-capable agent publication before p03") does not hold for the
     writer function or a relay: agents are room members with `participate` since p01, and both
     `write_destination_on` and the relay commit can be driven against a room fixture today.
  4. Gate r2 F5.1 (sender no longer a person at commit → `Superseded`, `thread/inbound.rs:823-840`) has no test; the
     retirement race test retires the mentioned member only. AGENTS.md asks for a competing-claimant test for a
     concurrency rule.
- **Needed:** DB-backed assertions for (a) the workflow writer on a room: agent author → `agent`/`none` header,
  system author → `system`/`none`, internal-reply note → no header; (b) a relay into a room by an agent member →
  `agent` header, and an agent notice → `system` (or, where a path truly cannot reach a room in p02, show the
  refusing code and add that item to 09R-C003 as a new revision instead of a TASK-only deferral); (c) structured
  spans refused on external transport and on a relay, nothing stored; (d) sender retired while the commit is held
  at the room gate → `Superseded`, nothing stored. Rename the origin test to what it asserts or make it assert the
  refusal. Update the mapping and manifest.
- **Instruction lesson:** candidate — a NOT EXERCISED entry that cites a later phase must name the coordination item
  that owns it; "covered by code and a trigger" is not evidence. Also: a test name is a claim; the mapping should be
  checked against the assertions, not the names.
- **Resolution history:** 2026-11-25 open (batch R1).
  - 2026-11-25 recheck `09R-P02-B1-R2-N1` (reviewer changed to Opus 5.5/xhigh; HEAD `a2884c8d`, digest `2a4313cd11f2074fa213d91f077d6093ec09883572ec657453346b43bb3fc209`; correction delta = four test files, confirmed by mtime against the R1 manifest; coordination r10 identical to `logs/coordination-r10.md`): **fixed as requested, with one accepted deferral.** (a) `room_origin_workflow_writer_send_into_a_room_records_a_header_addressing_nobody` drives a real workflow `message.send` into a room and asserts one header `(system, none)` from stored role `system`; the agent-role branch of the same `CASE` is owned by 09R-C003 r2 item 5(a) (p03). Accepted as the disposition: the branch is one literal read correctly by inspection (`messages.role='agent'` is exactly `WorkflowMessageAuthor::Agent`, `application/workflow/message.rs:299-300`). Note for p03: the path is fixture-limited in p02, not unreachable in production — an agent member's `message.send` tool call (`MessageAuthorSource::Agent`, `persistence/workflow/message.rs:306-346`) reaches it — so p03 should test a tool-call send as well as a turn's final reply. (b) `room_origin_relay_agent_member_relay_records_an_agent_header` asserts the `agent` header from a real relay; agent notices build only a principal-inbox association (`agent_notice_message.rs:96-110`), confirmed, owned by 09R-C003 r2 item 5(b). (c) `room_origin_structured_spans_on_email_and_relay_ingress_are_refused` reaches both `address_room` refusals (external and `Internal`), asserted by message, nothing stored. (d) `room_origin_sender_retired_before_commit_supersedes` is a real competing claimant (own database, commit held at the room gate, `remove_member`), `Superseded`, nothing stored; it passes through the room revision, the author-kind check being a backstop (see `09R-P02-B1-R2-S4`). Rename done; mapping and manifest updated; manifest validates (5 PASS). Reviewer run: 74 passed (`logs/b1-r2-reviewer-focused-run1.txt`). The zero-addressee assertions in (a) and (b) are vacuous for non-recursion and prose — carried into `09R-P02-B1-R2-F3`, not reopened here.

---

Common context for the `09R-P02-B1-R2-*` entries below: date 2026-11-25; workflow `implement-opus-reviewed-2_4`; phase
p02 (`09R-P02`), batch B1 (02A + 02B); stage **correction recheck of `09R-P02-B1-R1-F1` plus an independent review of
the whole batch** (reviewer changed); round note `09R-P02-B1-R2-N1`; reviewer **Opus 5.5 (`claude-opus-5-5`), effort
xhigh**; worktree `/Users/mac02/orca/workspaces/openbot/plan08_ph1`, branch `plan08_ph1`, HEAD `a2884c8d`, digest
`2a4313cd11f2074fa213d91f077d6093ec09883572ec657453346b43bb3fc209` (exclusions `plan/09-rooms/phases/p02/docs
plan/09-rooms/phases/p01/docs plan/09-rooms/COORDINATION.md .trail/learnings`); coordination revision 10
(`logs/coordination-r10.md`); gate 09R-P02-D1 r3. Records: `TASK.md` ("B1 implementation", "Verification mapping
(actual, B1)", "B1-R1 corrections"), `REVIEW.md`.

## 09R-P02-B1-R2-F1 — Outlook HTML replies: the quoted original's `@handle` is read as an authored mention

- **Classification:** actionable defect; severity **medium**; category correctness / requirements (02A.3; README
  design 4 "quotes … are not executable mention sources"; 06A.3 journey "Quoted/email … mentions … start nothing").
  Originates in an assumption of the gated decision (r2 F2: the D1.4 marker-line cut "then applies to that string",
  i.e. to the htmd rendering) that the implementation's matching does not satisfy; the fix is in implementation.
- **Evidence:**
  - For any mail with an HTML part, `ParsedEmail::mention_body` (`src/adapters/protocols/email/parser.rs:79-106`)
    renders the HTML with `htmd` (skip `pre code blockquote q script style head`) and the plain part is not used.
    Modern Outlook (desktop 2016+/365, OWA, new Outlook) always sends multipart/alternative and quotes the original
    **without a `<blockquote>`**: an `<hr>` or a border-top `<div>`, then a header block `<b>From:</b> …<br><b>Sent:</b>
    …`, then the original body as ordinary `<div>`/`<p>`.
  - htmd renders that block as `**From:** Bob <bob@x.com>` / `**Sent:** …`. Neither quote rule matches a line that
    starts with `**`: `quoted_text::strip_quote_markers` needs the trimmed line to start with `from:`
    (`src/domain/entities/quoted_text.rs:37-38`), and `opens_header_block` needs `lower.starts_with("from:")`
    (`src/domain/entities/room_addressing.rs:140-147`) — the rule written "as Outlook quotes".
  - Reproduced with the production configuration (htmd 0.1.6, same `skip_tags`, `strip_quote_markers` and
    `authored_mention_tokens`…`segment_tokens` copied verbatim): an OWA reply and an Outlook desktop reply both yield
    `Tokens(["alice", "carol"])`, where `@carol` is only in the quoted original; the Gmail (`gmail_quote`
    blockquote) and attribution-line cases are cut correctly (`logs/b1-r2-reviewer-outlook-probe.txt`). The same
    Outlook mail's plain part (`____…` line, `From:`/`Sent:` lines) would have been cut, so preferring the HTML
    rendering regressed the client the header-block rule was written for.
  - Impact: a member's Outlook reply in a room addresses (and, from B2/p03, notifies and starts turns for) every
    member mentioned in the quoted history. No test covers an Outlook-shaped HTML reply
    (`room_mention_parse_email_multipart_reads_the_html_rendering` uses `<blockquote>` only). This is not one of the
    S1 limits pinned as intended ("quotes without a marker line or `>` prefix"): this quote has a marker block.
  - Secondary (same criterion, optional to fold in): `<kbd>`, `<samp>`, `<tt>` content is read as authored
    (`@frank`, `@gina`, `@erin` in the probe).
- **Needed:** make the mention cut recognise the header block on the rendering (for example normalise Markdown
  emphasis — leading `*`/`_` and `**…:**` — before the `from:`/`sent:` checks in the mention path, and/or treat a
  thematic break followed by such a block as a cut), and add `room_mention_parse_email_` cases through the real
  `EmailIngressAdapter` with an OWA-shaped (`<hr>` + `divRplyFwdMsg`) and a desktop-shaped (`MsoNormal`, border-top
  div) multipart reply whose quoted part mentions a member, asserting no addressee for it while the authored mention
  still resolves. No gate reopen needed unless the choice of mention source (HTML rendering vs text part) changes.
- **Instruction lesson:** observation — the gate pass recorded "htmd's behavior on real client HTML (Outlook-style
  quotes without a blockquote)" as unverified and left it to the planned parser tests, but the planned tests named
  only `<blockquote>`/`<pre>`/`<code>` shapes. Candidate (workflow, scope: reviewer gate passes): when a gate pass
  leaves a behaviour "to the planned tests", name the concrete case the tests must include in the carried-over list.
- **Resolution history:** 2026-11-25 open (B1-R2).
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): **fixed.** `unemphasized_field` strips Markdown emphasis from header-field lines before `strip_quote_markers` and `opens_header_block` (`room_addressing.rs`); `kbd`/`samp`/`tt` skipped (`parser.rs:89-100`). `room_mention_parse_email_outlook_replies_cut_the_quoted_original` drives the real `EmailIngressAdapter` with OWA (`<hr>` + `divRplyFwdMsg`) and desktop (`MsoNormal`, border-top div, `<b><span>From:</span></b>`) replies whose quoted part names a third member, plus a `kbd/samp/tt` mail: exactly the authored `mention` addressee — discriminating (carol is a member). Domain cases pin `**…**`/`__…__` blocks and that emphasis-only lines (`**Fromage**`, `**To do:**`) keep their mentions. Reviewer probe on the new code (`logs/b1-r3-reviewer-header-edges-probe.txt`): English OWA cut; authored bold `From:`/`To:` lines kept. Residual, not part of this finding: non-English Outlook HTML and a `<b>From</b>:` shape still pass quoted mentions → optional `09R-P02-B1-R3-S5`.

## 09R-P02-B1-R2-F2 — Structured spans are checked against the sanitized body, not the submitted one

- **Classification:** actionable defect; severity **low** (fails closed — valid writes are refused, no wrong
  addressee is stored; latent until p05's composer sends spans); category correctness / contract (02A.2).
- **Evidence:**
  - The contract states spans are byte offsets of the submitted text: `IngressDirectives.mentions` "byte spans of the
    submitted body" (`src/application/transport/ingress.rs:188-191`), `ComposeForm.mentions` "byte spans of
    `text_body`" (`src/adapters/http/routes/ui.rs:143-145`).
  - `address_room` validates them against `draft.content.body_text()` (`src/application/use_cases/thread/ingest/
    routing.rs:758`), which `CanonicalContent::parse` has already passed through `sanitize_string`
    (`ingress.rs:110-118`). `is_invisible_or_malicious_unicode` removes U+200B–U+200F (incl. ZWJ) and U+FE00–U+FE0F
    (variation selectors), which ordinary emoji carry (❤️, ⚠️, ✔️, ZWJ families).
  - Probe with the copied sanitizer and `resolve_mention_spans`: `"Thanks @ann"` → `Ok`; `"Thanks ❤️ @ann"`,
    `"⚠️ check @ann"`, `"family 👨‍👩 @ann"` → `Err("A mention does not mark a part of the message.")`
    (`logs/b1-r2-reviewer-span-sanitize-probe.txt`). The whole product write is then refused (`BadRequest`). The only
    unit case with non-ASCII text (`héllo`) uses a character the sanitizer keeps.
- **Needed:** validate the spans against the text they were computed on — e.g. remap each span through the
  sanitizer's removed byte ranges in a pure domain helper before routing (refusing a span that starts/ends inside a
  removed range), or validate on the submitted `text_body` in `ingest_canonical` — and add a
  `room_mention_parse_`/`room_addressed_write_` case with a variation selector and a ZWJ sequence before a mention.
  If A instead redefines the contract as offsets of the sanitized body, the composer cannot reproduce that rule
  without the server's table, so that would need an explicit p05 notice and an exposed normaliser.
- **Instruction lesson:** cause — the span contract was written against the request type while validation reads the
  canonical (normalised) content. Candidate (scope: persistence/application boundaries that validate client offsets):
  "offsets supplied by a client are validated against the exact text they index; name any normalisation between the
  two." Single instance; recorded, not proposed for adoption yet.
- **Resolution history:** 2026-11-25 open (B1-R2).
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): **fixed.** `sanitized_mention_spans` moves each offset left by the bytes the sanitiser removes before it (same predicate as `CanonicalContent::parse`), refusing an offset inside a submitted character; `ingest_canonical` applies it to `ingress.mentions` against the untrimmed submitted `text_body` before building directives (`canonical.rs:34-39`). Decisive: `room_mention_parse_structured_spans_follow_the_stored_body` (raw spans fail on the stored body, moved spans resolve, inside-a-char refused, clean text unchanged) and `room_addressed_write_structured_spans_survive_emoji_before_the_mention` (❤️ + ZWJ before the mention: product write stores the `mention` addressee). Reviewer property probe: 200,000 random spans over strings with removable characters, the moved span always selects the sanitised span text (`logs/b1-r3-reviewer-domain-differential-probe.txt`). 09R-C003 r3 item 3 tells p05 about CRLF form encoding.

## 09R-P02-B1-R2-F3 — Named 02A/02B focused checks still lack discriminating assertions

- **Classification:** actionable defect; severity **low**; category verification (implementation correct by
  inspection; required checks missing or vacuous, and not recorded as NOT EXERCISED with an owner).
- **Evidence:**
  1. **Agent non-recursion and "prose mints no recipients"** (02B focused check "`room_reply_addressing_` proves … agent
     non-recursion"; gate verification plan "agent-origin reply addresses nobody"). Neither origin test can tell:
     `room_origin_relay_agent_member_relay_records_an_agent_header` (`relay_identity_tests.rs:178`) runs in a room whose
     only member is the relaying agent and whose message answers nothing, and
     `room_origin_workflow_writer_send_into_a_room_records_a_header_addressing_nobody`
     (`message_thread_tests.rs:484`) uses a room with no roster and the body `Posted @nobody` (not a handle). Their
     `0` addressee assertions hold whatever the code does. The doc comment of the relay test claims "relayed prose
     mints no mentions, and a relay carries no implicit reply audience"; the fixture cannot show either. The TASK
     mapping has no row for non-recursion.
  2. **Email reply addressing** (02B.1 for the email transport; gate r2 F5.3 email: unresolved/foreign/above-level
     `In-Reply-To` → accepted as plain). `address_room` uses `direct_parent` unfiltered for email
     (`routing.rs:774-779`), but every `room_reply_addressing_` case is a product write; no test sends a room email
     whose `In-Reply-To` names a member's room message (→ `reply` addressee) or a message of another room/above the
     sender's level (→ accepted, no addressee).
  3. **Tenant/thread pinning** (02A focused check "`room_addressed_write_` covers tenant/thread constraints";
     `src/adapters/persistence/AGENTS.md`: a composite tenant FK needs a test showing the invalid cross-tenant row is
     rejected). `room_addressed_write_schema_guards` (`room_addressing_tests.rs:356`) covers member, position,
     immutability, room kind, origin/source and the commit-time requirement, but no header whose
     `(company, channel, thread, message)` is not an association (`room_message_addressing_association_fk`), and no
     foreign-company addressee.
- **Needed:** (1) a case where an agent-origin message (real relay, or a writer `message.send`/reply) answers or
  follows a **person member's** room message and its body contains that member's real `@handle`, asserting the
  `agent` header with no `reply` and no `mention` addressee — or a NOT EXERCISED entry naming its owner, added to
  09R-C003 (p03's room turns reply to the triggering human message, the natural home); (2) an email reply case for
  each outcome above; (3) raw-insert refusals for a mismatched association and a foreign-company row, asserted by
  constraint name. Update the mapping and manifest.
- **Instruction lesson:** recurrence of `09R-P02-B1-R1-F1`'s lesson ("a test name is a claim; check the mapping
  against the assertions"): here the fixtures, not the names, make the assertion vacuous. Candidate (scope:
  verification-contracts, stand-ins): "a negative assertion (nothing addressed/created) needs a fixture in which the
  forbidden outcome was possible — name the would-be target in the mapping."
- **Resolution history:** 2026-11-25 open (B1-R2).
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): **fixed, with one accepted deferral.** (1) Mention half: the relay and writer origin tests now run in rooms with a person member whose real handle is asserted present in the stored body, still `(agent|system, none, 0)` — discriminating. Reply half → 09R-C003 r3 item 5(c) (p03): accepted, since producing an agent message that answers a room message needs a run triggered from a room, and the code cannot add a `reply` for these origins (`Internal` → `RoomAddressing::none()`, writer → fixed `none`, commit refuses non-human addressing). (2) `room_reply_addressing_email_in_reply_to`: member's `In-Reply-To` → `reply` addressee (discriminating); another room's message → accepted, `text` header, nobody; above-level parent → accepted, nobody. The above-level sub-case cannot attribute "nobody" to the level rule (its author, `f.agent_principal`, is not on the roster), but the guard is the same match arm the product test discriminates (`UnknownRecipient` reachable only through it) and the email-specific fall-through (accepted, not refused) is exercised → optional fixture tweak in `09R-P02-B1-R3-S5`. (3) `room_addressed_write_schema_guards` adds `…_association_fk`, another company's header (`…_room`), another company's principal (`…_member`) and `…_header_fk`. Mapping and manifest updated.

## 09R-P02-B1-R2-S1 — Optional: webhook transports drop an over-addressed email silently

- **Classification:** optional suggestion; category requirements clarity / operability.
- **Evidence:** SMTP answers `TooManyAddressees` with `550 5.7.1 Message rejected (A room message addresses at most
  16 members)` (`src/adapters/smtp/server.rs:815-841`), so the sender's MTA bounces with the reason. The rejection
  has no `bounce()` (`handle_bounce_dispatch` returns early, `use_cases/thread/notices.rs:11-14`), so on Resend it is
  filed as `InboundEventIgnoreReason::NotMessage` (`src/adapters/resend_api/inbound.rs:303-315`) and on SendGrid the
  webhook answers `200 {"processed": false, "reason": …}` (`routes/webhooks/sendgrid.rs:93-116`): an authenticated
  member's legitimate mail disappears without feedback (and, on Resend, under a misleading census bucket). 02A.2
  requires refusal, not feedback, so this is not a defect.
- **Suggestion:** give `TooManyAddressees` a bounce to the authenticated sender (as `ThreadInjection` has), or at
  least its own ignore reason; otherwise record the behaviour for p05's transport documentation.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): dispositioned to p05 under 09R-C003 r3 item 6(ii) (bounce, own ignore reason, or documentation). Accepted.

## 09R-P02-B1-R2-S2 — Optional: the writer's header bypasses `record_on` (deviation from D1.2), which p03 must replace

- **Classification:** optional suggestion; category architecture / coordination clarity.
- **Evidence:** D1.2 names one write, `room_addressing::record_on`, for the inbound commit **and** the workflow writer.
  The writer instead calls `record_workflow_message_on` (`src/adapters/persistence/room_addressing.rs:113-138`): a
  second `INSERT` that derives the origin from `messages.role` in SQL and always writes `mention_source='none'` with
  `ON CONFLICT DO NOTHING`. Behaviour is equivalent today (role is `agent`/`system` exactly as
  `WorkflowMessageAuthor` maps it, `application/workflow/message.rs:299-300`), and TASK describes it, but not as a
  deviation. For 09R-C003 item 1 p03 must replace this header rather than add to it: calling `record_on` after
  `write_destination_on` conflicts on the primary key, and inserting addressees under the existing `none` header
  would store a header whose source contradicts its addressees (no constraint ties them).
- **Suggestion:** record the deviation in TASK and add one sentence to 09R-C003 item 1 (p03 routes the writer
  through `record_on` with the run's author and recipients instead of `record_workflow_message_on`); optionally a
  CHECK/trigger that `mention_source='none'` implies no `mention` addressees.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): recorded as a deviation in TASK ("B1-R2 corrections") and in 09R-C003 r3 item 1 (p03 replaces `record_workflow_message_on` with `record_on`, never a second header or addressees under a `none` header). The optional CHECK was not added. Accepted.

## 09R-P02-B1-R2-S3 — Optional: authored-text cut — cost bound, documented rule, code-like tags

- **Classification:** optional suggestion; category robustness / requirements clarity.
- **Evidence:**
  - `outside_code_spans` (`room_addressing.rs:149-187`) rescans the rest of the line for every unmatched backtick run;
    a ~1 MB text-only line of runs of distinct lengths took 11 s in a debug build and 0.30 s in release
    (`logs/b1-r2-reviewer-code-span-cost-probe.txt`). Reachable only by an authenticated room member's text-only
    mail (≤ `MAX_BODY_BYTES` 1 MB); htmd escapes backticks one by one, so the HTML path is not affected.
    `src/AGENTS.md` "Bound work at every external boundary".
  - The doc comment of `authored_mention_tokens` (`room_addressing.rs:91-95`) says `>` lines are not authored, but
    `strip_quote_markers` cuts **everything after the first `>` line**, so an interleaved reply loses its later
    authored mentions (fail-closed). Neither the doc nor a test states it.
  - `<kbd>`, `<samp>`, `<tt>` are not in `skip_tags` (see F1).
- **Suggestion:** index backtick runs once per line (linear), state the `>` cut as implemented and pin it in
  `room_mention_parse_known_limits_…`, and decide on the code-like tags.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): adopted. `outside_code_spans` indexes runs once and links each to the next run of its length (linear); reviewer differential probe: 200,000 random lines, 0 mismatches against the R2 version (`logs/b1-r3-reviewer-domain-differential-probe.txt`). The doc states the `>` cut as implemented and `room_mention_parse_known_limits_…` pins the interleaved-reply cut; `kbd`/`samp`/`tt` skipped.

## 09R-P02-B1-R2-S4 — Optional: mapping precision, a route-level span test, file/function size

- **Classification:** optional suggestion; category verification hygiene / maintainability.
- **Evidence:**
  - Mapping row "r2 F5.1 sender recheck (R1-F1 d)": `room_origin_sender_retired_before_commit_supersedes`
    (`room_addressing_tests.rs:1022`) is refused by `verify_channel_settings` (the roster delete moves the room's
    revision), not by the commit-time author-kind check (`thread/inbound.rs:834`); for a roster member that branch is
    unreachable (the roster row and the kind change are one transaction), so it is a backstop. The test's doc says so;
    the mapping label does not.
  - `form_mentions` (`ui.rs:163-174`: valid JSON → spans; unreadable → refused, not dropped) has no route test; every
    UI test passes `mentions: None`.
  - `address_room` is 89 lines with a section comment (`routing.rs:724-812`); `routing.rs` (1,208 lines) and
    `thread/inbound.rs` (1,122) grow further past `src/AGENTS.md`'s ~1,000-line split point.
- **Suggestion:** relabel the mapping row; add one `/ui/reply` case with a JSON span and one with unreadable JSON;
  extract the reply-parent lookup from `address_room` (e.g. `reply_parent_author`).
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 recheck `09R-P02-B1-R3-N1` (Opus 5.5/xhigh; HEAD `a2884c8d`, digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11 = `logs/coordination-r11.md`): mostly adopted. Mapping row relabelled (room revision, author-kind branch as fallback); `address_room` moved with `email_mention_body` to `ingest/room_addressing.rs` with synchronous `explicit_mentions`/`refuse_structured` (guard `Some(_) if product` confirmed equivalent: `explicit` is already `None` for a product write without `reply_to_message_id`); `routing.rs` 1,098 lines; DB tests split (`room_addressing_reply_tests.rs`). Route-level `mentions` form test not added, recorded by A as a gap; accepted as optional.

## 09R-P02-B1-R3-S5 — Optional: localized Outlook HTML replies; email above-level fixture

- **Context:** correction recheck `09R-P02-B1-R3-N1`, p02 B1; Opus 5.5 (`claude-opus-5-5`), xhigh; HEAD `a2884c8d`,
  digest `1da09267e0645ec0fe5b4775e6d0a24a05313dbd8eadc95692e179fc128f37cd`; coordination r11.
- **Classification:** optional suggestion; category requirements coverage (02A.3) / verification precision (02B.1).
- **Evidence:**
  - The F1 fix recognises the header block by English field names. A German Outlook HTML reply (`<hr>`, then
    `<b>Von:</b>`/`<b>Gesendet:</b>`) still yields `["alice", "carol"]` with `@carol` only in the quoted original, as
    does a `<b>From</b>:` shape; the same German reply as a **text-only** mail is cut at Outlook's `____` separator
    (`quoted_text.rs:32`), which the HTML rendering turns into `* * *` (`logs/b1-r3-reviewer-header-edges-probe.txt`).
    So for non-English Outlook the HTML path still reads quoted mentions where the text path would not. Quote
    detection is English-centred throughout (the "On … wrote:" rule matches only `wrote:`), and S1's accepted limits
    cover "quotes without a marker line", which is why this stays optional.
  - `room_reply_addressing_email_in_reply_to`'s above-level sub-case parents a message authored by
    `f.agent_principal`, who is not on the room's roster, so "nobody addressed" would also hold without the level
    rule (the membership rule drops a non-member author). The shared guard is discriminated by the product test.
- **Suggestion:** treat a rendered thematic break (`* * *`, `---`, `___`) followed within a line or two by a bold
  `Word:` field line as a cut (language-independent), or add localized Outlook to the pinned S1 limits; in the email
  test, add the agent to the room's roster so the above-level parent's author would otherwise be addressed.
- **Resolution history:** 2026-11-25 open, optional.
  - 2026-11-25 root disposition (TASK "B1 acceptance"): (a) recorded as a known limit for p05 05C; (b) fixture fix
    taken into B2.
  - 2026-11-25 `09R-P02-B2-R1-N1` (digest `3d9f507b…ca81`): **(b) resolved.** The agent is now on the
    `mail-replies` roster (`room_addressing_reply_tests.rs:320-326`). The parent is found by `get_thread_message`
    (no entry-kind filter) and its author is a roster member. Only `visible_to(sender level, 5)`
    (`ingest/room_addressing.rs`) keeps the agent from being addressed, so the sub-case now discriminates the level
    rule. Passed in `logs/b2-r1-reviewer-focused-run1.txt`.

## 09R-P02-B2-R1-F1 — A room-mention notice outlives the roster membership it was addressed under (owner removal; a notice pending across removal and re-add)

- **Classification:** actionable defect; severity **medium**; category correctness / requirements (01B.3, 02C.1;
  challenges gate D1.8 and invariant I5).
- **Requirement:**
  - 01B.3: "Removing a participant revokes pending notices; … rejoin never revives old work or old notices."
  - 02C.1: "remove payload access when the principal or membership is revoked."
  - Gate D1.8: "`withdraw_unauthorized_notifications` covers roster removal/retirement; rejoin gets a new
    membership row id ⇒ old notices stay withdrawn".
  - I5: "never revived by rejoin".
- **Evidence** (schema at digest `3d9f507b…ca81`):
  1. The notice lifecycle is `room_mention_notification_can_view` (`:20298-20314`). It checks three things:
     - the captured *company root* membership (`membership_of` = `event.direct_membership_id`);
     - `notification_principal_can_view(room)`;
     - the message level.

     It does not check the room roster tenure. `notification_principal_can_view` (`:1003-1015`) admits
     `member.role='owner'` for every channel.
  2. **Owner.** A roster removal deletes `room_members`. The grant trigger then runs
     `withdraw_unauthorized_notifications` (`:1951-1966`), which withdraws only where
     `notification_principal_can_view` fails. The owner's notice therefore stays `active`. It is still listed (the
     list filter is the same can-view) and still opens.
  3. **Re-add.** A room re-add does not change the root membership id, and the re-derived `room_membership` grant
     passes the channel check. Consider an event that is still pending at removal (there is no notice row to
     withdraw) and is projected after the re-add:
     - `room_mention::source_on` reports it visible;
     - `recipient_for_source` → `notification_target_can_view` passes;
     - so it projects **Active**, and the person gets a notice for a mention made under their previous roster
       membership.

     D1.8's "new membership row" argument holds for a company rejoin, not for a room rejoin.
  4. Probe `logs/b2-r1-reviewer-roster-tenure-probe.txt` (rolled back, scratch test DB, on residual pending events
     of one room):
     - Both addressees on the roster; their notices are inserted active.
     - After both roster rows are deleted: member `withdrawn` / can_view `f`; owner `active` / can_view `t`.
     - After the member is re-added: can_view `t` and recipient view `t` (a pending event would project active).
       The already-withdrawn row stays withdrawn.
  5. `room_notification_roster_and_company_removal_withdraw_without_revival` covers three cases:
     - removal of an active notice;
     - pending → projected *before* the re-add;
     - re-add of an already-withdrawn notice.

     It has no owner-removal case and no case where an event stays pending across the re-add.
- **Impact:** there is no confidentiality leak:
  - the owner exemption keeps room reads;
  - a re-added member reads retained history under 01B.5.

  It is a lifecycle defect against explicit text. An owner removed from a room keeps an active mention notice. A
  quick remove/re-add, or a worker backlog, delivers an old notice after rejoin.
- **Needed:**
  - Bind the notice to the roster tenure under which the person was addressed. For example, capture the roster
    row's identity when the event is created (`room_members` has no id: add a surrogate id, or capture the row's
    `created_at` into the event) and require that same row in `room_mention_notification_can_view`.
  - Make roster removal withdraw room mentions without going through the owner exemption, for example with a
    `room_mention` clause on the roster/grant delete path.
  - Avoid ordering `room_members.created_at` (`clock_timestamp()`) against `addressee.created_at` or the event's
    `occurred_at` (transaction start), because the order is not guaranteed.
  - Alternative for the owner half only: root records an explicit decision that 01B.3 excludes the company owner,
    as a plan deviation, and a test asserts it. The pending-revival half contradicts I5 either way.
  - Tests: owner removal → withdrawn (or the recorded decision asserted); an event pending across removal + re-add
    → not active.
- **Instruction lesson:** none new. The gate chose "the membership" by analogy with direct messages. For a room,
  the membership that matters is the roster row.
- **Resolution history:** 2026-11-25 open (`09R-P02-B2-R1-N1`).
  - 2026-11-25 gate amendment r4 (`logs/09R-P02-D1-r4-decision-text.md`) chooses the tenure fix: a roster-row id,
    captured on the event, required by can-view, and an AFTER DELETE withdrawal on `room_members`; no owner
    deviation. The decision answers both halves of F1; r4 review `09R-P02-D1-R4-N1` asks for three protections
    against writers that bypass the application (`09R-P02-D1-F7`, low). F1 stays **open** until the code is
    reviewed.
  - 2026-11-25 recheck `09R-P02-B2-R2-N1` (digest `a94032b7…f275`): **fixed** as r4 + r5. The schema has:
    - `room_members.id`, minted by the guard, with `room_members_id_key`;
    - `notification_events.room_member_id` with its CHECK, and no foreign key;
    - capture in `notification_from_room_mention`, a tenure check in `guard_room_mention_event`, and the tenure
      required in `room_mention_notification_can_view`;
    - the new AFTER DELETE trigger `room_members_mention_notifications`.

    `lock_source_on` takes the tenure `FOR KEY SHARE` last. `room_notification_roster_…` now adds two cases:
    - owner removed from the roster → withdrawn. Under R1 code it stayed active, because the grant path passes
      owners, so only the tenure trigger decides it.
    - dave's event pending across remove → re-add → 2 events, only the old withdrawn row. Under R1 code it would
      have projected active.

    A mention under the new tenure is active; company removal withdraws it. The rolled-back probe
    `logs/b2-r2-reviewer-teardown-probe.txt` shows a raw owner roster delete withdrawing only the owner's notice,
    and company teardown with live notices completing.

## 09R-P02-B2-R1-F2 — No competing-claimant test for room-mention projection against roster removal

- **Classification:** actionable; severity **medium**; category verification / concurrency.
- **Requirement:**
  - AGENTS.md: "When adding or changing a concurrency protocol, include a test with competing claimants rather
    than relying only on sequential mocks."
  - Plan 01B focused checks: "`room_membership_competing_` races add/remove with ingress, notification delivery
    and turn admission."
- **Evidence:**
  - B2 adds a source to the projection lock protocol (`room_mention::lock_source_on`, dispatched from
    `projection_lock::lock_on`) and creates the first product path to a room notice.
  - Its safety against roster removal rests on two things:
    - both transactions take `companies … FOR NO KEY UPDATE`: `projection_lock.rs:35`, and
      `change_room_roster` → `begin_room_write` → `authorize_person_with_locks` (`workflow/authority.rs:81`,
      `RowLocks::Wait`);
    - the re-resolve/compare after the locks.
  - I traced both orders and they are correct:
    - removal first → the re-resolve sees can_view false → `Stale` → retried as withdrawn;
    - projection first → removal waits on the company row, then its grant trigger withdraws the committed notice.
  - Every B2 test is sequential.
  - The direct-message sibling has `direct_thread_notification_competing_projection_and_retirement_finish_in_both_lock_orders`
    and `…_open_and_retirement_…`, built on a company-row barrier and `pg_locks` waiters
    (`address_tests/notification_race_tests.rs:170-250`).
  - p01 recorded "removal racing a notification … in a room" as NOT EXERCISED, owner p03, because "no … room notice
    can exist on a room before p03" (p01 `TASK.md:479-482`). B2 falsifies that premise.
- **Needed:**
  - A room sibling of the two direct-message race tests: projection and open, each against roster removal, in both
    lock orders.
  - It should assert that no active notice survives and that the list is empty. For project-after-removal, it
    should also assert that the retried event projects not active.
  - If root keeps the p03 owner instead, record the changed premise, and record that p03's race test must include
    room-mention projection. B2 owns the lock path and has the template, so I recommend doing it in B2.
- **Resolution history:** 2026-11-25 open (`09R-P02-B2-R1-N1`).
  - 2026-11-25 recheck `09R-P02-B2-R2-N1`: **fixed.** New `room_notification_race_tests.rs` is the direct-message
    template applied to rooms:
    - a company-row barrier holds production `commit_notification_projection` or `open_notification`, plus
      `ChannelUseCases::change_room_roster` Remove, until both wait; then the barrier releases;
    - each test runs both orders;
    - assertions: Applied/Stale; href or NotFound/Conflict; removal commits; only `withdrawn` remains, or no row
      and a re-run projects nothing active;
    - a 10 s timeout catches a deadlock or lock-timeout victim, and a 3 s wait catches a contender that no longer
      reaches the company lock.

    Passed in my focused run and 5/5 repeats (`logs/b2-r2-reviewer-race-repeat.txt`).

## 09R-P02-B2-R1-F3 — The "competing deliveries" test proves neither competition nor a winner

- **Classification:** actionable; severity **low**; category verification.
- **Evidence:**
  - `room_notification_redelivery_and_competing_deliveries_notify_once` spawns two ingests on the current-thread
    test runtime and discards both results (`let _ = racer.await.unwrap();`, `room_notification_tests.rs:240`).
  - It then makes a third, sequential delivery and asserts 1 event and 1 active notice. That holds in three cases:
    - the racers ran strictly one after the other;
    - both racers failed (the third delivery is then the first);
    - the racers really overlapped.
  - Nothing forces overlap. The inbound commit serializes deliveries of the same message on
    `pg_advisory_xact_lock(hashtextextended('message:{binding}:{key}'))` (`thread/inbound.rs:494-511`), and the
    test never shows two sessions waiting on it.
  - What the test exercises is that inbound idempotency (B1/existing), not a B2 mechanism. B2's own per-notice
    idempotency is the addressee primary key plus the event identity key with `ON CONFLICT DO NOTHING`.
- **Needed:**
  - Assert the outcomes: both `Ok`, both naming the same stored message, one message, and 1 event *before* the
    third delivery.
  - Force overlap: hold that advisory lock in a separate transaction until two sessions wait on it, as the DM race
    test does with the company row.
  - Or rename and re-map it as a redelivery test and drop the "competing" claim from the mapping.
- **Resolution history:** 2026-11-25 open (`09R-P02-B2-R1-N1`).
  - 2026-11-25 recheck `09R-P02-B2-R2-N1`: **fixed.** The test holds the room gate (`ChangeSettings`) until
    `wait_until_backends_are_blocked(pool, 2)` (own database), so both deliveries are inside their transactions
    together. Each result must be accepted with its stored message or `Superseded`, and exactly one distinct
    message must be reported, so "both failed" and "two messages" now fail. Then: one room message, one event,
    one active notice after the redelivery. Passed 5/5 repeats.

## 09R-P02-B2-R1-S1 — Optional: mapping precision and small coverage gaps

- (a) TASK says "notices for system/agent-notice origin — those headers carry no addressees by construction (schema
  `room_message_addressing_source`)". The attribution is wrong:
  - the CHECK constrains `mention_source` only;
  - nothing in the schema stops addressee rows under a `system` header (a `reply` addressee needs no mention
    source);
  - `room_addressing::record_on` accepts them.

  The guarantee is the Rust commit check `record_room_addressing` (`thread/inbound.rs:846-852` → `Forbidden`), which
  B1's `room_origin_` tests assert. Correct the attribution, or add a schema guard if a database-level guarantee is
  intended.
- (b) The `room_mention` clause added to `withdraw_direct_message_notifications` (principal kind/user change) is
  not discriminated by any test, because a company removal withdraws first through the membership-delete recheck.
- (c) The 02C focused check names "notification-origin recursion suppression". Its decisive assertions are "no
  `thread_messages` with a principal" and "one new thread". Counting messages and admission intents before and
  after `project` would make "no re-entry / no wake" decisive.
- (d) Pre-existing, outside B2:
  - `notification_recheck_root_role` calls `withdraw_unauthorized_notifications(company, NULL)` (in HEAD's
    migration too);
  - `channel_id = NULL` matches no row, so an ownership change withdraws nothing that was visible only through the
    owner exemption;
  - reads stay safe (the list filter applies, and open re-resolves), but the stored state goes stale.

  After F1 this no longer touches room mentions. Route it elsewhere if wanted.
- **Resolution history:** 2026-11-25 open, optional (`09R-P02-B2-R1-N1`).
  - 2026-11-25 recheck `09R-P02-B2-R2-N1`: dispositions accepted.
    - (a) Fixed: the mapping row now credits `record_room_addressing` and the `room_origin_` tests, and says the
      CHECK only pins `system → none`.
    - (b) Recorded gap; acceptable for an optional item.
    - (c) Adopted: message, `thread_messages` and `workflow_message_intents` counts are unchanged across
      `project`.
    - (d) Recorded as pre-plan-09 and out of scope. After r4 it no longer affects room mentions: an owner off the
      roster has no live tenure.

## 09R-P02-D1-F7 — r4's tenure identity is not protected against writers that bypass the application

- **Context:** gate amendment 09R-P02-D1 r4 (`logs/09R-P02-D1-r4-decision-text.md`, identical to TASK "Gate
  09R-P02-D1 r4"), which answers `09R-P02-B2-R1-F1`; note `09R-P02-D1-R4-N1`.
- **Classification:** actionable; severity **low** (decision-text additions only; only writers that bypass the
  application can reach these gaps); category correctness / schema invariants.
- **Evidence:** r4's whole guarantee is that "a re-add is a new row and a new id" and that an event names one tenure
  for good. The schema already treats writers that bypass the application as in scope: `guard_room_member`
  normalizes or refuses `member_kind` and `root_membership_id`; `guard_notification_event_identity` freezes
  `direct_membership_id`; the room-mention guards refuse forged events and notices. Three gaps remain:
  1. `guard_notification_event_identity` (`:17883-17900`) freezes
     `(…, source_generation, occurred_at, direct_membership_id)`. r4 adds `room_member_id` but does not add it to
     that tuple. An `UPDATE notification_events SET room_member_id = <the re-added row's id>` would rebind an old
     event to the new tenure. The notice guard would then admit reactivation, and the list would show the notice
     again. That is the revival F1 closes.
  2. r4 item 1 gives `room_members.id` a `DEFAULT gen_random_uuid()`. `guard_room_member` (`:16482-16520`) leaves a
     supplied `NEW.id` alone, so a re-insert that supplies the removed row's id passes `UNIQUE (company_id, id)` once
     the old row is gone, and the old tenure is revived.
  3. r4 does not say whether `notification_events.room_member_id` references `room_members`. The design needs no
     foreign key, because a dangling id is how an ended tenure shows, just as `direct_membership_id` has none. A
     habitual `ON DELETE CASCADE` would *delete* events and, through `notifications_event_identity_fk`, their
     notices, instead of withdrawing them. `SET NULL` would violate the new CHECK.
- **Needed in r5 (decision text):**
  - add `room_member_id` to `guard_notification_event_identity`;
  - make the roster tenure id unforgeable, for example `NEW.id := gen_random_uuid()` in `guard_room_member`'s insert
    branch (a BEFORE trigger cannot tell a supplied id from the default, and RETURNING reflects the override);
  - state "no foreign key; a dangling id means the tenure ended".
  - Verification: in the guards test, add three refusals: an event naming another or an ended tenure
    (`room_mention_event_source`); a rewrite of `room_member_id`
    (`workflow_guard:guard_notification_event_identity`); reactivation of a notice whose tenure ended
    (`room_mention_notification_recipient`).
- **Resolution history:** 2026-11-25 open (gate r4 review, `09R-P02-D1-R4-N1`).
  - 2026-11-25 gate r5 (`logs/09R-P02-D1-r5-decision-text.md`, items 6–9) took all three. Recheck
    `09R-P02-B2-R2-N1`: **fixed** in code.
    - `guard_notification_event_identity` includes `room_member_id` (`:17896-17898`).
    - `guard_room_member` sets `NEW.id := gen_random_uuid()` after its UPDATE refusal (`:16519`).
    - The column has no foreign key, and a schema comment says so (`:4230-4234`).
    - The guards test covers each forgery, and each assertion would fail against the R1 schema:
      - a random tenure with the right membership → `room_mention_event_source` (the identity key would have
        answered otherwise);
      - a tenure rewrite → `workflow_guard:guard_notification_event_identity`;
      - a raw re-insert supplying the old id → a different minted id;
      - reactivation after re-add → `room_mention_notification_recipient`.
