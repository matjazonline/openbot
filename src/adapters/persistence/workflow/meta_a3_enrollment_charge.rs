use super::*;
use crate::adapters::persistence::workflow::meta_r49_observation as trace;
use crate::application::workflow::mcp::ReviewSessionIdentity;
use crate::entities::mcp::CompanyMcpConnection;
use chrono::{DateTime, TimeDelta, Utc};

const CLAIM: &str = "claim_meta_financial_enrollment";
const BEGIN: &str = "r52_enrollment_begin";
const RETURNED: &str = "r52_enrollment_returned";

pub(super) struct Enrollment {
    pin: trace::Pin,
    identity: ReviewSessionIdentity,
    detail: Value,
}

impl Enrollment {
    pub(super) fn begin(
        company: CompanyId,
        actor: Uuid,
        authority: &CompanyMcpConnection,
        token: &SecretString,
        scope: (&Value, &Value),
    ) -> Self {
        let identity = ReviewSessionIdentity::for_bearer(authority.endpoint.clone(), token);
        let pin = trace::Pin {
            company: company.as_uuid(),
            connection: authority.id,
            revision: authority.revision,
            credential_revision: authority.credential_revision,
        };
        let detail = json!({
            "purpose":CLAIM, "actor":actor, "installation":scope.0, "enrollment":scope.1, "pin":pin,
        });
        trace::marker(BEGIN, || detail.clone());
        Self {
            pin,
            identity,
            detail,
        }
    }

    pub(super) fn returned(&self) {
        trace::marker(RETURNED, || self.detail.clone());
    }

    fn receipt(&self) -> TracedDebit {
        assert!(trace::healthy(), "R52 enrollment evidence overflowed");
        enrollment_debit(
            &trace::snapshot(),
            &trace::Lane::from_identity(&self.identity),
            self.pin,
            &self.detail,
        )
        .expect("only the exact fixture enrollment discovery and its one close are allowed")
    }

