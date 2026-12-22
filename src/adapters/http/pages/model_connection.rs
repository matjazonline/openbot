//! Shared provider, model, and API-key controls used by model configuration forms.

use super::*;

pub(crate) struct ModelConnectionFields<'a> {
    pub agent_id_suffix: Option<&'a str>,
    pub provider: &'a str,
    pub model: &'a str,
}

pub(crate) fn model_connection_fields(fields: &ModelConnectionFields<'_>) -> String {
    let field_id = |name: &str| {
        fields
            .agent_id_suffix
            .map(|suffix| {
                format!(
                    r#" id="agent-{}-{}""#,
                    escape_html_attr(name),
                    escape_html_attr(suffix)
                )
            })
            .unwrap_or_default()
    };
    let selected = |provider: &str| {
        if fields.provider == provider {
            " selected"
        } else {
            ""
        }
    };
    let custom_provider = !fields.provider.is_empty()
        && crate::model_providers::preset_models(fields.provider).is_empty();
    let custom_selected = if custom_provider { " selected" } else { "" };
    let custom_hidden = if custom_provider { "" } else { " hidden" };
    let model_option = |model: &str| {
        let selected = if fields.model == model {
            " selected"
        } else {
            ""
        };
        format!(r#"<option value="{model}"{selected}>{model}</option>"#)
    };
    let model_options = crate::model_providers::preset_models(fields.provider)
        .iter()
        .map(|model| model_option(model))
        .collect::<String>();
    let model_select_hidden = if custom_provider { " hidden" } else { "" };
    let model_select_disabled = if fields.provider.is_empty() {
        " disabled"
    } else {
        ""
    };
    let model_prompt = if fields.provider.is_empty() {
        "Select provider first"
    } else {
        "Select model"
    };

    format!(
        r##"<div class="grid grid-cols-1 gap-4 md:grid-cols-3" data-model-connection>
            <label class="form-control w-full">
                <div class="label"><span class="text-xs opacity-70">LLM Provider</span></div>
                <select class="select w-full font-mono text-sm" data-action="model-provider">
                    <option value="">Server default</option>
                    <option value="google"{google_selected}>google</option>
                    <option value="openai"{openai_selected}>openai</option>
                    <option value="anthropic"{anthropic_selected}>anthropic</option>
                    <option value="xai"{xai_selected}>xai</option>
                    <option value="__custom__"{custom_selected}>Custom…</option>
                </select>
                <input type="text"{provider_id} name="provider" value="{provider}" placeholder="Custom provider" autocomplete="off" class="input mt-2 w-full font-mono text-sm{custom_hidden}">
            </label>
            <label class="form-control w-full">
                <div class="label"><span class="text-xs opacity-70">LLM Model</span></div>
                <select data-model-select class="select w-full font-mono text-sm{model_select_hidden}" data-action="model-select"{model_select_disabled}>
                    <option value="">{model_prompt}</option>
                    {model_options}
                </select>
                <input data-model-input type="text"{model_id} name="model" value="{model}" placeholder="Custom model" autocomplete="off" class="input w-full font-mono text-sm{custom_hidden}">
            </label>
            <label class="form-control w-full">
                <div class="label"><span class="text-xs opacity-70">LLM API Key</span></div>
                <input type="password"{api_key_id} name="api_key" value="" placeholder="API key" autocomplete="new-password" class="input w-full font-mono text-sm">
            </label>
        </div>"##,
        provider_id = field_id("provider"),
        model_id = field_id("model"),
        api_key_id = field_id("api-key"),
        google_selected = selected("google"),
        openai_selected = selected("openai"),
        anthropic_selected = selected("anthropic"),
        xai_selected = selected("xai"),
        custom_selected = custom_selected,
        custom_hidden = custom_hidden,
        model_select_hidden = model_select_hidden,
        model_select_disabled = model_select_disabled,
        model_prompt = model_prompt,
        model_options = model_options,
        provider = escape_html_attr(fields.provider),
        model = escape_html_attr(fields.model),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_choices_follow_the_provider_and_custom_values_remain_editable() {
        let google = model_connection_fields(&ModelConnectionFields {
            agent_id_suffix: None,
            provider: "google",
            model: "gemini-4-neon",
        });
        assert!(google.contains(r#"value="gemini-3.6-flash""#));
        assert!(google.contains(r#"value="gemini-3.7-flash""#));
        assert!(google.contains(r#"value="gemini-4-neon" selected"#));
        assert!(!google.contains(r#"<option value="gpt-5.6-sol""#));
        assert!(google.contains(r#"name="api_key" value="""#));

        let xai = model_connection_fields(&ModelConnectionFields {
            agent_id_suffix: None,
            provider: "xai",
            model: "grok-4.6",
        });
        assert!(xai.contains(r#"value="xai" selected"#));
        assert!(xai.contains(r#"value="grok-4.6" selected"#));
        assert!(!xai.contains(r#"value="__custom__" selected"#));

        let anthropic = model_connection_fields(&ModelConnectionFields {
            agent_id_suffix: None,
            provider: "anthropic",
            model: "claude-sonnet-5-5",
        });
        assert!(anthropic.contains(r#"value="anthropic" selected"#));
        assert!(anthropic.contains(r#"value="claude-opus-5-5""#));
        assert!(anthropic.contains(r#"value="claude-sonnet-5-5" selected"#));
        assert!(!anthropic.contains(r#"value="__custom__" selected"#));

        let custom = model_connection_fields(&ModelConnectionFields {
            agent_id_suffix: None,
            provider: "local&lt;provider",
            model: "local/model",
        });
        assert!(custom.contains(r#"value="__custom__" selected"#));
        assert!(custom.contains(r#"value="local&amp;lt;provider""#));
        assert!(custom.contains(r#"value="local/model""#));
        assert!(custom.contains("data-model-input type=\"text\""));
    }

    #[test]
    fn application_javascript_exposes_server_model_presets_including_gemini_4_neon() {
        let script = super::application_javascript();
        let line = script
            .lines()
            .find_map(|line| line.strip_prefix("var MODEL_PRESETS = "))
            .and_then(|rest| rest.strip_suffix(';'))
            .expect("MODEL_PRESETS declaration in app.js");
        let parsed: serde_json::Value =
            serde_json::from_str(line).expect("MODEL_PRESETS must be valid JSON");
        assert_eq!(
            parsed["google"],
            serde_json::json!(["gemini-3.6-flash", "gemini-3.7-flash", "gemini-4-neon"])
        );
        for provider in crate::model_providers::SUPPORTED_MODEL_PROVIDERS {
            let expected = crate::model_providers::preset_models(provider);
            if expected.is_empty() {
                assert!(parsed.get(provider).is_none());
            } else {
                assert_eq!(parsed[provider], serde_json::json!(expected));
            }
        }
    }
}
