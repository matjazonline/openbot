// Actual authenticated route markup, the shipped JavaScript/HTMX, and a real browser.
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { chromium, expect } from '@playwright/test';
const directory = process.env.VAULT_AUTHORING_BROWSER_FIXTURES;
assert.ok(directory, 'generate fixtures with vault_authoring_picker_is_owner_scoped_and_only_exposes_approved_metadata');
const fixture = name => readFileSync(`${directory}/${name}`);
const asset = name => readFileSync(new URL(`../../assets/${name}`, import.meta.url));
const genericConfirmation = JSON.parse(fixture('generic-confirmation.json'));

for (const theme of ['dark', 'light']) test(`vault ${theme}: native picker progress, escaped private metadata and recoverable consent`, async () => {
  const pending = [], errors = [], submits = [];
  let writes = 0;
  const server = createServer(async (request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (path.startsWith('/assets/')) {
      if (path.endsWith('.css')) return response.writeHead(200, {'content-type':'text/css'}).end(asset('app.css'));
      if (path === '/assets/theme-init.js') return response.writeHead(200, {'content-type':'text/javascript'}).end(fixture('theme-init.js'));
      if (path.includes('htmx-2.0.4')) return response.writeHead(200, {'content-type':'text/javascript'}).end(asset('htmx-2.0.4.min.js'));
      if (path.startsWith('/assets/app.') && path.endsWith('.js')) return response.writeHead(200, {'content-type':'text/javascript'}).end(fixture('app.js'));
      return response.writeHead(200, {'content-type':'text/javascript'}).end('');
    }
    if (request.method === 'POST') {
      let body = ''; for await (const chunk of request) body += chunk;
      writes++; pending.push({response, body, path}); return;
    }
    if (path === genericConfirmation.target) {
      return response.writeHead(200, {'content-type':'text/html'}).end(fixture('generic-owner-account.html'));
    }
    response.writeHead(200, {'content-type':'text/html'}).end(fixture(path === '/consent' ? 'consent.html' : 'source.html'));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {});
    const page = await browser.newPage(); page.on('pageerror', error => errors.push(error.message));
    await page.addInitScript(theme => localStorage.setItem('ui_theme', theme), theme);
    page.on('console', message => { if(message.text().startsWith('vault-submit:')) submits.push(JSON.parse(message.text().slice(13))); });
    await page.route('**/*', route => route.request().url().startsWith(base) ? route.continue() : route.abort());
    await page.goto(base); await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    assert.deepEqual(errors, [], 'shipped scripts initialize before submitting');
    assert.equal(await page.evaluate(() => typeof markSubmitBusy), 'function');
    const form = page.locator('form[data-submit="busy-once"]');
    const choose = form.getByRole('button', {name:'Choose private account'});
    // Read pending native navigation inside the real submit event. Playwright's DOM
    // queries otherwise wait for navigation to finish before inspecting the old page.
    await page.evaluate(() => document.addEventListener('submit', event => {
      const form = event.target;
      if (!form.matches('form[data-submit="busy-once"]') || event.defaultPrevented) return;
      const button = event.submitter;
      const duplicate = new SubmitEvent('submit', {bubbles:true, cancelable:true, submitter:button});
      const duplicateAccepted = form.dispatchEvent(duplicate);
      console.log('vault-submit:' + JSON.stringify({busy:form.getAttribute('aria-busy'),
        disabled:button.getAttribute('aria-disabled'), label:button.textContent,
        progress:getComputedStyle(form.querySelector('[data-progress]')).display,
        duplicateAccepted}));
    }));
    await choose.focus(); await choose.press('Enter', {noWaitAfter:true});
    await expect.poll(() => pending.length).toBe(1);
    assert.equal(submits.length, 1);
    assert.equal(submits[0].busy, 'true'); assert.equal(submits[0].disabled, 'true');
    assert.ok(submits[0].label.includes('Requesting confirmation'));
    assert.notEqual(submits[0].progress, 'none'); assert.equal(submits[0].duplicateAccepted, false);
    assert.equal(writes, 1);
    const first = pending.shift(); assert.ok(first.body.includes('expected_revision=') && first.body.includes('app='));
    first.response.writeHead(303, {location:'/consent'}).end();
    await expect(page).toHaveURL(`${base}/consent`);
    await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    const select = page.locator('select[name="account_revision"]');
    await expect(select.locator('option')).toHaveText(['<private label>']);
    assert.equal(await page.locator('private').count(), 0, 'stored label remains text');
    assert.ok(!(await page.content()).includes('sentinel-never-in-browser'));
    const confirm = page.getByRole('button', {name:'Confirm connection use'});
    await confirm.focus(); await confirm.press('Enter');
    await expect.poll(() => pending.length).toBe(1);
    await expect(confirm).toBeDisabled(); await expect(confirm).toHaveAttribute('aria-busy', 'true');
    await expect(confirm.locator('[data-request-spinner]')).toBeVisible();
    pending.shift().response.writeHead(422, {'content-type':'text/plain'}).end('Connection changed; reload and review again.');
    await expect(confirm).toBeEnabled(); await expect(confirm).not.toHaveAttribute('aria-busy', 'true');
    await expect(page.locator('#request-error-message')).toContainText('Connection changed');
    await confirm.press('Enter'); await expect.poll(() => pending.length).toBe(1);
    pending.shift().response.writeHead(genericConfirmation.status, genericConfirmation.headers).end();
    await expect(page).toHaveURL(`${base}${genericConfirmation.target}`);
    await expect(page.getByRole('heading', {name:'Company grants'})).toBeVisible();
    await expect(page.getByText('Owner consent recorded', {exact:false})).toBeVisible();
    await expect(page.getByRole('button', {name:'Unbind connection'})).toBeVisible();
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
    assert.equal(writes, 3); assert.deepEqual(errors, []);
  } finally {
    await browser?.close(); for (const item of pending) item.response.destroy();
    server.closeAllConnections(); await new Promise(resolve => server.close(resolve));
  }
});

