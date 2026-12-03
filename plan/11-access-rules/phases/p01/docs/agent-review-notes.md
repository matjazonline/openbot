# Plan 11 p01 — reviewer notes

## 11A-P01-B1-R1-N1 — Batch 01A–01C (unit head), 2026-12-02

- Digest `2b872d49f963eb15dcebe3d82914ae7c3610b1a0ecff77a24ab7fcc6534b5ca1`, HEAD `a5c98fb3`, six pinned inputs OK.
- Requirements read: `01-unit-head.md` in full; the README rulings diff; TASK Trace, Implementation, mapping and
  Checks as claims.
- Read: the whole code diff; every non-test writer of `department_roles` (`department/roles.rs`,
  `department.rs` placement and member removal, `company/root.rs` by grep, the demotion trigger); both read
  sites in context with `run_scopes`/`add_reports`; both callers of `capture_agent_on`; the desk and competing
  tests; the changed doc passages.
- Ran at load about 6: `unit_head_` 3 passed (`logs/11A-P01-B1-R1-reviewer-focused.txt`);
  `blueprint_apply_timing_` alone, passed with all twelve kinds inside budget
  (`logs/11A-P01-B1-R1-reviewer-hold-timing.txt`); `EXPLAIN` on the author's test database to see whether the
  function inlines (it does not).
- Not covered: the matrix test body; `company/root.rs` writers beyond noting they write owner and admin only;
  the 549-test focused run, fmt and the mutation run (author's logs); `any_unit_management_role` and
  `resource_default_unit` results beyond the diff being a one-for-one substitution.
- Outcome: **changes requested** (one low finding). Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.

## 11A-P01-B1-R2-N1 — Recheck of the corrections (2026-12-02)

- Digest `0edf5d38930f37beac3fa0371a6a50b55ca1b8733db46f1899dd3a435e6bb31c`, HEAD `a5c98fb3`, six pinned inputs OK.
- Read: the two changed queries, the new test, the mutation log's result lines, the changed doc paragraph.
- Ran: `knowledge_scope_ run_scopes_ unit_head_`, 34 passed, including the new test
  (`logs/11A-P01-B1-R2-reviewer-focused.txt`).
- Not covered: the 256-test run and fmt (author's logs); the mutation was not repeated by me.
- Outcome: **PASS**. No new findings. Model as run: Fable 5.2 (`claude-fable-5-2`), low effort.
