---
title: Include key identifiers in temporary TLS certificates
author: Mac02
date: 2026-12-09
branch: main
id: l-c5c55bd0
scope: repo
status: active
replaces: l-4be3169b
src: agent
touches:
  - scripts/attribution/topology.py
---

## Decided
Temporary HTTPS fixtures explicitly include subject key identifiers on the CA and leaf, plus the leaf authority key identifier. Verification explicitly enables VERIFY_X509_STRICT so older Python versions exercise the same certificate requirements as Python3.13.

## Tried and ruled out
A valid separate CA/leaf pair passed Chromium, Rust and older Python while the production-image topology readiness loop failed on Python3.13. A local HTTPS reproduction isolated Missing Authority Key Identifier. Extending the readiness deadline or disabling strict TLS would hide a malformed fixture instead of fixing it. Adding the identifiers made both full production topologies pass without changing applications or timeouts.

## Watch out
Do not classify a swallowed certificate error as application startup failure. Python's default verification flags vary across versions; preserve the trusted positive path and the untrusted-CA rejection assertion. Unrelated certificates in other fixtures still need their own evidence and scope.

In the code: scripts/attribution/topology.py main() and Fixture.wait_http(); plan/attribution-service/phases/p10/docs/logs/AS-P10-topology-certificate-diagnostic.txt, AS-P10-production-topologies-current-2.txt and AS-P10-production-topologies-current-3.txt.
