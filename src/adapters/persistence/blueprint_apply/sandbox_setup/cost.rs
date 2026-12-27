//! The paired measurement rule uses successful complete attempts in both load modes.
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub(super) struct Pair {
    pub instantiate: Duration,
    pub teardown: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Percentiles {
    median: Duration,
    p95: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Distribution {
    instantiate: Percentiles,
    teardown: Percentiles,
    paired: Percentiles,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Granularity {
    Attempt,
    SubjectRepeat,
}

const OBSERVATIONS: usize = 32;
const THRESHOLD: Duration = Duration::from_secs(2);

pub(super) fn distribution(samples: &[Option<Pair>]) -> Option<Distribution> {
    if samples.len() < OBSERVATIONS {
        return None;
    }
    let pairs = samples.iter().copied().collect::<Option<Vec<_>>>()?;
    let collect = |select: fn(&Pair) -> Duration| -> Percentiles {
        let mut durations: Vec<_> = pairs.iter().map(select).collect();
        durations.sort_unstable();
        Percentiles {
            median: durations[durations.len().div_ceil(2) - 1],
            p95: durations[durations.len().saturating_mul(95).div_ceil(100) - 1],
        }
    };
    Some(Distribution {
        instantiate: collect(|pair| pair.instantiate),
        teardown: collect(|pair| pair.teardown),
        paired: collect(|pair| pair.instantiate.saturating_add(pair.teardown)),
    })
}

pub(super) fn granularity(solo: &[Option<Pair>], parallel: &[Option<Pair>]) -> Option<Granularity> {
    let solo = distribution(solo)?;
    let parallel = distribution(parallel)?;
    Some(if solo.paired.p95.max(parallel.paired.p95) <= THRESHOLD {
        Granularity::Attempt
    } else {
        Granularity::SubjectRepeat
    })
}

fn pair(instantiate_ms: u64, teardown_ms: u64) -> Option<Pair> {
    Some(Pair {
        instantiate: Duration::from_millis(instantiate_ms),
        teardown: Duration::from_millis(teardown_ms),
    })
}

#[test]
fn sandbox_instantiate_cost_pairs_divergent_phase_outliers_before_ranking() {
    let mut above = vec![pair(800, 800); 30];
    above.extend([pair(1600, 800), pair(800, 1600)]);
    let mut below = vec![pair(800, 800); 28];
    below.extend([
        pair(500, 1300),
        pair(500, 1300),
        pair(1300, 500),
        pair(1300, 500),
    ]);
    assert_eq!(
        distribution(&above).unwrap().paired.p95,
        Duration::from_millis(2400)
    );
    assert_eq!(
        distribution(&below).unwrap().paired.p95,
        Duration::from_millis(1800)
    );
    assert_eq!(
        granularity(&above, &below),
        Some(Granularity::SubjectRepeat)
    );
    assert_eq!(
        granularity(&below, &above),
        Some(Granularity::SubjectRepeat)
    );
    assert_eq!(granularity(&below, &below), Some(Granularity::Attempt));
}

#[test]
fn sandbox_instantiate_cost_exact_threshold_and_incomplete_pairs() {
    let exact = vec![pair(900, 1100); OBSERVATIONS];
    let above = vec![
        Some(Pair {
            instantiate: Duration::from_millis(900),
            teardown: Duration::from_millis(1100) + Duration::from_nanos(1)
        });
        OBSERVATIONS
    ];
    assert_eq!(granularity(&exact, &exact), Some(Granularity::Attempt));
    assert_eq!(
        granularity(&exact, &above),
        Some(Granularity::SubjectRepeat)
    );
    assert_eq!(granularity(&exact, &[]), None);
    assert_eq!(granularity(&exact[..31], &exact), None);
    let mut failed = exact.clone();
    failed[0] = None;
    assert_eq!(granularity(&exact, &failed), None);
}

#[derive(Clone, Copy, Debug)]
pub(super) struct InstallRows {
    pub inserted: i64,
    pub updated: i64,
    pub deleted: i64,
}

tokio::task_local! {
    static INSTALL_ROWS: std::cell::Cell<Option<InstallRows>>;
}

pub(super) async fn measured_rows<T>(install: impl Future<Output = T>) -> (T, InstallRows) {
    INSTALL_ROWS
        .scope(std::cell::Cell::new(None), async move {
            let result = install.await;
            let rows = INSTALL_ROWS
                .with(std::cell::Cell::get)
                .expect("real attempt install sampled its write transaction");
            (result, rows)
        })
        .await
}

pub(super) async fn observe_install_rows(
    tx: &mut sqlx::PgConnection,
) -> crate::app_error::AppResult<()> {
    if INSTALL_ROWS.try_with(|_| ()).is_ok() {
        let (inserted, updated, deleted) = sqlx::query_as(
            "SELECT coalesce(sum(n_tup_ins),0)::bigint, coalesce(sum(n_tup_upd),0)::bigint,
                    coalesce(sum(n_tup_del),0)::bigint FROM pg_stat_xact_user_tables",
        )
        .fetch_one(tx)
        .await?;
        INSTALL_ROWS.with(|rows| {
            rows.set(Some(InstallRows {
                inserted,
                updated,
                deleted,
            }))
        });
    }
    Ok(())
}
