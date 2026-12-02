//! `blueprint_apply_timing_` and `blueprint_apply_hold_` (plan 10 p05 B1, gate `10B-P05-D1` r4
//! and r5, COORDINATION `10B-C006`): what an apply holds the company row for, measured alone, and
//! the hold's hard end against a step that waits on a row.
//!
//! The timed tests are `#[ignore]`d: under the parallel suite's load an apply takes several times
//! as long, so `scripts/blueprint-hold-budget.sh` runs them alone (a CI step and a `check.sh`
//! gate). The renewal side of the hold is `workflow::lease_tests::blueprint_hold_renewal`.
use super::blueprint_apply::{apply_as, blueprints, count, digest, team};
use super::blueprint_carried::{indented, schedulable};
use super::*;
use crate::adapters::persistence::blueprint_apply::{APPLY_DEADLINE, Hold, HoldLimits, apply_on};
use crate::application::blueprint::Encoding;
use crate::application::blueprint::operation::MAX_PLAN_COST;
use crate::application::ports::blueprint::{ApplyCommand, ApplyOrigin, ApplyRefusal};
use crate::use_cases::agent::SpamScanning;
use std::time::{Duration, Instant};

/// A person's apply of `source` at `team`, as the product path builds it.
pub(super) fn command(
    f: &Departments,
    team: DepartmentId,
    source: &str,
    plan_digest: String,
    key: &str,
) -> ApplyCommand {
    let blueprint =
        crate::application::blueprint::parse::parse(source.as_bytes(), Encoding::Yaml).unwrap();
    ApplyCommand {
        company: crate::domain::workflow::CompanyId::new(f.company),
        actor: crate::application::workflow::WorkflowActor::authenticated(f.owner).unwrap(),
        target: team,
        document_digest: crate::application::blueprint::canonical::document_digest(&blueprint)
            .unwrap(),
        blueprint,
        plan_digest,
        key: key.into(),
        spam: SpamScanning::Available,
        origin: ApplyOrigin::Person,
    }
}

/// `count` agents, each on its own desk with a responder binding, at `indent` spaces: an agent
/// create, a desk and a compiled reply workflow per agent.
fn agents_and_desks(count: usize, prompt: &str, indent: usize) -> String {
    let mut agents = String::new();
    let mut desks = String::new();
    for index in 0..count {
        agents.push_str(&format!(
            "  - {{slug: timing-agent-{index}, name: Agent {index}, prompt: {prompt}, model: \
             {{provider: openai, model: gpt-4o}}}}\n"
        ));
        desks.push_str(&format!(
            "  - slug: timing-desk-{index}\n    name: Desk {index}\n    bindings:\n      - \
             responder: {{agent: timing-agent-{index}, reply: autonomous}}\n"
        ));
    }
    indented(&format!("agents:\n{agents}desks:\n{desks}"), indent)
}

fn agents_document(count: usize, prompt: &str) -> String {
    format!(
        "format_version: 1\nunit:\n  slug: team\n{}",
        agents_and_desks(count, prompt, 2)
    )
}

/// `count` new child units under the target, each with its own desk when `own_desks`.
fn units_document(count: usize, own_desks: bool) -> String {
    let units: String = (0..count)
        .map(|index| {
            let desk = if own_desks {
                format!(", desk: {{slug: timing-unit-{index}-desk}}")
            } else {
                String::new()
            };
            format!("    - {{slug: timing-unit-{index}, name: Unit {index}{desk}}}\n")
        })
        .collect();
    format!("format_version: 1\nunit:\n  slug: team\n  units:\n{units}")
}

/// One carried procedure per id, each bound on its own desk.
fn procedures_document(ids: &[Uuid], body: &str) -> String {
    let mut procedures = String::new();
    let mut desks = String::new();
    for (index, id) in ids.iter().enumerate() {
        procedures.push_str(&format!(
            "  - id: {id}\n    title: Procedure {index}\n    source: |\n{}",
            indented(&schedulable(*id, body), 6)
        ));
        desks.push_str(&format!(
            "  - slug: timing-desk-{index}\n    name: Desk {index}\n    bindings:\n      - \
             procedure: {{id: {id}}}\n"
        ));
    }
    format!(
        "format_version: 1\nunit:\n  slug: team\n{}",
        indented(&format!("procedures:\n{procedures}desks:\n{desks}"), 2)
    )
}