for (const theme of ['dark', 'light']) test(`vault ${theme}: owner secrets start blank and reconnect failures remain recoverable`, async () => {
  const pending = [], errors = [];
  const server = createServer(async (request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (path.startsWith('/assets/')) {
      if (path.endsWith('.css')) return response.writeHead(200, {'content-type':'text/css'}).end(asset('app.css'));
      if (path.includes('htmx-2.0.4')) return response.writeHead(200, {'content-type':'text/javascript'}).end(asset('htmx-2.0.4.min.js'));
      if (path.startsWith('/assets/app.') && path.endsWith('.js')) return response.writeHead(200, {'content-type':'text/javascript'}).end(fixture('app.js'));
      return response.writeHead(200, {'content-type':'text/javascript'}).end('');
    }
    if (request.method === 'POST') {
      let body = ''; for await (const chunk of request) body += chunk;
      pending.push({response, body, path}); return;
    }
    response.writeHead(200, {'content-type':'text/html'}).end(fixture(path === '/reconnect' ? 'reconnect.html' : 'owner.html'));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {});
    const page = await browser.newPage(); page.on('pageerror', error => errors.push(error.message));
    await page.route('**/*', route => route.request().url().startsWith(base) ? route.continue() : route.abort());
    await page.goto(base); await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    const secrets = page.locator('textarea[name="value"]');
    assert.equal(await secrets.count(), 2);
    assert.deepEqual(await secrets.evaluateAll(nodes => nodes.map(node => node.value)), ['', '']);
    await expect(page.getByRole('heading', {name:'<owner label>'})).toBeVisible();
    assert.equal(await page.locator('owner').count(), 0);
    assert.ok(!(await page.content()).includes('owner-form-secret-sentinel'));
    const create = page.locator('form[hx-post="/ui/profile/vault"]');
    await create.locator('[name="key"]').fill('browser-new');
    await create.locator('[name="label"]').fill('New private account');
    await create.locator('[name="value"]').fill('browser-entered-secret');
    const save = create.getByRole('button', {name:'Save credential'});
    await save.focus(); await save.press('Enter');
    await expect.poll(() => pending.length).toBe(1);
    const submitted = pending.shift();
    const fields = new URLSearchParams(submitted.body);
    assert.equal(fields.get('value'), 'browser-entered-secret');
    assert.equal(fields.has('owner'), false);
    submitted.response.writeHead(422, {'content-type':'text/plain'}).end('Please review the current account form.');
    await expect(save).toBeEnabled();
    await expect(page.locator('#request-error-message')).toContainText('review the current');
    await page.goto(`${base}/reconnect`); await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    await expect(page.getByText('Reconnect required', {exact:true})).toBeVisible();
    const reconnect = page.locator('form').filter({has:page.getByRole('button', {name:'Reconnect github', exact:true})});
    assert.ok(await reconnect.locator('[name="account"]').inputValue());
    assert.equal(await reconnect.locator('[name="authorization"]').inputValue(), '2');
    const retry = reconnect.getByRole('button', {name:'Reconnect github', exact:true});
    await retry.focus(); await retry.press('Enter');
    await expect.poll(() => pending.length).toBe(1);
    await expect(retry).toBeDisabled();
    const attempt = pending.shift(); assert.equal(attempt.path, '/ui/profile/vault/apps/github/connect');
    assert.equal(new URLSearchParams(attempt.body).get('authorization'), '2');
    attempt.response.writeHead(422, {'content-type':'text/plain'}).end('Account changed; reload before reconnecting.');
    await expect(retry).toBeEnabled();
    await expect(page.locator('#request-error-message')).toContainText('Account changed');
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close(); for (const item of pending) item.response.destroy();
    server.closeAllConnections(); await new Promise(resolve => server.close(resolve));
  }
});

