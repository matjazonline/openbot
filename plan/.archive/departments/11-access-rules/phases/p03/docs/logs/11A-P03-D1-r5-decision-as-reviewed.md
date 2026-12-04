## Gate 11A-P03-D1 revision 5 (delta on revision 4)

r5 (2026-12-03) records a user decision taken during batch review `11A-P03-B1-R1`; revisions 4, 3 and 2 stand except
where this section replaces them.

- **User decision (2026-12-03).** A **public** desk is callable by `channel.call` without a request rule, at level 0.
  A rule raises the level, and still opens members-only desks. Asked why a call needs a rule on a public desk, the
  user chose this over the confirmed proposal 1's "the request rule is the only way in": at level 0 a public desk
  answers anyone who mails it, so the rule protects no content there; `message.send` already works this way.
- **D1.5 call (replaces "call writable = allowance not NULL").** The call allowance is
  `COALESCE(request_allowance(company, agent principal, run_asking_unit(company, run, agent), desk unit),
  CASE WHEN desk public AND NOT department_is_archived(company, desk unit) THEN 0 END)`, one SQL fragment shared by
  `call_allowance_on` (launch, consume recheck, sample capture) and the listing. A `participate` grant still admits
  no call, and the owner's run has no exemption on a members-only desk (unchanged from r2). A room is never public
  (`channels_room_access`), so the public arm never reaches a room.
- **D1.7 levels.** Unchanged formula; without a rule a public desk's child reads at most level 0.
- **Consume.** Unchanged form: allowance NULL or below the frozen child ceiling → `channel_call.revoked`. A desk
  switched from public to members-only, with no rule, revokes a waiting call; a public desk's rule removed while its
  child reads at 0 does not.
- **Listing (replaces F6's candidates).** Public desks of non-archived units (U8 stands); askable = the same fragment.
- **Consequences (replaces "U2 ends twice").** U2 ends once: an explicit `participate` grant no longer admits a
  call. A public desk of an unrelated unit stays callable, at level 0.
- **Tests.** `channel_call_authority_` gains: public desk with no rule starts at ceiling 0; members-only desk with a
  grant and no rule, and the owner's run there, refused; public→members switch revokes; rule removal on a public desk
  at 0 does not. Mutations re-run: the call-allowance mutation now drops the request-rule arm for members-only desks.

