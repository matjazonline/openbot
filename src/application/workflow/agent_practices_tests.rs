//! Worst-case prompt budget test for feedback learning caps (`plan/.archive/feedback-learning` 01 A4).
//! Raising any learning cap in `src/application/learning/limits.rs` must make this test fail first.
use super::*;
use crate::application::learning::limits;
use crate::application::workflow::agent::{
    PracticeGroup, PracticeScope, PreparedPractice, PreparedPractices,
};
use crate::entities::access_level::AccessLevel;
use crate::entities::learning::{LearningKind, LearningOriginKind};
use crate::services::harness::runs::LogicalSeed;

fn rule_entry() -> PreparedPractice {
    PreparedPractice {
        id: Uuid::new_v4(),
        kind: LearningKind::Rule,
        text: "a".repeat(limits::MAX_LEARNING_TEXT_BYTES),
        label: None,
        access_level: AccessLevel::PUBLIC,
        origin: LearningOriginKind::Manual,
    }
}

fn example_entry() -> PreparedPractice {
    PreparedPractice {
        id: Uuid::new_v4(),
        kind: LearningKind::Example,
        text: "b".repeat(limits::MAX_LEARNING_TEXT_BYTES),
        label: Some("c".repeat(limits::MAX_EXAMPLE_LABEL_BYTES)),
        access_level: AccessLevel::PUBLIC,
        origin: LearningOriginKind::Manual,
    }
}

fn worst_case_agent_run_practices(extra_rules: usize) -> PreparedPractices {
    PreparedPractices {
        groups: vec![
            PracticeGroup {
                scope: PracticeScope::Company,
                entries: (0..limits::MAX_DEPARTMENT_RULES)
                    .map(|_| rule_entry())
                    .collect(),
            },
            PracticeGroup {
                scope: PracticeScope::Department {
                    id: Uuid::new_v4(),
                    name: "Operations".into(),
                    slug: "operations".into(),
                },
                entries: (0..(limits::MAX_DEPARTMENT_CHAIN_RULES - limits::MAX_DEPARTMENT_RULES))
                    .map(|_| rule_entry())
                    .collect(),
            },
            PracticeGroup {
                scope: PracticeScope::Desk {
                    channel_id: Uuid::new_v4(),
                },
                entries: (0..limits::MAX_DESK_RULES).map(|_| rule_entry()).collect(),
            },
            PracticeGroup {
                scope: PracticeScope::Step {
                    workflow_id: Uuid::new_v4(),
                    step_key: "draft".into(),
                },
                entries: (0..(limits::MAX_STEP_RULES + extra_rules))
                    .map(|_| rule_entry())
                    .collect(),
            },
        ],
    }
}

fn worst_case_classifier_practices(extra_rules: usize, extra_examples: usize) -> PreparedPractices {
    let mut entries: Vec<PreparedPractice> = (0..(limits::MAX_STEP_RULES + extra_rules))
        .map(|_| rule_entry())
        .collect();
    entries.extend((0..(limits::MAX_STEP_EXAMPLES + extra_examples)).map(|_| example_entry()));
    PreparedPractices {
        groups: vec![PracticeGroup {
            scope: PracticeScope::Step {
                workflow_id: Uuid::new_v4(),
                step_key: "route".into(),
            },
            entries,
        }],
    }
}

#[test]
fn learning_worst_case_prompt_budget_fits_context() {
    let agent_practices = worst_case_agent_run_practices(0);
    let rendered_agent = agent_practices.rendered_text();
    assert!(
        rendered_agent.len() <= limits::MAX_AGENT_RUN_PRACTICES_BYTES,
        "worst-case agent.run practices {}B exceeded ceiling {}B",
        rendered_agent.len(),
        limits::MAX_AGENT_RUN_PRACTICES_BYTES,
    );
    let plus_one_agent = worst_case_agent_run_practices(1).rendered_text();
    assert!(
        plus_one_agent.len() > limits::MAX_AGENT_RUN_PRACTICES_BYTES,
        "ceiling {}B has too much slack for +1 rule ({}B)",
        limits::MAX_AGENT_RUN_PRACTICES_BYTES,
        plus_one_agent.len(),
    );

    let prepared = PreparedAgent::new(
        selection(vec![]),
        &inputs(),
        PreparedStep::AgentRun { targets: vec![] },
    )
    .unwrap()
    .with_practices(agent_practices)
    .unwrap();
    let budget = prepared.history_budget(&LogicalSeed::default()).unwrap();
    let remaining_for_history = budget
        .request_limit
        .saturating_sub(budget.mandatory_tokens)
        .saturating_sub(budget.reserved_output_tokens);
    assert!(
        remaining_for_history >= limits::MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS,
        "worst-case agent.run leaves only {remaining_for_history} tokens for history (floor {})",
        limits::MIN_AGENT_RUN_HISTORY_FLOOR_TOKENS,
    );

    let classifier_practices = worst_case_classifier_practices(0, 0);
    let rendered_classifier = classifier_practices.rendered_text();
    assert!(
        rendered_classifier.len() <= limits::MAX_CLASSIFIER_PRACTICES_BYTES,
        "worst-case classifier practices {}B exceeded ceiling {}B",
        rendered_classifier.len(),
        limits::MAX_CLASSIFIER_PRACTICES_BYTES,
    );
    let plus_one_rule = worst_case_classifier_practices(1, 0).rendered_text();
    assert!(
        plus_one_rule.len() > limits::MAX_CLASSIFIER_PRACTICES_BYTES,
        "classifier ceiling {}B has too much slack for +1 rule ({}B)",
        limits::MAX_CLASSIFIER_PRACTICES_BYTES,
        plus_one_rule.len(),
    );
    let plus_one_example = worst_case_classifier_practices(0, 1).rendered_text();
    assert!(
        plus_one_example.len() > limits::MAX_CLASSIFIER_PRACTICES_BYTES,
        "classifier ceiling {}B has too much slack for +1 example ({}B)",
        limits::MAX_CLASSIFIER_PRACTICES_BYTES,
        plus_one_example.len(),
    );

    let model_only = selection(vec![]).model_only();
    let classify_prepared = PreparedAgent::new(model_only, &inputs(), PreparedStep::Classify)
        .unwrap()
        .with_practices(classifier_practices)
        .unwrap();
    let classify_budget = classify_prepared
        .history_budget(&LogicalSeed::default())
        .unwrap();
    assert!(
        classify_budget.mandatory_tokens + classify_budget.reserved_output_tokens
            < classify_budget.request_limit
    );
}
