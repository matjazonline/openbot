---
title: "New Tailwind classes in page templates need the stylesheet rebuilt, and browser tests only see layout races once it is"
author: Mac02
date: 2026-11-28
branch: plan08_ph1
cost: { minutes: 296, tokens: 1749793 }
id: l-1bb2fdef
scope: repo
status: active
src: agent
touches:
  - docs/rooms.md
  - docs/departments.md
  - plan/09-rooms/phases/p05/docs/logs/b3-doc-checks.py
  - plan/09-rooms/phases/p06/docs/TASK.md
  - src/adapters/persistence/workflow/room_integration_e2e_tests.rs
  - src/adapters/persistence/workflow/room_turn_e2e_tests.rs
  - src/adapters/persistence/workflow/room_lifecycle_e2e_tests.rs
  - src/adapters/persistence/workflow/room_transport_e2e_tests.rs
  - src/adapters/persistence/workflow/room_api_e2e_tests.rs
  - src/adapters/http/pages/room_composer.rs
---

## Decided
Any change that adds a Tailwind/daisyUI class to page markup or a page script (the Rust page strings under src/adapters/http/pages/) also runs `npm run build:css` and commits the rebuilt `assets/app.css`. check.sh's "Generated CSS is current" gate is the only thing that notices, and it runs only in the full gate.

## Tried and ruled out
- Relying on per-phase focused checks: plan 09 rooms went through five reviewed phases with the room UI's classes (`kbd`, `max-h-56`, `max-h-72`, `my-3`, `p-1`, `sm:grid-cols-8`) missing from the bundle, so the member list rendered unbounded. No cargo test or focused browser run failed.

## Watch out
- Browser protocols load the compiled `assets/app.css`, so a stale bundle also hides layout-dependent behavior. Once the room member list got its `max-h-*`, a page-load race in the composer (a scroll-started load swallowed the ArrowDown into the next page) appeared that the tests had never exercised. Rebuild CSS before trusting a browser test of new UI.
- To make such a race deterministic in a browser test, hold the stub server's answer until the test releases it rather than using fixed delays; a list that does not overflow produces no scroll event from setting scrollTop, so dispatch the event.

In the code: assets/app.css.in → assets/app.css (`npm run build:css`); scripts/check.sh `generated_css_is_current`; src/adapters/http/pages/room_composer.rs `loadMore`/`move`; scripts/tests/room-composer-browser.mjs `holdPages`. Evidence: plan/09-rooms/phases/p06/docs/TASK.md "B3 implementation", logs/b3-r2-composer-browser-prefix.txt.
