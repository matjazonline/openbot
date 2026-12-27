#!/bin/bash
set -u
source /tmp/wviz-01a2b1b4/test-env.sh
work=/tmp/wviz-01a2b1b4/b56-r5-focus
export PATH="$work/pinned-node/node-v24.21.0-darwin-arm64/bin:/opt/homebrew/opt/postgresql@18/bin:$PATH"
export PLAYWRIGHT_BROWSERS_PATH="$work/playwright-browsers"
unset CHROME_PATH
export DATABASE_URL=postgresql://wviz_test@127.0.0.1:53621/wviz_check_utf8_diag TEST_DATABASE_URL=postgresql://wviz_test@127.0.0.1:53621/wviz_check_utf8_diag
export PGOPTIONS='-c log_parameter_max_length=0 -c log_parameter_max_length_on_error=0'
export CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=3 RUST_TEST_THREADS=1
{
 node --version
 printf 'Command: CARGO_BUILD_JOBS=3 scripts/test-network-isolation.sh cargo test --locked --offline --lib -- --ignored --exact Gmail native run journey\n'
 scripts/test-network-isolation.sh cargo test --locked --offline --lib -- --ignored --exact adapters::http::routes::ui_integrations::tests::google_tests::gmail_reply_tests::repair_tests::browser_gmail_batch3_reply_and_history_after_clearance_loss --nocapture
 runner_rc=$?
 printf 'Exit status: %s\n' "$runner_rc"
 exit "$runner_rc"
} > plan/workflow-visualisation/phases/workflow-visualisation/docs/logs/WV-B56-R6-gmail-final-linked.txt 2>&1
