set -eo pipefail; { sed -n '1,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs | sed 's@new URL(.*import.meta.url)@path@'; sed -n '/^const explorationBody/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; sed -n '/^function toolAndHistory/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; cat <<'NODE'
const h = await harness(explorationBody);
try {
  await h.respond('waiting');
  await h.page.getByText('Saved step', { exact: true }).click();
  await replyToolStep(h,'Old');
  await h.page.getByText('Agent history', { exact: true }).click();
  const first = await takeHistory(h, '/history');
  const summary = h.page.getByText('Agent history', { exact: true });
  await summary.click();
  await h.page.waitForTimeout(300);
  first.end(historyPage);
  await summary.click();
  await h.page.waitForTimeout(1000);
  console.log('Close during first load and reopen', {aborted: first.destroyed, retries: h.historyReads.length, pane: await summary.locator('..').innerText()});
  wake(h);await h.respond('next body');await replyToolStep(h,'Refreshing');
  (await takeHistory(h, '/history')).end(historyPage);
  await h.page.getByRole('button', { name: 'Inspect exchange 1' }).click();
  (await takeHistory(h, '/history?exchange=first')).end(historyInspection('Earlier history payload','first'));
  await h.page.getByText('Original input', { exact: true }).click();
  wake(h); await h.respond('restricted now'); await replyToolStep(h,'Fresh');
  const restrictedPage = historyPage.replace(/<button hx-get="[^"]+exchange=.*?<\/button>/g,'');
  (await takeHistory(h, '/history')).end(restrictedPage);
  (await takeHistory(h,'/history?exchange=first')).end('<article id="agent-history-saved-detail" data-run-history-exchange="">Restricted exchange (completed)</article>');
  await expect(h.page.getByText('Restricted exchange (completed)')).toBeVisible();
  wake(h);await h.respond('still restricted');await replyToolStep(h,'Fresh2');
  (await takeHistory(h, '/history')).end(restrictedPage);
  await h.page.waitForTimeout(500);
  console.log('inspection requests after freshly denied 200',h.historyReads.map(x=>x.url));
  if (h.historyReads.length) {
    h.historyReads.shift().response.end('<article id="agent-history-saved-detail" data-run-history-exchange="">Restricted exchange (completed)</article>');
    await expect(h.page.getByText('Restricted exchange (completed)')).toBeVisible();
  }
  wake(h);await h.respond('restored clearance');await replyToolStep(h,'Fresh3');
  (await takeHistory(h, '/history')).end(historyPage);
  await h.page.waitForTimeout(500);
  console.log('inspection requests after clearance restored',h.historyReads.map(x=>x.url));
} finally { await h.close(); }
NODE
} | CHROME_PATH='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' node --input-type=module
