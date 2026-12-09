//! Signed inbound webhook signature verification, pre-parse ingress rate limiting, and
//! fail-closed ingestion service (plan/.archive/07-external-event-triggers 02A).

pub mod ingress;
pub mod rate_limit;
pub mod verifiers;
