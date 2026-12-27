d=plan/workflow-visualisation/phases/workflow-visualisation/docs
set -eo pipefail; { sed -n '1,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs | sed 's@new URL(.*import.meta.url)@path@'; sed -n '/^const explorationBody/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; cat <<'NODE'
const h = await harness(explorationBody);
try {
  await h.respond('waiting');
  await h.page.getByText('Saved step', { exact: true }).click();
  const fresh = text => '<details><summary class="cursor-pointer text-xs opacity-80">Arguments</summary><pre>' + text + '</pre></details><details><summary class="cursor-pointer text-xs opacity-80">Result</summary><pre>' + text + '</pre></details><details class="mt-4"><summary>Agent history</summary><p>' + text + '</p></details>';
  await expect.poll(() => h.detailReads.length).toBe(1);
  h.detailReads.shift().end(fresh('Initial'));
  await h.page.getByText('Arguments', { exact: true }).click();
  await h.page.getByText('Result', { exact: true }).click();
  await h.page.getByText('Agent history', { exact: true }).click();
  const posture = () => h.page.evaluate(() => [document.querySelector('#state').textContent, [...document.querySelectorAll('[data-run-step-body] details')].map(e=>[e.firstChild.textContent,e.open]), document.activeElement.tagName]);
  console.log('before',await posture());
  wake(h); await h.respond('refresh 1');
  await expect.poll(() => h.detailReads.length).toBe(1);
  h.detailReads.shift().end(fresh('New'));
  await expect(h.page.getByText('New')).toHaveCount(3);
  console.log('after',await posture());
} finally { await h.close(); }
NODE
} | CHROME_PATH='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' node --input-type=module
