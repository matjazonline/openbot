# Gmail drafts and Google Calendar workflows

OpenBot can save a reply to **Gmail → Drafts** after you select a message. Open and
send the draft in Gmail. Calendar can independently list events, show an event,
find available times and create an event after a separate approval. A combined
workflow can suggest available times in a Gmail draft without booking a meeting
or notifying guests.

## Connect and review

Use a deployment approved for your accounts and model data handling. Open
**Integrations**, choose the Gmail or Calendar app with the permissions you need,
and install it into the managed unit. A unit manager starts setup with the
connection disabled. The account owner connects in **Vault / Connected apps** and
accepts local screening. Your Google account can differ from your OpenBot login.

The account owner separately confirms discovery for the company and connection.
A manager reviews the discovered schemas and selects the required tools and
approval settings. The owner confirms use of those tools for the same connection
and account, which enables the reviewed revision. Changing the review, the
connection's access or owning unit, or the account authorization can require
fresh setup and selection. Connect each app separately, even for the same
Google account. See the [app grants and setup guide](vault-integrations.md#google-mcp-configuration).

## Import, publish and run

Create a draft in the workflow editor and copy its assigned workflow ID from
the editor URL or starter source. In the example's `source`, replace
`workflow_id` with that ID before saving it in the editor. On the Sample tab,
select the reviewed tools and connections for the workflow's slots. Copy
`sample.input`, `sample.params`, and `sample.scripts` into their fields.
Use the draft's ID for `workflow_id` on every script. Keep the step names and
the sealed responses intact. The sample runner uses those responses without
calling Google business tools or creating a draft or event.

The plain Gmail draft requires a published, tool-free agent named
`mail-preparer`. Its model receives the selected message's subject and
plaintext body. The workflow derives the recipient from the confirmed sender.
The model must return one plain-text body as a JSON string. For Gemini, the
workflow screens the normalized model response, including any signature retained
by the provider adapter. Only the reply text goes into review and the draft.
The combined draft uses reviewed Gmail and Calendar read tools to assemble
the reply deterministically, without an agent or a model call.

For a live run on an approved deployment, publish with the selected reviewed
dependencies, then bind and activate that version. Replace the sample's
synthetic reviewer IDs with eligible reviewers in the live binding.

| Source | Result |
| --- | --- |
| [Gmail search](../samples/gmail-mcp-read.json) | Lists matching conversations and offers continuation when Google returns a cursor. |
| [Gmail thread](../samples/gmail-mcp-thread.json) | Displays message metadata and IDs with bodies and attachments omitted. |
| [Gmail reply draft](../samples/gmail-mcp-reply-draft.json) | Reads the confirmed message and saves a draft addressed to its sender. |
| [Calendar list](../samples/calendar-mcp-list.json) | Lists events in the connected primary calendar. |
| [Calendar availability](../samples/calendar-mcp-availability.json) | Shows verified available times and their zones. |
| [Calendar create event](../samples/calendar-mcp-create-event.json) | Requests approval and checks availability again before creating an event. |
| [Gmail scheduling reply](../samples/gmail-mcp-scheduling-reply.json) | Saves a reply draft with verified available times and no calendar write. |

From an active Gmail binding, choose **Start Gmail workflow**. Enter a nonblank
query of up to 256 Unicode characters. Use **Next search page** when Gmail
returns a cursor, even when the current page is empty. A guided reply needs
reviewed search, thread, message and draft operations on the same draft-capable
Gmail connection. To reply after searching through a read-only connection,
start a new search on the draft-capable connection. If no eligible workflow
appears or the binding has changed, open the desired connection's search
workflow and start a fresh selection. Choose the thread and the exact message
to answer. Confirm its sender, the displayed mailbox and the screening policy.
Check the run result for a draft reference.
When draft review is required, the reviewer sees the account, recipient, subject
and proposed body. Approve only the intended draft. Google can quote original
content when building the draft.

Calendar start also confirms the displayed account and screening policy. Event
inspection requires a separate active binding for the reviewed `get_event`
operation on the same connection. Check the selected slot, original time zone,
guests and notification choice before approving a booking. An eligible reviewer
must approve the exact booking. The workflow stops if availability or verified
identity changes before the create request. A rejected request creates no event.

## Access changes and uncertain writes

The Vault owner can inspect and revoke a company's grant or disconnect the private
account. Use the credential source page to restart company setup if its review
or consent is stale. Disconnecting stops local use. A revocation made at Google
can affect other app grants from the same project and lead to separate reconnects.

A timeout or blocked result after possible provider entry can leave a draft or
event in Google. Check Gmail Drafts or the selected Calendar for the effect
before starting new work. The workflow retains an uncertain outcome and refuses
write reruns. If you still need an effect after checking, start a new confirmed
selection. A fresh read rerun requires an active binding of the same workflow
and a fresh confirmation of the account and screening policy. Calendar event
inspection starts from a fresh Calendar list result. If the binding now points
to a plain version of the same workflow, a direct API rerun can use valid plain
input without a Google selection. Repeating the exact submitted rerun command
with its original key opens its saved run while you retain access.
Restricted viewers receive limited run details.
