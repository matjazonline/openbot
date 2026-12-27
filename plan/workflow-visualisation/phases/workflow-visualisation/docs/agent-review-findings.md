# Workflow visualisation review findings

The following three findings share this review identity. On 2026-12-26 reviewer B (gpt-6.3-astra high, confirmed in turn metadata) reviewed workflow-visualisation B1 in implement-astra-reviewed-2-3, [WV-B1-R1](agent-review-notes.md#wv-b1-r1) at [TASK](TASK.md) and [REVIEW](REVIEW.md). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact 01199cf1e0307e9d075c15ecff383e5e4037eb0d1ebd8512a8a4635480f24c0c. No gated decisions.

## WV-B1-F1

Actionable, medium, verification. Open on 2026-12-26, WV-B1-R1.

`src/adapters/http/routes/workflows/ui/runs/map_tests.rs:119–128` adds two SQL statements. `src/AGENTS.md:205–218` requires `cargo sqlx prepare -- --all-targets` for added SQL. `src/adapters/persistence/AGENTS.md:282–301` explicitly calls for the command even when runtime queries yield an empty cache diff. [TASK line 50](TASK.md) notes the lack of checked metadata and the [manifest](logs/WV-B1-R1.evidence.json) contains a migration check only for SQLx. There is no preparation evidence. Run preparation against the owned migrated DB, inspect the cache diff and record the result. The DB tests remain necessary to exercise the runtime statements. Existing instructions cover this case.

## WV-B1-F2

Actionable, medium, regression coverage. Open on 2026-12-26, WV-B1-R1.

`src/application/workflow/sample/jev_tests.rs:96–117` replaces the base assertion at lines 39–45 that the sample report contains a `decision.human` step exactly for the human route. The ordered step IDs now enforce the old count and the outputs distinguish choices. Neither checks the report's step kinds. A report that labels the `review` step incorrectly would pass the [current test](logs/WV-B1-R1-jev.txt). Restore the explicit report kind assertion for all three cases alongside the ID and output checks and rerun the named test. The skill already specifies preserving assertions.

## WV-B1-F3

Actionable, low, source conventions. Open on 2026-12-26, WV-B1-R1.

`src/adapters/http/routes/workflows/ui/runs/map_tests.rs:6–101` introduces a 96-line test spanning admission, editing, publication and visibility assertions. `src/AGENTS.md:39–52,70–93` directs splitting functions beyond about 80 lines and avoiding unnecessary async forwarding. Separate a coherent part of this test while preserving the original assertions and re-exercise the pinned map test. The existing instruction suffices.

## WV-B1-R2 resolutions

2026-12-26 · [Recheck WV-B1-R2](agent-review-notes.md#wv-b1-r2) · gpt-6.3-astra high · same worktree and base as R1 · artifact b74aec0da4846eef8fd98357ff3f98202a0acd5c26d8f6b81eb1fa54d003baf5.

- WV-B1-F1 **fixed**. [Preparation log](logs/WV-B1-R2-sqlx-prepare.txt) shows all-target SQLx preparation completed. The [reviewer checks](logs/WV-B1-R2-reviewer.txt) confirmed no .sqlx delta. The missing-row DB regression ran again in [map tests](logs/WV-B1-R2-map-tests.txt).
- WV-B1-F2 **fixed**. jev_tests.rs lines 86–125 restore the exact human-kind check inside the three-case loop and keep ordered IDs and outcomes. The [author](logs/WV-B1-R2-jev.txt) and [reviewer](logs/WV-B1-R2-reviewer.txt) reruns passed.
- WV-B1-F3 **fixed**. map_tests.rs lines 6–84 call the assertion helper at lines 86–105, retaining the two denied readers, both pane forms and the original-version checks. [Both map tests passed](logs/WV-B1-R2-map-tests.txt).

## WV-B2-R1 review identity

The following three findings share this identity. 2026-12-26 · implement-astra-reviewed-2-3 · workflow-visualisation batch 2 review · B gpt-6.3-astra high · [TASK](TASK.md#b2-readable-steps-and-decisions) · [REVIEW](REVIEW.md#wv-b2-r1) · [WV-B2-R1](agent-review-notes.md#wv-b2-r1). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact d06974acc2b0b252bedd2e312f87ed135a29101f99df4d16dfc426e7b3651f96. No gated decisions.

## WV-B2-F1

Actionable, medium, correctness and UI copy. Open 2026-12-26, WV-B2-R1.

`src/adapters/http/pages/workflow_authoring/graph.rs:334` shows “Reply with Gmail” and “Integration”. Yet `src/application/workflow/batch.rs:72–83,111–114` executes this as a pure step, `src/application/workflow/gmail.rs:309–314` returns the projected arguments, and lines 412–432 put the actual draft write in a separate step. The map claims an external reply for work that only prepares the reply. Accurately label the preparation and responsible system, and test the rendered Gmail step independently of the write. Root AGENTS already requires UI copy to match execution.

## WV-B2-F2

Actionable, medium, branch readability. Open 2026-12-26, WV-B2-R1.

`src/adapters/http/pages/workflow_authoring/graph.rs:118–145,169–198` emits labels before nodes, centers them between endpoints and compresses all repeated labels within a fixed gap. In the B1 join from `src/application/workflow/authoring/tests.rs:76–101`, start → join “Final error” is at (104,149), exactly under the subsequently painted work rectangle (x 16–192, y 126–172). A choice skipping one layer has the same failure. Even between adjacent layers 12 choices to the same target produce 5px spacing for 11px text. The long pair in the new test at lines 660–682 both appear as “review_review_review_…” in the drawing. Only the expanded list distinguishes those labels. See [geometry calculations and renderer test results](logs/WV-B2-R1-reviewer.txt). Validity bounds allow such routes (domain/workflow/graph.rs:8,86–106 and rule.rs:30–45).

Make branches identifiable at the decision even when a route skips a layer, labels share a prefix or the fan-out cannot fit. Retain all exact labels and targets and the existing node budget. Test the B1 join and crowded choices through the renderer, checking visible placement or readable equivalent branch presentation. The present tests check distinct text tags on a simple graph and exact names in the list, which cannot detect hidden or overlapping labels. Candidate for future renderer checks is to include a spanning edge with an intervening node and assert visibility independently from text presence.

## WV-B2-F3

Actionable, medium, rule fidelity. Open 2026-12-26, WV-B2-R1.

`src/adapters/http/pages/workflow_authoring/graph.rs:366–376,415–427,466–512` normalizes distinct identifiers into identical operand names. For a required pair of numeric input properties `duration-ms` and `duration_ms`, comparing the first with the second produces “Input · Duration ms is less than Input · Duration ms”. This looks impossible even when the first is 1 and the second 2. `src/domain/workflow/context/mod.rs:110–130,213–242` keeps those exact segments distinct. The same issue can affect references to separate step outputs. Preserve distinguishable operand identities or use the plan's safe choice-name fallback in ambiguous cases. Add a compiled comparison covering both spellings while retaining the redaction assertions. README §2 already requires faithful comparisons and provides the fallback.

## WV-B2-R2 resolutions

2026-12-26 · [Recheck WV-B2-R2](agent-review-notes.md#wv-b2-r2) · gpt-6.3-astra high · same worktree and base as WV-B2-R1 · artifact 4217d2147d638fc459b3ecd0c0626cee3f2de1f9f9a84f12580ea075440fadd7.

- WV-B2-F1 **fixed**. graph.rs line 298 now identifies Gmail preparation as System work. Lines 543–551 render the compiled step and assert its action, actor and exact type. [Reviewer rerun](logs/WV-B2-R2-reviewer.txt) passed.
- WV-B2-F2 **fixed for B2**. graph.rs lines 145–164 and 189–254 move label presentation into the default-open decision outline, where each choice and error appears under the source alongside its exact destination. Lines 595–637 verify the compiled 12-choice join, long prefixes, spanning bypass and final error. [Authorization responses](logs/WV-B2-R2-authorization.txt) cover this outline in both visibility states. The connectors alone have no text. B4 still owns the wide-screen labelled overview, responsive layout and browser verification.
- WV-B2-F3 **fixed**. graph.rs lines 430–477 preserve exact field, step and question IDs, with existing scope, units, bounds and escaping. Lines 640–675 exercise both pairs of formerly colliding identifiers in a compiled decision. The [six renderer tests](logs/WV-B2-R2-reviewer.txt) cover these corrections and prior redaction and ordering.

## WV-B4-R1 review identity

The following findings share this identity. 2026-12-26 · implement-astra-reviewed-2-3 · workflow-visualisation batch 4 review · B gpt-6.3-astra high · [TASK](TASK.md) · [REVIEW](REVIEW.md#wv-b4-r1) · [WV-B4-R1](agent-review-notes.md#wv-b4-r1). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact 40252c494006e6d6ddcda8185741a13a2de04832f163110661f2fd713ba5cd16. No gated decisions.

## WV-B4-F1

Actionable, medium, readability and verification. Open 2026-12-26, WV-B4-R1.

`src/adapters/http/pages/workflow_authoring/graph/mod.rs:315–350` limits action labels to 26 characters, then adds the entry glyph. Proportional text can exceed the 216px rectangle or be clipped by the SVG. With the shipped CSS in Chrome, a data.map entry named `ZUSAMMENFASSUNG_ERSTELLEN` measured 231px, and 26 uppercase W characters exceeded the left SVG edge by 50px. Both IDs are legal in `src/domain/workflow/ids.rs:15–24,39–51`. See [isolated renderer probe](logs/WV-B4-R1-reviewer-probe.txt) and [output](logs/WV-B4-R1-reviewer-probe-output.txt). The probe uses production drawing and layout code and synthetic safe graph data, with inert escaping and no rule data. `scripts/tests/workflow-authoring-browser.cjs:117–158` measures branch captions and a long outline choice, leaving card text unchecked. Keep action text inside its card with the entry cue and readable identity. Replay a wide valid step name on the actual editor and test card text bounds, preserving the accessible full identity and both layouts. Candidate guidance for SVG text checks is to include card glyphs and wide user-supplied names alongside branch labels.

## WV-B4-F2

Actionable, medium, route fidelity. Open 2026-12-26, WV-B4-R1.

`src/application/workflow/compiler/wire.rs:75–83` distinguishes a step named `end` from terminal `$end`. The new captions and existing outline use `src/adapters/http/pages/workflow_authoring/graph/mod.rs:192–211,465–471`, which prints both as “end”. For a rule with manual → a human step named end, auto → $end, [the renderer probe](logs/WV-B4-R1-reviewer-probe-output.txt) shows both destinations as “end” on the drawing and outline. The mobile reader cannot determine which choice needs a human. The duplicate technical table at `preview.rs:26–39,291–306` also conflates them. Further, applying replace("success", "error") to the entire formatted error route alters valid destination IDs such as `success_recovery`. These pre-existing presentation issues now affect the labelled overview and its technical fallback. Preserve the distinction between true terminal and step targets and preserve the identifier when labelling errors. Verify a compiled case with both destinations and an error target containing “success”, including the table. The prior [B3 review](agent-review-notes.md#wv-b3-r1) compared against expected strings that applied the same conversion. Candidate guidance is to test a real identifier equal to a friendly system label.

## WV-B4-R2 resolutions

2026-12-26 · [Recheck WV-B4-R2](agent-review-notes.md#wv-b4-r2) · gpt-6.3-astra high · same worktree and base as WV-B4-R1 · artifact 723a8f96fd56ceca01df9131268a95ad44a3ebbbb640a730f510e2bd8bf5c52a.

- WV-B4-F1 **fixed**. The [R1 editor replay](logs/WV-B4-R2-R1-editor-replay.txt) reproduces the overflow. graph/mod.rs lines 317–367 and app.css.in give the escaped action an inset two-line wrapping region. The [actual editor](logs/WV-B4-R2-browser-result.json) and [independent measurement check](logs/WV-B4-R2-reviewer.txt) show both reported actions on two lines with 5 px clearance in both themes. Full IDs remain in the outline.
- WV-B4-F2 **fixed**. graph/mod.rs now preserves edge.to including $end, and preview.rs uses typed targets and a separate error label. The [R1 editor replay](logs/WV-B4-R2-R1-editor-replay.txt) shows both prior failures. The [corrected browser journey](logs/WV-B4-R2-browser.txt) asserts the distinct terminal and human step, success_recovery error destination and exact technical cells. [Mobile routes](logs/WV-B4-R2-map-routes-320-light.png) and [desktop captions](logs/WV-B4-R2-map-1400-light.png) match the guide.

## WV-B56-R1 review identity

The three findings below share this identity. 2026-12-26 · implement-astra-reviewed-2-3 · workflow-visualisation combined batches 5 and 6 review · B gpt-6.3-astra high · [TASK](TASK.md) · [REVIEW](REVIEW.md#wv-b56-r1) · [WV-B56-R1](agent-review-notes.md#wv-b56-r1). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact ab55273edf23b0b42ccfbca9ab02d2480c154fc4dce7bb58937009fa33e9ed17. No gated decisions. All address README §6.1–2. Probes use real Chrome, shipped JS, HTMX and SSE with isolated responses based on the focused Node harness. Replay the linked shell scripts from the worktree root.

## WV-B56-F1

Actionable, high, refresh race. Open 2026-12-26, WV-B56-R1.

In assets/workflow-runs-exploration.js lines 39–67, 88–109 and 119–151, an open worker attempt and its focused summary are captured from current markup. During a lazy reread those IDs are only in the pending loader entry. A second same-run swap captures the placeholder, aborts the first read and drops its pending restoration state. [Burst probe](logs/WV-B56-R1-reviewer-burst.sh) opens and focuses Worker attempts, holds the first fresh step response, refreshes the same run again and delivers new and stale responses. [Chrome result](logs/WV-B56-R1-reviewer-burst.txt) shows fresh data but a closed attempt and focus on BODY. The existing reconnect test waits for the step before the next refresh. Carry still-applicable exploration across successive swaps without retaining old content or overriding user changes. Verify this ordering, fresh authority, navigation and new user focus at the production entry point. Candidate guidance for nested live reads is to interrupt restoration itself as well as the initial load.

## WV-B56-F2

Actionable, medium, disclosure persistence. Open 2026-12-26, WV-B56-R1.

The selector in assets/workflow-runs-exploration.js lines 3 and 12–16 excludes existing disclosures in src/adapters/http/pages/workflow_runs/step.rs lines 423–469 (tool arguments and results), history.rs lines 198–263 (agent history and inspected payloads) and provenance.rs line 58 (agent revisions and workflow versions). The step handler appends history at routes/workflows/ui/runs/mod.rs lines 1048–1055. Removing preservation of the finished execution in detail.rs lines 617–632 now closes its open tool details on every refresh. [Nested probe](logs/WV-B56-R1-reviewer-nested.sh) and [output](logs/WV-B56-R1-reviewer-nested.txt) show all three nested summaries closing in one same-run refresh. [Pane probe](logs/WV-B56-R1-reviewer-focus.sh) and [output](logs/WV-B56-R1-reviewer-focus.txt) show the dependency panel closing too. Restore equivalent authorised disclosures using stable scoped identities, including the correct call when several exist. Recheck a real completed tool step, revoked access, missing entries, lazy history and dependencies. Candidate guidance for replacing preserved fragments is to inventory their existing nested disclosures with producers before testing the replacement.

## WV-B56-F3

Actionable, medium, keyboard focus. Open 2026-12-26, WV-B56-R1.

The focus capture in assets/workflow-runs-exploration.js lines 18–37 cannot identify the existing run action buttons rendered by src/adapters/http/pages/workflow_runs/detail.rs lines 373–379. They have no name or ID. [Pane probe](logs/WV-B56-R1-reviewer-focus.sh) and [Chrome result](logs/WV-B56-R1-reviewer-focus.txt) show focus leaving Cancel run for BODY after a same-run refresh with the same button available. The live browser journey only verifies unrelated focus on the explicitly keyed input disclosure. Restore focus when the equivalent permitted action remains available, without triggering it, moving focus to another action, or taking it from the user. Recheck a real control with a same-run resync and its removal after cancellation. Candidate guidance for focus tests is to include one existing unrelated action alongside the new disclosure controls.

## WV-B56-R2 dispositions and review identity

The dispositions and new findings below share this identity. 2026-12-26 · implement-astra-reviewed-2-3 · workflow-visualisation combined batches 5 and 6 correction recheck · B gpt-6.3-astra high · [TASK](TASK.md#wv-b56-r2-correction-mapping) · [REVIEW](REVIEW.md#wv-b56-r2) · [WV-B56-R2](agent-review-notes.md#wv-b56-r2). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact 1f151d0b4dd647ec17fbafa2f86e1bb68ebbffbee1053a06ba9fa5c95b3c21f5. No gated decisions.

- WV-B56-F1 **fixed**. The scoped pending read and focus generation checks at assets/workflow-runs-exploration.js lines 49–87 and 137–174 retained the worker attempt and focus during the original two-refresh interruption. Subsequent focus changes and a closed execution remained respected in the [reviewer replay](logs/WV-B56-R2-reviewer-node.txt).
- WV-B56-F2 **original disclosure loss corrected, real completed-tool evidence pending**. Stable scoped tool turn and ordinal, history exchange, and dependency IDs now support fresh authorised reads. The [reviewer replay](logs/WV-B56-R2-reviewer-node.txt) verified missing results, open attempts, two history rereads and a revoked exchange on synthetic endpoints. The production [dependency resync](logs/WV-B56-R2-browser.txt) passed. Keep the real tool/agent probe outstanding for final verification. New exchange races below are specific to R2 restoration.
- WV-B56-F3 **fixed**. The new data-run-control action identity in detail.rs and focusKey matches the equivalent permitted action. [Real browser](logs/WV-B56-R2-browser.txt) and [reviewer replay](logs/WV-B56-R2-reviewer-node.txt) retained Cancel focus without a POST and cleared focus on removal after cancellation.

## WV-B56-F4

Actionable, high, stale history response. Open 2026-12-26, WV-B56-R2. README §6.1–2 and the R2 claim that a newer choice supersedes pending automatic inspection.

At assets/workflow-runs-exploration.js lines 176–186 and 207–210 the automatic GET uses the history section as its source and inherits the step loader's this:drop. Inspect buttons at src/adapters/http/pages/workflow_runs/history.rs lines 61–69 use the separate history-region replace group. Deleting the pending history record on a button request does not stop the automatic swap. The [isolated Chrome probe](logs/WV-B56-R2-reviewer-order.sh) reuses the shipped scripts and Node fixture. While exchange 1 automatically reloads, click Inspect exchange 2, then release 1 before 2. [Event trace](logs/WV-B56-R2-reviewer-order.txt) shows the obsolete article replacing the shared target. Exchange 2 succeeds with HTTP 200 but the target is detached, so the existing mod.rs lines 267–273 guard discards it. Exchange 1 remains. The test at scripts/tests/workflow-runs.mjs lines 817–826 only returns 2 first. Ensure superseded reads cannot swap after the newer selection. Preserve the detached guard and test both completion orders against the production history path. Candidate guidance for replaceable targets is to verify both arrival orders, including older-first after newer intent.

## WV-B56-F5

Actionable, medium, lost pending selection. Open 2026-12-26, WV-B56-R2. README §6.1–2 and the R2 user selection claim.

At assets/workflow-runs-exploration.js lines 49–61, 207–210 and 228–234 captureStep takes the exchange from the last rendered article. It does not record a pending user choice. Inspect exchange 1, start Inspect exchange 2 and hold the answer, then refresh the body before releasing it. [Isolated Chrome probe](logs/WV-B56-R2-reviewer-intent.sh) and [result](logs/WV-B56-R2-reviewer-intent.txt) show that the automatic fresh request queries exchange 1 and the final article is 1. This occurs even without any automatic read in flight at click time. Preserve the latest selected exchange identity across same-run rereads subject to the existing current authority and revocation checks. Verify replacement, denial, navigation and close while an explicit inspection is pending. Candidate guidance for lazy fragments is to interrupt user-initiated replacement with a full body refresh as well as interrupting automatic restoration.

## WV-B56-R3 dispositions and review identity

The dispositions and new findings below share this identity. 2026-12-26 · implement-astra-reviewed-2-3 · workflow-visualisation combined batches 5 and 6 correction recheck · B gpt-6.3-astra high · [TASK](TASK.md#wv-b56-r3-correction-mapping) · [REVIEW](REVIEW.md#wv-b56-r3) · [WV-B56-R3](agent-review-notes.md#wv-b56-r3). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact 16a7debe9e457bdb36927251efdb2b00a4cea637704eae0c9a7e4585d785d516. No gated decisions.

- WV-B56-F4 **fixed**. The scoped GET abort and superseded response guard in assets/workflow-runs-exploration.js lines 210–216 and 248–279 prevented the older article from replacing the target. [Reviewer order replay](logs/WV-B56-R3-reviewer-order.txt) shows sendAbort and exchange 2 arriving successfully. Both orders passed in the [focused suite](logs/WV-B56-R3-focused-history.txt).
- WV-B56-F5 **fixed**. captureStep now carries an explicit pending selection through refresh. [Reviewer intent replay](logs/WV-B56-R3-reviewer-intent.txt) requested and displayed exchange 2. Two successive refreshes, focus, cancellation by the user, 403/404 and navigation are tested. Two further issues below arise from R3 close and successful response handling.

## WV-B56-F6

Actionable, medium, unavailable history after closing. Open 2026-12-26, WV-B56-R3. README §6.1 and R3 close handling.

The close handlers at assets/workflow-runs-exploration.js lines 218–222 and 238–253 abort the first history list GET as well as a pending inspection. The loader in src/adapters/http/pages/workflow_runs/history.rs lines 259–267 uses revealed once, so it cannot make a second request on reopen. [Isolated Chrome probe](logs/WV-B56-R3-reviewer-disclosure.sh) and [result](logs/WV-B56-R3-reviewer-disclosure.txt) show zero retries and Loading agent history after closing and reopening before the first list answer. A completed run can stay this way until a manual reload. The R3 close test starts with a fully loaded list, then replaces the whole body. Keep history usable when either the history or its containing activation closes and reopens during the first list request. Preserve cancellation of obsolete selections and navigation protection. Candidate guidance for one-shot lazy loaders is to re-open after interrupted initial load without an intervening pane replacement.

## WV-B56-F7

Actionable, medium, revoked selection retained. Open 2026-12-26, WV-B56-R3. README §6.1 requires clearing revoked selections. docs/workflow-operations.md promises clearing an inspected exchange after access loss.

The production agent history endpoint can return HTTP 200 with a restricted article. src/adapters/persistence/workflow/agent_history_views/projection.rs lines 9–45 and 104–116 clear the exchange identity and payload on level restriction. routes/workflows/ui/runs/history.rs lines 55–66 returns that projected detail, and pages/workflow_runs/history.rs lines 152–162 renders data-run-history-exchange with an empty value. See also agent_history_views_authority_tests.rs lines 246–285 for a demotion during a read. At assets/workflow-runs-exploration.js lines 62–67, 181–205 and 224–230 a successful request retains the old explicit identity even when the new article omits it. The [Chrome probe](logs/WV-B56-R3-reviewer-disclosure.sh) with unchanged pane visibility and the restricted article [requests that same exchange again](logs/WV-B56-R3-reviewer-disclosure.txt) on both the next restricted refresh and after restored clearance. Server redaction held. The stale selection persists and can reopen automatically. Clear the selection when a fresh article withdraws its identity. Exercise both explicit and restored inspection with the real restricted-200 shape alongside 403/404, checking that a later refresh does not request the withdrawn exchange. Candidate guidance is to derive denial fixtures from actual HTTP status and rendered projection.

## WV-B56-R4 dispositions

2026-12-26 · implement-astra-reviewed-2-3 · workflow-visualisation combined batches 5 and 6 correction recheck · B gpt-6.3-astra high · [TASK](TASK.md#wv-b56-r4-correction-mapping) · [REVIEW](REVIEW.md#wv-b56-r4) · [WV-B56-R4](agent-review-notes.md#wv-b56-r4). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact 8345cc99555a8ad8e1a06537902df4893aca4b0b41d7c0534e7348ce76e4fdef. No gated decisions.

- WV-B56-F6 **fixed**. The first list GET can finish after closing either disclosure. A failed initial read can be retried on reopening, and pending exchange GETs are still cancelled. See assets/workflow-runs-exploration.js lines 244–271 and 279–310. The [R3 reproduction on R4](logs/WV-B56-R4-reviewer-disclosure.txt) shows the loaded list on reopen. Its response destroyed flag is sampled after ending the response. The [focused reviewer rerun](logs/WV-B56-R4-reviewer-node.txt) checks the request before completion, verifies reopening at both levels, successful inspection, and retry after failure.
- WV-B56-F7 **fixed**. The fresh article with an empty identity now clears selection, including after direct clicks, at assets/workflow-runs-exploration.js lines 201–233. Both empty page variants clear the pending identity. [R3 reproduction on R4](logs/WV-B56-R4-reviewer-disclosure.txt) shows no further inspection after restriction or regained clearance. The [focused reviewer rerun](logs/WV-B56-R4-reviewer-node.txt) covers both explicit and restored selections, a subsequent deliberate inspection and the two earlier refresh races. The real server and final production browser replays remain separate verification obligations.

## WV-B56-R5 dispositions

2026-12-27 · implement-astra-reviewed-2-3 · workflow-visualisation combined batches 5 and 6 targeted recheck · B gpt-6.3-astra high · [TASK](TASK.md#wv-b56-r5-final-verification-correction-mapping) · [REVIEW](REVIEW.md#wv-b56-r5) · [WV-B56-R5](agent-review-notes.md#wv-b56-r5). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz, base and HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, artifact 076dd0d3c49f60b2c936b882b85aa535b460eaff33927cf6488a893195965bba. No gated decisions.

- WV-B56-F2 **fixed and production replay verified**. The [real two-approval fixture and Chrome replay](logs/WV-B56-R5-tool-browser.txt) reached a completed agent.run and loaded agent history by scrolling the actual run pane. The [probe](logs/WV-B56-R5-tool-probe.cjs) checked two arguments/results pairs, the first arguments containing /first, the second result, dependency and attempts panels, and the same authorised exchange with its original input expanded. It held two actual activation replies across forced SSE reconnects, verified only the correct per-call disclosures reopened, and checked focus before releasing the stale answer. [Attempts](logs/WV-B56-R5-tool-worker-attempts.png) and [agent history](logs/WV-B56-R5-tool-agent-history.png) show the completed run and restored input. [Reviewer Chrome checks](logs/WV-B56-R5-reviewer-node.txt) included nested scrolling and matching disclosure keys.
- WV-B56-F1 and F3–F7 remain fixed. The [live journey](logs/WV-B56-R5-browser.txt) and completed-tool replay exercise focus, multiple updates, both real response orders, disabled Inspect controls, and closing and reopening the initial loader. The restricted HTTP 200 response was intentionally substituted at the browser boundary. Original backend authority tests and the remaining aggregate review are separate from that projection replay.

## WV-B56-F8

Records-only, low, verification accuracy. Opened and fixed 2026-12-27, WV-B56-R5, same review identity as above. TASK.md line 509 included the exploration JS among learning l-aca69420's stored touches. The actual metadata at .trail/learnings/2026-12-26-load-agent-history-when-the-run-mac03.md lines 10–12 lists history.rs and workflow-runs.mjs only. Root appended a clarification at TASK.md line 529, checked against the unchanged metadata. No runtime or artifact change. For Trail metadata claims, compare the persisted front matter with the task record.
