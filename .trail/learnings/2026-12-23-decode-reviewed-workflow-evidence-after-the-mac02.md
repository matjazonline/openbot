---
title: Decode reviewed workflow evidence after the database fetch
author: Mac02
date: 2026-12-23
branch: gmail
id: l-e2763823
scope: repo
status: active
src: agent
---

## Decided

Classify invalid reviewed Google operation evidence at the application decoding boundary. A syntactically valid JSONB row can be missing required review fields. Worker preparation must treat that row as terminal invalid output even if the data store itself is available.

## Tried and ruled out

Typed evidence decoded inside SQLx's row mapper turned an empty review object into a ColumnDecode database error. The Gmail worker classified the first attempt as agent.unresolved and kept the run running. Treating every database error as terminal would also stop normal retries for a failed fetch.

## Watch out

The pinned workflow capture and the reviewed evidence have different roles. A stored Google write still disallows a rerun if the review row disappears. At preparation, both a missing review row and an invalid domain value deny the model and history before the first attempt can progress.

In the code: src/adapters/persistence/workflow/google_selection.rs operations_on and matching_operations_on. src/adapters/persistence/workflow/gmail_runtime.rs screening_evidence_error.
