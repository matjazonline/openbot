d=plan/workflow-visualisation/phases/workflow-visualisation/docs
set -eo pipefail; { sed -n '1,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs | sed 's@new URL(.*import.meta.url)@path@'; sed -n '/^const explorationBody/,/^test(/ { /^test(/!p; }' scripts/tests/workflow-runs.mjs; cat <<'NODE'
const render = (...args) => explorationBody(...args).replace('<div data-run-scroll>', '<div data-run-scroll><details><summary class="cursor-pointer">Agent revisions and workflow versions</summary>Info</details><form hx-post="/cancel" hx-target="#run-pane" hx-swap="outerHTML" hx-disabled-elt="find button"><button type="submit" class="btn btn-sm btn-error">Cancel run</button></form>');
const h = await harness(render);
try {
  await h.respond('waiting');
  await h.page.getByText('Agent revisions and workflow versions', { exact: true }).click();
  await h.page.getByRole('button', { name: 'Cancel run' }).focus();
  const posture = () => h.page.evaluate(() => [document.querySelector('#state').textContent, document.querySelector('[data-run-scroll] > details').open, document.activeElement.tagName,document.activeElement.tagName === 'BUTTON' && document.activeElement.textContent]);
  console.log('before',await posture());
  wake(h); await h.respond('refresh 1');
  console.log('after',await posture());
} finally { await h.close(); }
NODE
} | CHROME_PATH='/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' node --input-type=module
