const assert = require('node:assert/strict');
const fs = require('node:fs/promises');
const path = require('node:path');
const { chromium, expect } = require('@playwright/test');
const base = 'http://127.0.0.1:53615';
const { WV_TRIAGE_COMPANY: company, WV_TRIAGE_RUN: run, WV_TRIAGE_SCENARIO: scenario,
    WV_TRIAGE_OUT: out, WORKFLOW_TRIAGE_BROWSER_PASSWORD: password } = process.env;
const workflow = '00000000-0000-0000-0000-000000000001';
const capture = (page, name) => page.screenshot({path: path.join(out, name + '.png'), fullPage:true});

const showMapTop = map => map.getByRole('button',{name:'This run',exact:true})
    .evaluate(button => button.scrollIntoView({block:'start'}));

async function login(page) {
    await page.addInitScript(() => document.addEventListener('htmx:load', event => {
        if (event.detail.elt === document.body) document.body.dataset.browserHtmxReady = '';
    }));
    await page.goto(base + '/login');
    await expect(page.locator('body')).toHaveAttribute('data-browser-htmx-ready', '');
    await page.locator('[name=email_or_username]').fill('workflow_owner');
    await page.locator('[name=password]').fill(password);
    const pending = page.waitForResponse(response =>
        response.request().method() === 'POST' && new URL(response.url()).pathname === '/api/user/login');
    await page.locator('form[hx-post="/api/user/login"] [type=submit]').click();
    const response = await pending;
    assert.equal(response.ok(), true);
    await response.finished();
    const redirect = await response.headerValue('hx-redirect');
    assert(redirect, 'fixture owner login redirected');
    await page.waitForURL(url => url.origin === base && url.pathname !== '/login');
}

async function doSample(page) {
    await page.goto(`${base}/ui/workflows?company_id=${company}&workflow_id=${workflow}`);
    await expect(page.locator('body')).toHaveAttribute('data-browser-htmx-ready', '');
    await page.getByRole('tab', {name:'Sample', exact:true}).click();
    const form = page.locator('#workflow-sample-form');
    await expect(form).toBeVisible();
    const fixture = JSON.parse(await fs.readFile('samples/jev-triage.json', 'utf8'));
    const sample = fixture.sample;
    if (scenario !== 'automatic') {
        sample.scripts[0].responses[0].output.answers.urgent.noul = 0.90;
        const review = fixture.uncertain_sample.scripts[1];
        const output = review.responses[0].output;
        output.choice = scenario.startsWith('reject') ? 'reject' : 'accept';
        if (output.choice === 'reject') output.feedback = 'Reopen billing investigation';
        sample.scripts.push(review);
    }
    for (const field of ['input','params','scripts']) {
        await form.locator(`[name=${field}]`).fill(JSON.stringify(sample[field], null, 2));
    }
    await form.getByRole('button', {name:'Run sample',exact:true}).focus();
    await page.keyboard.press('Enter');
    const report = page.locator('#sample-report');
    await expect(report.getByRole('status')).toHaveText('Sample completed');
    await expect(report).toContainText('132');
    await expect(report).toContainText(scenario === 'automatic' ? 'automatic' : 'review');
    await report.evaluate(element => element.scrollIntoView({block:'start'}));
    await capture(page, 'sample');
    console.log(`Sample page completed ${scenario} with one scripted call (132 tokens).`);
}

function edge(map, choice, mark) {
    return map.locator(`li[data-workflow-route="${mark}"]`).filter({hasText:
        new RegExp(`^${choice}\\s*→`)
    });
}

