pub mod browse;
pub mod ports;
pub mod publication;
pub mod webhook;

use std::sync::Arc;

#[cfg_attr(test, derive(Clone))]
pub struct MeetingServices {
    pub providers: Arc<dyn ports::MeetingProviderDirectory>,
    pub storage: Option<Arc<dyn ports::MeetingObjectStorage>>,
    pub stt: Option<Arc<dyn ports::SpeechToTextProvider>>,
    pub policy: Arc<dyn ports::MeetingEgressPolicy>,
    pub runtime: Option<Arc<MeetingRuntime>>,
}

#[cfg_attr(test, derive(Clone))]
pub struct MeetingRuntime {
    pub deletion: Arc<deletion::MeetingDeletion>,
    pub erasure: Arc<deletion::MeetingErasureWorker>,
    pub browser: Arc<browse::MeetingBrowser>,
    pub admission: Arc<dispatch::MeetingAdmission>,
    pub capture: Arc<in_person::InPersonCapture>,
    pub calendar_browser: Arc<dyn calendar_sync::CalendarBrowser>,
    pub calendar_authorizations: Arc<dyn calendar_sync::CalendarAuthorizations>,
    pub calendar: Arc<calendar_sync::MeetingCalendarSync>,
    pub dispatch: Arc<dispatch::MeetingDispatchWorker>,
    pub recordings: Arc<in_person::RecordingWorker>,
    pub media: Option<Arc<transcription::MeetingMediaWorker>>,
    pub export_cleanup: Option<Arc<transcription::MeetingExportCleanupWorker>>,
    pub recovery: Option<Arc<transcription::MeetingAudioRecovery>>,
    pub publication: Option<Arc<publication::MeetingPublicationWorker>>,
}

pub mod calendar_sync;
pub mod deletion;
pub mod dispatch;
pub mod in_person;
pub mod transcript;
pub mod transcription;

pub(super) async fn run_worker<F, Fut>(stop: &tokio_util::sync::CancellationToken, mut step: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = crate::app_error::AppResult<bool>>,
{
    loop {
        let delay = tokio::select! {
            biased;
            _ = stop.cancelled() => return,
            result = tokio::time::timeout(std::time::Duration::from_secs(60), step()) => match result {
                Ok(Ok(true)) => std::time::Duration::from_millis(25),
                Ok(Ok(false)) => std::time::Duration::from_secs(2),
                _ => {
                    tracing::warn!("Meeting worker could not advance its durable work");
                    std::time::Duration::from_secs(2)
                }
            },
        };
        tokio::select! {
            _ = stop.cancelled() => return,
            _ = tokio::time::sleep(delay) => {},
        }
    }
}
