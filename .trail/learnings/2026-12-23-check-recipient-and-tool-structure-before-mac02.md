---
title: Check recipient and tool structure before capturing a Gmail reply
author: Mac02
date: 2026-12-23
branch: gmail
id: l-0558b8e0
scope: repo
status: active
src: agent
---

## Decided

Classify structured recipient and tool fields in the bounded plain-reply validator shared by model capture and draft projection. Ordinary inline or indented To prose can be valid reply text.

## Tried and ruled out

Checking only for an opening flow delimiter missed dash sequences and nested mappings in block form. The actual worker persisted a model turn and parked an approval for each of those forms. A full YAML parse would require treating surrounding reply prose as a document, even though a directive can be embedded inside otherwise valid prose.

## Watch out

The recipient stays pinned in these cases. An assertion only on the provider's final addressee cannot detect a directive copied into an approved body. Count saved turns, decisions and provider calls, and check projection independently.

In the code: the worker regression is gmail_mcp_reply_normalizes_subject_and_rejects_structured_directives. The shared validator is reply_text in src/application/workflow/gmail.rs.
