use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock, Mutex, Weak},
};
use tokio::sync::Semaphore;
use uuid::Uuid;

pub(super) struct Barrier {
    pub arrived: Semaphore,
    pub release: Semaphore,
}

static OWNED_JOBS: LazyLock<Mutex<BTreeMap<Uuid, Weak<Barrier>>>> =
    LazyLock::new(|| Mutex::new(BTreeMap::new()));

pub(super) fn install(job: Uuid, barrier: &Arc<Barrier>) {
    OWNED_JOBS
        .lock()
        .unwrap()
        .insert(job, Arc::downgrade(barrier));
}

pub(super) fn remove(job: Uuid) {
    OWNED_JOBS.lock().unwrap().remove(&job);
}

pub(super) async fn after_checked_claim(job: Uuid) {
    let gate = OWNED_JOBS.lock().unwrap().get(&job).and_then(Weak::upgrade);
    if let Some(gate) = gate {
        gate.arrived.add_permits(1);
        gate.release.acquire().await.unwrap().forget();
    }
}
