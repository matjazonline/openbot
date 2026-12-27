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
  await h.page.getByRole('button', { name: 'Inspect exchange 2' }).click();
  const newer = await takeHistory(h,'/history?exchange=second');
  wake(h); await h.respond('refresh 1'); await replyToolStep(h,'Fresh');
  (await takeHistory(h,'/history')).end(historyPage);
  await expect.poll(() => h.historyReads.length).toBe(1);
  const automatic = h.historyReads.shift();
  console.log('after viewer request /history?exchange=second and one body refresh, automatic request',automatic.url);
  automatic.response.end(historyInspection('Automatic payload', automatic.url.split('=').at(-1)));
  newer.end(historyInspection('Viewer-selected history payload','second'));
  await h.page.waitForTimeout(500);
  console.log('after both arrive',await h.page.locator('[data-run-history-exchange]').getAttribute('data-run-history-exchange',{timeout:300}).catch(()=>null));
} finally { await h.close(); }
NODE
} | CHROME_PATH='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' node --input-type=module
