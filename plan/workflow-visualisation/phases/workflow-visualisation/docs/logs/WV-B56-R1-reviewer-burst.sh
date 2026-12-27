d=plan/workflow-visualisation/phases/workflow-visualisation/docs
set -eo pipefail; { sed -n '1,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs | sed 's@new URL(.*import.meta.url)@path@'; sed -n '/^const explorationBody/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; cat <<'NODE'
const h = await harness(explorationBody);
try {
  await h.respond('waiting');
  await h.page.getByText('Saved step', { exact: true }).click();
  await replyStep(h, 'Initial attempt payload');
  await h.page.getByText('Worker attempts', { exact: true }).click();
  const posture = () => h.page.evaluate(() => [document.querySelector('#state').textContent, document.querySelector('[data-run-disclosure=attempts]')?.open, document.activeElement.tagName, document.activeElement.tagName === 'SUMMARY' && document.activeElement.textContent]);
  console.log('before',await posture());
  wake(h); await h.respond('refresh 1');
  await expect.poll(() => h.detailReads.length).toBe(1);
  const old = h.detailReads.shift();
  wake(h); await h.respond('refresh 2');
  await replyStep(h, 'New attempt payload');
  old.end(stepResult('Old attempt payload'));
  await expect(h.page.getByText('New attempt payload')).toHaveCount(1);
  console.log('after',await posture());
} finally { await h.close(); }
NODE
} | CHROME_PATH='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' node --input-type=module
