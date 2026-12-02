//! Shipped sample documents (plan 10, 06B): starting points a person imports like any other
//! document, through the same preview and apply. A sample names no person; [`Sample::seats`]
//! says which seats the importer fills after applying.

/// One shipped sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample {
    /// Stable identifier, also the file name without `.yaml`.
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    /// The seats a person fills after applying, in plain words.
    pub seats: &'static [&'static str],
    /// The document, YAML.
    pub source: &'static str,
}

/// Every shipped sample, in the order the page offers them.
pub const SAMPLES: [Sample; 1] = [Sample {
    id: "goals-office",
    title: "Goals office",
    description: "A standing unit with a planning agent and an example goal unit with its own \
                  desk, ready for the plan, approve and dispatch workflow.",
    seats: &[
        "a lead for the goals office (a person, or the goals planner)",
        "the example goal's sponsor, a person who decides",
        "then bind the template goal-plan-approve-dispatch on the example goal's desk",
        "the Agent Builder: copy it from the library into the goals office; you become its approver",
    ],
    source: include_str!("fixtures/goals-office.yaml"),
}];

/// The sample with this id.
pub fn sample(id: &str) -> Option<&'static Sample> {
    SAMPLES.iter().find(|sample| sample.id == id)
}
