//! Every reason code that can reach `room_turns.reason` or `room_discussions.stop_reason` has words
//! on the room timeline (09R-P05-D1 D1.4). The codes come from their producers, not from a prefix:
//! the named constants and enums, a scan of the non-test source and the init migration for the
//! literals written to those columns, and a plain search for every quoted literal that is exactly a
//! room code [R3-F2].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::app_error::{
    AppError, BudgetExhausted, KNOWLEDGE_TRIGGER_ABOVE_CEILING, ResourceOutsideUnit, UnitCheckStage,
};
use crate::entities::department::RoleRefusalKind;
use crate::entities::room_timeline::room_reason_text;

const MIGRATION: &str = "migrations/20260817000000_init_schema.sql";

/// The codes the named producers carry.
fn named_codes() -> BTreeSet<String> {
    let admission = ResourceOutsideUnit {
        stage: UnitCheckStage::Admission,
        kind: crate::application::ports::unit_resources::UnitResourceKind::Skill,
        resource: uuid::Uuid::nil(),
        name: String::new(),
    };
    let mut codes: BTreeSet<String> = RoleRefusalKind::ALL
        .iter()
        .map(|kind| kind.code().to_owned())
        .collect();
    codes.extend(
        [
            admission.code(),
            BudgetExhausted::CODE,
            BudgetExhausted::GOAL_CODE,
            AppError::UNIT_ARCHIVED,
            AppError::ROOM_STEP_UNSUPPORTED,
            KNOWLEDGE_TRIGGER_ABOVE_CEILING,
            super::token_budget::TOKEN_LIMIT,
        ]
        .map(str::to_owned),
    );
    codes
}

/// Whether a source file is test code, which produces no reasons.
fn is_test_file(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("");
    name.ends_with("tests.rs")
        || name.ends_with("_fixture.rs")
        || name == "test_support.rs"
        || name.starts_with("test_")
        || path
            .components()
            .any(|part| matches!(part.as_os_str().to_str(), Some("tests" | "test_support")))
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read src") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") && !is_test_file(&path) {
            out.push(path);
        }
    }
}

/// A non-test source file's text, without an inline `#[cfg(test)] mod …` block at its end.
fn production_text(path: &Path) -> String {
    let text = std::fs::read_to_string(path).expect("read source");
    let inline_tests =
        Regex::new(r"(?m)^#\[cfg\(test\)\]\s*\n\s*(pub(\(crate\))? )?mod \w+ \{").expect("regex");
    match inline_tests.find(&text) {
        Some(found) => text[..found.start()].to_owned(),
        None => text,
    }
}

/// SQL statements of the init migration, with dollar-quoted bodies kept whole.
fn migration_statements(migration: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = Vec::new();
    let mut quoted = false;
    for line in migration.lines() {
        current.push(line);
        if line.matches("$$").count() % 2 == 1 {
            quoted = !quoted;
        }
        if !quoted && line.trim_end().ends_with(';') {
            statements.push(current.join("\n"));
            current.clear();
        }
    }
    statements
}

/// The literals written to the two reason columns, found in `text` (Rust or SQL).
fn produced_literals(text: &str, sql_scope: bool, codes: &mut BTreeSet<String>) {
    let rust = [
        r#"BindingOutcome::(?:Refused|Failed)\("([^"]*)"\)"#,
        r#"(?s)\.(?:settle_turn|cancel_room_turns)\([^;]*?,\s*"([^"]*)"\s*,?\s*\)"#,
    ];
    for pattern in rust {
        let pattern = Regex::new(pattern).expect("regex");
        codes.extend(pattern.captures_iter(text).map(|found| found[1].to_owned()));
    }
    if sql_scope {
        let sql = [
            r"(?:stop_)?reason\s*(?:=|:=)\s*'([^']*)'",
            // The reason is the last argument, after the closing `ARRAY(…)`.
            r"(?s)cancel_room_turns\(.*?\)\s*,\s*'([^']*)'\s*\)",
        ];
        for pattern in sql {
            let pattern = Regex::new(pattern).expect("regex");
            codes.extend(pattern.captures_iter(text).map(|found| found[1].to_owned()));
        }
    }
}

/// [R3-F2] Every quoted literal whose whole value is a room code.
fn quoted_room_codes(text: &str, codes: &mut BTreeSet<String>) {
    let pattern = Regex::new(r#"["'](room\.[a-z_]+|unit\.archived)["']"#).expect("regex");
    codes.extend(pattern.captures_iter(text).map(|found| found[1].to_owned()));
}

/// Every code the producers can write, and where the scan found it.
fn produced_codes() -> BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut codes = named_codes();
    let mut files = Vec::new();
    rust_sources(&root.join("src"), &mut files);
    assert!(files.len() > 100, "the scan must see the source tree");
    for file in files {
        let text = production_text(&file);
        // A Rust file's SQL is scoped as the migration's is: only where it names a room table.
        let names_room_table = text.contains("room_turns") || text.contains("room_discussions");
        produced_literals(&text, names_room_table, &mut codes);
        quoted_room_codes(&text, &mut codes);
    }
    let migration = std::fs::read_to_string(root.join(MIGRATION)).expect("read migration");
    for statement in migration_statements(&migration) {
        let names_room_table =
            statement.contains("room_turns") || statement.contains("room_discussions");
        produced_literals(&statement, names_room_table, &mut codes);
    }
    quoted_room_codes(&migration, &mut codes);
    codes
}

fn unworded(codes: &BTreeSet<String>, worded: impl Fn(&str) -> bool) -> Vec<String> {
    codes.iter().filter(|code| !worded(code)).cloned().collect()
}

#[test]
fn room_reason_codes_from_every_producer_have_words() {
    let codes = produced_codes();
    let missing = unworded(&codes, |code| room_reason_text(code).is_some());
    assert!(
        missing.is_empty(),
        "reason codes with no row in room_reason_text: {missing:?}"
    );
    // The scan reaches each kind of producer, so a code added by any of them has to be worded
    // (counterfactuals recorded in 09R-P05-D1 r4): `room.turn_limit` is written only in a CASE in
    // the migration, `room.unavailable` only in `settle_explained`'s `Ok(Some(…))`, and
    // `room.stale_binding` only in Rust.
    for (code, producer) in [
        ("room.turn_limit", "a migration CASE"),
        ("room.unavailable", "settle_explained"),
        ("room.stale_binding", "Rust only"),
        ("workflow.role_no_holder", "RoleRefusalKind"),
        ("budget.goal_exhausted", "BudgetExhausted::GOAL_CODE"),
        ("input_rejected", "BindingOutcome::Refused"),
        ("room.admission_failed", "settle_turn"),
    ] {
        assert!(codes.contains(code), "the scan missed {code} ({producer})");
        let missing = unworded(&codes, |candidate| {
            candidate != code && room_reason_text(candidate).is_some()
        });
        assert_eq!(
            missing,
            vec![code.to_owned()],
            "removing {code}'s row must fail"
        );
    }
}
