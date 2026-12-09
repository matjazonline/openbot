---
title: Run grouped verification gates outside Bash conditions
author: Mac02
date: 2026-12-09
branch: main
id: l-f6993c76
scope: repo
status: active
replaces: l-07b51ae9
src: agent
touches:
  - scripts/check.sh
  - scripts/check-support.sh
  - scripts/tests/check-runner.py
---

## Decided
The local full-suite runner invokes each gate as an ordinary command, captures its status, and only then branches to record PASS or FAIL. Grouped gates run in subshells with set -e so a failed prerequisite stops that group while the parent can continue other groups.

## Tried and ruled out
Wrapping a grouped shell function in `if "$@"` disables Bash errexit throughout the function, even when the function explicitly enables set -e. A failing build can then be followed by a successful command and the gate is reported as passing. A focused shell probe and a regression test reproduce that failure without running application suites.

## Watch out
Do not restore a conditional invocation of a grouped gate while simplifying the runner. Keep the fail-fast and continue-after-failure tests, and explicitly register new script suites so the local entrypoint cannot silently drift away from CI.

In the code: scripts/check.sh gate(); scripts/check-support.sh; scripts/tests/check-runner.py. The user identifies scripts/check.sh as the full-suite entrypoint; reviewing or editing its registration does not by itself request a full-suite execution.
