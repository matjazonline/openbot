# Gmail and Google Calendar through Google's MCP servers

> **No backward compatibility.** We don't need backward compatibility and will reset the database
> when needed. Do not add data backfills, dual reads/writes, legacy decoders, compatibility shims,
> or staged rollouts for existing data.

## Outcome

A person connects a Gmail mailbox, selects a conversation and asks OpenBot to draft a reply.
OpenBot reads the chosen conversation through Google's hosted MCP server and saves a reply
in **Gmail → Drafts**. The person reviews and sends it in Gmail. A successful run returns a
draft reference. Producing suggested text alone does not count as success.

Calendar works independently. A person can list events, check availability and approve a
new meeting. When both accounts are connected, OpenBot can suggest available times in a
Gmail draft. Drafting a reply never books a meeting or invites anyone.

This is a replacement plan. The existing [Gmail connector](../../src/application/integrations/manifests/definitions/gmail.json)
uses HTTP. The [read example](../../samples/gmail-read-prepare.json) returns text and the
[reviewed send example](../../samples/gmail-reviewed-send.json) sends a message. The proposed
replacement deliberately retires that Gmail send example and grants no sending capability.
Keep OpenBot's existing OAuth engine, private vault, permissions, workflow runtime and MCP client.
Replace the [Calendar HTTP connector](../../src/application/integrations/manifests/definitions/google_calendar.json)
as well. Leave Google sign-in and unrelated HTTP and MCP integrations unchanged.

## Implementation order

Complete these batches in one change set. Each links to its focused checks. Make the production
registration switch once, with its dependent examples, documentation and tests in place.

| Order | Plan | Exit condition |
| --- | --- | --- |
| 1 | [Connector and OAuth](01-connector-and-oauth.md) | A dedicated agent client can authorise only the pinned Gmail MCP service. |
| 2 | [Connection and tool access](02-connection-and-tool-access.md) | The mailbox owner consents to the exact company connection. Only reviewed tools work. |
| 3 | [Read and draft](03-read-and-draft.md) | A selected message produces a real reply draft through the workflow path. |
| 4 | [Calendar availability and scheduling](04-calendar.md) | Calendar reads work independently. Creating an event requires separate approval. |
| 5 | [Replacement and verification](05-replacement-and-verification.md) | Both REST connectors are removed, the full suite passes and live results are documented. |

## Decisions to preserve

- Target Google's hosted Gmail and Calendar MCP services directly through Streamable HTTP. No intermediary
  REST wrapper, external directory dependency or user-supplied server URL.
- Offer Gmail read-only and read-plus-create-draft access. Sending, forwarding, draft edits, mailbox
  cleanup and automatic inbox polling are outside this first implementation.
- Offer Calendar read-only and read-plus-create-event access. Keep the two products' tokens,
  permissions, destinations and tool approvals separate even for the same Google identity.
- Use the existing separation between connecting a private account, consenting to a company
  connection and approving specific tools. None of these actions grants the others.
- Keep CI independent of Google. Use synthetic mail, local OAuth and MCP fixtures and disposable
  databases. Record each command, result, failure, skip and rerun. Verify that filters ran tests.
  Run `cargo test --locked --offline --test source_modules` after adding or moving Rust files.
  Follow the final gate in batch 5 before declaring completion.

## Google references

- [Gmail MCP setup and authentication](https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server)
- [Toolsets and endpoints](https://developers.google.com/workspace/gmail/api/reference/mcp)
- [Read a thread](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/get_thread)
- [Create a reply draft](https://developers.google.com/workspace/gmail/api/reference/mcp/tools_list/create_draft)
- [Calendar MCP setup](https://developers.google.com/workspace/calendar/api/guides/configure-mcp-server)
- [Calendar tools and endpoints](https://developers.google.com/workspace/calendar/api/v3/reference/mcp)
