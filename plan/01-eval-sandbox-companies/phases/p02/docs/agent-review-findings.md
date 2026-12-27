# ESC p02 independent findings

No backward compatibility. We will reset the database when needed.

## ESC-P02-B1-AR1 shared context

Both findings originate in [D1](logs/ESC-P02-B1-D1.txt), before any p02 implementation. Date 2026-12-26. Workflow implement-astra-reviewed-2-3, p02 B1 architecture review by B /root/reviewer 01a2b252-5bc6-7563-8dbb-efd4ceb17293, gpt-6.3-astra/high. [Task](TASK.md#d1-verification-contracts), [review](REVIEW.md#esc-p02-b1-ar1), [round note](agent-review-notes.md#esc-p02-b1-ar1), [inventory](logs/ESC-P02-B1-D1-inventory.txt), [coordination r7](logs/coordination-r7.txt) ESC-C001 r2. Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot main, start/base/HEAD e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, accepted p01 source 0506cc9fef1a646cb377bb5405ed9758f5455baa7813410f1e71eb1b85534f82, ESC-P02-B1-D1 SHA-256 452bbe75612bb5d7363cfdebf1b9bdc49bed1344fc43ad52c721c4b3cae23818.

## ESC-P02-B1-F1

[ESC-P02-B1-AR1](#esc-p02-b1-ar1-shared-context) · actionable · high · concurrency and verification. Open 2026-12-26.

D1.5 line 47 serializes claimants and counts live leases plus active or cancelling turns from a fresh statement snapshot. Admission retains the existing row fence and does not serialize with this count. In src/adapters/persistence/workflow/admission.rs:139–290,310–397 the room branch calls room_turns.rs:655–719 to lock an unexpired lease. Then room_turns.rs:723–750 promotes it to active in that transaction. The init guard at migrations/20260817000000_init_schema.sql:23565–23598 permits this promotion. The lease may expire before the transaction commits.

Take three active sandbox turns and one leased turn from that source. Hold its valid admission open after promotion. After the lease deadline, another claimant still sees the prior, expired version of that fourth row. It can skip that locked row and claim a different ready thread. On both commits the sandbox owns five slots, violating D1's four-slot limit and group 02B.4. A final deadline check before promotion still permits this interleaving across commit.

Required for the gate is an explicit ownership rule preventing double allocation across expiry and uncommitted activation, including recovery when the holder aborts, with consistent lock order. Map a real two-connection admission versus claim test to this interleaving, checking combined leased and active counts on both outcomes, continued production progress and eventual reclaim. The general simultaneous claimant test alone misses the transition.

Instruction lesson for lease changes under src/adapters/persistence/AGENTS.md and the root competing-claimant rule. When a temporary lease can become a durable seat, include a race paused between transition and commit in the verification plan. This is a candidate for this protocol only.

## ESC-P02-B1-F2

[ESC-P02-B1-AR1](#esc-p02-b1-ar1-shared-context) · actionable · high · persisted authorization and verification. Open 2026-12-26.

D1.3 lines 25–29 defines the controller, stand-in decision identity and a receipt-backed run authority. It leaves the binding's simulated run-as identity unresolved through the required automatic reply, room and cross-desk execution paths. Group 01B separates real operators from the simulated seats, and 03A rewrites the binding run-as to a stand-in. The existing schema requires channel_reply_contexts.actor_id and workflow_channel_calls.run_as_user_id to reference users (init SQL:13557,23084). It copies a binding user into the reply snapshot at 13668–13675 and enforces the binding, run and context actor equalities at 13717,13769,13790,23141. The runtime checks membership_of(discussion.actor_user_id, ...) at src/adapters/persistence/workflow/room_turns.rs:655–719. Stand-ins have no user, and the p01 predicate at init SQL:1021–1048 excludes every eval_attempt.

Reproduction to map in TASK. Authorize a valid controller injection to a desk bound to a different simulated person. Let the run call another desk with another stand-in as run-as, and exercise an actual room turn in an attempt. A stand-in UUID cannot satisfy these user keys and checks. Substitution of a real operator would confer the wrong role and clearance, and cannot authorize the attempt. A receipt proving controller authority alone does not identify or authorize the destination binding's simulated principal.

Required for the gate is a persistent identity and authority decision across those concrete consumers, including the p03 binding contract, current seat and clearance, ownership consistency and replay. Retain the production constraints. Map successful execution in both kinds plus rejection of swapped or foreign seats, with distinct controller and run-as readback and production controls. The current matrix tests dual identity for decisions and replies but never distinguishes the controller from multiple execution seats in a real continuation.

Instruction lesson for cross-phase authorization changes. Trace each actor through the schema's actual identity domain and a production continuation before treating a new receipt as sufficient. ESC-C001 r2 and group 01B establish why the distinction is required here.

## ESC-P02-B1-AR2 dispositions

2026-12-26. [Round note](agent-review-notes.md#esc-p02-b1-ar2), [review](REVIEW.md#esc-p02-b1-ar2), [D2](logs/ESC-P02-B1-D2.txt) SHA-256 6d75a079a15ac112e427a491a72d0091c25d267e739ac1e79f53333e8708f432, [TASK](TASK.md#esc-p02-b1-ar2), [r8](logs/coordination-r8.txt) and [checks](logs/ESC-P02-B1-AR2-check.txt). Same reviewer, worktree, base and accepted source as AR1. These dispositions resolve the architecture findings only. Actual implementation proof remains required.

- [ESC-P02-B1-F1](#esc-p02-b1-f1) fixed in D2.1. Counting every committed owned queued row through expiry charges the old visible version during a locked activation. Commit retains the same reservation as active. Rollback leaves a fenced, expirable holder. A bounded skipped-lock sweep under the same allocation gate can reclaim it only when unlocked. The mapped admission barrier test covers both outcomes, actual deadline passage, stale generation, production progress and subsequent reclaim.
- [ESC-P02-B1-F2](#esc-p02-b1-f2) fixed in D2.2–3. Binding, context, run, child and room now have explicit disjoint execution identity arms and a same-tenant principal witness. Current seat, tenure and content authorization remain distinct from receipt controller and message author throughout execution and replay. Mapped cases separate the controller, initiating author and two destination seats in both sandbox kinds, including attempted substitutions, authority loss, stricter seat clearance and production controls. The p03 producer/consumer obligations in proposed ESC-C002 r1 agree with the revision.

## ESC-P02-B1-AR3 dispositions

2026-12-26. [D3](logs/ESC-P02-B1-D3.txt), [round note](agent-review-notes.md#esc-p02-b1-ar3) and [review](REVIEW.md#esc-p02-b1-ar3). No new finding or reopened disposition. D3 resolves the creator authorization gap identified by A after AR2, before dependent changes. [ESC-P02-B1-F2](#esc-p02-b1-f2) concerned runtime seats. The setup writer supplies the distinct creation authority to persist those seats while the target remains unavailable to ordinary editors. F1 is unaffected. Actual caller and constraint evidence remains due at implementation review.

## ESC-P02-B1-AR4 dispositions

2026-12-26. [D4](logs/ESC-P02-B1-D4.txt), [round note](agent-review-notes.md#esc-p02-b1-ar4), [review](REVIEW.md#esc-p02-b1-ar4). No new architectural finding. [F2](#esc-p02-b1-f2) remains resolved at the design level. D4 extends the typed local execution model to two additional consumers identified by the first real [runtime failures](logs/p02-focused-current-tests.txt). Neither worker replay nor disposition of those runtime failures is credited by this architecture gate.

## ESC-P02-B1-R1 shared context

2026-12-27. Workflow implement-astra-reviewed-2-3, p02 B1 whole implementation review. B /root/reviewer 01a2b252-5bc6-7563-8dbb-efd4ceb17293, gpt-6.3-astra/high. [Task](TASK.md#r1-implementation-evidence), [review](REVIEW.md#esc-p02-b1-r1), [round note](agent-review-notes.md#esc-p02-b1-r1), [manifest](logs/ESC-P02-B1-R1.evidence.json), [r12](logs/coordination-r12.txt). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot main, phase start e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, base/HEAD 10898718dcbe001edb5068faa6d5cd0078f10b57, [reviewed source](logs/ESC-P02-B1-R1.snapshot.txt) 7550ce507679e9484eee7dc2d3aefacb706381763f2d84aee93c1a53d039f7f5. Findings below are implementation or verification issues against D1–D4.

## ESC-P02-B1-F3

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · outbound boundary. Open 2026-12-27.

In scripts/sandbox-egress-boundary.py:11–29,40–53, the scanner omits a normal reqwest client constructor and discards all text after the first inline test module. [Independent isolated check](logs/ESC-P02-B1-R1-B-boundary.txt) used the actual script with an empty inventory and a new src/file.rs. The ordinary reqwest::Client::new() positive detection failed the gate as expected. Changing that expression to reqwest::Client::default() or placing the original function after an inline test module passed with zero anchors. The latter is compiled production code. These cases defeat 02B.5 and D1.6 even in a new file.

Require classification for those forms, limit test exclusions to the actual test items, and replay both fixtures through the real check and permanent CI self-test. Preserve current inventory and missing-rg behavior. Instruction lesson for boundary scripts. Include a production statement after test-only code in negative fixtures whenever the scanner excludes test modules.

## ESC-P02-B1-F4

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · durable schedule recovery. Open 2026-12-27.

src/infra/workflow/services.rs:50–64 discards the materializer outcome after reserving the named fire. A queue-full deferral in src/application/workflow/schedule_admission.rs:215–245 calls hold_occurrence at src/adapters/persistence/workflow/schedules.rs:1222–1237, returning the occurrence to pending. A worker interruption before settlement can also leave an expired materializing claim. The worker's only recovery scan at schedules.rs:965–970 excludes every sandbox. The sweep at :851–888 sees only exhausted leases. The single-occurrence path at :992–1022 can recover a command if a client later resubmits that exact key after the retry deadline. The UI renders a fresh key on each form at src/adapters/http/pages/schedules.rs:254–268. A normal successful response can thus leave the user's only fire permanently pending even after capacity returns.

Preserve exclusion from ordinary time-based capture and claim. Provide the D1.3 fenced continuation for existing control-owned occurrences. Prove a blocked admission then restored capacity, and an interrupted lease, both progress to one run without another browser submission. Verify unchanged recurrence and concurrent replay. The current [passing schedule case](logs/ESC-P02-B1-R1-B-tests.txt) at workflow/sandbox_learning_tests.rs:355–365 explicitly invokes the client twice after reservation and stops the worker. Instruction lesson for durable controls. Check the owner that resumes an accepted deferred command after the initiating request has ended.

## ESC-P02-B1-F5

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · reviewer scope. Open 2026-12-27.

The sandbox arm of migrations/20260817000000_init_schema.sql:18944–18952 checks only same-company mapping and run existence. src/adapters/persistence/workflow/decisions.rs:813–845 uses it when parking. sandbox_decision.rs:90–97,130–172,296–321 checks the retained reviewer, current root membership and clearance, and verifies the execution seat. It never checks a non-learning reviewer's own current desk/direct-thread visibility. The execution seat can remain valid when the reviewer loses access. The production branch at init SQL:18922–18946 checks the actual subject's access. D1.3 requires the simulated reviewer's current association and D2 keeps the controller separate.

Use distinct simulated reviewer and run-as identities on a restricted desk. Park a business decision, withdraw only the reviewer's view access while retaining root tenure, decision assignment and sufficient level, then submit through the actual operator or attempt control. Current predicates still allow this decision. Require current local reviewer scope at selection and settlement, and cover that refusal plus an authorized control, including no decision, audit receipt or successor on denial. Preserve the production viewer checks. Instruction lesson for dual identity. Vary reviewer access independently of run-as and controller authorization.

## ESC-P02-B1-F6

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · independent destination policy. Open 2026-12-27.

02A.2, the group 02 exit criterion and D1.1 require an independent destination wall for business clients, including discovery, refresh and reentry. In src/adapters/persistence/workflow/mcp.rs:499,531–538 the only MCP-specific denial check follows unconditional live credential authorization on the same immutable company. In src/application/use_cases/mcp.rs:450–474, ordinary admin refresh goes from the credential lookup directly to a client taking the endpoint and token. Integration discovery in src/adapters/persistence/mcp/discovery.rs:81–124 reaches a gateway via the host configuration check. Neither discovery path supplies the company's deny-all decision at the client boundary. Trail's production policy search located company-derived policy for native HTTP in src/adapters/workflow_http/mod.rs:136–145. It found no comparable MCP destination selection for either discovery path.

The existing credential and dispatcher checks protect these paths in current tests. This is a missing required layer. I did not observe a live sandbox send. Require company-derived policy at the remaining business client and session boundaries, including admin discovery, integration use and cached reuse. Exercise the policy independently with counted resolution or construction and warm-session entry for each company kind, and verify production still reaches the approved sink. The current native interception test returns before this boundary. Instruction lesson for layered controls. Identify the mechanism exercised by each zero-hit check separately.

## ESC-P02-B1-F7

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · integration fixture selection. Open 2026-12-27.

D1.4 and 02B.1 cover integration-backed tools alongside native HTTP and MCP. src/adapters/persistence/workflow/sandbox_dispatch.rs:25–40 selects the Integration arm only if context.integration is set. In http_runtime.rs:100,224–237,282–294,338–345 that field starts empty and sandbox requests return after checking metadata. mcp_runtime.rs:42,83–99,148–154,169–181 uses the same initial context and also returns early. No sandbox metadata check supplies an integration classification. An authorized Integration fixture for this invocation is ignored because sandbox_dispatch.rs:209–233 matches kind as well as key. The attempt is recorded as native HTTP or MCP and reports sandbox_no_fixture even on the intended integration match.

src/adapters/persistence/workflow/http_tests.rs:195–245 calls the live grant guard on a native request and attaches an Http fixture. vault_tests/authority.rs:4–47 tests sandbox grant storage rejection and production invocation. Neither drives an integration-backed sandbox selection. Require an actual integration operation through the normal step and tool dispatch paths with a faithful tenant-local classification, matched and missing fixtures, captured kind and replay, and counted no credential or wire activity. Keep live grant refusal intact. Instruction lesson for dispatch contracts. Check that the ordinary producer emits every distinct match category advertised by the fixture port.

## ESC-P02-B1-F8

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · production progress during sandbox cleanup. Open 2026-12-27.

src/adapters/persistence/workflow/room_turns.rs:175–225 commits the production page and then awaits the sandbox pass whenever the page has spare room. A failure at any later statement or commit discards the production result. Specifically, release_expired_sandbox_turns at lines 149–171 fails an exhausted turn. The deferred room_discussions_close trigger at migrations/20260817000000_init_schema.sql:23957–23969 then updates its discussion at commit. A lock on that open discussion can block commit even when SKIP LOCKED acquired its final turn immediately. A timeout returns Err. src/application/workflow/room_turns.rs:228–242 then processes none of the already committed production turns. Waiting past the lease also loses the production admission opportunity. The same discard on a sandbox pass error follows autocommitted production message claims in persistence/workflow/message_intents.rs:297–335. This affects 02B.4 and D2.1's production-first rule.

Replay with one eligible production turn and an expired final-attempt sandbox turn on a different open discussion. Hold just the sandbox discussion row externally, observe production progress while it is held and verify eventual sandbox settlement and slot accounting on release. Also force a sandbox pass error after production allocation on both queues. Require prompt handoff of the committed production generation without losing attempts and a visible sandbox failure. The successful busy-gate and in-flight activation cases cover different locks. Instruction lesson for concurrency reviews. Trace deferred trigger writes through commit and the caller that receives an earlier committed lease.

## ESC-P02-B1-F9

[ESC-P02-B1-R1](#esc-p02-b1-r1-shared-context) · actionable · high · polling verification. Open 2026-12-27.

The [R1 map](TASK.md#r1-implementation-evidence) credits an actual bounded polling sequence while sandbox sources are saturated. src/adapters/persistence/workflow/sandbox_room_fairness_tests.rs:439–535 uses direct claim_io with the five known job keys. That does prove concurrent capacity, including a distinct source. But finish_run at lines 538–612 directly queries only the desired run's due job, constructs a PollCandidate and calls process. This skips the real worker's poll_fair at src/application/workflow/worker.rs:92 and the new saturated sticky demand deletion and source filtering in persistence/workflow/fair_polling.rs:24–44,71–112. The production-only fairness suite and capacity_tests.rs:301–316 using false and an empty bucket array cannot exercise those sandbox branches. My focused execution reproduced the green result with those limitations.

Group 02B.4 and D1.5 explicitly cover production progress in poll rotation across many sibling sandbox companies. Exercise the real polling loop with enough retained eligible sandbox companies to hide a production page if filtering is wrong, a live saturated source and a worker with a sticky demand on that source. Require bounded discovery and completion of production work, stale demand handling and maintained per-source and global bounds. Distinguish full global sandbox capacity from a single saturated source and update the evidence map. Instruction lesson for poll tests. A targeted process call demonstrates execution after selection. A selection fairness claim requires observation through the actual selector.

### ESC-P02-B1-R1 dispositions

F3–F9 remain open. R1 introduced no further architecture change. AR1 F1's admission-versus-expiry race and F2's typed run seat have direct R1 evidence. F8 is a separate commit and handoff scenario. F5 concerns reviewer visibility independently of the run seat.

## ESC-P02-B1-AR5 disposition

2026-12-27. [AR5 note](agent-review-notes.md#esc-p02-b1-ar5), [review](REVIEW.md#esc-p02-b1-ar5), [D5](logs/ESC-P02-B1-D5.txt) cb4d3778e8e39e37470f3185d41c6bf032eaaba604a825e2a8a6036f08fdd834. PASS on the architecture correction for [F8](#esc-p02-b1-f8). Sandbox-only limits through deferred commit, production lease preservation, failure visibility and unchanged atomic reservation accounting cover the reported interaction. F8 remains open for R2 worker and competing-transaction proof. No new finding or change to other R1 dispositions.

## ESC-P02-B1-AR6 disposition

2026-12-27. [AR6 note](agent-review-notes.md#esc-p02-b1-ar6), [review](REVIEW.md#esc-p02-b1-ar6), [D6](logs/ESC-P02-B1-D6.txt) 33b102869a8307463d59d4749c014f97ac6f93d9723fb544de01e22338441380. PASS on the architecture correction for [F7](#esc-p02-b1-f7) and proposed ESC-C004 r1. The inert marker preserves classification independently of live grants. F7 remains open for R2 storage and actual step and agent dispatch replay. Reserved MCP origin installation remains an original p03 obligation as detailed in the note. No new p02 finding or change to other R1 dispositions.

## ESC-P02-B1-R2 dispositions

2026-12-27. Workflow implement-astra-reviewed-2-3, p02 B1 correction recheck by B /root/reviewer 01a2b252-5bc6-7563-8dbb-efd4ceb17293, gpt-6.3-astra/high. [Task](TASK.md#r2-implementation-evidence-and-correction-mapping), [review](REVIEW.md#esc-p02-b1-r2), [note](agent-review-notes.md#esc-p02-b1-r2), [manifest](logs/ESC-P02-B1-R2.evidence.json), [r14](logs/coordination-r14.txt). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot main. Phase start e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, base and HEAD 10898718dcbe001edb5068faa6d5cd0078f10b57, [R2 snapshot](logs/ESC-P02-B1-R2.snapshot.txt) 79b73712685edeb9a59c4886b618442050cc1eedba7834aa26787495aba6e6b2. The following updates refer to that artifact, the [independent tests](logs/ESC-P02-B1-R2-B-tests.txt) and D1–D6.

### ESC-P02-B1-F3 recheck

[Original F3](#esc-p02-b1-f3) remains actionable, high, partly corrected. [Independent static fixtures](logs/ESC-P02-B1-R2-B-boundary.txt) confirm both original constructor cases now fail as required, and the permanent self-test passes. However scripts/sandbox-egress-boundary.py:13–27 names UdpSocket while omitting its ordinary bind constructor and send_to entry. A new unclassified production file using std::net::UdpSocket::bind followed by send_to passed with zero anchors under an empty registry. Only the scanner ran, with no socket activity. This is a direct UDP site within D1.6 and 02B.5. R1's auxiliary probe also printed a zero-anchor UDP result. I missed that signal when describing the original two reproductions.

Require coverage of the actual UDP constructor and outbound entry forms for standard and async sockets, including a permanent regression through the real inventory gate. Keep the existing cfg tests and dependency checks. Guidance for each listed network family is to exercise a normal constructor and wire operation in a clean fixture and account for every zero-anchor result.

### ESC-P02-B1-F6 recheck

[Original F6](#esc-p02-b1-f6) remains actionable, high, partly corrected. The new company-specific MCP policy in persistence/mcp.rs:16–28 is called on admin refresh, integration discovery and reentry, watcher preparation and native cold and warm execution. Checked the destination-only probes and production calls in workflow/mcp_tests.rs and application/workflow/mcp_runtime.rs:419–478. Those MCP paths address the reported MCP omission.

D1.1 and 02A.2 also require the independent HTTP destination wall across integration clients and dry runs. In src/adapters/integrations/workflow_dispatch.rs:56–112 a live HTTP integration uses gateway.execute_http. It bypasses the native HTTP invoke policy at adapters/workflow_http/mod.rs:134–145. The current authority in persistence/workflow/integration_authority.rs:323–335 only applies a destination check for MCP. Integration execution builds the client with the shared policy in adapters/integrations/execution/http.rs:71–92. The new workflow/http_tests.rs:203–209 exercises the native policy explicitly. The integration fixture stops at interception, and neither case exercises destination denial on the integration transport.

Another affected reader is adapters/workflow_change_watch.rs:77–88,310–367. fetch_dry_run uses the default LiveCompanyExecutionPolicy which returns true for every ID at application/workflow/trigger_admission.rs:227–236. Its public adapter can load a retained watcher via persistence/workflow/change_watch_fetch.rs:403–429. finish_http_on at lines 708–811 lacks the MCP counterpart's tenant policy. It can read the envelope table and prepare even a credential-free HTTP target before the shared HTTP client resolves the origin. The ordinary trigger admin wrapper at triggers_admin/dry_run.rs:135 checks credentials, and leased claims filter production. I observed no external business send via these protected entry points. They do not establish the requested independent destination layer.

Require the trusted company to determine destination eligibility independently on integration HTTP and owned watcher HTTP, including the dry-run reader before credentials or DNS. Prove denial through those actual boundaries with counted clients, including retained keyless metadata, and keep production integration and watcher controls live. The R1 description highlighted MCP but also required the remaining business boundaries. The durable lesson is to trace both protocol arms of each gateway and test the actual caller of a shared client.

### ESC-P02-B1-F4 recheck

[Original F4](#esc-p02-b1-f4) fixed. The worker at application/workflow/schedule_admission.rs:474–518 claims receipt-owned work separately. Persistence workflow/schedules.rs:992–1032 ties recovery to the current control, tenant, schedule, target, key and eligible occurrence. sandbox_learning_tests.rs:381–482 verifies actual held and expired cases without additional client commands, unchanged recurrence, one run per key and a stale generation.

### ESC-P02-B1-F5 recheck

[Original F5](#esc-p02-b1-f5) fixed. The SQL reviewer selector at init:18945–18983 now checks the actual local association including room roster and membership. decisions.rs:813–845 uses it at selection, and sandbox_decision.rs:296–323 requires it at submission. The mounted test in sandbox_reviewer_tests.rs:96–162 removes only the distinct reviewer's grant, asserts denial without mutation, restores the grant and observes one successful outcome with concurrent replay. Learning and attempt controls remain covered.

### ESC-P02-B1-F7 recheck

[Original F7](#esc-p02-b1-f7) fixed for p02. Init:25805–25829 enforces the inert marker, forbids sandbox live grant references and preserves marker identity. Checked actual step, workflow-tool and agent branches in http_runtime.rs and mcp_runtime.rs and frozen selection in sandbox_dispatch.rs:24–52. The integration HTTP and MCP checks and sandbox_binding_setup_tests.rs:128–498 use the actual prepared intent and repeat dispatch, then observe one durable typed effect and a checkpoint with the expected result. The seed and fixture adapter do not prove installation. ESC-C003/C004/C005 r1 retain p03 duties.

### ESC-P02-B1-F8 recheck

[Original F8](#esc-p02-b1-f8) fixed. Checked workflow/persistence_bound.rs:20–39, room_turns.rs:175–215,398–429 and message_intents.rs:297–331,575–611 against D5. Production results survive sandbox transaction failure, conversion precedes commit, and sandbox rows are handed back only on success. sandbox_room_fairness_tests.rs:275–477 observes the actual deferred lock error with only the discussion held and the forced errors in both paths. It checks unchanged charge, generation, one production attempt and subsequent clean recovery. The prior D2 race also passed.

### ESC-P02-B1-F9 recheck

[Original F9](#esc-p02-b1-f9) fixed. sandbox_room_fairness_tests.rs:752–974 uses the real poll selector and WorkflowWorker.run with a one-item page, valid held demand and distinct source and global saturation. The worker observes production success within the timeout with no remaining sticky demand, no blocked company visit and the expected live jobs. This extends the direct claim and in-flight activation cases.

## ESC-P02-B1-R3 dispositions

2026-12-27. Workflow implement-astra-reviewed-2-3, p02 B1 correction recheck by B /root/reviewer 01a2b252-5bc6-7563-8dbb-efd4ceb17293, gpt-6.3-astra/high. [Task](TASK.md#r3-implementation-evidence-and-correction-mapping), [review](REVIEW.md#esc-p02-b1-r3), [note](agent-review-notes.md#esc-p02-b1-r3), [manifest](logs/ESC-P02-B1-R3.evidence.json), [r14](logs/coordination-r14.txt). Worktree /Volumes/ssd1tb/dev/orca-workspaces/openbot/openbot main. Phase start e1c8c8e87a8610fba2ec2aa9710a1ff2b1847418, base and HEAD 10898718dcbe001edb5068faa6d5cd0078f10b57, [R3 snapshot](logs/ESC-P02-B1-R3.snapshot.txt) 7c71867a33654d7c137eea8d0ec7d7fdb4161f6f2959a8f12d4c1ad6e67a152e.

### ESC-P02-B1-F3 R3 resolution

[Original F3](#esc-p02-b1-f3) fixed, including the [R2 UDP gap](#esc-p02-b1-f3-recheck). Checked scripts/sandbox-egress-boundary.py:22–27 and scripts/tests/sandbox-egress-boundary.sh:24–37,73–114. [Independent execution](logs/ESC-P02-B1-R3-B-boundary.txt) of the real inventory and permanent tests passed at 78 production anchors. The exact R2 standard UDP constructor and send fixture failed classification with both expected anchors. A separate Tokio bind and try_send_to fixture failed with both anchors. The default-client and trailing-production cases remain detected. The permanent self-test also fails a new send in an already classified file. This is static inventory evidence, with runtime policy verified separately.

### ESC-P02-B1-F6 R3 resolution

[Original F6](#esc-p02-b1-f6) fixed, including the [R2 HTTP and watcher gap](#esc-p02-b1-f6-recheck). Persistence company/sandbox.rs:80–103 checks the immutable tenant and applies the deny-all scope before credentials. Workflow integration_authority.rs:323–335,533–555 enforces it in initial preparation and the gateway callback. change_watch_fetch.rs:454–475,616–656 enforces it in the retained authority and leased or dry-run preparation before any transport selection. The HTTP post-DNS read also uses this reader. The shared scope guard preserves production endpoint and credential checks. The MCP-specific helper retains its refusal shape.

[Independent cases](logs/ESC-P02-B1-R3-B-tests.txt) reached both sandbox kinds with real retained watcher lease and keyless metadata under the default fetcher. The exact destination refusal precedes credential lookup and the counted peer receives one production request only. Checked the normal integration intent and the test-only retained callback in workflow/http_tests.rs:277–289, integration_authority.rs:405–428 and vault_tests/wire.rs:11–99. The callback injects an inconsistent retained scope deliberately to distinguish destination denial from live authorization. The direct original callback check observes the destination error. The gateway reports denial with zero transport preparations or calls. Live integration and watcher controls pass. R2's F4, F5, F7, F8 and F9 resolutions stand. No open acceptance-blocking findings.
