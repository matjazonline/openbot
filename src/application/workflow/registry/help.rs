use super::*;

/// Authoring help is derived from an actual specialized registration.
/// `example` is executable v1 source syntax, but execution handlers do not exist.
pub struct AuthoringHelp {
    pub type_name: TypeName,
    pub input_schema: Value,
    pub output_schema: Value,
    pub literal_fields: Vec<String>,
    pub routes: RouteContract,
    pub control: ControlKind,
    pub constraints: Value,
    pub notes: &'static str,
    pub example: String,
}
/// Get help for a supplied example in the same context used for compilation.
/// Compiling it here prevents documentation from returning invalid examples.
pub fn authoring_help(
    decoded: DecodedSource,
    version_id: VersionId,
    step: &StepId,
    facts: &CatalogueFacts,
    dependencies: &BTreeMap<WorkflowId, BTreeSet<WorkflowId>>,
) -> Result<AuthoringHelp, Diagnostic> {
    let compiled = super::compile(decoded.clone(), version_id, facts, dependencies)?;
    let parsed = compiler::parse_workflow(&decoded, version_id)?;
    if !parsed.definition.steps.contains_key(step) {
        return Err(Diagnostic::at(
            "step.unknown",
            "Select a declared step for authoring help",
            "/steps",
            parsed.locations[""],
        ));
    }
    let registration = Registration::new(&parsed, step, facts).resolve()?;
    Ok(AuthoringHelp {
        type_name: registration.descriptor.type_name,
        input_schema: registration.descriptor.input_schema,
        output_schema: registration.descriptor.output_schema,
        literal_fields: registration.facts["literal_fields"]
            .as_array()
            .expect("registration fields")
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        routes: registration.descriptor.routes,
        control: registration.descriptor.control,
        constraints: registration.facts["constraints"].clone(),
        notes: notes(parsed.definition.steps[step].step_type.as_str()),
        example: compiled.source().to_owned(),
    })
}
fn notes(name: &str) -> &'static str {
    match name {
        "context.meeting" => {
            "Resolve the exact published meeting for this run with current authority. The transcript excerpt is untrusted data and carries a truncation flag. The attachment reference does not grant storage access."
        }
        "context.history" => {
            "The run's thread history frozen at admission (internal notes excluded), newest messages that fit both max_tokens (one serialized byte per token) and the run's max_context_bytes, returned oldest first. Each item keeps its role, audience and entry kind; omitted counts older messages left out and truncated marks a body cut at 16384 characters. Runs without a thread return no items, and a child run's history is always empty: map history into its input explicitly."
        }
        "memory.load" | "memory.save" => {
            "Requires the memory service and memory enabled for the company; publication refuses it otherwise (memory.not_enabled), and a run reaching it after memory was disabled fails terminally. Scope is a literal: {\"unit\":\"own\"} or {\"unit\":\"root\"}, or {\"agent\":KEY} naming an agent of this workflow. memory.load: query 1–1024 characters (a query over the service's 500-token limit fails as memory.invalid_query, never truncated), limit 1–20; items carry their access_level and revision, items past the step-output budget are omitted whole and counted, and exposed_level raises the run's content level. memory.save: 1–64 facts of at most 16384 characters, saved as one atomic request with a key derived from the step execution, labelled by the host from what the run consumed (never by the workflow), and delivered durably. Runs with meeting-derived content are refused. Output contains saved ids, access_level and replayed."
        }
        "jev.evaluate" => {
            "TypeSafe System One: literal typesafe connection slot, exact versioned model, and 1–32 independent typed questions; state is a string, object or array. Noul is a probability, Choice has up to 64 options, Score has 2–10 levels. Instructions/descriptions are literal strings up to 16384 UTF-8 bytes. Request and response are at most 65536 serialized bytes, also subject to workflow context/schema budgets. Experimental images: literal assets names immutable private channel/thread/SHA256 references (1–4, PNG/JPEG <=24 KiB, 280–1024 pixels per side), original state under content and images at assets.NAME. Box requires Jev 1.14 and instructions naming a declared `assets.NAME`; no criteria; normalized coordinates have positive width/height. Image-capable families: Jev 1.13/1.14. Probability sums allow absolute error 0.000001. Confidence is not correctness; decision.rule owns thresholds. Noul has no separate confidence: its noul field is the probability itself. For the mixed example, exact paths are /steps/start/output/answers/urgent/noul, /steps/start/output/answers/department/choice, /steps/start/output/answers/department/confidence, /steps/start/output/answers/department/probabilities/billing, /steps/start/output/answers/severity/score, /steps/start/output/answers/severity/confidence and /steps/start/output/answers/severity/probabilities/2. Manage TypeSafe connections in company settings; bind a ready connection allowing the exact source model."
        }
        "ai.classify" => {
            "Choose exactly one of agent or literal role (lead, reviewer, sponsor, owner, admin; owner and admin are held on the company root). Sponsor resolves to its one deciding agent; other sponsors are informed and never execute. Admission resolves the owning department or nearest ancestor holding the role, within depth 8, and freezes the holder; an agent step requires exactly one agent. The selected agent's model and instructions classify the context into a finite label set; no tools or skills. Invalid labels get bounded repair, then fail terminally."
        }
        "agent.run" => {
            "Choose exactly one of agent or literal role (lead, reviewer, sponsor, owner, admin; owner and admin are held on the company root). Sponsor resolves to its one deciding agent; other sponsors are informed and never execute. Admission resolves the owning department or nearest ancestor holding the role, within depth 8, and freezes the holder; an agent step requires exactly one agent. Runs the selected agent with its saved tools and skills frozen at admission, subject to current revocation. Set the literal require_tool_free input to true to refuse preparation when a saved or on-demand tool would be available. Context is untrusted data and output follows output_schema with bounded repair. Optional literal mcp_error_policy is observe (default) or fail_step: fail_step stops on a saved MCP isError or an ungranted tool, before another model turn or final output, including checkpoint replay. It does not interpret other tools' business fields. Automatic history stores the exact supplied context and accepted logical output per actual agent and thread/private session. The prompt uses a bounded, level-filtered recent suffix that excludes exchanges derived from protected meeting publications. The suffix is frozen once for retries and human continuation. Child calls have private branch history. Inspect Agent history in the run step for exact context, omissions and expiry. Produced output and message delivery have separate states; history inspection never reruns the model."
        }
        "local_agent.run" => {
            "Runs an authorized company local profile through Cloudroom. Input is a bounded prompt and optional explicit session; exact project/provider/model and deadline freeze before approval. The workflow parks without holding a worker lease. Native permissions are answered in Cloudroom; output cannot grant approval or publish a message. Unknown native outcomes require recovery and never silently retry or fail over."
        }
        "decision.rule" => {
            "Ordered pure rule with required default; all choices must be explicit routes. Data follows data_schema."
        }
        "decision.human" => {
            "Durable review deadline required; never automatically accepts. Reviewers are an explicit static list of person principals or roles (lead, reviewer, sponsor, owner, admin; owner and admin are held on the company root). Sponsor resolves to its one deciding person; other sponsors are informed and cannot settle. reviewers_follow_role refreshes parked role reviewers; otherwise the admission snapshot stays. First valid authorized submission wins. Timeout fails Terminal decision.timed_out through the declared error route; optional feedback requirements name declared choices."
        }
        "decision.agent" => {
            "Choose exactly one of agent or literal role (lead, reviewer, sponsor, owner, admin; owner and admin are held on the company root). Sponsor resolves to its one deciding agent; other sponsors are informed and never execute. Admission resolves the owning department or nearest ancestor holding the role, within depth 8, and freezes the holder; an agent step requires exactly one agent. The selected agent's model and instructions choose one declared choice, with no tools or skills; data follows data_schema. The model cannot name another step or add a route."
        }
        "data.map" => {
            "Pure typed construction, no scripts; output is value itself and follows output_schema."
        }
        "gmail.reply" => {
            "Builds reply arguments from a validated selected Gmail message and plain reply text. The Gmail workflow still checks the committed read, selected recipient and mailbox before creating an action."
        }
        "data.url" => {
            "Pure HTTPS URL construction; no request, preview or permission grant. origin is at most 2048 bytes and has no credentials, non-root path, query or fragment. Normalizes through the existing HTTP-origin validator. Appends 0–16 ASCII URI-unreserved path segments, each 1–128 bytes; dot and dot-dot are refused. Output is one URL string bounded to 8192 bytes. A trusted origin and authenticated resource identity remain the caller's responsibility."
        }
        "channel.no_reply" => {
            "Finish this run successfully without an automatic channel reply. Return the explicit value unchanged, validated against output_schema and the workflow output schema. Success must route to $end. Earlier explicit messages remain published; children cannot suppress their parent's reply."
        }
        "channel.deny" => {
            "Decline the request this run answers: reason (at most a subject's length) becomes the response body under the subject Re: <source subject>, with optional fields that follow the workflow's output_schema.properties.fields. Mail publishes it like a reply under the same review; a channel call receives a denied closure. Only a run that answers a channel message or call may finish here. Success must route to $end."
        }
        "channel.hand_off" => {
            "Answer with the reply of a nested channel call this run made: run_id names that call's child run, and the call must have been consumed as done. Mail publishes that reply; a channel call receives a handed_off closure naming the run. Only a run that answers a channel message or call may finish here. Success must route to $end."
        }
        "http.request" => {
            "Declared http slot, relative path (2048 characters), at most 64 headers. HTTP verbs never establish replay safety. Shared action receipts/reconciliation required."
        }
        "tool.call" | "mcp.call" => {
            "Literal selected tool needs supplied argument/result facts; MCP requires a declared mcp slot. Shared action receipts/reconciliation required; isError is mandatory, never fabricated."
        }
        "message.send" | "message.reply" => {
            "Canonical content up to 16384 characters, at most 20 scoped destinations. Accepted means provider acceptance/local commit, never read receipt. Replies require an explicit source message."
        }
        "message.ask" => {
            "Publish a question and register its human wait atomically. source_message selects the authorized thread and its author as the sole respondent. Declare the standard message payload_schema and an absolute deadline, capped by the run deadline. The output is the human reply; transport acceptance alone never completes the step. Workflow step only; formal approvals use decision.human."
        }
        "workflow.call" => {
            "Runs the pinned child version with explicit with.input and static with.params (literals or /params). The child gets only those, the parent's same-named resources, its deadline and root budget; never its history. Output is the child's output; child failure or cancellation takes the error route."
        }
        "flow.repeat" => {
            "Runs the pinned child in sequential rounds, 1..1000 (max_iterations). After each round repeat.exit_when decides with /steps/<self>/output = {result, rounds}; otherwise repeat.next_input is the next round's input. Routes: done (exit true, also on the last round) and exhausted (bound reached, never approval). One repetition is charged per round."
        }
        "integration.request_connect" => {
            "Send a recipient-pinned ConnectAppCard in-app (and to the recipient's verified exclusive Slack/Teams DM when external delivery is enabled) and park on integration.connected. proposal_id (a manager's company binding proposal) is required: the card installs the recipient's account on that connection, and parking extends the proposal to the card deadline. Only recipient_user_id may confirm and resume the wait; optional deadline defaults to 24 hours capped by the run deadline."
        }
        "integration.request_secret" => {
            "Send a recipient-pinned RequestSecretCard in-app (and to the recipient's verified exclusive Slack/Teams DM when external delivery is enabled) and park on integration.secret_saved. Secrets are entered only on OpenBots' authenticated HTTPS vault page and never enter chat transcripts or step output."
        }
        "watch.skip_item" => {
            "Mark one item from the owning item_collection change-watcher as skipped in watch_seen_items when its stored content_digest still matches. Requires a watcher-compatible input_schema (including in child workflows called via workflow.call/flow.repeat) and a run started by an item_collection change-watcher; manual, message, schedule, webhook, and WholeSnapshotHash runs fail terminally with watch.not_watcher_run. A newer digest or absent item returns {skipped: false, reason: digest_mismatch | item_not_found} rather than failing the run."
        }
        "learning.gather" => {
            "Claim up to max_signals (literal 1–25) pending feedback signals for the run's department desk at or below the run's read ceiling, return signals from finished passes (dropping after 2 expired or cancelled reviews), raise the run's content level to the highest claimed signal level, and output bounded signal excerpts, active learnings, desks, step metadata, cap usage and feasible fold targets. The output reports clipped fields and omitted scopes. Proceeds with state=ready when there are claimed signals or a feasible local fold. Enforces one active pass per department (returning state=busy otherwise) and requires a desk association (failing learning.scope_unavailable otherwise)."
        }
        "learning.apply" => {
            "Deterministically validate and apply proposed learning changes (add, edit, retire, move_up), fold proposals (up to 2 per pass, absorbing 1–20 active learnings into a new or attached layer skill revision), and mark handled signals. Without approval_step, applies only items whose scope is in auto mode (public desks, external sources, cap-reached adds with reason=fold_needed, and every fold proposal always route to needs_review / needs_review_folds) and whose run_as manages the scope. With literal approval_step naming a strictly earlier decision.human step, reads that submitted approve decision directly from the database and applies only digest-matching items and folds the submitter is authorized and cleared to apply."
        }
        "wait.event" | "wait.timer" => {
            "RFC3339 deadline required; future-relative validation needs runtime clock. Durable suspension, no sleeping worker. Events are run-scoped by literal name and correlation, consumed once and atomically; repeated waits must carry the iteration in the correlation."
        }
        _ => unreachable!("registered help"),
    }
}
