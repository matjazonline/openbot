---
title: Evaluate related tool fields together in plain Gmail replies
author: Mac02
date: 2026-12-23
branch: gmail
id: l-a75f1033
scope: repo
status: active
src: agent
---

## Decided

Evaluate the tool field with its sibling structured arguments because the tool name can be a plain scalar. Keep that relationship within the current mapping even when arguments come first or have nested content. Ordinary Tool and Arguments labels can still be prose when there is no structured value.

## Tried and ruled out

Checking each known field in isolation missed the valid form with a scalar tool name followed by a separate arguments map. The worker saved a model turn and parked an approval, while the independent projection accepted the same text.

## Watch out

The pinned read was the sole provider call in the reproducer. A check for unintended tool execution alone misses structured material entering the proposed draft body. Keep the durable turn and approval assertions and verify the projection as well.

In the code: the reply_text validator owns this rule, and gmail_mcp_reply_normalizes_subject_and_rejects_structured_directives exercises it through the worker and direct projection.
