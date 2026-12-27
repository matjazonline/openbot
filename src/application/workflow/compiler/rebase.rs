use super::{Diagnostic, SourceSpan, parse_workflow};
use crate::domain::workflow::{VersionId, WorkflowId};

pub const MAX_SOURCE_BYTES: usize = 262_144;

/// Trusted bounded decoder boundary. Implementations preserve exact source and
/// byte spans and reject unsupported YAML, aliases, duplicate keys and budgets.
pub trait SourceDecoder: Send + Sync {
    fn decode(&self, source: &str) -> Result<super::DecodedSource, Diagnostic>;
}

/// Trusted encoder boundary, the decoder's inverse: the text decodes back to the same values in
/// the same order, within `MAX_SOURCE_BYTES`.
pub trait SourceEncoder: Send + Sync {
    fn encode(&self, source: &super::SourceNode) -> Result<String, Diagnostic>;
}

/// Change only the located root scalar, then decode and type-check the result.
/// Child pins and identical text in literals/comments are never rewritten.
pub fn rebase_workflow_id(
    decoder: &impl SourceDecoder,
    source: &str,
    destination: WorkflowId,
) -> Result<String, Diagnostic> {
    let decoded = decoder.decode(source)?;
    let version = VersionId::new(uuid::Uuid::nil());
    let parsed = parse_workflow(&decoded, version)?;
    let span = parsed.locations["/workflow_id"];
    if destination.as_uuid().is_nil() || destination == parsed.definition.workflow_id {
        return Err(error(
            "copy.identity",
            "A fresh non-nil workflow identity is required",
            span,
        ));
    }
    let scalar = source.get(span.start..span.end).ok_or_else(|| {
        error(
            "copy.span",
            "Decoder returned an invalid scalar byte span",
            span,
        )
    })?;
    // Preserve ordinary quoted scalar style; unusual YAML scalar forms are
    // replaced as one complete scalar, never by searching for UUID text.
    let replacement = replacement_scalar(scalar, &destination.to_string());
    let size = source.len() - scalar.len() + replacement.len();
    if size > MAX_SOURCE_BYTES {
        return Err(error(
            "source.limit",
            "Rebased source exceeds 256 KiB",
            span,
        ));
    }
    let mut result = String::with_capacity(size);
    result.push_str(&source[..span.start]);
    result.push_str(&replacement);
    result.push_str(&source[span.end..]);
    let checked = decoder.decode(&result)?;
    if parse_workflow(&checked, version)?.definition.workflow_id != destination {
        return Err(error(
            "copy.identity",
            "Rebased root identity does not match destination",
            span,
        ));
    }
    Ok(result)
}

/// Point one `agent.run` step's literal agent at `agent` (p08 D2.3): only the located scalar
/// changes, written double-quoted so no slug can read as another YAML type, then the result is
/// decoded and checked. Assistant provisioning uses it on a shipped reply-mode template.
pub fn retarget_agent(
    decoder: &impl SourceDecoder,
    source: &str,
    step: &str,
    agent: &str,
) -> Result<String, Diagnostic> {
    let pointer = format!("/steps/{step}/with/agent/literal");
    let decoded = decoder.decode(source)?;
    let version = VersionId::new(uuid::Uuid::nil());
    let parsed = parse_workflow(&decoded, version)?;
    let invalid = |message: &str, span| Diagnostic::at("provision.agent", message, &pointer, span);
    let span = *parsed.locations.get(&pointer).ok_or_else(|| {
        invalid(
            "The template has no literal agent here",
            parsed.locations[""],
        )
    })?;
    if agent.is_empty()
        || !agent
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(invalid("The agent key is not a valid literal", span));
    }
    let scalar = source
        .get(span.start..span.end)
        .ok_or_else(|| invalid("Decoder returned an invalid scalar byte span", span))?;
    if scalar.contains('\n') {
        return Err(invalid(
            "The template's agent literal must be a single-line scalar",
            span,
        ));
    }
    let mut result = String::with_capacity(source.len() + agent.len() + 2);
    result.push_str(&source[..span.start]);
    result.push('"');
    result.push_str(agent);
    result.push('"');
    result.push_str(&source[span.end..]);
    if result.len() > MAX_SOURCE_BYTES {
        return Err(invalid("Retargeted source exceeds 256 KiB", span));
    }
    let checked = parse_workflow(&decoder.decode(&result)?, version)?;
    let literal = checked
        .definition
        .steps
        .get(
            &crate::domain::workflow::StepId::parse(step)
                .map_err(|_| invalid("The template step is not a valid step id", span))?,
        )
        .and_then(|definition| definition.inputs.get("agent"));
    if !matches!(literal, Some(crate::domain::workflow::Binding::Literal(value)) if value == agent)
    {
        return Err(invalid("Retargeted agent does not match", span));
    }
    Ok(result)
}

