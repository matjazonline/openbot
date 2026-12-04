### r5 (2026-11-25) — `09R-P02-D1-F7` incorporated (B: "start the edits with F7's three additions")

6. `guard_notification_event_identity` includes `room_member_id` in the immutable identity tuple.
7. `guard_room_member` mints the tenure id on insert (`NEW.id := gen_random_uuid()`); a supplied id is ignored.
8. `room_member_id` has no foreign key (as `direct_membership_id`): a dangling id is how an ended tenure shows; a
   cascade would delete events/notices instead of withdrawing them, and `SET NULL` would break the CHECK.
9. Tests: an event naming another tenure → `room_mention_event_source`; rewriting `room_member_id` →
   `guard_notification_event_identity`; reactivating a notice whose tenure ended → `room_mention_notification_recipient`;
   a re-inserted roster row gets a fresh id.
