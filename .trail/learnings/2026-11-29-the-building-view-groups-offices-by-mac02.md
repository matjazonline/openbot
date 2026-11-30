---
title: "The building view groups offices by department, and only outside workers walk the hallways"
author: Mac02
date: 2026-11-29
branch: ui-departments-2
cost: { minutes: 38, tokens: 585932 }
id: l-80f14c0a
scope: repo
status: active
src: agent
touches:
  - src/application/department_workspace/request.rs
  - src/adapters/http/security.rs
---

## Decided
User decisions on 29 Nov 2026 for a planned "building" view of the Departments workspace. Nothing is implemented yet; only concept renders exist.

- The company is shown as a building. Each floor holds a fixed maximum number of offices (departments). When the top floor fills, a floor is added, so a large company becomes a skyscraper.
- Offices are grouped: a department sits beside its sub-departments on neighbouring offices and floors. The user accepted that adding an office in the middle moves the later ones up.
- People who walk around are outside workers (maintenance, cleaners, couriers). They are not company members and appear only in hallways. Company people stay in their offices. Agents may walk the hallways on errands and wander when idle.
- The plan must pan by dragging and zoom in and out, and should feel alive rather than fixed.
- Visual style: low-poly 3D, floating islands at dusk, dark glass panels joined by glowing lines (from a reference image the user supplied).

## Tried and ruled out
- New offices always placed on the top floor (nothing ever moves, but a department's offices scatter): the user chose grouped instead.
- Company people wandering the floor: the app does not know whether a person is present, so a walking person would suggest presence that is not real.
- A hand-drawn floorplan editor: my recommendation against it, because a drawn plan goes stale whenever a department, desk or agent changes. The user did not object, but did not explicitly decide this.

## Watch out
- "Eight offices per floor" is the number I used in the sketches, not a user decision.
- Meeting rooms in the sketches depend on rooms, which are still only proposed in plan 09.
- The app's content policy allows only same-origin scripts and images. From reading it, not from testing, I expect it to block textures embedded in .glb models and compressed model formats.

In the code: a third view would sit beside `Map` and `Directory` in `DepartmentView` (src/application/department_workspace/request.rs). The content policy is the `CSP` constant in src/adapters/http/security.rs. The concept renders were made with three.js 0.170.0 in a headless browser.
