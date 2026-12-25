---
title: Finish structured values before changing Gmail reply scope
author: Mac02
date: 2026-12-23
branch: gmail
id: l-dbf29773
scope: repo
status: active
src: agent
---

## Decided

Track complete flow values before deciding whether a line leaves the surrounding reply mapping, because a flush-left close still belongs to the field that opened it. Inspect the decoded MCP method and params together when a request appears after prose.

## Tried and ruled out

The original line-by-line scope check dropped the remembered arguments when the closing brace reached column one. Searching only for a literal tool key also missed the standard MCP request fields. Both recordings reached an approval through the worker and passed projection.

Decoding every possible YAML flow suffix was too expensive because each suffix reparsed nesting. An isolated 4096-byte bracket probe took about 22 seconds with that approach. Tracking mapping frames and decoding only relevant complete YAML maps reduced that probe to under one millisecond without removing streamed JSON recognition.

## Watch out

The reply presence of a valid-looking tool request is a body-validation problem. The original runs still made only the pinned provider read. Check the persisted model turn, approval and independent projection, as well as provider calls.

In the code: reply_text keeps the 4 KiB input bound and delegates syntax checks to gmail/reply_syntax.rs. The authenticated regression is gmail_mcp_reply_normalizes_subject_and_rejects_structured_directives.
