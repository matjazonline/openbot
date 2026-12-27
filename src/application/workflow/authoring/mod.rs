//! Pure views the authoring pages render (p09 B1a, B1b): the read-only graph of a compiled
//! definition, a bounded line diff between two sources, the publication selections a draft
//! asks for, the step catalogue reference, and the binding form's parameter fields. Nothing
//! here decides or grants anything; the lifecycle commands still validate, compile and
//! authorize every save, publication and binding.
mod catalogue;
mod diff;
mod graph;
mod needs;
mod params;
mod practice_moves;

pub use catalogue::{CatalogueEntry, catalogue_reference};
pub use diff::{
    DeclaredSpreadsheet, DiffLine, LineDiff, MAX_DIFF_CELLS, SheetTargetChange,
    declared_spreadsheets, line_diff, sheet_target_changes,
};
pub use graph::{
    END_NODE, GraphEdge, GraphEdgeKind, GraphNode, WorkflowGraph, WorkflowStages, workflow_graph,
    workflow_stages,
};
pub use needs::{McpNeed, PublicationNeeds, ToolNeed, publication_needs};
pub use params::{
    MAX_PARAMETER_FIELDS, ParameterField, ParameterInput, field_value, fields_for,
    parameter_fields, parameters_from_fields, parameters_from_json,
};
pub use practice_moves::{
    DisappearingPracticesSummary, DisappearingStepGroup, ModelStepDescriptor,
    analyze_disappearing_practices, extract_labels_from_compiled_step, extract_model_step_labels,
    extract_model_step_labels_from_str, is_step_learning_orphaned, model_step_descriptors,
    validate_step_learning,
};

#[cfg(test)]
mod tests;
