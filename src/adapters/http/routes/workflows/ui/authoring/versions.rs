//! The versions tab: its usage list and the compare between two sources.
use super::*;

impl Ui {
    pub(super) async fn versions_body(
        &self,
        company: Uuid,
        detail: &DefinitionDetail,
        banner: Option<&str>,
        compare_html: Option<&str>,
    ) -> AppResult<String> {
        let company_id = super::company(company);
        let usage = self
            .engine
            .authoring_reads()
            .workflow_usage(company_id, detail.summary.workflow)
            .await?;
        let usage_truncated = usage.truncated;
        let (visible, hidden) = self.visible_usage(company, usage, "workflow-usage").await?;
        // The tool registry and company templates are company-wide; only company administrators
        // are offered their forms.
        let administers = match self.companies.managed_company(self.user, company).await {
            Ok(_) => true,
            Err(AppError::NotFound(_)) => false,
            Err(error) => return Err(error),
        };
        let tool_form_html = if administers {
            self.tool_form_html(company, detail)
        } else {
            String::new()
        };
        Ok(pages::workflow_versions(&pages::VersionsView {
            company_id: company,
            workflow: detail.summary.workflow.as_uuid(),
            draft_revision: detail.summary.revision,
            versions: &detail.versions,
            versions_truncated: detail.versions_truncated,
            usage: &visible,
            usage_truncated,
            hidden_bindings: hidden,
            banner,
            compare_html,
            tool_form_html: &tool_form_html,
            save_template: administers,
        }))
    }
}

/// GET /ui/workflows/{workflow}/compare — a line diff between two of: the draft, a version.
pub(super) async fn compare(
    ui: Ui,
    Path(workflow): Path<Uuid>,
    Query(query): Query<CompareQuery>,
) -> AppResult<Html<String>> {
    let company = ui.unit_company(query.company_id).await?.id;
    let detail = ui.detail(company, workflow).await?;
    let side = |name: &str| -> AppResult<Option<Uuid>> {
        match name {
            "draft" => Ok(None),
            other => other
                .parse()
                .map(Some)
                .map_err(|_| AppError::BadRequest("Compare names the draft or a version".into())),
        }
    };
    let mut sources = Vec::with_capacity(2);
    for name in [&query.from, &query.to] {
        sources.push(match side(name)? {
            None => (
                format!("draft revision {}", detail.summary.revision),
                detail.source.clone(),
            ),
            Some(version) => {
                let version = ui
                    .engine
                    .authoring_reads()
                    .version_source(
                        super::company(company),
                        WorkflowId::new(workflow),
                        VersionId::new(version),
                    )
                    .await?
                    .ok_or_else(|| AppError::NotFound("Workflow version not found".into()))?;
                (
                    format!(
                        "version {} (draft revision {})",
                        pages::short_id(version.version.as_uuid()),
                        version.draft_revision
                    ),
                    version.source,
                )
            }
        });
    }
    let (to_label, to_source) = sources.pop().expect("two sides");
    let (from_label, from_source) = sources.pop().expect("two sides");
    let sheet_changes = crate::application::workflow::authoring::sheet_target_changes(
        &WorkflowSourceDecoder,
        &from_source,
        &to_source,
    );
    let mut out = String::new();
    if !sheet_changes.is_empty() {
        use crate::adapters::http::pages::escape_html_text;
        out.push_str(
            r#"<div id="workflow-compare-sheet-targets" class="alert alert-warning mb-3 text-sm" role="status"><div><p class="font-semibold">Google Sheets target changes detected</p><ul class="list-disc pl-5">"#,
        );
        for change in &sheet_changes {
            let scope = match &change.step {
                Some(step) => format!("step {step} (slot {})", change.slot),
                None => format!("slot {}", change.slot),
            };
            let old_desc = match (&change.old_name, &change.old_id) {
                (Some(n), Some(id)) => format!("{n} ({id})"),
                _ => "none".to_owned(),
            };
            let new_desc = match (&change.new_name, &change.new_id) {
                (Some(n), Some(id)) => format!("{n} ({id})"),
                _ => "none".to_owned(),
            };
            let same_name = change.old_name.is_some()
                && change.old_name == change.new_name
                && change.old_id != change.new_id;
            let note = if same_name {
                " — spreadsheet ID changed under the same local name"
            } else {
                ""
            };
            out.push_str(&format!(
                "<li>{}: {} → {}{}</li>",
                escape_html_text(&scope),
                escape_html_text(&old_desc),
                escape_html_text(&new_desc),
                note,
            ));
        }
        out.push_str("</ul></div></div>");
    }
    out.push_str(&pages::diff_block(
        &line_diff(&from_source, &to_source),
        &from_label,
        &to_label,
    ));
    Ok(Html(out))
}