/// A child unit `lab` with a skill and `count` agents on responder desks.
fn populated_lab(count: usize) -> String {
    format!(
        "format_version: 1\nunit:\n  slug: team\n  units:\n    - slug: lab\n      name: Lab\n      \
         skills:\n        - {{slug: lab-style, name: Style, description: How., instructions: \
         Plainly.}}\n{}",
        agents_and_desks(count, "Help.", 6)
    )
}

/// `count` addressed members of `team`, so a stated empty list removes every one.
async fn addressed_members(f: &Departments, root: DepartmentId, team: DepartmentId, count: usize) {
    super::blueprint_plan::bulk_people(f, root, Some(team), count).await;
    sqlx::query(
        "INSERT INTO addresses(company_id, slug, target_kind, principal_id, is_primary) \
         SELECT member.company_id, 'bulk-' || replace(member.principal_id::text, '-', ''), \
                'principal', member.principal_id, true \
         FROM department_members AS member \
         WHERE member.company_id = $1 AND member.department_id = $2",
    )
    .bind(f.company)
    .bind(team.as_uuid())
    .execute(f.pool())
    .await
    .unwrap();
}

/// Apply `source` at `team` untimed, as setup.
async fn applied(f: &Departments, team: DepartmentId, source: &str, key: &str) {
    let plan_digest = digest(f, f.owner, team, source).await;
    apply_as(f, f.owner, team, source, &plan_digest, key)
        .await
        .unwrap()
        .unwrap_or_else(|refusal| panic!("{key}: {refusal:?}"));
}

/// The kinds whose owners do the most, each measured as a plan of `size` operations of it.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Removals,
    Units,
    OwnDesks,
    Agents,
    AgentUpdates,
    Procedures,
    ProcedureUpdates,
    Archive,
    Restore,
}

/// Each kind's measured size, and the most one cost unit of it may take in a debug build alone on
/// the test server: about twice what it measured on 2026-11-30 (arm64/macOS, load ~5 from
/// resident sessions; TASK "Checks (B1)"). A kind
/// over it has grown slower than the weights in `Operation::cost` assume; lower `MAX_PLAN_COST`
/// or raise that kind's weight, never the hold (AGENTS.md; on new hardware, calibrate first).
const KINDS: [(Kind, usize, Duration); 12] = [
    (Kind::Removals, 384, Duration::from_millis(8)),
    (Kind::Units, 16, Duration::from_millis(10)),
    (Kind::OwnDesks, 4, Duration::from_millis(7)),
    (Kind::Agents, 2, Duration::from_millis(22)),
    (Kind::AgentUpdates, 2, Duration::from_millis(10)),
    (Kind::Procedures, 2, Duration::from_millis(10)),
    (Kind::ProcedureUpdates, 2, Duration::from_millis(10)),
    (Kind::Archive, 1, Duration::from_millis(16)),
    (Kind::Archive, 4, Duration::from_millis(16)),
    (Kind::Archive, 8, Duration::from_millis(16)),
    (Kind::Restore, 1, Duration::from_millis(25)),
    (Kind::Restore, 8, Duration::from_millis(25)),
];

struct Measured {
    operations: usize,
    cost: u32,
    elapsed: Duration,
}

const ARCHIVED_LAB: &str =
    "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, archived: true}\n";

/// The document a plan of `size` operations of `kind` is applied from, after its setup.
async fn prepared(
    f: &Departments,
    root: DepartmentId,
    team: DepartmentId,
    kind: Kind,
    size: usize,
) -> String {
    let ids: Vec<Uuid> = (0..size).map(|_| Uuid::new_v4()).collect();
    match kind {
        Kind::Removals => {
            addressed_members(f, root, team, size).await;
            "format_version: 1\nunit: {slug: team, members: []}\n".to_owned()
        }
        Kind::Units => units_document(size, false),
        Kind::OwnDesks => units_document(size, true),
        Kind::Agents => agents_document(size, "Help."),
        Kind::AgentUpdates => {
            applied(f, team, &agents_document(size, "Help."), "setup").await;
            agents_document(size, "Help more.")
        }
        Kind::Procedures => procedures_document(&ids, "Received."),
        Kind::ProcedureUpdates => {
            applied(f, team, &procedures_document(&ids, "Received."), "setup").await;
            procedures_document(&ids, "Got it.")
        }
        Kind::Archive => {
            applied(f, team, &populated_lab(size), "setup").await;
            ARCHIVED_LAB.to_owned()
        }
        Kind::Restore => {
            applied(f, team, &populated_lab(size), "setup").await;
            applied(f, team, ARCHIVED_LAB, "archive").await;
            "format_version: 1\nunit:\n  slug: team\n  units:\n    - {slug: lab, archived: false}\n"
                .to_owned()
        }
    }
}

