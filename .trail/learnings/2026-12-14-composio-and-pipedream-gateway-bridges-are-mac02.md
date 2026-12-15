---
title: "Composio and Pipedream gateway bridges are refused at startup because they never matched the vendors' APIs"
author: Mac02
date: 2026-12-14
branch: review-code
cost: { minutes: 1, tokens: 1877 }
id: l-eba30a11
scope: repo
status: active
src: agent
touches:
  - src/infra/config.rs
  - src/adapters/integrations/gateways/mod.rs
  - docs/vault-integrations.md
---

## Decided
The Composio and Pipedream connector-gateway bridges are refused at startup (any ENABLED=true or API key) until they are rewritten from the vendors' current documentation. Only the self-hosted action gateway (INTEGRATION_GATEWAY_ACTION_URL), which speaks OpenBot's own discovery format, stays available. Checked against vendor docs on 2026-12-14:
- Composio: GET /api/v1/actions answers 410 ("upgrade to v3"). Current listing is GET https://backend.composio.dev/api/v3.1/tools (cursor pagination, `items`/`next_cursor`), and execution is a fixed POST /api/v3.1/tools/execute/{tool_slug}, not a per-action path.
- Pipedream: listing is GET /v1/connect/{project_id}/actions with a required x-pd-environment header and `data`/`page_info` pagination; execution is POST /v1/connect/{project_id}/actions/run with external_user_id.
- Neither vendor returns apps[].actions[] with method/path_template, and their read-only hints are best-effort, so they cannot back an auto-allow.

## Tried and ruled out
Keeping the bridges and fixing only pagination/caching: the discovery path, the response shape and how actions execute were all wrong, so the bridge would have to be rewritten, not patched.

## Watch out
A rewrite must cite the vendor pages next to the code and test with documented payload shapes, including a second page and an error response. A gateway's read_only label is accepted only for GET and HEAD.

In the code: src/infra/config.rs (ExternalGatewaysConfig::from_lookup), src/adapters/integrations/gateways/mod.rs (discovery_path, ExternalGatewayAction::validate), docs/vault-integrations.md
