---
title: TLS integration fixtures need a separate CA and server certificate
author: Mac02
date: 2026-12-09
branch: main
id: l-900f71b2
scope: repo
status: active
replaces: l-a47308cb
src: agent
touches:
  - scripts/attribution/topology.py
---

## Decided
Use an ephemeral CA trust anchor and a separately signed server leaf with CA:FALSE,
serverAuth and the actual host SANs when exercising application HTTPS. Install only
the CA in the container trust store; keep normal application verification enabled.
Pin the fixture leaf key for the local browser when avoiding machine-wide trust edits.

## Tried and ruled out
Serving the self-signed CA itself worked for the browser/OpenSSL fixture but the
actual attribution-to-Openbot callback failed with HTTP 503. Replacing it with a
CA-signed server leaf allowed the real PKCE exchange to complete. Browser HTTPS
success alone did not establish that the application's TLS verifier accepted it.

## Watch out
A test-only TLS bypass can conceal an invalid fixture certificate. Keep the trusted
and untrusted checks separate, and do not claim an OpenSSL probe alone exercises the
application transport. The fixture key is public test material, never a production key.

In the code: scripts/attribution/topology.py; p09 logs AS-P09-topologies-7.txt and
AS-P09-topologies-8.txt retain the failed and corrected callback evidence.
