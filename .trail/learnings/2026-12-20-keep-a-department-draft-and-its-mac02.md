---
title: Keep a department draft and its revision together when polling
author: Mac02
date: 2026-12-20
id: l-b1ca9978
scope: repo
status: active
src: agent
touches:
  - src/adapters/http/pages/department_workspace/workspace.js
  - src/adapters/http/pages/learning.rs
  - scripts/tests/learning-browser.mjs
---

## Decided

The department workspace owns requests whose resolved htmx target is the workspace root. Section exchanges use their own synchronization. Background reads refresh a pristine Learning form as a unit and keep the original revision for a dirty form. Protected rows still come from the current response.

## Tried and ruled out

The bare Learning fixture passed while the actual workspace swallowed successful section responses. The real page also showed Review while sending the next revision from a poll that had read Auto. Keeping a visible field by itself made the compare-and-set accept a silent overwrite.

## Watch out

Exercise a resolved section write versus a delayed workspace poll and navigation in the real shell. Preserve editable fields only while the stable scoped form and its allowed options still exist.

In the code: src/adapters/http/pages/department_workspace/workspace.js, src/adapters/http/pages/learning.rs, scripts/tests/learning-browser.mjs
