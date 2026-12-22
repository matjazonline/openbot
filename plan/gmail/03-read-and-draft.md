# 3. Read a selected message and save a Gmail reply draft

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

**Depends on** [batch 2](02-connection-and-tool-access.md). Use one approved mailbox
connection throughout. The model writes reply text. The workflow controls the mailbox,
message, recipients and operations.

## Ordered work

1. **Find the message.** Provide a read-only example using `search_threads` with a bounded
   query and page size, then `get_thread` for the chosen thread. Show the subject, sender,
   date and message ID needed for selection. Keep the search result and selected message
   distinct. A message supplied by ID can start the reply workflow directly. Never select
   the first search result or first message automatically.
2. **Read the selected message.** Declare an MCP resource slot and use `mcp.call` with the
   reviewed `get_message` tool, the selected `messageId` and `messageFormat: PLAIN_TEXT`.
   Confirm the returned identity and any supplied thread ID. Validate the bounded result
   against the reviewed schema. Check `isError` and the actual structured result shape.
   Missing, oversized, ambiguous or mismatched content ends the run with a clear reason
   before any draft write. Exclude attachments and HTML.
3. **Prepare the reply.** Pass only the required text and context to a published agent
   with no business tools. Treat email content as untrusted input. Require a bounded,
   nonempty plain-text result. Resolve the intended reply recipient from the selected
   message and the user's confirmed choice. Stop for clarification if ambiguous. Do not
   let the model choose recipients, add copies, set tools or change the account.
4. **Save the draft.** Use the approved `create_draft` operation. Freeze the original
   message ID as `replyToMessageId`, the intended recipient, reply subject and plain-text
   `body`. Preserve the configured write approval policy. When approval is required,
   show the exact account, recipient, subject and body. Recheck authority before dispatch.
   Rejection, expiry or revocation must leave zero writes. Do not invoke `reply`,
   `forward` or `send_message`.
5. **Report the actual outcome.** Validate the returned draft ID and thread association.
   Show **Draft saved** and an authorised Gmail link when the returned `viewUrl` is a
   verified Gmail HTTPS URL. Otherwise show the draft ID. Treat tool errors separately
   from a lost or malformed success response after dispatch. For uncertain writes, use
   existing action reconciliation and tell the operator to check Gmail Drafts before a
   new attempt. OpenBot's MCP idempotency key alone cannot guarantee Google deduplication.
6. **Make both examples runnable.** Add `samples/gmail-mcp-read.json` and
   `samples/gmail-mcp-reply-draft.json` with synthetic inputs, reviewed tool snapshots
   and scripted responses following the existing sample harness. Keep samples sealed.
   Extend [the Gmail sample tests](../../src/application/workflow/sample/gmail_tests.rs)
   to compile each shipped source and verify the actual result and ordered effects.

## Focused checks

- Exercise search, a multi-message thread where the selected message is neither first nor
  last, a missing message, malicious instructions in mail, model failure, changed grants,
  rejection and a response lost after the fake server records a draft. Assert recipient,
  original message ID, one draft on success, no duplicate on uncertain completion and
  zero sends. Compare the draft reference in the run with the fixture server's saved draft.
- Replay through publication, binding, admission and the worker with disposable PostgreSQL
  and a local authenticated MCP server. Keep this test separate from scripted samples.
- Run `cargo test --locked --offline gmail_mcp_`,
  `cargo test --locked --offline vault_authoring_gmail_`,
  `python3 scripts/workflow-sample-boundary.py`,
  `python3 scripts/integration-boundary.py` and `node --test scripts/tests/workflow-samples.mjs`.
