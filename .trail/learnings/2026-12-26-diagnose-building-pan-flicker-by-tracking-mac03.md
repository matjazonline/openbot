---
title: Diagnose Building pan flicker by tracking the same exposed floor points across camera moves
author: Mac03
date: 2026-12-26
branch: main
id: l-1e1a5248
scope: repo
status: active
src: agent
touches:
  - assets/building/scene-kit.js
---

## Decided
Check for z-fighting first when exposed floor patches alternate gray and brass. Keeping the same camera sweep and raising only the slab in memory stopped all 200 sampled color switches on both pan and zoom. This identifies competing top faces without changing the shipped geometry.

## Tried and ruled out
Raw brightness changes gave false positives because highlights move with the camera. Classifying material changes by red minus blue isolated the switching. The sweep stayed below Tower zoom with motion reduced, all models loaded and a stable build count.

## Watch out
The horizontal brass trim spans the entire slab. The cap below the open floor or the grass under the lobby also reaches the slab top. Keep one visible face per surface. The diagnostic uses a specific mesh scale and light palette, so revisit its control when geometry changes.

In the code: assets/building/scene-kit.js and plan/improve-3d/probe-flicker.mjs. Run BROWSER_CHANNEL=chrome node plan/improve-3d/probe-flicker.mjs.
