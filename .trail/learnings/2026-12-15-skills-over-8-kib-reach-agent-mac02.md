---
title: "Skills over 8 KiB reach agent.run steps only through read_skill, so agent instructions must say to call it"
author: Mac02
date: 2026-12-15
branch: main
cost: { minutes: 1, tokens: 940 }
id: l-c2734f63
scope: repo
status: active
src: agent
touches:
  - integrations/doop/document-editor.md
  - src/adapters/persistence/workflow/doop_document_agent_tests.rs
---

## Decided
Since feedback learning (plan 04, Batch C), an agent.run step whose collected skills total more than INLINE_SKILL_BYTES (8 KiB) no longer gets their text in the prompt. It gets a list ("- <slug> (<layer>): <description>") and the built-in read_skill tool, which returns a listed skill's text from the frozen preparation. read_skill is offered without the agent granting it. Any shipped agent whose skills exceed the limit must tell the model to call read_skill. The Doop document editor (three guides, ~30 KB) now reads guide 1, 2 and 3 through read_skill before any other tool.

## Tried and ruled out
Leaving the Doop editor instructions as they were ("read all three attached guides… use only the five published operations"). A model following them literally never calls the sixth tool, so it never sees the guides. Tests with a scripted model still pass that way, because the script doesn't follow the instructions.

## Watch out
A test that checks skill text inside the first request fails once skills cross 8 KiB. Read results come back as a JSON string in a tool message, so assert on the parsed tool message, not on the serialized request.

In the code:
- src/application/workflow/agent_skills.rs (`PreparedSkills::render`, `SkillRenderMode::OnDemand`, `read_skill_prepared_tool`)
- src/adapters/harness/rig/workflow.rs (read_skill result shape)
- integrations/doop/document-editor.md
- src/adapters/persistence/workflow/doop_document_agent_tests.rs (`draft_turns`, the parsed read assertion)
