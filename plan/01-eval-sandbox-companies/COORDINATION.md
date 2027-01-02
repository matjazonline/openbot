# Eval sandbox companies coordination

- Authority `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot/plan/01-eval-sandbox-companies/COORDINATION.md`
- Writer `/root` session 01a2b250-eb16-7280-921a-ab9585b3f4ce in `/Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot`
- Revision 23
- Writer transfer under the p01 handoff from session 01a2b1b0-7021-7aa0-a70b-0807b2ee14cc, confirmed ended. No change to notices or scope.

## Plan-wide instructions

The README and groups 01 through 05 govern sequential delivery. This session is authorized through p03 only. Stop there and write a handoff. Accept each prerequisite before dependent work. Use the existing init migration and disposable databases. No backward compatibility. We will reset the database when needed.

## Phase directory

| Phase | Owner/session | Worktree | Authoritative TASK/HANDOFF paths |
| --- | --- | --- | --- |
| p01 | /root 01a2b250-eb16-7280-921a-ab9585b3f4ce | /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot | [TASK](phases/p01/docs/TASK.md) and [HANDOFF](phases/p01/docs/HANDOFF.md) |
| p02 | /root 01a2b250-eb16-7280-921a-ab9585b3f4ce | /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot | [TASK](phases/p02/docs/TASK.md) and [HANDOFF](phases/p02/docs/HANDOFF.md) |
| p03 | /root 01a2b250-eb16-7280-921a-ab9585b3f4ce | /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot | [TASK](phases/p03/docs/TASK.md) and [HANDOFF](phases/p03/docs/HANDOFF.md) |

## Cross-phase notices

### ESC-C001 / r1

- State superseded by r2
- Origin p01 [ESC-P01-B1-D1](phases/p01/docs/logs/ESC-P01-B1-D1.txt)
- Targets p02, p03 and future p04 and p05
- Use the p01 source and lifecycle checks for creation and content clearance. Keep authenticated membership separate from internal selection. Use the stand-in directory for simulated people. p02 owns execution of stand-in decisions with dual identity and the required 01B control test. p03 owns publication after clone and provenance for stubs and stand-ins. p04 owns deletion and renewal.
- Dependency is the accepted p01 artifact. Review of the decision is pending. No dependent edits before acceptance.
- Verify with 01B dual identity, 02 runtime isolation, 03 clone and snapshot tests, and future teardown and integrated checks.
- Responses pending at receiver startup.

### ESC-C001 / r2

