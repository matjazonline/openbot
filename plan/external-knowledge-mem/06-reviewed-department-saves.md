# 06 — Reviewed department memory

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

Requires [05](05-personal-saves.md). Follow the [common checks](README.md).
A desktop may draft a fact for one department. The author sees exactly what would be
shared before anyone else can read the proposal. A separate cleared manager decides whether
it should enter department memory. This path writes a memory observation, never a trusted
instruction, learning, skill or knowledge document.

## A. Store a private draft and bind the intended audience

Add `memory.department.propose` to the same registries as 05. Require
`memory.department.read` for the selected department. Expose a distinct write tool
`propose_department_memory({text, request_id})`. Reuse 05 validation, immutable classification,
deduplication and pending-work budget. Never accept a destination, reviewer, approval flag,
source ID or subject from the client. A personal save cannot be converted into a proposal.

Use the operation row as the state owner. Store the original target department, ready
namespace ID, tenant disable epoch, immutable level, author and grant, one normalized draft,
review deadline, state and revision. Keep draft text only while awaiting action. Bound it in
Rust and SQL, restrict read paths and purge it on resolution. Preserve the digest for
idempotency. Index open rows by company, department, state and deadline. Set the deadline
to the earlier of grant expiry or seven days after creation. Require a live tenant and exact
target at every transition. Store no workflow execution or synthetic decision rows.

```text
awaiting_author → awaiting_review → queued → existing delivery outcomes
       │                │
       └→ withdrawn     ├→ rejected
                        └→ withdrawn
Either open state → expired or cancelled
```

Return only operation ID, status, level and a fixed-origin authenticated OpenBot link.
Do not place a capability secret or text in the URL. No reviewer preview or notification
may expose the private draft. A retry resolves the same operation and never reopens it.

**Check A** — `external_mcp_proposal_`. Race duplicate drafts and changed targets, verify
no delivery and no reviewer-visible rows before author submission. Cover root department,
expired grant, disabled memory, forged scope and unready namespace.

## B. Implement review in OpenBot

Use the protected Connected apps UI for the author and a department settings review list
for eligible reviewers. Use bounded pages of 25, stable ordering by creation and ID, and
apply authority and level filters before counts, pagination, links, previews and details.
Use the normal browser layout, escaped plain text, accessible labels and same-origin POSTs.
Add no approval tool to MCP. Include a clear department name, author, level, exact text,
expiry and a warning that other authorized department readers may recall the text.

- **Author.** Require the same account, original grant session and current write authority.
  Allow submit or withdraw. Only submit exposes the text to reviewers. Require the user to
  confirm that the text may be shared at this level, including any content from local files.
  Keep text immutable. Correct mistakes by withdrawing and submitting a new request.
- **Reviewer.** Require a different signed-in person in the same company, current authority
  to manage the target via the existing department management predicate and a current level
  at least the proposal level. Recheck the author's grant and eligibility before showing
  text and at approval. Owner/admin status alone never bypasses the level. With no eligible
  reviewer, explain the pending state and allow withdrawal or expiry. Never self-approve.
- **Decision.** Accept only operation ID, expected revision and action. Re-read the stored
  target, text, author and level under lock. Resolve both people in the ordered transaction
  from 01. Require the expected pending state, version and a live deadline. Approval records
  reviewer identity and membership witness, inserts the single 05 delivery using the locked
  draft and clears draft text, all with the event in one commit. Use the original author as
  producer, the selected unit as owner and no caller-supplied subject. A failed enqueue leaves
  the draft pending. Reject or withdraw clears text immediately and creates no delivery.
  Return a conflict for a stale decision. An already committed same-action retry by the same
  actor can return the existing receipt. Expose no competing actor's private details.
- **Delivery and cleanup.** Recheck both people's account/membership witnesses, the author's
  grant, reviewer management and level, exact owner, epoch and original approval at the 05
  pre-send boundary. A reviewer's routine sign-out after a decision does not invalidate
  that decision. Loss of authority before dispatch blocks it. Use 05's ambiguous-send rules.
  Hide invalid drafts immediately. Cancel or expire them in bounded cleanup, clearing text
  even if a session, grant or department has already disappeared. Preserve only minimal
  receipt metadata and authorized audit events. Exercise account and company deletion paths.

**Check B** — `external_mcp_review_` through real browser routes and the worker. Race two
approvers, approval versus withdrawal and approval versus expiry. Assert one legal transition,
at most one delivery and one observation. Include an under-cleared manager, removed manager,
self-approval, unauthorized list counts, rejoined author, archived unit, lost authority before
send, expired draft cleanup and HTML-looking text. Extend and run
`node --test scripts/tests/external-mcp-browser.mjs` with generated fixtures. Check keyboard
operation and that a reviewer can never retrieve an unsubmitted draft by direct URL.
