pub mod guard;
pub mod meetings;
pub mod resend_api;
pub mod sendgrid;
pub mod slack;
pub mod teams;
pub mod triggers;
pub mod whatsapp;

#[cfg(test)]
mod cross_transport_webhook_tests;

use axum::Router;

use crate::adapters::http::app_state::AppState;

pub fn router() -> Router<AppState> {
    Router::new()
        .merge(meetings::router())
        .merge(resend_api::router())
        .merge(sendgrid::router())
        .merge(slack::router())
        .merge(teams::router())
        .merge(triggers::router())
        .merge(whatsapp::router())
}