    pub(super) async fn verify_before_hold(&self, p: &PostgresPersistence) -> Value {
        let debit = self.receipt();
        let row: (DateTime<Utc>, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as(
            "SELECT expires_at,closed_at,retain_until FROM workflow_mcp_review_debits d
             WHERE (d.endpoint,d.credential,d.id)=($1,$2,$3)
               AND (d.discovery_company_id,d.discovery_connection_id,d.discovery_revision,d.discovery_credential_revision)=($4,$5,$6,$7)
               AND d.job_id IS NULL AND d.execution_generation IS NULL
               AND d.origin_turn IS NULL AND d.origin_purpose IS NULL AND d.closed_at IS NOT NULL"
        ).bind(self.identity.endpoint.as_str()).bind(self.identity.credential.as_slice()).bind(debit.id)
         .bind(self.pin.company).bind(self.pin.connection).bind(self.pin.revision).bind(self.pin.credential_revision)
         .fetch_one(p.pool()).await.unwrap();
        let reserved = row.0 - TimeDelta::seconds(40);
        assert_eq!(row.0, debit.expires);
        assert!(reserved <= row.1 && row.1 < row.0);
        assert_eq!(row.2, row.1 + TimeDelta::seconds(60));
        json!({
            "purpose":CLAIM, "pin":self.pin,"lane":trace::Lane::from_identity(&self.identity),
            "actor":self.detail["actor"],"installation":self.detail["installation"],
            "enrollment":self.detail["enrollment"],"debit":debit.id,"reserved_at":reserved,
            "expires_at":row.0,"closed_at":row.1,"retain_until":row.2,"call_ns":debit.call_ns,
        })
    }

    pub(super) async fn verify_no_work(
        &self,
        p: &PostgresPersistence,
    ) -> (i64, i64, i64, i64, i64) {
        let debit = self.receipt();
        let counts = sqlx::query_as(
            "SELECT (SELECT count(*) FROM workflow_runs WHERE company_id=$1),
                    (SELECT count(*) FROM background_tasks WHERE company_id=$1),
                    (SELECT count(*) FROM workflow_mcp_review_debits WHERE job_id IS NOT NULL),
                    (SELECT count(*) FROM workflow_mcp_protected_request_uses WHERE company_id=$1),
                    (SELECT count(*) FROM workflow_mcp_review_debits WHERE (endpoint,credential,id) <> ($2,$3,$4))"
        ).bind(self.pin.company).bind(self.identity.endpoint.as_str())
         .bind(self.identity.credential.as_slice()).bind(debit.id).fetch_one(p.pool()).await.unwrap();
        assert!(
            no_work(counts),
            "R52 diagnostic admitted or funded disallowed work: {counts:?}"
        );
        counts
    }
}

fn no_work(counts: (i64, i64, i64, i64, i64)) -> bool {
    counts == (0, 0, 0, 0, 0)
}

#[derive(Debug)]
struct TracedDebit {
    id: Uuid,
    expires: DateTime<Utc>,
    call_ns: [u64; 4],
}

fn enrollment_debit(
    events: &[trace::Received],
    enrollment_lane: &trace::Lane,
    enrollment_pin: trace::Pin,
    detail: &Value,
) -> Option<TracedDebit> {
    let [begin, charge, close, returned] = events else {
        return None;
    };
    let (
        trace::Evidence::Marker {
            name: BEGIN,
            detail: start,
        },
        trace::Evidence::OtherCharge {
            owner: "discovery",
            lane,
            debit,
            exact,
        },
        trace::Evidence::DebitClosed {
            lane: closed_lane,
            debit: closed_debit,
            changed: 1,
            retry_after: None,
        },
        trace::Evidence::Marker {
            name: RETURNED,
            detail: finish,
        },
    ) = (
        &begin.evidence,
        &charge.evidence,
        &close.evidence,
        &returned.evidence,
    )
    else {
        return None;
    };
    if start != detail
        || finish != detail
        || lane != enrollment_lane
        || closed_lane != lane
        || closed_debit != debit
        || exact["pin"] != json!(enrollment_pin)
    {
        return None;
    }
    let call_ns = [
        begin.monotonic_ns,
        charge.monotonic_ns,
        close.monotonic_ns,
        returned.monotonic_ns,
    ];
    if !call_ns.windows(2).all(|p| p[0] < p[1]) {
        return None;
    }
    let expires = serde_json::from_value(exact["expires"].clone()).ok()?;
    Some(TracedDebit {
        id: *debit,
        expires,
        call_ns,
    })
}

#[test]
fn r52_enrollment_trace_rejects_non_enrollment_work() {
    let lane = trace::Lane::from_parts("http://localhost:5000/audience".into(), [1; 32]);
    let pin = trace::Pin {
        company: Uuid::new_v4(),
        connection: Uuid::new_v4(),
        revision: 1,
        credential_revision: 2,
    };
    let debit = Uuid::new_v4();
    let now = Utc::now();
    let detail = json!({"purpose":CLAIM,"pin":pin});
    let mut events = [
        trace::Evidence::Marker {
            name: BEGIN,
            detail: detail.clone(),
        },
        trace::Evidence::OtherCharge {
            owner: "discovery",
            lane: lane.clone(),
            debit,
            exact: json!({"pin":pin,"expires":now}),
        },
        trace::Evidence::DebitClosed {
            lane: lane.clone(),
            debit,
            changed: 1,
            retry_after: None,
        },
        trace::Evidence::Marker {
            name: RETURNED,
            detail: detail.clone(),
        },
    ]
    .into_iter()
    .enumerate()
    .map(|(i, evidence)| trace::Received {
        monotonic_ns: i as u64 + 1,
        utc: now,
        evidence,
    })
    .collect::<Vec<_>>();
    let match_debit = |events: &[trace::Received]| enrollment_debit(events, &lane, pin, &detail);
    assert_eq!(match_debit(&events).unwrap().id, debit);
    let valid = events.clone();
    events.push(events[1].clone());
    assert!(match_debit(&events).is_none());
    events.clone_from(&valid);
    events[2].monotonic_ns = events[3].monotonic_ns;
    assert!(match_debit(&events).is_none());
    events.clone_from(&valid);
    events[2].evidence = trace::Evidence::DebitClosed {
        lane: lane.clone(),
        debit: Uuid::new_v4(),
        changed: 1,
        retry_after: None,
    };
    assert!(match_debit(&events).is_none());
    events.clone_from(&valid);
    events[1].evidence = trace::Evidence::OtherCharge {
        owner: "discovery",
        lane: lane.clone(),
        debit,
        exact: json!({"pin":trace::Pin{connection:Uuid::new_v4(),..pin},"expires":now}),
    };
    assert!(match_debit(&events).is_none());
    events.clone_from(&valid);
    events[1].evidence = trace::Evidence::OtherCharge {
        owner: "worker_data",
        lane: lane.clone(),
        debit,
        exact: json!({"pin":pin,"expires":now}),
    };
    assert!(match_debit(&events).is_none());
    for counts in [
        (1, 0, 0, 0, 0),
        (0, 1, 0, 0, 0),
        (0, 0, 1, 0, 0),
        (0, 0, 0, 1, 0),
        (0, 0, 0, 0, 1),
    ] {
        assert!(!no_work(counts));
    }
}
