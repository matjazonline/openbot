---
title: Replay the route reply when testing HTMX confirmation navigation
author: Mac02
date: 2026-12-23
branch: gmail
id: l-ef407b64
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/routes/ui_vault_bindings.rs
  - src/adapters/http/routes/vault_authoring_route_tests.rs
  - scripts/tests/vault-authoring-browser.mjs
---

## Decided

Capture the authenticated route's actual successful status, navigation headers, and destination markup for browser replay. An HTMX confirmation that navigates returns a 200 carrying HX-Redirect. Native submission returns a 303. Discovery still returns its intermediate HTML.

## Tried and ruled out

A synthetic 200 plus HX-Redirect made the browser fixture pass while the real route returned a 303. The XHR followed Location and lost the intermediate HX-Redirect. Account detail did not include the consent fragment selected by the original HTMX request.

## Watch out

Use shipped HTMX in both themes and assert the resulting account URL and visible saved grant. Validating storage alone would pass in the failing case because the grant had already been written.

In the code: `ui_vault_bindings::confirm`, `vault_authoring_picker_is_owner_scoped_and_only_exposes_approved_metadata`, and the generic consent scenario in `vault-authoring-browser.mjs`.
