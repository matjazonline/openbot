//! Pure formatter for thread failure notes (`plan/.archive/agent-builder-debugging/04-failure-note-in-thread.md`).
//!
//! Produces a short, UTF-8-safe bounded `system_event` body (<= 1 KiB) naming the failing step,
//! failure code, and — when the thread audience permits — the last tool error from the step's
//! harness checkpoint.

/// Hard UTF-8 byte bound for a thread failure note body (plan `04-failure-note-in-thread.md` §2).
pub const MAX_FAILURE_NOTE_BYTES: usize = 1024;

/// Last tool error recorded in a failing step's harness checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastToolError {
    pub tool_id: String,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

/// Format a thread failure note within `MAX_FAILURE_NOTE_BYTES`.
pub fn format_failure_note(
    step_id: &str,
    failure_code: &str,
    last_tool_error: Option<&LastToolError>,
) -> String {
    format_failure_note_bounded(
        step_id,
        failure_code,
        last_tool_error,
        MAX_FAILURE_NOTE_BYTES,
    )
}

/// Format a thread failure note bounded to at most `max_bytes` UTF-8 bytes.
pub fn format_failure_note_bounded(
    step_id: &str,
    failure_code: &str,
    last_tool_error: Option<&LastToolError>,
    max_bytes: usize,
) -> String {
    let base = format!("Run failed at step {step_id}: {failure_code}.");
    let full = match last_tool_error.and_then(format_tool_error) {
        Some(detail) => {
            if detail.ends_with('.') {
                format!("{base} Last tool error: {detail}")
            } else {
                format!("{base} Last tool error: {detail}.")
            }
        }
        None => base,
    };
    truncate_utf8_bytes(full, max_bytes)
}

fn format_tool_error(error: &LastToolError) -> Option<String> {
    let tool = normalize_inline(&error.tool_id);
    let code = error
        .error_code
        .as_deref()
        .map(normalize_inline)
        .filter(|s| !s.is_empty());
    let message = error
        .error_message
        .as_deref()
        .map(normalize_inline)
        .filter(|s| !s.is_empty());

    let head = match (tool.is_empty(), code) {
        (false, Some(code)) => format!("{tool} {code}"),
        (false, None) => tool,
        (true, Some(code)) => code,
        (true, None) => String::new(),
    };

    match (head.is_empty(), message) {
        (false, Some(msg)) => Some(format!("{head} — {msg}")),
        (false, None) => Some(head),
        (true, Some(msg)) => Some(msg),
        (true, None) => None,
    }
}

fn normalize_inline(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn truncate_utf8_bytes(mut text: String, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text;
    }
    const ELLIPSIS: &str = "...";
    if max_bytes <= ELLIPSIS.len() {
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        return text;
    }
    let mut end = max_bytes - ELLIPSIS.len();
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    while text.ends_with(char::is_whitespace) {
        text.pop();
    }
    text.push_str(ELLIPSIS);
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_failure_note_format_without_and_with_tool_error() {
        assert_eq!(
            format_failure_note("draft", "agent.budget", None),
            "Run failed at step draft: agent.budget."
        );

        let err = LastToolError {
            tool_id: "plan_blueprint".into(),
            error_code: Some("blueprint.invalid".into()),
            error_message: Some(
                "unit.units[0].desks[0].bindings[0].template:\n  expected struct TemplateBindingSpec"
                    .into(),
            ),
        };
        assert_eq!(
            format_failure_note("draft", "agent.budget", Some(&err)),
            "Run failed at step draft: agent.budget. Last tool error: plan_blueprint blueprint.invalid — unit.units[0].desks[0].bindings[0].template: expected struct TemplateBindingSpec."
        );

        let code_only = LastToolError {
            tool_id: "plan_blueprint".into(),
            error_code: Some("blueprint.invalid".into()),
            error_message: None,
        };
        assert_eq!(
            format_failure_note("draft", "agent.budget", Some(&code_only)),
            "Run failed at step draft: agent.budget. Last tool error: plan_blueprint blueprint.invalid."
        );
    }

    #[test]
    fn run_failure_note_format_bounds_multibyte_utf8_at_1kib() {
        let err = LastToolError {
            tool_id: "plan_blueprint".into(),
            error_code: Some("blueprint.invalid".into()),
            error_message: Some("é".repeat(1200)),
        };
        let note = format_failure_note("draft", "agent.budget", Some(&err));
        assert!(note.len() <= MAX_FAILURE_NOTE_BYTES, "len={}", note.len());
        assert!(note.ends_with("..."), "{note}");
        assert!(note.starts_with("Run failed at step draft: agent.budget. Last tool error: "));
    }
}
