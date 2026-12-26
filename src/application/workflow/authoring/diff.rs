use crate::application::workflow::compiler::{SourceDecoder, parse_workflow};
use crate::domain::integrations::SpreadsheetId;
use crate::domain::workflow::{ResourceName, SpreadsheetName, VersionId};
use std::collections::BTreeMap;
use uuid::Uuid;

/// A literal Google spreadsheet declared in a `google-sheets-v1` resource slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeclaredSpreadsheet {
    pub slot: ResourceName,
    pub name: SpreadsheetName,
    pub spreadsheet_id: SpreadsheetId,
}

/// A highlighted change to a resolved or declared Google Sheets target between two sources,
/// surfaced even when the local spreadsheet name stays identical.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SheetTargetChange {
    pub step: Option<String>,
    pub slot: String,
    pub old_name: Option<String>,
    pub new_name: Option<String>,
    pub old_id: Option<String>,
    pub new_id: Option<String>,
}

/// Structurally extracts every literal Google spreadsheet declared in a workflow source.
/// Returns an empty list if the source is not yet valid workflow YAML.
pub fn declared_spreadsheets(
    decoder: &impl SourceDecoder,
    source: &str,
) -> Vec<DeclaredSpreadsheet> {
    let Ok(decoded) = decoder.decode(source) else {
        return Vec::new();
    };
    let Ok(parsed) = parse_workflow(&decoded, VersionId::new(Uuid::nil())) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for res in &parsed.definition.resources {
        for (name, id) in &res.spreadsheets {
            out.push(DeclaredSpreadsheet {
                slot: res.slot.clone(),
                name: name.clone(),
                spreadsheet_id: id.clone(),
            });
        }
    }
    out
}

/// Structurally compares resolved Google Sheets step targets and slot declarations between
/// `old_source` and `new_source`. Tolerant of unparseable drafts (returns an empty list so
/// raw line diffs still render).
pub fn sheet_target_changes(
    decoder: &impl SourceDecoder,
    old_source: &str,
    new_source: &str,
) -> Vec<SheetTargetChange> {
    let (Ok(old_dec), Ok(new_dec)) = (decoder.decode(old_source), decoder.decode(new_source))
    else {
        return Vec::new();
    };
    let (Ok(old_parsed), Ok(new_parsed)) = (
        parse_workflow(&old_dec, VersionId::new(Uuid::nil())),
        parse_workflow(&new_dec, VersionId::new(Uuid::nil())),
    ) else {
        return Vec::new();
    };
    let mut changes = Vec::new();
    // 1. Compare step-level resolved targets.
    let old_steps: BTreeMap<_, _> = old_parsed
        .sheet_targets
        .iter()
        .map(|t| (t.step.as_str().to_owned(), t))
        .collect();
    let new_steps: BTreeMap<_, _> = new_parsed
        .sheet_targets
        .iter()
        .map(|t| (t.step.as_str().to_owned(), t))
        .collect();
    let mut all_steps: Vec<String> = old_steps.keys().chain(new_steps.keys()).cloned().collect();
    all_steps.sort();
    all_steps.dedup();
    for step in all_steps {
        match (old_steps.get(&step), new_steps.get(&step)) {
            (Some(old_t), Some(new_t))
                if old_t.slot != new_t.slot
                    || old_t.spreadsheet_name != new_t.spreadsheet_name
                    || old_t.spreadsheet_id != new_t.spreadsheet_id =>
            {
                changes.push(SheetTargetChange {
                    step: Some(step),
                    slot: new_t.slot.as_str().to_owned(),
                    old_name: Some(old_t.spreadsheet_name.as_str().to_owned()),
                    new_name: Some(new_t.spreadsheet_name.as_str().to_owned()),
                    old_id: Some(old_t.spreadsheet_id.as_str().to_owned()),
                    new_id: Some(new_t.spreadsheet_id.as_str().to_owned()),
                });
            }
            (Some(old_t), None) => {
                changes.push(SheetTargetChange {
                    step: Some(step),
                    slot: old_t.slot.as_str().to_owned(),
                    old_name: Some(old_t.spreadsheet_name.as_str().to_owned()),
                    new_name: None,
                    old_id: Some(old_t.spreadsheet_id.as_str().to_owned()),
                    new_id: None,
                });
            }
            (None, Some(new_t)) => {
                changes.push(SheetTargetChange {
                    step: Some(step),
                    slot: new_t.slot.as_str().to_owned(),
                    old_name: None,
                    new_name: Some(new_t.spreadsheet_name.as_str().to_owned()),
                    old_id: None,
                    new_id: Some(new_t.spreadsheet_id.as_str().to_owned()),
                });
            }
            _ => {}
        }
    }
    // 2. Compare declared slot (slot, name) -> spreadsheet_id mappings for unused declarations too.
    let collect_decls = |parsed: &crate::application::workflow::compiler::ParsedWorkflow| {
        let mut map = BTreeMap::new();
        for res in &parsed.definition.resources {
            for (name, id) in &res.spreadsheets {
                map.insert(
                    (res.slot.as_str().to_owned(), name.as_str().to_owned()),
                    id.as_str().to_owned(),
                );
            }
        }
        map
    };
    let old_decls = collect_decls(&old_parsed);
    let new_decls = collect_decls(&new_parsed);
    for ((slot, name), new_id) in &new_decls {
        if let Some(old_id) = old_decls.get(&(slot.clone(), name.clone()))
            && old_id != new_id
            && !changes.iter().any(|c| {
                c.slot == *slot
                    && c.old_name.as_deref() == Some(name.as_str())
                    && c.new_name.as_deref() == Some(name.as_str())
                    && c.old_id.as_deref() == Some(old_id.as_str())
                    && c.new_id.as_deref() == Some(new_id.as_str())
            })
        {
            changes.push(SheetTargetChange {
                step: None,
                slot: slot.clone(),
                old_name: Some(name.clone()),
                new_name: Some(name.clone()),
                old_id: Some(old_id.clone()),
                new_id: Some(new_id.clone()),
            });
        }
    }
    changes
}

