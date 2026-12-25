---
title: Validate stored Google tool entries as objects before decoding
author: Mac02
date: 2026-12-24
branch: gmail
id: l-e94b9b1a
scope: repo
status: active
src: agent
touches:
  - src/adapters/persistence/workflow/google_selection.rs
---

## Decided
At the thin Gmail rerun read boundary, require every element of the stored Google tool list to be a JSON object before decoding the typed entries. A malformed record must block rerun while a failed database read still surfaces as a database error.

## Tried and ruled out
Typed deserialization with deny_unknown_fields alone still accepted positional arrays for a named struct. The object-shaped control and the positional row classified identically, and the changed plain head was admitted. Full restoration rejected the positional shape but the thin path deliberately avoids that restore.

## Watch out
Use otherwise matching historical evidence and a valid new head when testing malformed data. Keep a canonical control, assert both the run detail and admission behavior, and ensure the refusal creates no work or additional bundle restore.

In the code:
- src/adapters/persistence/workflow/google_selection.rs stores the shape check in stored_google_rerun_on.
- src/adapters/http/routes/ui_integrations_gmail_rerun_classification_tests.rs exercises workflow_rerun_classification_rejects_positional_historical_projection through the production read and admission paths.