async function doRun(page) {
    const fetches = [];
    page.on('request', request => {
        if (new URL(request.url()).pathname.startsWith(`/ui/workflow-runs/${run}/steps/`)) {
            fetches.push(new URL(request.url()).pathname);
        }
    });
    const url = `${base}/ui/workflow-runs?company_id=${company}&run_id=${run}`;
    await page.goto(url);
    const map = page.locator('#run-body [data-workflow-map]');
    await expect(map).toBeVisible();
    await page.waitForTimeout(500);
    const auto = scenario === 'automatic';
    const waiting = scenario.endsWith('-waiting');
    const path = auto ? 'automatic' : 'uncertain';
    await expect(map).toHaveAttribute('data-workflow-view','run');
    const takenStroke = map.locator('svg path[data-workflow-route="traversed"]').first();
    await expect(takenStroke).toHaveCSS('stroke-width','3px');
    await expect(edge(map,path,'traversed')).toContainText('Taken');
    await expect(edge(map,auto ? 'uncertain' : 'automatic','bypassed')).toContainText('Bypassed');
    if (waiting) {
        await expect(map.locator('[data-workflow-step=review] > summary')).toContainText('decision needed');
        for (const action of ['accept','reject']) {
            await expect(edge(map,action,'pending')).toContainText('Pending decision');
        }
    } else if (!auto) {
        await expect(edge(map,scenario,'traversed')).toContainText('Taken');
        await expect(edge(map,scenario === 'accept' ? 'reject' : 'accept','bypassed')).toContainText('Bypassed');
    }
    await showMapTop(map);
    await capture(page, 'run-default');
    assert.equal(fetches.length,0,'overview sends zero step detail requests');
    const decision = map.locator(`[data-workflow-step=${auto ? 'route' : 'review'}]`);
    await decision.locator(':scope > summary').click();
    if (auto) {
        for (const label of ['urgent probability', 'department confidence', 'severity score']) {
            await expect(decision).toContainText(label);
        }
    }
    const workflowButton = map.getByRole('button',{name:'Workflow',exact:true});
    const runButton = map.getByRole('button',{name:'This run',exact:true});
    const scrolling = page.locator('#run-body > div.overflow-y-auto');
    await workflowButton.scrollIntoViewIfNeeded();
    const before = await scrolling.evaluate(element => element.scrollTop);
    await workflowButton.focus();
    await page.keyboard.press('Space');
    await expect(workflowButton).toHaveAttribute('aria-pressed','true');
    await expect(takenStroke).toHaveCSS('stroke-width','1.5px');
    await expect(decision).toHaveAttribute('open','');
    assert.equal(await scrolling.evaluate(element => element.scrollTop),before);
    await runButton.click();
    await expect(decision).toHaveAttribute('open','');
    assert.equal(await scrolling.evaluate(element => element.scrollTop),before);
    assert.equal(fetches.length,0,'mode and disclosure changes send zero step detail requests');
    const activation = decision.getByRole('link',{name:/Activation \d+ · latest/});
    const execution = await activation.getAttribute('data-workflow-activation');
    const row = page.locator(`[data-run-execution="${execution}"]`);
    const body = row.locator('[data-run-step-body]');
    const once = `**/ui/workflow-runs/${run}/steps/${execution}?*`;
    if (auto) {
        let release;
        await page.route(once, async route => {
            await new Promise(resolve => { release = resolve; });
            await route.fulfill({status:503, body:'Fixture network failure'});
        }, {times:1});
        await activation.focus();
        await page.keyboard.press('Enter');
        await expect(body).toHaveAttribute('aria-busy','true');
        await expect(row.locator(':scope > summary')).toBeFocused();
        await expect.poll(() => typeof release).toBe('function');
        release();
        await expect(body.getByRole('status')).toHaveText('Step details are unavailable.');
        await expect(page.locator('#request-error-toast')).toBeHidden();
        await capture(page,'retry-local');
        await body.getByRole('button',{name:'Retry'}).click();
    } else {
        await activation.click();
    }
    await expect(body).toHaveAttribute('data-step-load','ready');
    await expect(row.locator(':scope > summary')).toBeFocused();
    assert.equal(fetches.length,auto ? 2 : 1,'one step request per open/retry');
    if (scenario === 'reject') await expect(body).toContainText('Reopen billing investigation');
    await capture(page,'activation');
    const back = row.getByRole('button',{name:'Back to map',exact:true});
    await back.focus();
    await page.keyboard.press('Enter');
    await expect(activation).toBeFocused();
    await capture(page,'back-to-map');
    await page.setViewportSize({width:320,height:900});
    await page.goto(url);
    await expect(map).toBeVisible();
    await expect(map.locator('.workflow-map-drawing')).toBeHidden();
    await expect(edge(map,path,'traversed')).toBeVisible();
    if (waiting) await expect(edge(map,'accept','pending')).toBeVisible();
    const width = await page.evaluate(() => ({
        visible: document.documentElement.clientWidth, layout: document.documentElement.scrollWidth
    }));
    assert.equal(width.layout,width.visible);
    await showMapTop(map);
    await capture(page,'run-320');
    await fs.writeFile(process.env.WV_TRIAGE_OUT + '/dom-320.html',await page.content());
    console.log(JSON.stringify({scenario, path, pendingDecision:waiting, activationRequests:fetches,
        modeScrollRetained:true, narrowLayout:width}));
}

(async () => {
    const browser = await chromium.launch({ channel:'chrome',headless:true });
    try {
        const page = await browser.newPage({viewport:{width:1400,height:950}});
        const errors = [];
        page.on('pageerror', error => errors.push(error.message));
        await login(page);
        if (['automatic','accept','reject'].includes(scenario)) await doSample(page);
        await doRun(page);
        assert.deepEqual(errors,[]);
    } finally { await browser.close(); }
})().catch(error => { console.error(error); process.exitCode = 1; });
