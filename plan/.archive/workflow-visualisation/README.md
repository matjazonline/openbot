# Workflow visualisation

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

All six batches were implemented in `37908903` and passed the
[final workflow review](phases/workflow-visualisation/docs/REVIEW.md#wv-final-r1). The review records the
remaining repository-wide verification gaps.

## What a person should see

Open a workflow and understand its purpose, possible outcomes and points of human involvement.
Open a run and see where it got to, what requires attention and which decision led there.
Keep the same map in both views. Reveal detail where the person is looking.

| Depth | Question | Visible information |
| --- | --- | --- |
| Overview | What happens here? | Title, available description, stages, decisions, handoffs and outcomes |
| Logic | How does this part work? | Steps in the selected stage, who does the work, conditions and alternative routes |
| Execution | What happened this time? | Recorded path, current wait or failure, individual attempts and their results |
| Technical detail | How can I investigate? | Step ID, type, authorised inputs, outputs, errors, receipts and child runs |

Use [ticket triage](../../../samples/jev-triage.json) as the first acceptance case. The names
below illustrate the intended reading order.

```text
                  Assess the ticket
                         │
                 Is review needed?
                  ┌──────┴──────┐
           All checks pass    Otherwise
                  │             │
         Finish automatically   Ask a reviewer
                                ├─ Accept → End
                                └─ Reject with feedback → End
```

In the workflow view, opening the decision reveals the three checks. In a run, the selected
route stays visible when the decision is closed. The shipped sample passes all three checks
(team confidence 0.80, urgency 0.70, severity 1.5). In a separate test fixture change only
urgency to 0.90 to exercise review. The workflow records a decision. It does not send the
ticket to another team.

## Implementation order

Complete each batch and its focused checks before starting the next. Use a disposable test
database for database-backed tests. Record the commands, results and any unavailable checks
with the implementation. Confirm each test filter actually selects the intended tests.

### 1. Establish one map for preview and runs

1. Start with [workflow_graph](../../../src/application/workflow/authoring/graph.rs). It already
   derives steps, positions and labelled routes from a validated definition. Keep this as the
   only source of topology. Preserve entry, success, choices, final errors and `$end`.
2. Trace the two callers of [workflow_graph_view](../../../src/adapters/http/pages/workflow_authoring/graph/mod.rs).
   [Preview](../../../src/adapters/http/pages/workflow_authoring/preview.rs) uses the compiled
   draft. [Run inspection](../../../src/adapters/http/routes/workflows/ui/runs/mod.rs) uses the
   bundle pinned to the authorised run. Keep both paths and their existing access checks.
   If a run has no bundle, keep its history available and explain why the map is unavailable.
3. Add tests for the two triage paths, a join, two choices with the same target, a final
   error route and a single-step workflow. Assert that editing the draft cannot change a
   prior run's map. Capture the existing behaviour at 60 and 61 graph nodes including `$end`.

**Focused checks** — `cargo test --locked --offline workflow::authoring` and the new
database-backed preview and run cases under `cargo test --locked --offline workflows::ui`.

### 2. Make steps and decisions readable

1. In the shared renderer, give each step a short action label and a text cue for the
   responsible person, AI, system or integration. Reuse existing step descriptions where
   available. Use a readable step name plus its type when intent is ambiguous. Keep the
   exact ID and type available on expansion. Never infer a business action from a payload.
2. Label outgoing branches at the decision. For authorised rule details, format the compiled
   comparisons in order, preserving units, inclusive bounds, grouping and the default case.
   Use the choice name when a safe plain-language rendering is unavailable. Distinguish a
   final error after retries from an ordinary choice. Keep distinct choices to the same target.
3. Keep labels escaped and bounded. Do not expose source literals, prompts, reviewer identities
   or restricted values through summaries, tooltips, hidden HTML or client state. Use the same
   visibility rules as the existing detail surfaces. No source-format or schema change is needed.

**Focused checks** — run `cargo test --locked --offline workflow_authoring` with renderer
cases for ambiguous names, hostile text, repeated targets and rule boundaries. Exercise
restricted and unrestricted responses with
`cargo test --locked --offline workflows::ui::runs::tests::authorization_tests`.

### 3. Collapse long paths into stages

1. Derive groups from graph structure before applying run state. Follow a success edge only
   when it is the source's sole exit and the target's sole entrance. Keep decisions, joins,
   error exits, human approvals, waits, external writes and child calls visible. If an effect
   cannot be classified safely, keep that step visible.
2. Fold related consecutive steps into a stage with a readable activity name and step count.
   For mixed work use the first and last action as a range. Leave short workflows like triage
   expanded. A stage must expand to the original ordered steps and preserve every boundary
   edge. Use stable step identities so a status update cannot move a step.
3. Apply the existing drawing limit to each visible drawing. When a branch-heavy map still
   exceeds the limit, offer the complete grouped outline with labelled destinations and
   local expansion. Keep the existing limit. Avoid fetching child graphs or payloads on load.

**Focused checks** — run `cargo test --locked --offline workflow::authoring` for grouping
and `cargo test --locked --offline workflow_authoring` for rendering. Expand a 50-step chain,
a wide fork and a graph above the limit. Compare every original step and labelled edge after
expansion. Verify a shared destination appears once and a human handoff is never hidden.

### 4. Ship the overview and inline exploration in preview

1. Render the overview first in the existing preview. Show the start, outcomes and handoffs
   without requiring zoom or hover. Use labelled branches on wide screens and a vertical
   outline on narrow screens. Preserve the route list as an accessible way to follow any path.
2. Let people open a stage, then a step, then technical details with native disclosure controls.
   Keep the surrounding route visible. Return focus to the opener on collapse. Move duplicate
   technical tables behind disclosure while keeping publication checks and actions visible.
3. Use the existing page theme tokens, visible focus, text with status icons and keyboard
   navigation. Check both themes, long translated labels, 320 px width and desktop.
   Update [the authoring guide](../../../docs/workflow-language-v1.md) with the shipped behaviour.

**Focused checks** — run `cargo test --locked --offline workflows::ui::authoring`,
`npm run build:css` for changed utilities and `npm run check:css`. Extend and run
`WORKFLOW_TEST_URL="$DISPOSABLE_URL" node scripts/tests/workflow-authoring-browser.cjs` against
a dedicated local server. Exercise expand, collapse, keyboard focus and the publish form.

### 5. Show what happened on the same map

1. In [run detail](../../../src/adapters/http/pages/workflow_runs/detail.rs), default to **This run**.
   Offer **Workflow** to see all possible routes on that same version. Switching views keeps
   the open stage, selected step and scroll position. Preview only needs **Workflow**.
2. Extend the existing `marks` logic. Use the latest activation for a step's current state,
   retain earlier activations for inspection and use recorded routes to highlight traversed
   edges. Never recompute decisions from today's rules or infer a choice from its target.
   Distinguish a pending decision from a branch known to have been bypassed.
3. Surface failures, blocked work and outstanding human decisions on collapsed stages, with
   a direct way to reveal the relevant step. Keep stopped work distinct from completed work.
   Show a reason only when authorised evidence supports it. Keep existing action permissions.
4. Link each activation to the existing lazy step detail request. Reuse its access checks,
   redaction, bounded previews and links to permitted child runs. Preserve the timeline,
   controls and reconciliation forms. Give loading, unavailable and retry feedback locally.

**Focused checks** — run `cargo test --locked --offline workflows::ui::runs` and
`node --test scripts/tests/workflow-runs.mjs`. Replay both triage cases through the real
sample and run pages. Check wait, acceptance, rejection with feedback, failure, cancellation,
repeated activation, inaccessible child and restricted payload. Assert opening the overview
does not issue one request per step.

### 6. Preserve exploration during live updates and verify the whole journey

1. Integrate with the existing run pane's HTMX and SSE refresh handling. Keep only the
   open and selected IDs scoped to the current run. Restore them against fresh authorised
   markup. Clear missing or revoked selections and discard late responses from another run.
   Preserve existing protections for in-progress writes. Avoid freezing the live graph with
   `hx-preserve`.
2. Extend the browser tests on the real pages. Refresh while inspecting a completed step,
   resolve a wait, switch runs during a pending detail read and reconnect after missed events.
   Prove the latest status wins while unrelated focus and open details survive. Include
   out-of-order reads and an event between render and subscription.
3. Update [operations](../../../docs/workflow-operations.md) and
   [verification](../../../docs/workflow-verification.md). Ask a reader unfamiliar with the
   workflow to identify its purpose, both outcomes and who needs to act, then find the
   recorded choice and inspect an attempt without losing their place. Record where they
   hesitate and correct unclear labels before sign-off.

**Focused checks** — run `node --test scripts/tests/workflow-runs.mjs scripts/tests/workflow-samples.mjs`
and `WORKFLOW_TEST_URL="$DISPOSABLE_URL" node scripts/tests/workflow-runs-browser.cjs` on
the dedicated server. Verify desktop and mobile layouts, keyboard use and both themes.

## Final gate

Run `cargo test --locked --offline --test source_modules` whenever adding or moving Rust files.
Run `python3 scripts/workflow-sample-boundary.py` for sample changes and the other applicable
path gates in [scripts/check.sh](../../../scripts/check.sh). Once all batches are integrated, run
`./scripts/check.sh` in full, including formatting, locked offline compilation, fresh migrations,
database-backed tests and browser checks. Run `trail check` before review. Record failures,
skips, fixes and reruns. Claim full verification only when all required checks have passed.