/// Set up a fresh company for `kind`, then apply a plan of `size` of it and time the apply.
async fn measure(kind: Kind, size: usize) -> Option<Measured> {
    let f = Departments::new().await?;
    let (root, team) = team(&f).await;
    let source = prepared(&f, root, team, kind, size).await;
    let preview = blueprints(&f, SpamScanning::Available)
        .preview(f.owner, f.company, team, source.as_bytes(), Encoding::Yaml)
        .await
        .unwrap();
    assert_eq!(preview.refusals, Vec::new(), "{kind:?}");
    let plan_digest = preview.plan_digest.unwrap();
    let started = Instant::now();
    let outcome = apply_as(&f, f.owner, team, &source, &plan_digest, "timed")
        .await
        .unwrap();
    let elapsed = started.elapsed();
    let applied = outcome.unwrap_or_else(|refusal| panic!("{kind:?}: {refusal:?}"));
    Some(Measured {
        operations: applied.operations.len(),
        cost: preview.cost,
        elapsed,
    })
}

/// Gate r5 (D1.9, R5-S1): each costly kind's time per cost unit, alone on the test server. In a
/// debug build each stays under its budget in [`KINDS`]; in a release build (the measurement
/// record) a plan of each kind at `MAX_PLAN_COST` fits inside the apply deadline.
#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_timing_each_kind_stays_under_its_cost_budget() {
    let mut over = Vec::new();
    for (kind, size, debug_budget) in KINDS {
        let Some(measured) = measure(kind, size).await else {
            return;
        };
        assert!(measured.cost > 0, "{kind:?}");
        let per_unit = measured.elapsed / measured.cost;
        let at_budget = per_unit * MAX_PLAN_COST;
        eprintln!(
            "blueprint_apply timing: {kind:?} x{size}: {} operations costing {} in {:?}, \
             {per_unit:?} per unit, {at_budget:?} at the {MAX_PLAN_COST} budget",
            measured.operations, measured.cost, measured.elapsed
        );
        let fits = if cfg!(debug_assertions) {
            per_unit <= debug_budget
        } else {
            at_budget <= APPLY_DEADLINE
        };
        if !fits {
            over.push(format!("{kind:?}: {per_unit:?} per unit"));
        }
    }
    assert!(over.is_empty(), "over budget: {over:?}");
}

/// After a deadline refusal the apply's transaction is usable: a statement never prepared on it
/// runs (the dropped work may have been mid-prepare), then the caller rolls back.
async fn still_usable(mut tx: sqlx::Transaction<'_, sqlx::Postgres>) {
    let marker = Uuid::new_v4().to_string();
    let echoed: String = sqlx::query_scalar(&format!("SELECT '{marker}'::text || $1"))
        .bind("")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(echoed, marker);
    tx.rollback().await.unwrap();
}

/// Run `command` under `limits`, its hold taken `already` ago, and return the outcome with when it
/// gave up and when the company row was free, both from the hold's start.
async fn held(
    f: &Departments,
    command: &ApplyCommand,
    limits: HoldLimits,
    already: Duration,
) -> (
    Result<crate::application::ports::blueprint::Application, ApplyRefusal>,
    Duration,
    Duration,
) {
    let scope = crate::application::ports::department::DepartmentScope {
        company: command.company,
        actor: command.actor,
    };
    let mut tx = super::begin_department_write(&f.persistence, scope)
        .await
        .unwrap();
    let locked_at = Instant::now().checked_sub(already).unwrap();
    let outcome = apply_on(
        &mut tx,
        f.pool(),
        &provisioning_templates(),
        command,
        Hold::from(locked_at, limits),
    )
    .await
    .unwrap();
    let gave_up = locked_at.elapsed();
    still_usable(tx).await;
    (outcome, gave_up, locked_at.elapsed())
}

