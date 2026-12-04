---
title: "Finished plans are archived under plan/.archive, grouped by family, never at the repo root"
author: Mac02
date: 2026-12-04
branch: plan08_ph1
cost: { minutes: 9, tokens: 82011 }
id: l-6240f0cf
scope: repo
status: active
src: agent
touches:
  - src/main.rs
---

## Decided
User, 2026-12-04: completed plans move into the single archive folder inside plan/, grouped by plan family (the department plans 01–12 went to plan/.archive/departments). There is one archive folder; the older plan/.archived was merged into plan/.archive.

## Tried and ruled out
A root-level .archive/departments folder (read literally from "./.archive/departments"): the user corrected it — archives belong under plan/.

## Watch out
Moving a plan changes its depth, so update everything that names its path: the startup list of no-backward-compatibility notes, the per-plan log rules in .gitattributes, script comments, and relative markdown links in both directions (active plans linking to the moved ones, and moved plans linking back into plan/, docs/, services/). Old phase logs and review records are historical; leave their path text alone.

In the code:
- NO_BACKWARD_COMPATIBILITY_NOTES in src/main.rs lists archived plans as "plan/.archive/<...>"
- .gitattributes `plan/.archive/departments/*/phases/.../logs/** -text -whitespace`
- Use `git mv` so history follows; check the remaining plans for broken relative links after the move.
