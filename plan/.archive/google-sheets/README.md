# Named Google Sheets in OpenBot workflows

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Status · archived 26 December 2026

All five phases passed review. The implementation shipped in `6e7ea4d4`, followed by result
validation and rerun safeguards in `ecd4eeb1`. Both reached main in `0bc7606b`. All 29 Sheets
tests passed on that revision, including the two-file journey, refused targets with zero
dispatches and reconciliation after a lost append response.

Live Google verification remains pending because a disposable account and credentials were
unavailable. The [verification summary](COORDINATION.md) records the local checks and wider
suite failures. The original phase records and detailed logs remain in Git at `6e7ea4d4`.

## Design

A workflow author names one or more existing spreadsheets in YAML and chooses a name at each
step. Sales can append a lead today and Finance can read that row in a different workflow
tomorrow. Both use the Google account that owns the private file. The owner keeps Google sharing
set to **Restricted** with only themselves listed. Department members get precisely the operations
OpenBot authorizes through the connection. They can see data returned to them by workflows even
when they cannot open the file in Google.

## What the author writes

Extend the existing [workflow v1 resource and MCP syntax](../../../docs/workflow-language-v1.md).
These are proposed examples with synthetic file IDs. The current parser accepts only `slot`,
`kind` and `contract` on a resource. The new `spreadsheets` map belongs to the MCP slot.
Its keys are local document names and its values are literal Google spreadsheet IDs. Copy the
ID between `/d/` and `/edit` in the Google URL. A tab's numeric `gid` identifies something else.

### One document

This complete example appends one row to the named file. The caller supplies only the row data.
The action receipt is the final step output. Supply an empty parameter object at binding time.

```yaml
format_version: 1
workflow_id: 38739d76-5ebc-4c0d-a3a6-38aa3e29928a
input_schema:
  type: object
  properties:
    lead_id: {type: string, minLength: 1, maxLength: 64}
    company: {type: string, minLength: 1, maxLength: 200}
  required: [lead_id, company]
  additionalProperties: false
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: sales
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      "Sales leads": "1ExampleLeads_AaBbCcDdEeFf0123456789"
entry: save_lead
steps:
  save_lead:
    type: mcp.call
    with:
      connection: {literal: sales}
      spreadsheet: {literal: "Sales leads"}
      tool: {literal: append_values}
      arguments:
        object:
          range: {literal: "Leads!A:B"}
          values:
            array:
              - array:
                  - {ref: /input/lead_id}
                  - {ref: /input/company}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 65536}
```

### Two documents in one workflow

This second workflow reads the first file by the same ID under a different local name, then
appends the report ID to a second file. Both files can have a tab called `Leads` or even the
same Google title. Each step resolves exactly one target. The example records a successful
read, including an empty range. For a transfer of actual cell values, validate and map the
read's structured result before writing it to a destination.

```yaml
format_version: 1
workflow_id: ed309746-dc0d-437c-9c2a-0b01063b2bd0
input_schema:
  type: object
  properties:
    report_id: {type: string, minLength: 1, maxLength: 64}
  required: [report_id]
  additionalProperties: false
parameter_schema: {type: object, additionalProperties: false}
output_schema: true
resources:
  - slot: reporting
    kind: mcp
    contract: google-sheets-v1
    spreadsheets:
      source: "1ExampleLeads_AaBbCcDdEeFf0123456789"
      "Report log": "1ExampleReports_XxYyZz9876543210"
entry: read_leads
steps:
  read_leads:
    type: mcp.call
    with:
      connection: {literal: reporting}
      spreadsheet: {literal: source}
      tool: {literal: get_values}
      arguments: {object: {range: {literal: "Leads!A2:B101"}}}
    routes: {success: log_read}
  log_read:
    type: mcp.call
    with:
      connection: {literal: reporting}
      spreadsheet: {literal: "Report log"}
      tool: {literal: append_values}
      arguments:
        object:
          range: {literal: "Runs!A:B"}
          values:
            array:
              - array:
                  - {ref: /input/report_id}
                  - {literal: "Read completed"}
    routes: {success: $end}
limits: {max_steps: 4, max_context_bytes: 131072}
```

Use ordinary step output references for data needed only within the run. A later run reads the
current Google data explicitly. To select a document conditionally, route to steps with different
literal names. To use different accounts or independent grants, declare two MCP slots, each with
its own map. A single-document slot also requires an explicit name so adding a second file cannot
change the meaning of an existing step.