- State active
- Origin p01 [ESC-P01-B1-D2](phases/p01/docs/logs/ESC-P01-B1-D2-final.txt)
- Targets p02, p03 and future p04 and p05
- Retain r1's scope and responsibilities. Apply the p01 content ceiling to internal writes and authenticated edits, including privileged operators. p03 computes the ceiling before copying snapshot content. After readiness, p02 runtime writes and future p04 edits and renewals must respect the fixed ceiling.
- Dependency is the accepted p01 artifact. [AR2](phases/p01/docs/REVIEW.md#esc-p01-b1-ar2) passed D2. Implementation acceptance pending.
- Verify r1 checks plus runtime and clone content boundary cases in p02 and p03. Responses pending at receiver startup.

## ESC-C001 r2 responses at revision 7

- Producer p01 [accepted R2](phases/p01/docs/TASK.md#accepted-in-phase--esc-p01-b1-r2), digest 0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82, [review verdict](phases/p01/docs/REVIEW.md#esc-p01-b1-r2). The active notice's producer prerequisite is met.
- p02 [acknowledged](phases/p02/docs/TASK.md#coordination) for dual-actor controls and runtime content clearance. Verification pending. No changed requirements. p03 and future p04 and p05 acknowledgements still pending.

## ESC-C002 / r1

- State superseded by r2 after activation following [p02 AR2](phases/p02/docs/REVIEW.md#esc-p02-b1-ar2). P03 edits still depend on p02 implementation acceptance.
- **Origin** p02 [ESC-P02-B1-D2](phases/p02/docs/logs/ESC-P02-B1-D2.txt), AR1 F1 and F2, binding/room/child response contracts.
- **Targets** p03 clone, snapshots and attempt instantiation. Future p04 promotion/teardown and p05 round-trip verification rely on the same contract. The future company-evals plan is a downstream consumer of the p02 internal execution and fixture interface.
- **Instruction** For every cloned runnable binding, resolve the source run-as human through its p01 original-principal mapping to the same-tenant stand-in. Rewrite authored references to the local synthetic address, and commit the typed sandbox run-as principal through the p02 binding writer. Rebase all room member bindings using their one canonical mapped actor and the same-company simulated roster. Do not select the real root operator as a fallback. Use the existing `BindingRunAs` omission and mark the desk unfaithful when a stable or authorized mapping is missing. Frozen snapshot and attempt instantiation rebind stable source provenance to their own local IDs and validate the seat on each runnable binding before `ready`. Carry keyless model/HTTP/MCP metadata and fixed p01 ceiling. Do not export runtime commands, controller provenance, effects, synthetic spend or lease state as setup. P04 uses the original provenance for promotion and follows explicit teardown. It retains the ceiling. Later company-evals uses the sealed attempt/run and fixture interfaces. Only its separately authorized live-model delegate may resolve a real key against production source provenance.
- **Order and acceptance** p02 owns and proves typed binding and execution authority, controller separation and queue/egress contracts. p03 consumes only the accepted p02 artifact, acknowledges this exact revision, and records the actual clone and attempt verification. No dependent source edits before the owning architecture gate passes. No p04/p05 implementation in this session.
- **Verification** `sandbox_clone_principals_`, `sandbox_clone_stubs_`, `sandbox_clone_knowledge_`, and `sandbox_snapshot_instantiate_` assert exact sandbox binding arm and local stand-in edge, room agreement, omission for missing mapping, zero secret copy and rejection of over-ceiling rows. A real cloned automatic reply/call or room execution from an attempt follows its mapped binding seat and retained lineage, separate from the real controller. Subsequent promotion and teardown use source/original mapping and retain current permission checks.

- Responses pending at receiver startup.

## ESC-C002 / r2

- State active following [p02 AR3](phases/p02/docs/REVIEW.md#esc-p02-b1-ar3). Supersedes r1, retaining its original obligations. P03 implementation depends on p02 acceptance.
- Origin [p02 D3](phases/p02/docs/logs/ESC-P02-B1-D3.txt). Targets p03 and all r1 consumers.
- Retain r1’s origin mapping, p01 ceiling, resource stub, artifact exclusion and later promotion/teardown obligations. Add this binding setup obligation for p03. Invoke the p01-authorized same-transaction creation owner and the p02 sealed setup binding writer when copying or instantiating the typed binding and room responder selection. No ordinary target membership or request-time actor substitution for attempts. Prove the creating target and the authenticated source creator, exact local stand-in tenure and scoped audit through publication. A frozen snapshot remains source-owned and consulted under current source authority. The setup writer ends with publication or rollback, and setup audit and runtime controls are not replayable setup data. P03 depends on accepted p02 implementation as already established. P02 owns the setup binding authority and focused positive, negative and contention evidence. P03 owns actual clone/instantiate consumer behavior and records acceptance of this exact revision before dependent source changes.
- Verify [D3.3](phases/p02/docs/logs/ESC-P02-B1-D3.txt) in addition to r1. Responses pending at receiver startup.

## ESC-C003 / r1

- State active as a p03 verification obligation. No new p02 authority. ESC-C001 r2 and ESC-C002 r2 remain active.
- Origin [p02 TASK](phases/p02/docs/TASK.md) and [D3](phases/p02/docs/logs/ESC-P02-B1-D3.txt). P02 can exercise a pre-existing, schema-checked agent revision. That fixture cannot prove p03 can install the revision. Ordinary publication requires target management, which eval attempts exclude.
- Target p03 after p02 acceptance. Include authorization of actual hosted-agent setup in the p03 architecture gate before dependent edits. Preserve ordinary publication authority. A binding setup witness alone grants no permission to publish an agent.
- Require the real clone and snapshot installer to create a tenant-local active immutable revision with mapped tools, skills and keyless model metadata before publication. Prove normal runtime lookup and a scripted call in an instantiated attempt with distinct local seats and eval controller. Include the attempted learning continuation in the consumer verification when the actual installer supplies the analyst.
- P03 acknowledgment and evidence pending at startup. No additional phases authorized.

## ESC-C004 / r1

- State active following [AR6](phases/p02/docs/REVIEW.md#esc-p02-b1-ar6) on [D6](phases/p02/docs/logs/ESC-P02-B1-D6.txt). P03 edits still depend on p02 implementation acceptance. Responses pending at receiver startup.
- Origin p02 D6, targets p03 clone, freeze and instantiate. Preserve ESC-C001 r2, ESC-C002 r2 and ESC-C003 r1.
- When a supported production HTTP or MCP connection uses integration-backed credentials, preserve the integration-backed classification as inert metadata on the mapped sandbox stub. Use the validated current source definition and original stub mapping. Carry the marker through the frozen snapshot and the instantiated attempt. The installer stores the marker on an existing local keyless connection before ready, without source integration account/grant/revision IDs, OAuth/consent/setup state, live selector, keys, tokens, or credential envelopes. A stub still carries its mapped unit, minimum clearance, cached contracts and operation identities. Unsupported sources follow existing manifest omission and fidelity rules. Promotion and ordinary authoring retain their own approved source/target authority.
- Verify the real clone/instantiate installer preserves the marker and contract mapping, and that actual local step and/or hosted-agent runtime classifies and consumes an Integration fixture with no production grant or provider activity. Include missing or wrong-category refusal and retained controls for native, cross-tenant and secret-bearing shapes. P02 implements and proves the writer guard and runtime consumption. P03 owns obtaining the local rows through the actual installer. The later company-evals plan owns any separate grant issuer.

## ESC-C005 / r1

- State active as p03 verification obligation. Origin [AR6](phases/p02/docs/agent-review-notes.md#esc-p02-b1-ar6), target p03 after p02 acceptance.
- Reserved Google MCP endpoints currently require live setup state. Include a safe keyless representation in the p03 architecture gate that preserves the required origin, with a clone and instantiate regression and the production setup-state guard intact. Group 03A still requires the stub. P03 response pending at startup.

## Acceptance and responses at revision 15

- Producer [p02 R3 accepted in phase](phases/p02/docs/TASK.md#accepted-in-phase--esc-p02-b1-r3), digest 7c71867a33654d7c137eea8d0ec7d7fdb4161f6f2959a8f12d4c1ad6e67a152e. ESC-C001 r2 satisfied for p02 and ESC-C002 r2 producer verified. [Review](phases/p02/docs/REVIEW.md#esc-p02-b1-r3).
- [P03 acknowledges](phases/p03/docs/TASK.md#coordination) ESC-C001 r2, ESC-C002 r2 and ESC-C003, ESC-C004 and ESC-C005 r1. Prerequisite p01 and p02 artifacts received. P03 verification pending for all five. No additional authorization. Stop after p03 and write the handoff.

## ESC-C006 / r1

- State active as a handoff for future p04. No additional authorization. Origin [p03 AR3](phases/p03/docs/REVIEW.md#esc-p03-b1-ar3) and [F2](phases/p03/docs/agent-review-findings.md#esc-p03-b1-f2).
- The browser currently selects sandbox Business decisions only. When implementing p04, distinguish the exact D3 final-reply approval subject from ordinary approvals and unrelated tools. Preserve restricted payload handling and recheck reviewer and operator access. Verify the mounted browser control through release with rejection controls.
- P03 proves its mounted operator API and retains this distinction in the handoff. No p04 UI work now. Future response pending until p04 starts.

## ESC-C007 / r1

- State active for p03 and future p05 integration following [AR11](phases/p03/docs/REVIEW.md#esc-p03-b1-ar11). Origin [p03 AR10](phases/p03/docs/REVIEW.md#esc-p03-b1-ar10) and [F7](phases/p03/docs/agent-review-findings.md#esc-p03-b1-f7). No additional authorization.
- P03 must preserve p01 quota accounting, retry identity, atomic publication and p02 production lease service when multiple snapshot attempts compete with ordinary creation. Include all conflicting lock waits when proving renewal safety. A failed attempt must release capacity and leave no partial company.
- P03 owns the implementation and competing-claimant proof after independent approval of the revised architecture. P05 retains the production lease, capacity and mixed attempt cases in its combined checks. Existing ordinary contracts continue to apply. No acceptance or implementation is implied. P05 response is pending future startup.

## ESC-C007 r1 activation at revision 18

- [D11](phases/p03/docs/logs/ESC-P03-B1-D11.txt) passed AR11, resolving F7–F9 in design. P03 [acknowledges the proof obligations](phases/p03/docs/TASK.md#esc-c007-r1-acknowledgement). The full conflicting interval, receipt order and runtime authority distinction are part of the proof. Implementation and mixed renewal, quota, rollback and retry evidence remain pending. P05 response is due only at its authorized startup.

## ESC-C007 / r2

- State superseded proposal, never active. [P03 D12](phases/p03/docs/logs/ESC-P03-B1-D12.txt) and [mapping](phases/p03/docs/TASK.md) address the observed attempt latency. R1 remains active until approval and activation.
- Preserve r1 and add a fair local queue. At most two snapshot attempts per shared pool can construct at once. Preserve production renewal and settlement capacity. Eight simultaneous callers still enter the real method. Include the queue in their complete measured latency and enforce the existing admission budget. No connection or source lock while waiting for a local permit. Retain the current quotas, source authority, sealed runtime boundary, receipt and deadlines.
- P03 owns the proof. P05 retains mixed capacity and lease renewal, ordering, abandonment, rollback and lost acknowledgement checks at its authorized startup. No change to public commands, p04 scope or the downstream isolation rule. No new authorization.


## ESC-C007 / r3

- State active after [AR13](phases/p03/docs/REVIEW.md#esc-p03-b1-ar13). [D13](phases/p03/docs/logs/ESC-P03-B1-D13.txt) revises the r2 proposal after [AR12](phases/p03/docs/REVIEW.md#esc-p03-b1-ar12). This is published as r3 to retain the original r2 text. R3 supersedes r1 and retains all its obligations.
- Proposed for p03 and future p05. Retain the r1 proof obligations. One explicit configured sandbox setup owner issues all service handles for the mounted application and reserves at most two local constructions and their unsettled database sessions. The existing five-second fair admission applies to the whole call. A queued caller holds no database connection or source lock. Dropping an admitted caller keeps its reservation with the owning task through bounded confirmed rollback, discard or ambiguous commit handling. Separate configured pools retain independent local admission and the existing database-wide staging and committed limits. Every confirmation preserves exact current source authorization, the sealed runtime control distinction, the original production hold and lease limits and atomic ready receipts. Eight concurrent benchmark callers enter the real method and their full queue, activation and teardown latency remains measured. P03 owns the proof. P05 retains capacity, fair admission, queued and in-flight abandonment, production renewal, rollback, lost acknowledgement and exact retry cases at its authorized startup. No additional authorization.
- P03 owns this verification. Future p05 response at its authorized startup. No additional authorization.

## ESC-C007 r3 activation at revision 21

[AR13](phases/p03/docs/REVIEW.md#esc-p03-b1-ar13) passed D13 and C007 r3, resolving the owner and cancellation design findings. [P03 acknowledges](phases/p03/docs/TASK.md#esc-c007-r3-acknowledgement) the admission, settlement and contention proof. Implementation and runtime verification remain pending. No new authorization. P05 acknowledges on future startup.

## ESC-C008 / r1

State active for p03 and future p04 and p05. [D14](phases/p03/docs/logs/ESC-P03-B1-D14.txt) and the [p03 verification mapping](phases/p03/docs/TASK.md) address the ordinary export of stand-ins.

P03 owns the proof of unchanged-clone ordinary Blueprint export and empty authorized production preview. Its authenticated read of a ready P03 interactive sandbox represents each referenced local stand-in as sandbox-person- plus its 32 lowercase local principal UUID digits. This value is an export identity derived only from that exact persisted company-scoped stand-in. An equal ordinary address within the same company causes typed export conflict. Runtime addresses and the normalized frozen setup/snapshot identities keep their existing meaning. For future p04 promotion, resolve each exported alias through the current exact sandbox/source stand-in relationship and live production principal/address before rewriting bounded typed references. Report an unavailable or ambiguous mapping instead of choosing a substitute, then use the existing production preview and explicit authorized apply. Read authority, source drift, clone-only exclusions and fidelity checks stay under 04B. Future p05 retains the original two-company proof and verifies that the export, mapping and promotion preserve exact tenant/seat scope. This notice adds no scope for p04 or p05 implementation now.

## ESC-C008 r1 activation at revision 23

[AR14](phases/p03/docs/REVIEW.md#esc-p03-b1-ar14) passed D14 and the [pinned proposal](phases/p03/docs/logs/coordination-r22.txt). P03 [records its response](phases/p03/docs/TASK.md#esc-c008-r1-acknowledgement) before affected edits. The ordinary export and empty preview proofs remain pending. P04 and p05 acknowledge on authorized startup. No additional authorization.
