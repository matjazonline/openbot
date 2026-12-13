# FTC p05 HANDOFF

- **Phase:** `p05`, workflow `implement-opus-reviewed-2_4`; records in this directory.
- **Worktree:** `/Volumes/ssd1tb/dev/orca-workspaces/openbot/bowhead`, branch `resume-interrupted-task`, start `8e73f7f0`.
- **Roles:** root is author (Opus 5.5 / xhigh). Reviewer B: Fable/medium, agent ID a6917b1357a22aaae.
- **Coordination:** revision 11. Snapshot exclusion `plan/flexible-tracking-crm/phases`.
- **Environment:** FTC-I002; Python 3.9 venv + tomllib shim.
- **State:** **p05 accepted in phase** (2026-12-09): B1 `d0009c09…ae02`, B2 `1b44ddd8f58fc297dfd3cc69d9eca85631a1b8b8dee02aa8bcf75f643c80f4b3` (B PASS FTC-P05-B2-R1, root recomputed; manifest 7 PASS). No open finding. Optional FTC-P05-B2-S1 (per-store 100-item lookups) carried to p06. Nothing committed.
- **Next action:** none in p05. p06 (retention, erasure, final full-suite gate incl. `verify.py full` with `attribution_profiles_browser_`) starts from COORDINATION r14.
- Coordination: revision 12. FTC-N002 acknowledged by p05; FTC-N004 (history FK carries campaign) published to p06.
- **Local browser runs available (2026-12-09).** Pinned Playwright 1.65.1 and Chromium headless shell 159.0.8154.6 are installed in the session scratchpad, not globally and not in the repo. Run browser tests with `ATTRIBUTION_PLAYWRIGHT_MODULE=<scratchpad>/pwci/node_modules/playwright/index.mjs PLAYWRIGHT_BROWSERS_PATH=<scratchpad>/pw/browsers cargo test --locked --offline --lib <prefix> -- --ignored --nocapture`. Baseline: `attribution_dashboard_browser_` passes (`logs/p05-baseline-dashboard-browser.txt`). The scratchpad can be cleared, in which case reinstall with `npm ci` in a copy of `services/attribution/browser/` (lockfile integrity, S1 of FTC-P05-G2-R1) and `npx playwright install chromium`.
- **Earlier browser journeys run once (S1 of FTC-P05-G2-R1, 2026-12-09):** on the current working tree, with Chromium in the scratchpad and without the `test-network-isolation.sh` wrapper that `verify.py full` adds:
  - `attribution_setup_browser_` PASS (12 checks);
  - `attribution_checkout_handoff_browser_` PASS;
  - `attribution_dashboard_browser_` PASS.

  Logs: `logs/p05-existing-browser-<prefix>.txt`. This closes, for this tree, the NOT EXERCISED browser items recorded by p01 and p02. The p06 gate reruns them through `verify.py full`.