/// The most cells the line LCS table may hold (rows × columns of the differing middle). A
/// source is at most 256 KiB, so the table is what bounds the work: past this, the middle is
/// shown as one removed block and one added block instead.
pub const MAX_DIFF_CELLS: usize = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffLine<'a> {
    Same(&'a str),
    Removed(&'a str),
    Added(&'a str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineDiff<'a> {
    pub lines: Vec<DiffLine<'a>>,
    /// False when the middle was too large to align line by line.
    pub exact: bool,
}

impl LineDiff<'_> {
    pub fn changed(&self) -> bool {
        self.lines
            .iter()
            .any(|line| !matches!(line, DiffLine::Same(_)))
    }
}

/// Lines of `old` and `new` aligned by their longest common subsequence, after trimming the
/// common prefix and suffix.
pub fn line_diff<'a>(old: &'a str, new: &'a str) -> LineDiff<'a> {
    let old: Vec<&str> = old.lines().collect();
    let new: Vec<&str> = new.lines().collect();
    let prefix = old
        .iter()
        .zip(&new)
        .take_while(|(left, right)| left == right)
        .count();
    let suffix = old[prefix..]
        .iter()
        .rev()
        .zip(new[prefix..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let (old_middle, new_middle) = (
        &old[prefix..old.len() - suffix],
        &new[prefix..new.len() - suffix],
    );
    let mut lines: Vec<DiffLine> = old[..prefix]
        .iter()
        .map(|line| DiffLine::Same(line))
        .collect();
    let exact = old_middle.len().saturating_mul(new_middle.len()) <= MAX_DIFF_CELLS;
    if exact {
        lines.extend(aligned(old_middle, new_middle));
    } else {
        lines.extend(old_middle.iter().map(|line| DiffLine::Removed(line)));
        lines.extend(new_middle.iter().map(|line| DiffLine::Added(line)));
    }
    lines.extend(
        old[old.len() - suffix..]
            .iter()
            .map(|line| DiffLine::Same(line)),
    );
    LineDiff { lines, exact }
}

fn aligned<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<DiffLine<'a>> {
    let columns = new.len() + 1;
    // lcs[i * columns + j]: the LCS length of old[i..] and new[j..].
    let mut lcs = vec![0_u32; (old.len() + 1) * columns];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            lcs[i * columns + j] = if old[i] == new[j] {
                lcs[(i + 1) * columns + j + 1] + 1
            } else {
                lcs[(i + 1) * columns + j].max(lcs[i * columns + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut lines = Vec::with_capacity(old.len() + new.len());
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            lines.push(DiffLine::Same(old[i]));
            i += 1;
            j += 1;
        } else if lcs[(i + 1) * columns + j] >= lcs[i * columns + j + 1] {
            lines.push(DiffLine::Removed(old[i]));
            i += 1;
        } else {
            lines.push(DiffLine::Added(new[j]));
            j += 1;
        }
    }
    lines.extend(old[i..].iter().map(|line| DiffLine::Removed(line)));
    lines.extend(new[j..].iter().map(|line| DiffLine::Added(line)));
    lines
}