/// Gate r4 test (b), r7: a late step waiting on a row another transaction holds gives up at the
/// hold's end; the apply refuses whole, and the company row is free in time for a renewal.
#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (root, team) = team(&f).await;
    addressed_members(&f, root, team, 1).await;
    let source = "format_version: 1\nunit: {slug: team, members: []}\n";
    let plan_digest = digest(&f, f.owner, team, source).await;
    let command = command(&f, team, source, plan_digest, "late");
    let members = "SELECT count(*) FROM department_members WHERE company_id = $1";
    let before = count(&f, members).await;
    // Another writer holds the member row the removal deletes, not the company row.
    let mut blocker = f.pool().begin().await.unwrap();
    sqlx::query(
        "SELECT 1 FROM department_members WHERE company_id = $1 AND department_id = $2 \
         FOR NO KEY UPDATE",
    )
    .bind(f.company)
    .bind(team.as_uuid())
    .execute(&mut *blocker)
    .await
    .unwrap();
    // As if earlier steps had taken 0.65 s: the removal starts with about 0.85 s of the hold
    // left, less than the 1 s a step's lock wait is otherwise allowed.
    let limits = HoldLimits::PRODUCTION;
    let (outcome, gave_up, released) = held(&f, &command, limits, Duration::from_millis(650)).await;
    blocker.rollback().await.unwrap();
    eprintln!(
        "blueprint_apply hold: the blocked step gave up at {gave_up:?}, the row was free at \
         {released:?}, of a {:?} end",
        limits.end()
    );
    assert!(
        matches!(outcome, Err(ApplyRefusal::Deadline)),
        "{outcome:?}"
    );
    assert!(
        gave_up + Duration::from_millis(50) >= limits.end(),
        "the hold's end stopped the wait, not another bound: {gave_up:?}"
    );
    assert!(
        released < limits.end() + HoldLimits::after_end(),
        "a renewal queued behind it still has its work's time: {released:?}"
    );
    assert_eq!(count(&f, members).await, before, "nothing was removed");
}

/// Gate r7 test (b2): the end passes while a step is in application code (agents' reply
/// workflows compiling); the apply stops there, refuses whole and keeps nothing.
#[tokio::test]
#[ignore = "timing: run alone by scripts/blueprint-hold-budget.sh"]
async fn blueprint_apply_hold_the_end_stops_a_step_in_application_code() {
    let Some(f) = Departments::new().await else {
        return;
    };
    let (_, team) = team(&f).await;
    let source = agents_document(8, "Help.");
    let plan_digest = digest(&f, f.owner, team, &source).await;
    let command = command(&f, team, &source, plan_digest, "compiling");
    // Eight agents take about 0.8 s in release and several seconds in debug, mostly compiling.
    // The deadline is the end, so no step boundary refuses first: the end finds a step running.
    let end = Duration::from_millis(300);
    let limits = HoldLimits::new(end, end);
    let (outcome, gave_up, released) = held(&f, &command, limits, Duration::ZERO).await;
    eprintln!(
        "blueprint_apply hold: stopped at {gave_up:?}, the row was free at {released:?}, of a \
         {:?} end",
        limits.end()
    );
    assert!(
        matches!(outcome, Err(ApplyRefusal::Deadline)),
        "{outcome:?}"
    );
    assert!(
        gave_up >= end,
        "the end stopped it, not a step boundary: {gave_up:?}"
    );
    assert!(
        released < limits.end() + HoldLimits::after_end(),
        "stopped within what a production hold leaves after its end: {released:?}"
    );
    let agents = "SELECT count(*) FROM agents WHERE company_id = $1 AND slug LIKE 'timing-agent-%'";
    assert_eq!(count(&f, agents).await, 0, "nothing was kept");
    let desks = "SELECT count(*) FROM channels WHERE company_id = $1 AND name LIKE 'Desk %'";
    assert_eq!(count(&f, desks).await, 0, "nothing was kept");
}

/// D1.9 r7: the read counts what an archive walks, so the preview's cost of archiving a lab grows
/// by 3 for each agent and each desk it holds.
#[tokio::test]
async fn blueprint_preview_an_archive_costs_the_subtree_it_walks() {
    let mut costs = Vec::new();
    for agents in [1, 4] {
        let Some(f) = Departments::new().await else {
            return;
        };
        let (_, team) = team(&f).await;
        applied(&f, team, &populated_lab(agents), "setup").await;
        let preview = blueprints(&f, SpamScanning::Available)
            .preview(
                f.owner,
                f.company,
                team,
                ARCHIVED_LAB.as_bytes(),
                Encoding::Yaml,
            )
            .await
            .unwrap();
        assert_eq!(preview.refusals, Vec::new());
        costs.push(preview.cost);
    }
    // Three more agents, each a placed principal with its own desk.
    assert_eq!(costs[1] - costs[0], 3 * (3 + 3), "{costs:?}");
}
