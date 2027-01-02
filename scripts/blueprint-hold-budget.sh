#!/usr/bin/env bash
#
# Fail when a blueprint apply's hold or its cost per budget unit drifts toward its bound.
#
# An apply holds the company row, which every lease renewal in the company takes first within
# its 2 s bound (COORDINATION 10B-C006). The production hold is 1.25 s to the last step and a
# hard end at 1.5 s (blueprint_apply/hold.rs); the plan budget, MAX_PLAN_COST, keeps a plan's
# apply well inside it. Test builds raise the hold (HoldLimits::SUITE, 30 s) so the parallel
# suite is not flaky, which removes the signal that applies are approaching it. This re-runs,
# uncontended (--test-threads=1):
#   - blueprint_apply_hold_: production limits; the hold ends where it should and the row is
#     free in time for a queued renewal's own work, on the product path and, for an approved
#     agent call, on the action transaction with its receipt and commit after the end;
#   - blueprint_apply_timing_: each costly kind's debug time per budget unit stays under the
#     budget recorded in blueprint_hold_tests.rs (KINDS), about twice what it measured.
#
# Calibrated 2026-11-30 on arm64/macOS (debug), see plan/.archive/departments/10-blueprints/phases/p05/docs/TASK.md.
# When a kind fails, lower MAX_PLAN_COST or raise that kind's weight in Operation::cost, never the
# hold, and record the reason in KINDS either way. Treat a first failure on new hardware as
# calibration, not regression; the figures assume nothing else is loading the machine.

set -uo pipefail

# A green run must have measured: every test below must pass and print its figures, so a renamed
# test, a filter that drifts or a missing database fails here rather than passing on nothing.
REQUIRED_TESTS="blueprint_apply_hold_a_late_step_blocked_on_a_row_gives_up_at_the_end
blueprint_apply_hold_the_end_stops_a_step_in_application_code
blueprint_apply_hold_a_renewal_behind_a_whole_hold_renews_and_the_step_survives
blueprint_apply_hold_sandbox_attempt_late_quota_preserves_production_renewal
blueprint_apply_hold_sandbox_attempt_final_source_releases_for_renewal
blueprint_apply_hold_sandbox_attempt_early_refusal_reuses_only_settled_connection
blueprint_apply_hold_sandbox_attempt_abandoned_writers_retain_reservations
blueprint_apply_timing_each_kind_stays_under_its_cost_budget
blueprint_apply_hold_an_approved_call_ends_in_a_step_and_commits_its_receipt"
# One line per entry of KINDS in blueprint_hold_tests.rs, and one per hold test.
REQUIRED_TIMINGS="${BLUEPRINT_HOLD_REQUIRED_TIMINGS:-12}"
REQUIRED_HOLDS=8

output=$(mktemp -t blueprint-hold-budget.XXXXXX)
trap 'rm -f "$output"' EXIT

cargo test --locked --lib "$@" -- --ignored --test-threads=1 --nocapture \
    blueprint_apply_hold_ blueprint_apply_timing_ 2>&1 | tee "$output"
status=${PIPESTATUS[0]}
if [[ $status -ne 0 ]]; then
    echo "blueprint hold budget: the measured tests failed (status $status)" >&2
    exit "$status"
fi

failed=0
while IFS= read -r name; do
    # cargo exited 0, so a test that ran passed.
    if ! grep -Eq "^test .*::${name} \.\.\. " "$output"; then
        echo "blueprint hold budget: $name did not run and pass" >&2
        failed=1
    fi
done <<<"$REQUIRED_TESTS"
timings=$(grep -c "blueprint_apply timing: " "$output" || true)
holds=$(grep -cE "blueprint_apply hold: |blueprint_apply_hold renewal: " "$output" || true)
if [[ $timings -ne $REQUIRED_TIMINGS ]]; then
    echo "blueprint hold budget: $timings of $REQUIRED_TIMINGS kinds were measured" >&2
    failed=1
fi
if [[ $holds -ne $REQUIRED_HOLDS ]]; then
    echo "blueprint hold budget: $holds of $REQUIRED_HOLDS hold tests reported their figures" >&2
    failed=1
fi
exit "$failed"
