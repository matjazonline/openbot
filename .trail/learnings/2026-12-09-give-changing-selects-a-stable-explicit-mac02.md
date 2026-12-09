---
title: Give changing selects a stable explicit label
author: Mac02
date: 2026-12-09
branch: main
id: l-25e30f47
scope: repo
status: active
replaces: l-73b4ae1a
src: agent
touches:
  - services/attribution/assets/setup.html
  - services/attribution/assets/app.css
  - services/attribution/browser/setup.mjs
---

## Decided
Use a separate label with an explicit for/id association for the verified-domain select. Keep browser tests selecting it by its exact label. Rebuilding option text must not change the control's user-facing label.

## Tried and ruled out
The setup browser journey repeatedly timed out on getByLabel("Verified domain", {exact:true}) after DNS verification had succeeded. Disabling action buttons through refresh did not resolve it. The original label wrapped the select and its changing option text. Replacing that wrapping label with an explicit association made the complete eight-check journey pass, without loosening the locator or bypassing the form.

## Watch out
A passing API test cannot establish that the rendered form can be used by its label. Keep the complete keyboard/form journey. Also keep [hidden] explicitly hidden when author CSS sets display on forms or labels, so member views do not reveal management controls.

In the code: services/attribution/assets/setup.html, assets/app.css, browser/setup.mjs. Evidence: plan/attribution-service/phases/p04/docs/logs/AS-P04-browser-3.txt and AS-P04-browser-4.txt (fail), AS-P04-browser-5.txt (pass).
