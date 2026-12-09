//! Signing controls of a webhook trigger (finding 03 #4): rotating a minted secret, setting a
//! secret the provider issued, and the Generic HMAC scheme's configuration fields.
//!
//! Every container that can carry a secret opts out of htmx's history cache (finding 03 #14), so
//! a later history-pushing navigation never writes it to `localStorage`.

use uuid::Uuid;

use crate::application::workflow::triggers_admin::WebhookTriggerView;

/// The badge stating whether the trigger has a signing secret.
pub(super) fn signing_secret_status(webhook: &WebhookTriggerView) -> &'static str {
    match (
        webhook.has_primary_secret,
        webhook.verifier_kind.provider_issues_secret(),
    ) {
        (false, true) => {
            r#"<span class="badge badge-warning badge-sm">No secret yet. Set the provider's signing secret to activate</span>"#
        }
        (false, false) => {
            r#"<span class="badge badge-warning badge-sm">No secret yet. Set one or rotate to generate one, then activate</span>"#
        }
        (true, _) => "",
    }
}

const GRACE_OPTIONS: &str = r#"<option value="24" selected>24 hours (recommended)</option>
                                <option value="1">1 hour</option>
                                <option value="72">72 hours</option>
                                <option value="0">Immediate revoke (0h)</option>"#;

/// The forms that replace the trigger's signing secret. A provider-issued scheme offers only
/// "Set signing secret", since a minted secret would be one the provider never sends with.
pub(super) fn signing_secret_forms(webhook: &WebhookTriggerView, company_id: Uuid) -> String {
    let id = webhook.id.as_uuid();
    let rotate = if webhook.verifier_kind.provider_issues_secret() {
        String::new()
    } else {
        format!(
            r##"<form method="post" action="/ui/triggers/webhooks/{id}/rotate?company_id={company_id}"
                        hx-post="/ui/triggers/webhooks/{id}/rotate?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-disabled-elt="find button[type=submit]"
                        class="flex flex-wrap items-end gap-2 pt-2 border-t border-base-300">
                        <label class="flex flex-col gap-1">
                            <span class="text-xs">Dual-secret grace window</span>
                            <select name="grace_hours" class="select select-sm">
                                {GRACE_OPTIONS}
                            </select>
                        </label>
                        <button type="submit" class="btn btn-warning btn-xs">
                            Rotate secret
                            <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                        </button>
                    </form>"##
        )
    };
    format!(
        r##"{rotate}
                    <form id="webhook-set-secret" method="post" hx-history="false"
                        action="/ui/triggers/webhooks/{id}/secret?company_id={company_id}"
                        hx-post="/ui/triggers/webhooks/{id}/secret?company_id={company_id}"
                        hx-target="#trigger-detail-pane" hx-swap="outerHTML"
                        hx-disabled-elt="find button[type=submit]"
                        class="flex flex-col gap-2 pt-2 border-t border-base-300">
                        <label class="flex flex-col gap-1">
                            <span class="text-xs">Signing secret issued by the provider</span>
                            <input type="password" name="secret" required minlength="16" maxlength="512"
                                autocomplete="off" spellcheck="false" class="input input-sm w-full font-mono" />
                        </label>
                        <div class="flex flex-wrap items-end gap-2">
                            <label class="flex flex-col gap-1">
                                <span class="text-xs">Keep the previous secret for</span>
                                <select name="grace_hours" class="select select-sm">
                                    {GRACE_OPTIONS}
                                </select>
                            </label>
                            <button type="submit" class="btn btn-primary btn-xs">
                                Set signing secret
                                <span class="htmx-indicator loading loading-spinner loading-xs"></span>
                            </button>
                        </div>
                    </form>"##
    )
}

/// Configuration fields of the Generic HMAC-SHA256 preset; ignored for the other presets.
pub(super) fn generic_verifier_fields() -> &'static str {
    r#"<fieldset class="fieldset rounded-box border border-base-300 p-3">
                    <legend class="fieldset-legend text-xs">Generic HMAC-SHA256 only</legend>
                    <div class="grid grid-cols-1 gap-3 md:grid-cols-3">
                        <label class="flex flex-col gap-1 w-full">
                            <span class="text-xs font-medium">Signature header</span>
                            <input type="text" name="generic_signature_header" placeholder="x-signature"
                                maxlength="64" class="input input-sm w-full font-mono" />
                        </label>
                        <label class="flex flex-col gap-1 w-full">
                            <span class="text-xs font-medium">Signature prefix (optional)</span>
                            <input type="text" name="generic_signature_prefix" placeholder="sha256="
                                maxlength="32" class="input input-sm w-full font-mono" />
                        </label>
                        <label class="flex flex-col gap-1 w-full">
                            <span class="text-xs font-medium">Encoding</span>
                            <select name="generic_encoding" class="select select-sm w-full">
                                <option value="hex" selected>hex</option>
                                <option value="base64">base64</option>
                            </select>
                        </label>
                        <label class="flex flex-col gap-1 w-full">
                            <span class="text-xs font-medium">Signed timestamp header (optional)</span>
                            <input type="text" name="generic_timestamp_header" placeholder="x-timestamp"
                                maxlength="64" class="input input-sm w-full font-mono" />
                        </label>
                        <label class="flex flex-col gap-1 w-full">
                            <span class="text-xs font-medium">Delivery id header (optional, display only)</span>
                            <input type="text" name="generic_delivery_id_header" placeholder="x-delivery-id"
                                maxlength="64" class="input input-sm w-full font-mono" />
                        </label>
                        <label class="flex flex-col gap-1 w-full">
                            <span class="text-xs font-medium">Timestamp tolerance (seconds)</span>
                            <input type="number" name="generic_tolerance_seconds" value="300" min="10" max="3600"
                                class="input input-sm w-full" />
                        </label>
                    </div>
                </fieldset>"#
}
