set -eo pipefail; { sed -n '1,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs | sed 's@new URL(.*import.meta.url)@path@'; sed -n '/^const explorationBody/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; sed -n '/^function toolAndHistory/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; cat <<'NODE'
const h = await harness(explorationBody);
try {
  await h.respond('waiting');
  await h.page.getByText('Saved step', { exact: true }).click();
  await replyToolStep(h,'Old');
  await h.page.getByText('Agent history', { exact: true }).click();
  (await takeHistory(h, '/history')).end(historyPage);
  await h.page.getByRole('button', { name: 'Inspect exchange 1' }).click();
  (await takeHistory(h, '/history?exchange=first')).end(historyInspection('Earlier history payload','first'));
  await h.page.getByText('Original input', { exact: true }).click();
  wake(h); await h.respond('refresh 1'); await replyToolStep(h,'Fresh');
  (await takeHistory(h, '/history')).end(historyPage);
  const old = await takeHistory(h,'/history?exchange=first');
  await h.page.getByRole('button', { name: 'Inspect exchange 2' }).click();
  const newer = await takeHistory(h,'/history?exchange=second');
  console.log('after viewer request, old automatic response still alive?', !old.destroyed);
  old.end(historyInspection('Superseded history payload','first'));
  await h.page.waitForTimeout(300);
  console.log('superseded exchange still shown while newer pending?', await h.page.locator('[data-run-history-exchange]').getAttribute('data-run-history-exchange',{timeout:300}).catch(()=>null));
  newer.end(historyInspection('Viewer-selected history payload','second'));
  await h.page.waitForTimeout(300);
  console.log('after newer arrives',await h.page.locator('[data-run-history-exchange]').getAttribute('data-run-history-exchange',{timeout:300}).catch(()=>null));
} finally { await h.close(); }
NODE
} | CHROME_PATH='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' node --input-type=module
