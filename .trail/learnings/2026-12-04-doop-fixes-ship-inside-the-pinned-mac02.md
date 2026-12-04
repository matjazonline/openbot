---
title: "Doop fixes ship inside the pinned Doop patch, so judge Doop plans by that package, not by Openbot code or the plan's status line"
author: Mac02
date: 2026-12-04
branch: plan08_ph1
cost: { minutes: 18, tokens: 54335 }
id: l-1996f2e1
scope: repo
status: active
src: agent
touches:
  - integrations/doop/managed.patch
  - integrations/doop/README.md
---

## Decided
The private file and image access fix for Doop (plan fix-file-access) is done: it ships in the pinned Doop source patch that Openbot carries, merged to main in cd73cc45, and the package README records its private-file checks passing. The plan's own status still said "proposed". On 2026-12-04 it was archived together with doop-canvas, which only waited on it.
The memory_management plan (document upload into memory providers) was deleted, not archived, at the user's request: the memory-provider code it extends was removed, and the knowledge library (department and access-level scoped .txt/.md documents with native search) covers its goal. PDF/Word extraction and per-agent documents remain unbuilt.

## Tried and ruled out
Searching Openbot's src/ and git log for the file-access fix: the fix is in Doop's server code, which this repo has only as a patch file, so a source search finds nothing and the plan looks unimplemented.

## Watch out
To check whether a Doop-side plan has landed, read the pinned package's README (evidence, fingerprints) and grep the patch for the touched upstream files. Don't rely on the plan's status line or on Openbot source.

In the code:
- integrations/doop/managed.patch (touches server/access.ts, assets.ts, storage.ts, screenshot.ts, pdfExport.ts, mcpMedia.ts; raw /a/ and /i/ need current browser cookies)
- integrations/doop/README.md: base revision, patch SHA256 and private-file check results
- knowledge library: knowledge_documents / knowledge_chunks tables; upload accepts .txt and .md only
