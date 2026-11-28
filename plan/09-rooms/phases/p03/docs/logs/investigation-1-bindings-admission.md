# p03 investigation 1 — bindings and message admission (Explore agent, 2026-11-25; root to verify cited spans)

1. Bindings: `workflow_bindings` (schema :5251; `num_nonnulls(channel_id, principal_id) <= 1` :5262; thread check
   :20092; head FK :10851; uniques :7393, :20089); `workflow_binding_revisions` (:5228; run_as_user_id,
   message_trigger direct|any|mentioned|mentioned_or_reply; immutable :11963). `save_binding_on`
   (src/adapters/persistence/workflow/bindings.rs:46; principal target must be agent :54-66; check_run_as :221;
   MAX_MESSAGE_BINDINGS_PER_CHANNEL = 8 :258). `RelatedAssociation` authorization.rs:57; no desk+responder variant.
   Nothing refuses desk-style bindings on a room today.
2. Selected response: `channel_reply_settings` (:13002) UNIQUE (company, channel) and (company, principal)
   (:20103-20105); guard :13079. Trigger `capture_channel_reply_context` AFTER INSERT ON workflow_message_intents
   (:13116-13144) → `channel_reply_contexts` (:13023, PK (company, intent_id); freezes binding_revision,
   settings_revision, contract, approval_policy, actor_id = run_as; immutable :13146). `channel_reply_runs` (:13055,
   PK (company, owner_id=intent_id)); guard :13201-13254. Code: channel_reply.rs configure_reply_on :134,
   selected_on :279, write_settings :336, bootstrap_native_on :67, native_contract :193.
3. Provisioning: create_company_agent_on (company_agent.rs:69) → provision_agent_workflow_on
   (provisioning_native.rs:295) → provision_workflow_on (:169; AUTONOMOUS_RESPONSE template, insert_draft_on with
   owner_agent_id, publish_on) → provision_binding_on (:240; MessageTrigger::Direct, run_as = requester, Principal
   association, bootstrap_native_on). `workflow_definitions_owner_agent_key UNIQUE(company, owner_agent_id)`
   (:20431, immutable :20440); deterministic ProvisioningKey::agent ids. Reply author: message_author_on
   (message.rs:306) from agent_history_exchanges.agent_id, fallback principal target — no responder check.
4. MessageFacts {role, mentioned, replies_to_workflow} (domain/workflow/trigger.rs:27; admits :44); `mentioned` is
   channel-wide (routing.rs channel_was_mentioned). Intents created inside the inbound commit (`commit_as_on`
   inbound.rs:130 → create_intents :914; UNIQUE (company, message, channel) :7717 / (company, message, principal)
   :20088). CANDIDATES (message_intents.rs:138-162): frozen response owner + every active message-trigger binding on
   the exact target activated before the intent (observers). process (message_admission.rs:234). Stale: observers
   via AdmissionResult::Stale / verify_current (admission.rs:287-336), retried 3×, then skipped silently; selected
   responder keeps its frozen revision after reconfigure (test channel_reply_binding_freezes_head_contract_and_
   responder_at_ingress), deactivation → Refused("unavailable"). Outcomes: workflow_message_intent_bindings (:5747;
   admitted|refused|failed; reason ≤ 64) via record_binding_outcome (message_intents.rs:333); classify
   (message_admission.rs:450); workflow_admission_refusals (:18123).
5. Queue/worker: claim_intents (message_intents.rs:241; per-company fair rank 4, SKIP LOCKED, claim_generation, 60 s
   lease; FENCE :165; fail_expired_intents :202; defer_intent :392 2·2^(n-1) s; MAX_INTENT_ATTEMPTS 5; state CHECK
   :5826). MessageAdmissionWorker::run (message_admission.rs:547). Admit transaction admission.rs:11-104 (archived
   desk, run_as, admission_source::authorize, claim_holds, refusal/replay, verify_current, resources,
   admission_write::create (agent_manifest::capture_on), settle_claim :174 + channel_reply::link_run :419).
6. Observers = any non-selected active message binding on the target; thread-scoped bindings; schedules
   (channel_schedules :3713-3728, schedule_admission.rs); channel calls (channel_reply_runs owner kind 'call').

Obstacles for room member bindings: one responder per channel; one response owner per intent (contexts/runs PK);
no responder column; every room binding is an observer; per-agent provisioning keys and owner_agent uniqueness;
frozen-revision semantics differ from 03A.3 (reconfigure should stale); no impersonation check on reply author;
run_as agreement across bindings unenforced.
