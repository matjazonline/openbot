## Gate 09R-P02-D1 r4 — room-mention notices bound to the roster tenure (amends D1.8 / r2 F3), 2026-11-25

Origin: `09R-P02-B2-R1-F1`. D1.8 bound a notice to the captured *company* membership and relied on the channel-grant
withdrawal for roster removal. That misses (a) owners, who pass `notification_principal_can_view` for every room,
and (b) an event pending across remove → re-add, since the company membership does not change. Invariant I5 and
01B.3 require the notice to end with the roster membership it was addressed under.

Decision (replaces the D1.8 visibility/withdrawal bullets; everything else in D1.8 and r2 F3 stands):

1. **Roster tenure identity.** `room_members` gains `id uuid NOT NULL DEFAULT gen_random_uuid()` with
   `UNIQUE (company_id, id)`. Rows are already insert/delete only (rewrites refused), so a re-add is a new row and a
   new id: the id names one tenure on the roster.
2. **Captured tenure on the event.** `notification_events` gains `room_member_id uuid` with
   `CHECK ((source_kind = 'room_mention') = (room_member_id IS NOT NULL))` (named
   `notification_events_room_member_check`). `notification_from_room_mention` captures the addressee's current
   roster row id (the addressee guard already holds that row `FOR KEY SHARE`); `guard_room_mention_event`
   requires `room_member_id` to be the addressee's current roster row in that room. `direct_membership_id` keeps the
   captured company membership (level and rejoin semantics unchanged).
3. **Visibility.** `room_mention_notification_can_view` additionally requires that roster row to still exist
   (`room_members.id = event.room_member_id` for the same company/room/principal). `notification_principal_can_view`
   stays (grant and verification policy). So an owner removed from the roster, and a member re-added after removal,
   no longer see the old notice; a pending event projects `Withdrawn`.
4. **Withdrawal.** New AFTER DELETE trigger on `room_members` withdraws the removed principal's active
   `room_mention` notices for that room that are no longer viewable (covers owners, direct deletes and the cascade
   from a deleted root membership). The grant-path withdrawal remains as is.
5. **Locks.** Unchanged: roster changes and projection both take `companies FOR NO KEY UPDATE` first (B2-R1-N1
   trace); `room_mention::lock_source_on` additionally takes the captured roster row `FOR KEY SHARE` after the
   addressee/message rows so projection and open see a stable tenure under the race test (`09R-P02-B2-R1-F2`).

Failure modes: a forged event naming another tenure → `room_mention_event_source`; a notice for a deleted tenure →
`room_mention_notification_recipient` on insert/reactivation. No backward compatibility: scratch DBs are recreated.

Verification: `room_notification_roster_…` extended with an owner addressee removed from the roster (withdrawn) and
an event left pending across remove → re-add (projects withdrawn, never active); competing projection/open vs roster
removal in both lock orders (F2); the competing-delivery test forced to overlap at the room gate (F3).

### r5 (2026-11-25) — `09R-P02-D1-F7` incorporated (B: "start the edits with F7's three additions")

6. `guard_notification_event_identity` includes `room_member_id` in the immutable identity tuple.
7. `guard_room_member` mints the tenure id on insert (`NEW.id := gen_random_uuid()`); a supplied id is ignored.
8. `room_member_id` has no foreign key (as `direct_membership_id`): a dangling id is how an ended tenure shows; a
   cascade would delete events/notices instead of withdrawing them, and `SET NULL` would break the CHECK.
9. Tests: an event naming another tenure → `room_mention_event_source`; rewriting `room_member_id` →
   `guard_notification_event_identity`; reactivating a notice whose tenure ended → `room_mention_notification_recipient`;
   a re-inserted roster row gets a fresh id.