const googleFixtures = [
  'integrations.html', 'integrations-alternate.html', 'integrations-discovered.html',
  'integrations-filter.html', 'google-setup.html', 'google-setup-discovered.html',
  'google-setup-reviewed.html', 'google-setup-active.html', 'google-review.html',
  'google-review-error.html', 'google-final-consent.html', 'google-discovery-consent.html',
  'google-discovery-prompt.html', 'google-discovery-done.html', 'theme-init.js',
  'google-discovery-share.html', 'google-final-share.html', 'google-owner-redirect.txt', 'google-owner-account.html',
];
const googleApps = [
  ['gmail_mcp-read_only', ['get_message'], 'Gmail', 'gmailmcp', 'messageId'],
  ['calendar_mcp-read_only', ['suggest_time'], 'Calendar', 'calendarmcp', 'attendeeEmails'],
  ['calendar_mcp-create_event', ['suggest_time', 'create_event'], 'Calendar', 'calendarmcp', 'attendeeEmails'],
];
const googleFixture = (app, name) =>
  fixture(app === 'gmail_mcp-read_only' || ['theme-init.js', 'app.js'].includes(name) ? name : `${app}/${name}`);
for (const [app] of googleApps) {
  for (const name of googleFixtures) assert.ok(googleFixture(app, name).length, `missing ${app} fixture ${name}`);
}
const googleJourneys = googleApps.flatMap(app => ['dark', 'light'].map(theme => [...app, theme]));
for (const [app, tools, product, endpoint, schemaField, theme] of googleJourneys) test(
  `Google MCP ${app} ${theme}: disabled install, setup navigation and exact review`, {timeout:30000}, async () => {
  const appFixture = name => googleFixture(app, name);
  const submitted = [], errors = [];
  let releaseInstall, releaseReview;
  let phase = 'pending', attempts = 0;
  const filters = [];
  const setupPath = appFixture('integrations-discovered.html').toString()
    .match(/href="([^"]+\/connection-credentials\/mcp\/[^"]+)">Google MCP setup/)[1];
  const alternate = appFixture('integrations-alternate.html').toString()
    .match(/name="company_id" value="([^"]+)"/)[1];
  const discoveryPath = appFixture('google-discovery-consent.html').toString()
    .match(/action="([^"]+\/binding-proposals\/[^"]+)"/)[1];
  const consentPath = appFixture('google-final-consent.html').toString()
    .match(/action="([^"]+\/binding-proposals\/[^"]+)"/)[1];
  const ownerPath = appFixture('google-owner-redirect.txt').toString();
  const server = createServer(async (request, response) => {
    const path = new URL(request.url, 'http://localhost').pathname;
    if (path.startsWith('/assets/')) {
      if (path.endsWith('.css')) return response.writeHead(200, {'content-type':'text/css'}).end(asset('app.css'));
      if (path === '/assets/theme-init.js') return response.writeHead(200, {'content-type':'text/javascript'}).end(appFixture('theme-init.js'));
      if (path.includes('htmx-2.0.4')) return response.writeHead(200, {'content-type':'text/javascript'}).end(asset('htmx-2.0.4.min.js'));
      if (path.startsWith('/assets/app.') && path.endsWith('.js')) return response.writeHead(200, {'content-type':'text/javascript'}).end(appFixture('app.js'));
      return response.writeHead(200, {'content-type':'text/javascript'}).end('');
    }
    if (path === '/ui/integrations/catalog') {
      filters.push(response);
      return;
    }
    if (request.method === 'POST') {
      let body = ''; for await (const chunk of request) body += chunk;
      submitted.push(new URLSearchParams(body));
      if (path === '/ui/integrations/google-mcp/install') {
        releaseInstall = () => response.writeHead(303, {location:setupPath}).end();
        return;
      }
      if (path.endsWith('/review')) {
        attempts++;
        releaseReview = () => {
          if (attempts === 1) return response.writeHead(409, {'content-type':'text/html'}).end(appFixture('google-review-error.html'));
          phase = 'reviewed';
          return response.writeHead(303, {location:setupPath}).end();
        };
        return;
      }
      if (path === '/ui/profile/vault/binding-proposals') {
        const share = phase === 'pending' ? 'google-discovery-share.html' : 'google-final-share.html';
        return response.writeHead(200, {'content-type':'text/html'}).end(appFixture(share));
      }
      if (path === discoveryPath) {
        phase = 'discovering';
        assert.equal(request.headers['hx-request'], 'true');
        return response.writeHead(200, {'content-type':'text/html'}).end(appFixture('google-discovery-prompt.html'));
      }
      if (path === '/ui/integrations/google-mcp/discover') {
        phase = 'discovered';
        return response.writeHead(200, {'content-type':'text/html'}).end(appFixture('google-discovery-done.html'));
      }
      if (path === consentPath) {
        phase = 'active';
        assert.equal(request.headers['hx-request'], 'true');
        return response.writeHead(200, {'hx-redirect':ownerPath}).end();
      }
    }
    const query = new URL(request.url, 'http://localhost').searchParams;
    let name = 'integrations.html';
    if (path === setupPath) name = phase === 'pending' ? 'google-setup.html' : `google-setup-${phase}.html`;
    else if (path === consentPath) name = 'google-final-consent.html';
    else if (path === discoveryPath) name = 'google-discovery-consent.html';
    else if (path === ownerPath) name = 'google-owner-account.html';
    else if (path.endsWith('/review')) name = 'google-review.html';
    else if (query.has('discovered')) name = 'integrations-discovered.html';
    else if (query.get('company_id') === alternate) name = 'integrations-alternate.html';
    response.writeHead(200, {'content-type':'text/html'}).end(appFixture(name));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await chromium.launch(process.env.CHROME_PATH ? {executablePath:process.env.CHROME_PATH} : {});
    const page = await browser.newPage({colorScheme:theme});
    await page.addInitScript(theme => localStorage.setItem('ui_theme', theme), theme);
    page.setDefaultTimeout(8000);
    page.on('pageerror', error => errors.push(error.message));
    await page.route('**/*', route => route.request().url().startsWith(base) ? route.continue() : route.abort());
    await page.goto(`${base}/ui/integrations?company_id=${alternate}`);
    await expect(page.getByRole('heading', {name:'Integrations Catalog'})).toBeVisible();
    const switcher = page.getByRole('navigation', {name:'Company switcher'});
    await expect(page.locator('[data-catalog-entry="gmail_mcp-read_only"] form [name="company_id"]')).toHaveValue(alternate);
    await switcher.locator('a.btn-ghost').first().click();
    await expect(page.getByRole('heading', {name:'Integrations Catalog'})).toBeVisible();
    await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    for (const app of ['calendar_mcp-read_only', 'calendar_mcp-create_event']) {
      const calendar = page.locator(`[data-catalog-entry="${app}"]`);
      await expect(calendar).toContainText('https://calendarmcp.googleapis.com/mcp/v1self');
      await expect(calendar.getByRole('button', {name:'Install pending tool review'})).toBeVisible();
      await expect(calendar.locator('form[action="/ui/integrations/google-mcp/install"] [name="entry_id"]')).toHaveValue(app);
    }
    const search = page.getByRole('searchbox', {name:'Search connectors'});
    const filter = page.getByRole('button', {name:'Filter', exact:true});
    await search.fill('old search');
    await filter.click();
    await expect.poll(() => filters.length).toBe(1);
    await expect(filter).toBeDisabled();
    await search.fill(product);
    // Simulate another fragment request while the visible submit control stays busy.
    await page.evaluate(() => htmx.trigger(document.querySelector('form[hx-get="/ui/integrations/catalog"]'), 'submit'));
    await expect.poll(() => filters.length).toBe(2);
    filters[1].writeHead(200, {'content-type':'text/html'}).end(appFixture('integrations-filter.html'));
    filters[0].writeHead(200, {'content-type':'text/html'}).end('<div id="catalog-results">Old results must never install</div>');
    await expect(page.getByText('Old results must never install')).toHaveCount(0);
    const card = page.locator(`[data-catalog-entry="${app}"]`);
    await expect(card).toContainText(`https://${endpoint}.googleapis.com/mcp/v1self`);
    const install = card.getByRole('button', {name:'Install pending tool review'});
    const form = card.locator('form[action="/ui/integrations/google-mcp/install"]');
    const units = form.locator('select[name="unit_id"]');
    await expect(units.locator('option')).not.toHaveCount(1);
    await units.selectOption({index:1});
    const unit = await units.inputValue();
    const company = await form.locator('[name="company_id"]').inputValue();
    assert.notEqual(company, alternate);
    await page.evaluate(() => document.addEventListener('submit', event => {
      if (!event.target.matches('form[action="/ui/integrations/google-mcp/install"]')) return;
      console.log(`install-busy:${event.target.getAttribute('aria-busy')}`);
    }));
    const busy = page.waitForEvent('console', {predicate: message => message.text() === 'install-busy:true'});
    await install.press('Enter', {noWaitAfter:true});
    await busy;
    await expect.poll(() => submitted.length).toBe(1);
    assert.equal(submitted[0].get('company_id'), company);
    assert.equal(submitted[0].get('unit_id'), unit);
    assert.equal(submitted[0].get('entry_id'), app);
    releaseInstall();
    await expect(page).toHaveURL(`${base}${setupPath}`);
    await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    await expect(page.getByRole('status')).toContainText('Waiting for owner consent to list tools');
    const ownerPage = await browser.newPage({colorScheme:theme});
    await ownerPage.addInitScript(theme => localStorage.setItem('ui_theme', theme), theme);
    ownerPage.on('pageerror', error => errors.push(error.message));
    await ownerPage.route('**/*', route => route.request().url().startsWith(base) ? route.continue() : route.abort());
    await page.getByRole('button', {name:'Request discovery consent'}).click();
    await expect(page.getByRole('heading', {name:'Owner confirmation requested'})).toBeVisible();
    const discoverLink = await page.locator('a[href^="/ui/profile/vault/binding-proposals/"]').getAttribute('href');
    assert.equal(discoverLink, discoveryPath);
    await ownerPage.goto(`${base}${discoverLink}`);
    await expect(ownerPage.getByRole('heading', {name:'Confirm company credential use'})).toBeVisible();
    await ownerPage.locator('[name="screening_acceptance"]').check();
    await ownerPage.getByRole('button', {name:'Allow tool discovery'}).click();
    await expect(ownerPage.getByRole('heading', {name:'Discovery consent recorded'})).toBeVisible();
    await expect(ownerPage).toHaveURL(`${base}${discoveryPath}`);
    await ownerPage.getByRole('button', {name:'List tools', exact:true}).click();
    await expect(ownerPage.getByRole('heading', {name:'Tool discovery complete'})).toBeVisible();
    await page.getByRole('link', {name:'Return to setup'}).click();
    await expect(page.getByRole('status')).toContainText('Tools ready for review');
    await expect(page.getByText('Enable connection after approval')).toHaveCount(0);
    await page.getByRole('link', {name:'Review discovered tools'}).click();
    await expect(page.getByRole('heading', {name:'Review Google MCP tools'})).toBeVisible();
    await page.evaluate(theme => document.documentElement.dataset.theme = theme, theme);
    await expect(page.getByText('Fixture <metadata>').first()).toBeVisible();
    assert.equal(await page.locator('metadata').count(), 0);
    await expect(page.getByRole('checkbox', {name:`Allow ${tools[0]}`})).not.toBeChecked();
    await expect(page.getByText('Read', {exact:true}).first()).toBeVisible();
    await expect(page.getByText('Write with approval', {exact:true})).toHaveCount(tools.includes('create_event') ? 1 : 0);
    await expect(page.getByRole('checkbox', {name:'Allow delete_event'})).toHaveCount(0);
    await expect(page.locator('[name="draft_without_approval"]')).toHaveCount(0);
    assert.equal(await page.locator('html').getAttribute('data-theme'), theme);
    assert.notEqual(await page.getByRole('checkbox', {name:`Allow ${tools[0]}`}).evaluate(el => getComputedStyle(el).borderRadius), '0px');
    await expect(page.getByText('send_message')).toHaveCount(0);
    await page.locator('fieldset').filter({has:page.getByRole('checkbox', {name:`Allow ${tools[0]}`})}).getByText('Input and output schemas').click();
    await expect(page.getByText(schemaField, {exact:false}).first()).toBeVisible();
    const selectTools = async () => {
      for (const tool of tools) await page.getByRole('checkbox', {name:`Allow ${tool}`}).check();
    };
    await selectTools();
    await page.evaluate(() => document.addEventListener('submit', event => {
      if (!event.target.action.endsWith('/review')) return;
      console.log(`review-busy:${event.target.getAttribute('aria-busy')}`);
    }));
    const reviewing = page.waitForEvent('console', {predicate: message => message.text() === 'review-busy:true'});
    await page.getByRole('button', {name:'Save reviewed tools'}).press('Enter', {noWaitAfter:true});
    await reviewing;
    await expect.poll(() => attempts).toBe(1);
    assert.equal(submitted.at(-1).get('company_id'), company);
    assert.deepEqual(submitted.at(-1).getAll('selection').sort(), tools.map(tool => `${tool}:`).sort());
    releaseReview();
    await expect(page.getByRole('alert')).toContainText('Reload the latest tool catalogue');
    await page.getByRole('link', {name:'Review again'}).click();
    await selectTools();
    await page.getByRole('button', {name:'Save reviewed tools'}).press('Enter', {noWaitAfter:true});
    await expect.poll(() => attempts).toBe(2);
    assert.deepEqual(submitted.at(-1).getAll('selection').sort(), tools.map(tool => `${tool}:`).sort());
    releaseReview();
    await expect(page.getByRole('status')).toContainText('Waiting for final owner consent');
    await page.getByRole('button', {name:'Request final consent'}).click();
    await expect(page.getByRole('heading', {name:'Owner confirmation requested'})).toBeVisible();
    const finalLink = await page.locator('a[href^="/ui/profile/vault/binding-proposals/"]').getAttribute('href');
    assert.equal(finalLink, consentPath);
    await ownerPage.goto(`${base}${finalLink}`);
    await expect(ownerPage.getByRole('heading', {name:'Confirm company credential use'})).toBeVisible();
    const screening = ownerPage.locator('[name="screening_acceptance"]');
    await expect(screening).not.toBeChecked();
    await screening.check();
    await ownerPage.getByRole('button', {name:'Enable reviewed workflow tools'}).click();
    await expect(ownerPage).toHaveURL(`${base}${ownerPath}`);
    await expect(ownerPage.getByRole('heading', {name:'Company grants'})).toBeVisible();
    await page.getByRole('link', {name:'Return to setup'}).click();
    await expect(page.getByRole('status')).toContainText('Final owner consent recorded');
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    server.closeAllConnections(); await new Promise(resolve => server.close(resolve));
  }
});
