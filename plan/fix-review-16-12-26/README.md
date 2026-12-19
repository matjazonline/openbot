# Fix review 2026-12-16 — commits of 14–16 December

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Resume here · 17 December 2026

Read the [handoff](phases/p02/docs/HANDOFF.md) before opening a fresh checkout. The fixes
for 01 and the first batch of 02 are in the uncommitted `review-code` tree. Continue in
order. Use the existing decisions and repository instructions directly. The old review
records document earlier work and require no additional review workflow to resume.

| Next work | Start with | Completion evidence |
| --- | --- | --- |
| [02, batch 2](fix-02-levels-folds-and-skills.md#implementation-notes-for-the-remaining-batch) | Recover the two unfinished baseline runs, then work through the five implementation sections. | Quiet passes avoid the model, declined subsets stay suppressed, reviewer statistics respect access, provenance survives retirement and large passes fit. Record lock measurements. |
| [03](fix-03-learning-ui-and-copy.md#implementation-notes) | Exercise the real department page before editing its controller. | Browser submits the intended revision, concurrent retries create one learning, invalid writes leave no partial changes and masked warnings omit identifiers. |
| [04](fix-04-blueprint-and-retention-seams.md#implementation-notes) | Compare exported and hand-authored documents, then measure the post-02 schema. | Preview and apply agree, gauges reflect eligible trees, measured FK lookups justify index choices and only root managers control the shared analyst. |
| [05](fix-05-mcp-idempotency-key.md#implementation-notes) | Reproduce collisions with an honoring MCP server before changing key derivation. | Child positions survive reruns, workers respect fences and the action detail shows the actual wire key during reconciliation. |

The original findings retain their historical line numbers. Look up symbols in the current
tree with Trail and check their callers before editing. Each phase's implementation notes
give the order of work and the cases that distinguish success from the old behavior.
Record any changed assumption, its evidence and the resulting decision in **Results**.
After the last phase, run the [combined checks](#verification).

## Why

This plan comes from a static review, on 2026-12-16, of the commits on main after `e0aa730b`
(the last commit the previous review covered). Nothing was built or run. Seven reviewers read one
area each; the plan author re-read the code behind every finding marked CONFIRMED (re-read).

The feedback-learning feature works as designed on its main paths: replay, one pass per
department, caps, frozen practices and capture all hold, with competing-claimant tests. The
defects that got through share four shapes:

- **The model decides what skips review.** Auto mode applies a change when the sources the model
  *cites* are internal, not when everything it *read* was. Outsider text in the same pass, or a
  retire that cites nothing, applies with no human.
- **A level is lost when text moves.** Folding learnings into a skill drops their access level;
  signals from inexact runs take a level lower than their content. Restricted text reaches
  public desks.
- **A test passes on a fixture the product never uses.** The department Learning tab is tested in
  a bare `<main>`; on the real page `workspace.js` swallows every request, so no write ever
  shows its result.
- **An identity is narrower than the thing it names.** The MCP key names "this step in this
  lineage", so every round of a repeat sends the same key and an honouring server performs only
  the first.

The new shapes are now rules in the `AGENTS.md` files. See "Rules added" below.

## Commits reviewed

| Commit | Subject | Phase here |
| --- | --- | --- |
| `8dfd11f2` | Implement plan/feedback-learning (p01–p06): records, capture, passes, layer skills, folds | [01](fix-01-learning-trust-boundary.md), [02](fix-02-levels-folds-and-skills.md), [03](fix-03-learning-ui-and-copy.md) |
| `a782f1dc` | Merge origin/main `28f86caa` into feedback-learning | [04](fix-04-blueprint-and-retention-seams.md); the merge itself is clean |
| `71297006`, `e025cf0a` | Stable idempotency key on every MCP write; its plan and docs | [05](fix-05-mcp-idempotency-key.md) |
| `cb3019de` | Compile the shipped template catalogue once per process | no findings |
| `cf34f69f`, `9e03e67a`, `28f86caa`, `ce1ed0aa` | The previous review's plan, fixes and renames | not reviewed again |

Each finding has a verification status:

- **CONFIRMED (re-read):** the plan author re-read the code path.
- **CONFIRMED (traced):** a reviewer traced it end to end; the plan author did not re-read every
  link.
- **PLAUSIBLE:** read but not followed end to end, or the failure mode is inferred. The phase's
  first step proves the finding or drops it, and records which.

Findings reported independently by several reviewers are merged and say so.

## Phases

| # | File | Outcome | Severity |
| --- | --- | --- | --- |
| 01 | [fix-01-learning-trust-boundary.md](fix-01-learning-trust-boundary.md) | Code, not the model, decides what skips review. Only the department's managed pass can apply learnings. Learning text renders as data, at a level that covers its content. Reviewers who are offered a review can apply it. | high |
| 02 | [fix-02-levels-folds-and-skills.md](fix-02-levels-folds-and-skills.md) | A fold keeps its level and changes only its scope. An agent's pinned skill revision holds. Fold-due clears. Provenance survives retention. Revision history is bounded and diffs every field. | high |
| 03 | [fix-03-learning-ui-and-copy.md](fix-03-learning-ui-and-copy.md) | The department Learning tab works on the real page, polls do not revert edits, writes are idempotent and validated, and the docs say what is enforced. | high |
| 04 | [fix-04-blueprint-and-retention-seams.md](fix-04-blueprint-and-retention-seams.md) | Blueprint preview refuses what apply refuses for learning-owned rows. Retention metrics and delete paths account for pinned pass runs. | medium |
| 05 | [fix-05-mcp-idempotency-key.md](fix-05-mcp-idempotency-key.md) | Each round and child call gets its own key; reruns and competing claimants are tested; the key is stored and shown; docs say what agent writes get. | medium-high |

Work sequentially in this tree, 01 → 02 → 03 → 04 → 05. Phase 03 consumes 02's source
and fold projections. Phase 04 measures retention after 02 removes historical pass pins.
Phase 05 shares the init migration and the final verification run.

## Decision defaults

Follow the recorded 01 and 02 decisions. For outstanding work use the recommended defaults
unless the user overrides them, and record the choice in the phase file's results.

| Id | Decision | Recommended default |
| --- | --- | --- |
| D1.1 | What makes an auto pass's output need review | Every claimed signal, not the cited ones: if any signal the pass claimed is outsider-influenced, every item goes to review. |
| D1.2 | Automatic retire | Never automatic. A retire, with or without sources, always goes to review. |
| D1.3 | Who is offered a pass review | Only people who can apply it (the department's managers). The template drops `reviewer`; refused items leave their signals pending. |
| D1.4 | Where `learning.gather` / `learning.apply` may run | Only in a run of the department's registered pass binding. `learning-review` leaves the copy library. |
| D1.5 | Level of a signal from an inexact run | The run's read ceiling, as the memory service labels unknown consumption. |
| D2.1 | Folding leveled learnings into a skill | Skill revisions carry an access level (the highest absorbed). Layer skills are filtered by the step's read ceiling and raise the run's content level, as practices do. |
| D2.2 | Agent's pinned skill revision vs. the same skill on a layer | The agent's pinned revision wins; the layer copy is skipped and "Where used" says so. |
| D2.3 | Which attachments a fold may change | Only a skill attached solely to the fold's scope; otherwise the fold creates a new skill. |
| D5.1 | MCP key for children and repeat rounds | Add the parent step id and the round or child ordinal, chained to the lineage root. |
| D5.2 | Agent MCP writes and the key | Keep the derived key and say in the docs that a rerun deduplicates only identical arguments. No key template in this plan. |

## Out of scope

- **A per-department analyst copy** (finding 4.4) beyond homing the shared copy at the root.
- **A key template for agent MCP writes** (D5.2). If wanted, it gets its own plan.
- **Raising any learning limit** (caps, 512-byte text, 16 KiB skill) without saying what then
  fails early. See "A raised limit must leave something that fails" in `AGENTS.md`.

## Coordination

- **Phase databases.** Each phase uses its own test databases on the local server:
  `openbot_fr16_<phase>_author` (for example `openbot_fr16_p03_author`). Set
  `TEST_DATABASE_URL` explicitly. Reserve existing review databases for their owners. Never run
  tests against the shared `DATABASE_URL` database or another phase's database. Test support truncates
  tables. The machine is shared: run the full suite only when no other suite is running, and
  record the load if timing tests fail.
- **Commits.** Commit only after the user confirms, with one commit per accepted phase or for the
  whole plan, as the user chooses.
- **Reset notice.** Every `.md` here carries the reset notice and is listed in
  `NO_BACKWARD_COMPATIBILITY_NOTES` (`src/main.rs`).

## Verification

Each phase lists its focused checks. For a schema change edit the single init migration
and apply it on a fresh owned database. Confirm filtered test names and counts, since a
zero-match invocation can pass. Run `scripts/transport-boundary-check.sh` for transport
edits, `python3 scripts/integration-boundary.py` and `python3 scripts/check-integration-docs.py`
for integration changes, `python3 scripts/workflow-sample-boundary.py` for workflow samples
and `cargo test --locked --offline --test source_modules` when adding or moving Rust files.
For each check, record:

- the command and its result in the phase file's "Results" section;
- any check that could not run, by name.

A defect fix is proven by replaying the reported scenario through the production entry point
(the real pass workflow with a scripted analyst, the real department page in a browser, the real
child or repeat path), not by a narrower case.

After the last code phase, run the full gate once:

```sh
cargo fmt --check
./scripts/check.sh
```

`check.sh` runs the stack budget, the browser protocols and the integration-docs check itself.

## Rules added

- `src/application/AGENTS.md`, "Treat prompt input as untrusted data": whether model output skips
  review is decided from everything the model was shown, never from what it cites; text that
  becomes a trusted instruction renders as delimited data.
- `src/AGENTS.md`, "Claims need proof; labels need enforcement": a container that absorbs leveled
  text carries the highest level it absorbed and is filtered by the reader's ceiling; an inexact
  run's content is labelled at its ceiling.
- `src/adapters/http/pages/AGENTS.md`: a fragment that lives inside a page-level controller is
  tested on the real page, not in a bare fixture.
