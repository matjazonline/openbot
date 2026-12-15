# Pinned coordination snapshot for FBL-P01-B1-G1 (rev 1)

Authority: `/Users/mac02/dev/openbot/plan/feedback-learning/COORDINATION.md`
Revision: 1

Plan-wide instructions:
- `FBL-I001 / r1`: No backward compatibility; edit init migration in place, reset local/test DBs, regenerate `.sqlx/`.
- `FBL-I002 / r1`: Sequential phase execution (p01–p06) in `/Users/mac02/dev/openbot` on `main`, resetting Reviewer (B) and re-checking `agy usage --json` at each phase boundary.
- `FBL-I003 / r1`: Single integration owner for shared surfaces (init migration, `.sqlx/`, `PREPARED_AGENT_VERSION` & SQL readers, step registry, routes, shared CSS).

Cross-phase notices: None.
