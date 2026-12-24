---
title: Match Gmail reply tool directives by their wire fields
author: Mac02
date: 2026-12-23
branch: gmail
id: l-bc7a4def
scope: repo
status: active
src: agent
---

## Decided

Classify a named MCP tools/call request without requiring arguments, because the locked client omits the argument field for parameterless calls. Classify typed Responses function_call records using the raw arguments string because Rig preserves empty or truncated argument strings at the wire boundary.

## Tried and ruled out

Looking for a structured arguments map rejected an ordinary answered request shape but missed rmcp's own parameterless serialization. Looking for a function_call key also missed the Responses discriminator, which is the value of the type field. Each missed form made it through the worker to a captured turn and a parked approval.

## Watch out

The pinned Gmail read was still the only provider call. The proof needs the worker's capture and approval state and a direct projection assertion, even when provider call counts show no unintended invocation.

In the code: gmail/reply_syntax.rs uses one protocol field matcher for decoded objects and local mapping scans. The locked contracts are rmcp 1.8.0 CallToolRequestParams and rig-core 0.42.0 Responses OutputFunctionCall.
