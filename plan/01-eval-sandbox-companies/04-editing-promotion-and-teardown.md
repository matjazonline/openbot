# 04 — Editing, promotion, and teardown

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome and dependency

Depends on 02–03. Let operators manage sandbox clones from the parent company's workspace, modify
the promotable setup through the existing company/department/agent/workflow UI with clear sandbox
guardrails, promote changes back to production exclusively through the existing Blueprint
**preview → authorized apply** flow, confirm that production then matches what was promoted, and
clean up sandboxes reliably.

## Batch 04A — Sandbox workspace, normal UI editing, and guardrails

Add a **Sandboxes** section under each production company's workspace (extending the existing
company/department navigation, not a separate app):

- **Create clone:** choose label, TTL (within cap), and optional knowledge-snapshot scope (default
  none); show the resulting Clone Manifest (objects by class, stubs, stand-ins, omissions, and
  the units or desks marked unfaithful). A bound refusal names the bound.
- **Edit in place:** opening an `eval_sandbox` enters the normal departments, desks, rooms,
  agents, skills, workflows, and schedules UI scoped to that sandbox's `company_id`, with:
  - A persistent, high-contrast **Sandbox Banner** naming the parent company, base Blueprint
    digest, TTL remaining, and links back to the parent company and the Blueprint Diff view.
  - **Clone-only setup shown read-only** (connections, workflow tool grants, non-default binding
    escalation, procedures with memory steps, skill files, knowledge), with a short note that it
    cannot be promoted from a sandbox. The refusal itself lives in the use cases
    ([03B](03-full-company-cloning-and-stubs.md)).
  - Production-only actions disabled: adding keys or OAuth credentials, pairing a machine,
    inviting anyone, enabling SMTP or webhook domains.
  - **Decide as a stand-in:** where a decision, review, or reply waits on a stand-in, an operator
    sees an explicit "Decide as <label>" control. It is not shown, and is refused, in a
    production company.
  - **Try it:** inject an inbound message and fire a schedule now, through the sandbox control
    operations; intercepted effects are listed on the run.
  - A lock indicator while an eval run holds the short snapshot-freeze lock. Edits are never
    blocked once the snapshot is captured.
- Follow existing HTMX/CSRF/escaping/Tailwind conventions (rebuild `assets/app.css` whenever new
  Tailwind/daisyUI classes are added).

**Focused checks:** `sandbox_ui_authoring_` HTTP/auth tests plus a browser protocol fixture:
banner presence, CSRF, refusal of credential/invite/machine actions, read-only rendering and
refusal for each clone-only kind, "decide as" for an operator and its refusal for everyone else,
and normal editing of departments, agents, desks, and workflows in the clone.

## Batch 04B — Blueprint diff, promotion with a fidelity check, and teardown

1. **Diff and promote.**
   - Produce the sandbox's **ordinary** Blueprint export (never the clone document) and map it
     back: the root unit slug becomes production's, each stand-in address becomes the address of
     the production principal it stands for, and operators are dropped.
   - A stand-in whose production principal has since been removed, or lost its address, is
     reported in the preview; the affected change is not silently rewritten to someone else.
   - Show the structural **Blueprint Diff** between that mapped export and production's live root
     Blueprint, and flag drift if production changed since `base_blueprint_digest`.
   - "Promote to production" never mutates production directly. It feeds the mapped export into
     the existing **Blueprint preview → explicit authorized apply** flow on the source company,
     with current apply authority, plan digest checks, and every existing refusal.
   - Because clone-only setup is read-only, a promotion export never needs a manual rebinding
     step. Stubs carry their production connection's slug, so a promoted HTTP grant, binding
     resource, or operation selection names the production connection. If the mapped export would still change something outside the promotable class, that
     is a defect: refuse the promotion and report it.
2. **Fidelity check after apply.**
   - After an authorized apply, re-export production's root Blueprint and compare it with the
     mapped candidate export. Report "production matches the promoted candidate" or list each
     difference (for example drift that the reviewer chose to keep).
   - This is the evidence that what was tested is what is live; an eval report that led to the
     promotion links to it.
3. **Teardown and TTL cleanup.**
   - Delete through one explicit teardown: mark `deleting`, cancel in-flight sandbox work and
     wait for it to stop, then remove the company through the existing
     `delete_company_with_cleanup` path, followed by sandbox-scoped storage (skill files,
     knowledge). There is no memory-service namespace to remove.
   - Reuse the existing bounded cleanup/maintenance worker pattern to reap expired `eval_sandbox`
     and `eval_attempt` companies in bounded batches without long locks on `companies`.
   - Deleting a sandbox never deletes eval run summaries or verdicts stored under the source
     company (those follow [02-company-evals](../02-company-evals/README.md) retention).

**Focused checks:** `sandbox_promote_` and `sandbox_teardown_` database-backed tests:

- clone → edit an agent prompt and a desk binding → diff → preview → authorized apply; production
  is updated, its credentials and clone-only setup are untouched, and the fidelity check reports
  a match;
- a stale digest is rejected, an unauthorized user is refused, and a stand-in whose principal was
  removed is reported, not remapped;
- production drift between clone and apply is flagged before apply and listed by the fidelity
  check after it;
- TTL expiry and delete racing an active sandbox run: cancellation settles cleanly and no row or
  file owned by the sandbox remains (whole-table assertions on `own_database`).

## Exit criteria

Operators can clone a production company, modify its promotable setup in the normal UI, see the
exact diff against production, promote through the existing Blueprint preview/apply, see
confirmation that production matches what was promoted, and tear sandboxes down cleanly.