## Access and sharing

1. The owner signs into their personal Google account and selects the existing spreadsheets for
   OpenBot. Google authenticates this owner for every provider call. Workflows never receive the
   owner's credentials.
2. A manager creates a company Sheets connection in the narrowest suitable department. The owner
   reviews the company, department and descendants, exact endpoint, files, permitted operations
   and approval policy. Confirm use through the private vault. Enabling this connection requires
   both manager review and owner consent to the same revision.
3. Bind each workflow slot to an eligible connection. For each file, allow only the intersection
   of Google's permissions, the current grant for that file, the connection's reviewed tools and
   the operations selected by the frozen workflow. A YAML declaration can only narrow access.
4. Use the existing [department resource rules](../../../docs/departments.md#resources). Publication
   checks the managing department. Binding and admission check the desk's department. Recheck
   reach and current authority at dispatch, including after waits. Expose which descendants can
   use a connection before a move or grant. A root connection reaches every department.

| Desired access | Configuration |
| --- | --- |
| Two Sales workflows use the same file | Bind both slots to the Sales connection and declare the same ID in each source. |
| A parent and all its children need identical access | Put one connection on that parent. Every descendant can use the reviewed operations. |
| Only Sales and Finance need access, with different rights | Bind two department connections to the same vault account with independent grants. Sales may append to the leads file. Finance may read it and append only to the report log. A sibling has neither grant. |
| One department must never read another's rows | Keep those rows in separate files with separate grants. A tab name or range in YAML provides addressing only. |

Use whole-file authorization with a per-file set of tools. File A readable and file B writable
must never imply file A writable. A reader can see any permitted data in that file through an
authorized workflow. Preserve existing run visibility, data levels and downstream disclosure
checks. Treat Google IDs as visible to anyone allowed to inspect the source. Keep cell contents,
OAuth material and private account details out of diagnostics, logs and catalogue listings.

## Implementation order

Use the existing workflow compiler, publication bundles, vault, integration gateway and MCP
action ledger. Keep the Google-specific policy in the integration layer. The following test
prefixes beginning with `sheets_` are proposed for the new cases. For every batch record the
commands, test counts, results and any unavailable checks. Verify each filter selects tests.
Run database cases on a fresh isolated database and use local provider fixtures in CI. Run
`cargo test --locked --offline --test source_modules` whenever Rust files are added or moved.

### 1. Establish the personal Google connection

- Target Google's hosted Streamable HTTP endpoint
  `https://sheetsmcp.googleapis.com/mcp/v1self`. Check the live protocol, discovery, supported
  schemas and result envelopes before finalizing fixtures. Google lists all nine Sheets tools
  here. Start with `get_spreadsheet` for basic metadata, `get_values` for reads,
  `append_values` for new rows and `update_values` for existing cells. Explicitly exclude
  grid dumps and comments from metadata. Keep formula, batch mutation, copy, insertion and
  clear tools unavailable in this release. Some can address additional files or erase data.
- Reuse the exact-endpoint manifests and dedicated agent OAuth client that Gmail and Calendar
  MCP use on main. Keep Sheets authorization independent of the Gmail and Calendar grants.
  See [Google MCP configuration](../../../docs/vault-integrations.md#google-mcp-configuration). Extend the
  [manifest catalogue](../../../src/application/integrations/manifests/mod.rs),
  [configuration](../../../src/infra/config.rs) and [composition](../../../src/infra/integrations.rs).
  Use the existing pair `INTEGRATION_GOOGLE_MCP_CLIENT_ID` and
  `INTEGRATION_GOOGLE_MCP_CLIENT_SECRET`. Both absent makes setup unavailable, a partial pair
  fails startup. Keep login credentials separate. Reject alternate origins, paths, redirects,
  query strings and generic HTTP use of the Sheets grant.
- Enable the Sheets API, Sheets MCP API and Google Picker API in the same Google Cloud project.
  Configure a web OAuth client for an AI-powered agent with the exact public
  `/auth/integrations/google/callback` redirect. Reuse state, PKCE, verified account identity,
  encrypted storage, offline renewal and revocation. Request identity scopes and `drive.file`
  for selected files. Google accepts this scope for all four tools. It permits writes, so
  OpenBot must enforce a read-only grant itself.
- Use Google Picker for existing files. Configure the project number and a browser key restricted
  to Picker and the approved web origins. Document the actual configuration keys with the code.
  Use a short-lived Picker authorization in the owner's browser with the same project and
  verified account. Keep vault tokens and client secrets server-side. Restrict selection to
  spreadsheets, support multi-select, and verify selected IDs through the owner's MCP grant
  before offering consent. Treat every browser-supplied ID as untrusted. Pasting an ID into
  YAML cannot grant `drive.file` access. Show the authorized owner a copyable name/ID mapping.
- Prove Picker selection works with the agent client's MCP token and after renewal using a
  disposable private file early. If access fails, stop setup with the actual cause. Any request
  for broader Google scopes requires a separate product decision.

**Focused proof.** Run `cargo test --locked --offline sheets_oauth_`,
`cargo test --locked --offline vault_google_e2e_`, `python3 scripts/integration-boundary.py`
and `scripts/transport-boundary-check.sh`. Cover overlapping Google sign-ins, cancelled selection,
wrong account, missing scope, inaccessible file, disallowed endpoints, competing refreshes and
revocation. Prove configuration absence leaves other connectors usable.

### 2. Grant files and tools to departments

- Add a Sheets entry to Integrations. Start a disabled connection with zero grants. Permit
  authenticated discovery separately. Compare the returned catalogue to the four supported
  schemas and effects. Register approved operations against the correct slot and tool. Treat
  new or changed schemas as requiring review. Use the existing tool approval controls. Default
  writes to **Require approval**. Allow **Auto-allow** only after explicit review.
- Extend the existing revisioned connection consent with a bounded set of unique
  `(spreadsheet ID, tool)` pairs. Store the policy with the immutable consent revision and
  include it in the reviewed digest. Reuse the vault account across connections. Enforce
  company, connection, account and revision ownership in storage. If schema changes are
  needed, edit the [single init migration](../../../migrations/20260817000000_init_schema.sql)
  in place and regenerate affected SQLx metadata. Commit policy edits, invalidation of prior
  consent and revision changes atomically. Reject stale concurrent edits.
- Show a manager the granted files and tools on that connection only. Show the owner all their
  grants and allow revoking one independently. Reconfirm after changes to the account, files,
  tool permissions, approval mode or owning department. Recheck inherited scope on hierarchy
  changes. An old binding cannot follow a recreated connection that reused its slug.
- Centralize file/tool authorization at the trusted integration boundary. Require a verified
  explicit workflow selection for business calls in this release. Refuse generic MCP slots,
  arbitrary agent calls, native clients and other entry points that cannot prove that selection.
  Apply the same check even when a caller knows a valid file ID. Limit setup-time file
  verification to the owner's metadata lookup.

**Focused proof.** Run `cargo test --locked --offline sheets_grant_`,
`cargo test --locked --offline unit_resource_`, `cargo test --locked --offline vault_binding_`
and `python3 scripts/integration-boundary.py`. Include two claimants updating one revision,
a cross-company ID, root/parent/sibling reach, a moved desk, a moved connection, revoked owner,
reused slug, file/tool pair inversion and a direct call outside a workflow. Assert zero business
requests when denied. Prove removing Sales access leaves Finance's independent grant usable.

### 3. Compile named spreadsheets into fixed MCP calls

1. Extend [resource parsing](../../../src/application/workflow/compiler/wire.rs) for
   `kind: mcp` with `contract: google-sheets-v1`. Require a nonempty `spreadsheets` mapping
   there and reject it on other resources. Use typed names and IDs. Propose at most 32 entries
   per slot, names of 1–80 UTF-8 bytes with no controls or surrounding whitespace, compared
   exactly and case-sensitively. IDs are opaque, case-sensitive strings of 1–256 ASCII letters,
   digits, underscores or hyphens. Reject duplicate keys, duplicate IDs within a slot, URLs,
   numeric values, bindings and unknown fields. Preserve source, node, depth and compiled size
   budgets. Point diagnostics at the exact offending name, field or reference.
2. Resolve `with.spreadsheet` during compilation against the literal `with.connection` slot.
   Require a literal local name on every Sheets call. Require an explicit `arguments.object`.
   Reject user-supplied `spreadsheetId`, dynamic argument objects, extra target fields and
   unsupported tools. Reject `spreadsheet` on unrelated calls. Allow normal bindings for
   values. Require a literal tab-qualified A1 range for value operations in the first release.
   Limit reads and updates to finite rectangles and appends to a bounded column span. Parse
   quoted tab names correctly. Refuse named ranges, external references and oversized payloads.
3. Before registry input checks, lower the selected name into a literal `spreadsheetId` inside
   the existing arguments object. Remove the author-only selector from provider inputs. For
   `save_lead`, Google receives `spreadsheetId` equal to `1ExampleLeads_AaBbCcDdEeFf0123456789`,
   `range` equal to `Leads!A:B` and a two-dimensional array of evaluated values. Preserve the
   slot, name, ID and step association as immutable publication data for review and dispatch.
   Use one resolver for validation, preview, publication and bundle reload. Preserve source
   spans through lowering. Keep generic MCP argument validation and output references working.
4. Include declarations and resolved targets in the [frozen publication](../../../src/application/workflow/publication/mod.rs)
   identity and persistence round trip. A Google title change leaves the ID fixed. A YAML name
   or ID change requires publishing a new version. Diffs must highlight target changes even
   when a name stays the same. A binding selects a connection only. Inputs, parameters, agent
   output and child bindings cannot override the ID. Pinned children use their own declarations.
5. Check every declared file and every step's file/tool pair against the selected connection
   at readiness and admission, including scheduled starts. Revalidate at publication wherever
   concrete operation selections exist. A draft can be checked offline. A draft or template
   copy carries no grant. Preserve declarations in authorized source copies, rebases, visual
   edits and exports. Show a review warning for literal IDs before sharing source and require
   fresh connection selection in the destination company. Keep private IDs out of shipped
   examples and public catalogues.

**Focused proof.** Port both examples verbatim into compiler fixtures. Run
`cargo test --locked --offline sheets_yaml_` and `cargo test --locked --offline sheets_publication_`.
Exercise the examples through decode, validation, compile, freeze, reload, bind and input
preparation. Inspect the resolved arguments exactly. Test duplicate aliases, malformed IDs,
wrong slots, same local name on two slots, missing selectors, attempted runtime substitution,
ambiguous and renamed titles, invalid ranges, bounds at and over the limits, switched ID under
one name, stale bindings and a pinned child. Run existing generic MCP fixture and workflow
sample compile/freeze tests and verify their counts.

### 4. Execute and recover safely

- At input preparation, freeze the selected operation, exact arguments and file ID in the
  existing action snapshot before review. Include file, range, tool, company, connection and
  approval revision in the reviewed action identity. A changed target requires fresh approval.
  Recheck current authority after waits and immediately before the provider call through
  [workflow integration authority](../../../src/adapters/persistence/workflow/integration_authority.rs)
  and the [MCP gateway](../../../src/adapters/integrations/execution/mcp.rs). Compare the actual
  wire ID with the compiled target. Fail closed on any mismatch.
- Constrain values to a bounded, nonempty rectangular array of strings, booleans or finite
  numbers. Validate widths, update extents and encoded bytes before dispatch. Confirm how
  Google interprets formula-like strings with synthetic data. Reject values that could execute
  as formulas unless literal storage is proven. Limit response size, elapsed time and pages.
  Verify the tool result against the reviewed schema. Preserve the standard MCP result envelope.
  Test a later step reading `/steps/read_leads/output/structuredContent/values` against the
  actual wire shape. Use an explicit default for a valid empty range. Treat missing required
  proof of a successful write, malformed results and tool errors as failures.
- A private, owner-only edit generally runs without a Google prompt. Google evaluates each
  call. OpenBot approval and Google confirmation are independent. If Google requires user input
  or reports `MissingRequiredClientCapability`, explain that the operation needs interaction
  and stop. Never auto-accept, switch endpoints, or repeat the call to obtain approval.
  Distinguish this case from lost authorization, missing tabs and an uncertain write. A file
  shared later can trigger a different policy. Show the owner how to inspect sharing and access.
- Preserve the existing safe retry boundary. Retry transient reads within policy. After a
  write could have reached Google, a lost response must enter the existing
  [reconciliation flow](../../../docs/workflow-reconciliation-safety.md). A definitive MCP tool
  error ends that call. Preserve a stable business reference such as `lead_id` in the row
  for inspection. Google documents no deduplication guarantee for OpenBot's MCP key. Never
  automatically reappend after an ambiguous response. Warn before a fresh run or rerun that
  could duplicate a row. A successful first write survives a later step failure.
- Use `append_values` to append directly. Avoid calculating the next empty row with a separate
  read. Concurrent updates to the same range can overwrite one another. Prefer separate
  writable ranges or a single writer when ordering matters. Record sanitized action and run
  IDs, tool, connection revision, outcome and timestamps. Keep raw rows out of telemetry.

**Focused proof.** Run `cargo test --locked --offline sheets_dispatch_`,
`cargo test --locked --offline workflow_action_reconciliation_`,
`cargo test --locked --offline integration_service_contract_` and
`scripts/transport-boundary-check.sh`. Use a local OAuth and Streamable HTTP server through
the production workflow path. Capture outbound requests. Test concurrent workers claiming
one action, independent simultaneous appends, a response lost after the server records the
row, cancellation, stale approval, schema drift, interaction required, quota errors and
revocation during refresh. Verify one dispatch for a single claimed action and zero automatic
resends for an uncertain append. Show which calls reached the server in each failure case.

### 5. Deliver the authoring experience and prove the workflow

- Add an editable list of names and IDs to each Sheets resource in the workflow editor.
  Support adding a row, selecting an authorized file, pasting a literal ID and removing a row.
  Show a step picker limited to its slot's declared names. Surface broken references before
  publication. Show the name, stable ID, tab/range, effect and approval mode to authorized
  reviewers. Report inaccessible files without revealing another owner's metadata. Round-trip
  YAML and visual edits. Use synthetic data for preview and sample runs with zero Google calls.
- Wire production registration, connection setup, approvals and run diagnostics. Update
  [workflow language](../../../docs/workflow-language-v1.md), [vault setup](../../../docs/vault-integrations.md),
  [department rules](../../../docs/departments.md), [operator guidance](../../../docs/workflow-operations.md)
  and [deployment](../../../docs/deploy.md) alongside the behavior. Explain that an account
  connection, file selection, department grant and workflow binding are separate decisions.
  Give recovery steps for a deleted file, renamed tab, revoked account, required confirmation
  and uncertain append. Document actual configuration keys and required Google settings.
- Replay the two examples through the UI and normal worker using synthetic fixtures. Have
  Sales append a unique lead, Finance read it in a separate run and record a report in file B.
  Assert the returned lead ID and the exact row in B. Change the Google title and repeat a
  read. Try a third file and an unauthorized sibling. Grant the same parent connection to two
  reachable desks, then repeat with separate sibling connections and disjoint tool rights.
  Revoke one grant during review. Assert no blocked request was dispatched.
- With explicit access to a disposable personal account, repeat the owner selection, read,
  append, update and independent read-back on two private test files outside CI. Confirm the
  actual Google sharing list, exercise token renewal and record whether a prompt occurred.
  Use synthetic rows and redact IDs and credentials in evidence. Report live verification
  as pending when access is unavailable.

**Focused proof.** Run `cargo test --locked --offline sheets_journey_` and the existing vault
and workflow authoring browser harnesses with fresh fixtures in both themes. Run
`python3 scripts/workflow-sample-boundary.py`, `python3 scripts/integration-boundary.py`,
`python3 scripts/check-integration-docs.py` and `npm run check:css` for affected styles.
Check keyboard operation, validation messages, saved source and insufficient-access views.

## Final implementation gate

Run `./scripts/check.sh` once after all batches on the integrated branch. Require formatting,
locked offline all-target compilation, fresh migrations, SQLx metadata verification, database-backed
tests, browser coverage and the repository boundary checks. Run `trail check` before review.
Record each gate's outcome, failures, unavailable prerequisites, fixes and reruns. Rerun affected
checks after fixes and the full suite again for cross-cutting changes. Keep local fixture results
and live Google observations distinct. Completion requires that a published run reaches exactly
the named files, forbidden targets produce zero calls, and an ambiguous append stays visible for
reconciliation.

## Provider references

- [Sheets MCP setup, agent OAuth and services](https://developers.google.com/workspace/sheets/api/guides/configure-mcp-server)
- [Both Sheets MCP toolsets](https://developers.google.com/workspace/sheets/api/reference/mcp)
- [Read ranges](https://developers.google.com/workspace/sheets/api/reference/mcp/tools_list/get_values),
  [append rows](https://developers.google.com/workspace/sheets/api/reference/mcp/tools_list/append_values)
  and [update values](https://developers.google.com/workspace/sheets/api/reference/mcp/tools_list/update_values)
- [Per-file scopes](https://developers.google.com/workspace/sheets/api/scopes) and
  [Google Picker setup](https://developers.google.com/workspace/drive/picker/guides/web-picker)
- [Google approval behavior for unattended clients](https://developers.google.com/workspace/guides/mcp-elicitation)