fn error(code: &'static str, message: &str, span: SourceSpan) -> Diagnostic {
    Diagnostic::at(code, message, "/workflow_id", span)
}

/// Rebase only a setup's parsed workflow and child pin identities. All child targets must
/// already have exact graph mappings. Literal UUID strings are outside these typed fields.
pub(crate) fn rebase_setup_workflow_pins(
    decoder: &impl SourceDecoder,
    source: &str,
    destination: WorkflowId,
    mapped: &std::collections::BTreeMap<(WorkflowId, VersionId), (WorkflowId, VersionId)>,
) -> Result<String, Diagnostic> {
    let version = VersionId::new(uuid::Uuid::nil());
    let original = parse_workflow(&decoder.decode(source)?, version)?;
    let mut result = if original.definition.workflow_id == destination {
        source.to_owned()
    } else {
        rebase_workflow_id(decoder, source, destination)?
    };
    if original.controls.is_empty() {
        return Ok(result);
    }
    let parsed = parse_workflow(&decoder.decode(&result)?, version)?;
    let mut expected = std::collections::BTreeMap::new();
    let mut replacements = Vec::new();
    for (step, control) in &parsed.controls {
        let prefix = format!("/steps/{}", step.as_str());
        let workflow_path = format!("{prefix}/child_workflow_id");
        let version_path = format!("{prefix}/child_version_id");
        let workflow_span = parsed.locations[&workflow_path];
        let version_span = parsed.locations[&version_path];
        let Some(&(workflow, version)) =
            mapped.get(&(control.child_workflow_id, control.child_version_id))
        else {
            return Err(Diagnostic::at(
                "setup.child_pin",
                "A child has no exact setup mapping",
                &version_path,
                version_span,
            ));
        };
        if workflow.as_uuid().is_nil() || version.as_uuid().is_nil() {
            return Err(Diagnostic::at(
                "setup.child_pin",
                "A mapped child pin must have complete identities",
                &version_path,
                version_span,
            ));
        }
        expected.insert(step.clone(), (workflow, version));
        replacements.push((workflow_span, workflow.to_string(), workflow_path));
        replacements.push((version_span, version.to_string(), version_path));
    }
    replacements.sort_by_key(|(span, _, _)| std::cmp::Reverse(span.start));
    for (span, value, path) in replacements {
        let scalar = result.get(span.start..span.end).ok_or_else(|| {
            Diagnostic::at(
                "copy.span",
                "Decoder returned an invalid scalar byte span",
                &path,
                span,
            )
        })?;
        let replacement = replacement_scalar(scalar, &value);
        result.replace_range(span.start..span.end, &replacement);
    }
    let checked = parse_workflow(&decoder.decode(&result)?, version)?;
    if checked.definition.workflow_id != destination || checked.controls.len() != expected.len() {
        return Err(error(
            "setup.child_pin",
            "Rebased workflow differs from its setup mapping",
            checked.locations["/workflow_id"],
        ));
    }
    for (step, control) in checked.controls {
        if expected.get(&step) != Some(&(control.child_workflow_id, control.child_version_id)) {
            let path = format!("/steps/{}/child_version_id", step.as_str());
            return Err(Diagnostic::at(
                "setup.child_pin",
                "Rebased child differs from its setup mapping",
                &path,
                checked.locations[&path],
            ));
        }
    }
    Ok(result)
}

/// Preserve ordinary scalar quotation and any line separator included in a block span.
fn replacement_scalar(scalar: &str, value: &str) -> String {
    let mut replacement = match scalar.as_bytes().first() {
        Some(b'\'') => format!("'{value}'"),
        Some(b'"') => format!("\"{value}\""),
        _ => value.to_owned(),
    };
    if scalar.ends_with("\r\n") {
        replacement.push_str("\r\n");
    } else if scalar.ends_with('\n') {
        replacement.push('\n');
    }
    replacement
}
