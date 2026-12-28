// Full p09 admin journey against an explicitly selected disposable application server.
const { chromium } = require('playwright-core');
const { expect } = require('@playwright/test');
const crypto = require('node:crypto');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const BASE = process.env.WORKFLOW_TEST_URL || 'http://localhost:3001';
const OUT = process.env.OUT || fs.mkdtempSync(path.join(os.tmpdir(), 'workflow-authoring-'));
fs.mkdirSync(OUT, { recursive: true });

const longChoice = 'enregistrer_la_revision_apres_un_controle_independant_de_toutes_les_pieces_justificatives_du_dossier';
const wideEntry = 'ZUSAMMENFASSUNG_ERSTELLEN';
const wideLetters = 'W'.repeat(26);
const orientationRoutes = ['auto → $end', 'manual → end', 'ouvrir → relire-1', 'terminer → automatique'];

async function submitAuthForm(page, action) {
    const form = page.locator(`form[hx-post="${action}"]`);
    const pending = page.waitForResponse(response =>
        response.request().method() === 'POST' && new URL(response.url()).pathname === action);
    await form.locator('[type=submit]').click();
    const response = await pending;
    expect(response.ok()).toBe(true);
    await response.finished();
    const redirect = await response.headerValue('hx-redirect');
    if (redirect) {
        const origin = new URL(redirect,BASE).origin;
        await page.waitForURL(url => url.origin === origin && !['/register','/login'].includes(url.pathname));
    }
}

async function workflowPaneReady(page) {
    const pending = page.locator('#workflow-pane.htmx-settling, #workflow-pane .htmx-added, #workflow-pane .htmx-request');
    await expect(pending).toHaveCount(0);
}

async function publishPreview(page, preview) {
    await workflowPaneReady(page);
    const request = page.waitForRequest(request =>
        request.method() === 'POST' && new URL(request.url()).pathname.endsWith('/publish'));
    await preview.getByRole('button',{name:/Publish revision/}).focus();
    await page.keyboard.press('Enter');
    await request;
    await expect(page.getByText(/Published version/).first()).toBeVisible();
}

function mapSource(workflow, reviewer) {
    const literal = value => ({literal:value});
    const map = success => ({type:'data.map', with:{
        value:literal('Exemple'), output_schema:literal({type:'string'}),
    }, routes:{success}});
    return JSON.stringify({
        format_version:1, workflow_id:workflow,
        input_schema:true, parameter_schema:true, output_schema:true, resources:[],
        entry:wideEntry, limits:{max_steps:100,max_context_bytes:65536},
        steps:{
            [wideEntry]:map(wideLetters),
            [wideLetters]:map('orienter'),
            orienter:{
                type:'decision.rule',
                with:{data:literal('Contrôle'),data_schema:literal({type:'string'})},
                routes:{choices:{ouvrir:'relire-1',terminer:'automatique',manual:'end',auto:'$end'}},
                rule:{cases:[
                    {when:literal(true),choice:'ouvrir'},
                    {when:literal(false),choice:'manual'},
                    {when:literal(false),choice:'auto'},
                ],default:'terminer'},
            },
            'relire-1':map('relire-2'),
            'relire-2':map('relire-3'),
            'relire-3':map('end'),
            end:{
                type:'decision.human',
                with:{
                    proposal:literal({summary:'Contrôle indépendant du dossier'}),
                    reviewers:literal([{kind:'principal',id:reviewer}]),
                    deadline:literal('2030-01-01T00:00:00Z'),
                    data_schema:literal({type:'string'}),
                    feedback_required:literal(['refuser']),
                },
                routes:{choices:{[longChoice]:'$end',refuser:'$end'}},
            },
            automatique:{...map('$end'),routes:{success:'$end',error:'success_recovery'}},
            success_recovery:map('$end'),
        },
    },null,2);
}

async function setMapTheme(page, theme) {
    await page.evaluate(theme => {
        const toggle = document.getElementById('theme-toggle');
        toggle.checked = theme === 'light';
        toggle.dispatchEvent(new Event('change',{bubbles:true}));
    },theme);
    await expect(page.locator('html')).toHaveAttribute('data-theme',theme);
}

async function exploreMap(page, map, capture) {
    const stage = map.locator('details[data-workflow-stage="relire-1"]');
    const stageSummary = stage.locator(':scope > summary');
    const step = stage.locator('details[data-workflow-step="relire-1"]');
    const stepSummary = step.locator(':scope > summary');
    const technical = step.locator('details[data-workflow-disclosure]');
    const technicalSummary = technical.locator(':scope > summary');
    const route = stage.getByText('relire-2',{exact:true}).filter({visible:true}).first();
    await expect(stageSummary).toContainText('Starts at relire-1');
    await expect(map.getByText('success → end',{exact:true}).filter({visible:true})).toBeVisible();
    await stageSummary.focus();
    await page.keyboard.press('Enter');
    await expect(stage).toHaveAttribute('open','');
    await expect(route).toBeVisible();
    await page.keyboard.press('Tab');
    await expect(stepSummary).toBeFocused();
    const focusStyle = await stepSummary.evaluate(element => {
        const style = getComputedStyle(element);
        return {outline:style.outlineStyle,width:style.outlineWidth,color:style.outlineColor};
    });
    expect(focusStyle.outline).toBe('solid');
    expect(focusStyle.width).toBe('2px');
    await page.keyboard.press('Space');
    await expect(step).toHaveAttribute('open','');
    await expect(route).toBeVisible();
    await page.keyboard.press('Tab');
    await expect(technicalSummary).toBeFocused();
    await page.keyboard.press('Enter');
    await expect(technical.locator('code').filter({hasText:'data.map'})).toBeVisible();
    if (capture) await page.screenshot({path:capture,fullPage:true});
    await page.keyboard.press('Escape');
    await expect(technical).not.toHaveAttribute('open','');
    await expect(technicalSummary).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(step).not.toHaveAttribute('open','');
    await expect(stepSummary).toBeFocused();
    await expect(route).toBeVisible();
    await page.keyboard.press('Escape');
    await expect(stage).not.toHaveAttribute('open','');
    await expect(stageSummary).toBeFocused();
    return focusStyle;
}

async function verifyMapDrawing(drawing) {
    await expect(drawing).toBeVisible();
    const branchLabels = drawing.locator('[data-workflow-branch-label]');
    const captions = await branchLabels.locator('text').allTextContents();
    expect(captions).toEqual(expect.arrayContaining([
        ...orientationRoutes, 'On error → success_recovery', 'Branches in outline',
    ]));
    const labelsFit = await branchLabels.evaluateAll(labels =>
        labels.every(label => label.querySelector('text').getBBox().width < label.querySelector('rect').getBBox().width));
    expect(labelsFit).toBe(true);
    await expect(drawing.locator('svg > text')).toHaveText('$end');
    const bypass = drawing.locator('path[data-workflow-bypass]');
    await expect(bypass).toHaveCount(3);
    const avoidsCards = await bypass.evaluateAll(edges => {
        const cards = [...edges[0].ownerSVGElement.querySelectorAll('g:has(>title) > rect')]
            .map(card => card.getBBox());
        return edges.every(edge => {
            for (let distance = 1; distance < edge.getTotalLength(); distance += 1) {
                const point = edge.getPointAtLength(distance);
                if (cards.some(card => point.x > card.x && point.x < card.x + card.width
                    && point.y > card.y && point.y < card.y + card.height)) return false;
            }
            return true;
        });
    });
    expect(avoidsCards).toBe(true);
    const cards = await drawing.locator('svg > g:has(>title)').evaluateAll(elements => elements.map(card => {
        const box = card.querySelector('rect').getBoundingClientRect();
        const action = card.querySelector('.workflow-map-action');
        const range = document.createRange();
        range.selectNodeContents(action);
        const actionBoxes = [...range.getClientRects()];
        const otherText = [...card.querySelectorAll('text')].map(text => text.getBoundingClientRect());
        range.selectNode(action.lastChild);
        const actionLines = range.getClientRects().length;
        const inset = Math.min(...[...actionBoxes, ...otherText].flatMap(text =>
            [text.left-box.left, box.right-text.right, text.top-box.top, box.bottom-text.bottom]));
        return {title:card.querySelector('title').textContent, action:action.textContent, actionLines, inset};
    }));
    expect(cards.every(card => card.inset >= -0.5)).toBe(true);
    const entryCard = cards.find(card => card.title === `${wideEntry} (data.map)`);
    const lettersCard = cards.find(card => card.title === `${wideLetters} (data.map)`);
    expect(entryCard.action).toBe('▶\u00a0ZUSAMMENFASSUNG ERSTELLEN');
    expect(lettersCard.action).toBe(wideLetters);
    expect(entryCard.actionLines).toBe(2);
    expect(lettersCard.actionLines).toBe(2);
    return {captions, bypasses:await bypass.count(), cards};
}

async function verifyMapRoutes(map) {
    const outline = map.getByText('Steps and routes as a list',{exact:true});
    await expect(outline).toBeVisible();
    const entry = map.locator(`[data-workflow-step="${wideEntry}"] > summary`);
    await expect(entry).toContainText('entry');
    await expect(entry).toContainText(wideEntry);
    await expect(map.locator(`[data-workflow-step="${wideLetters}"] > summary`)).toContainText(wideLetters);
    await expect(map.locator('[data-workflow-step="end"] > summary')).toContainText('Ask for review');
    await expect(map.locator('[data-workflow-step="orienter"] + ul > li')).toHaveText(orientationRoutes);
    await expect(map.locator('[data-workflow-step="automatique"] + ul > li')).toHaveText([
        'success → $end', 'Final error after retries → success_recovery',
    ]);
    const longRoute = map.getByText(longChoice,{exact:true});
    await expect(longRoute).toBeVisible();
    await expect(longRoute.locator('..')).toContainText('→ $end');
}

async function verifyTechnicalTable(page, preview) {
    const summary = preview.getByText('Technical tables and schemas',{exact:true});
    const table = preview.getByRole('table').filter({hasText:'After retries'});
    await expect(table).toBeHidden();
    await summary.focus();
    await page.keyboard.press('Enter');
    await expect(table).toBeVisible();
    const stepCells = id => table.getByRole('row')
        .filter({has:page.getByRole('cell',{name:id,exact:true})}).getByRole('cell');
    await expect(stepCells('orienter').nth(2)).toHaveText(orientationRoutes.join(', '));
    await expect(stepCells('automatique').nth(2)).toHaveText('success → $end');
    await expect(stepCells('automatique').nth(3)).toHaveText('error → success_recovery');
    await expect(stepCells('end').nth(1)).toHaveText('decision.human');
    await page.keyboard.press('Escape');
    await expect(summary).toBeFocused();
    await expect(table).toBeHidden();
}

async function verifyMapLayout(page, preview, map, theme, width) {
    await page.setViewportSize({width,height:width === 320 ? 900 : 1280});
    await setMapTheme(page,theme);
    await verifyMapRoutes(map);
    const drawing = map.locator('.workflow-map-drawing');
    let drawingChecks;
    if (width === 320) {
        await expect(drawing).toBeHidden();
    } else {
        drawingChecks = await verifyMapDrawing(drawing);
    }
    const detailCapture = theme === 'light' ? path.join(OUT,`map-open-${width}-${theme}.png`) : null;
    const focus = await exploreMap(page,map,detailCapture);
    const bounds = await map.evaluate(element => {
        const longLabel = [...element.querySelectorAll('li > span.font-mono')]
            .find(span => span.textContent.startsWith('enregistrer_la_revision'));
        const rect = element.getBoundingClientRect();
        return {
            documentWidth:document.documentElement.scrollWidth,
            viewportWidth:document.documentElement.clientWidth,
            mapWidth:element.clientWidth,
            mapScrollWidth:element.scrollWidth,
            mapRight:rect.right,
            labelLines:longLabel.getClientRects().length,
            contentColor:getComputedStyle(element).color,
        };
    });
    expect(bounds.mapScrollWidth).toBeLessThanOrEqual(bounds.mapWidth+1);
    expect(bounds.documentWidth).toBeLessThanOrEqual(bounds.viewportWidth+1);
    expect(bounds.mapRight).toBeLessThanOrEqual(bounds.viewportWidth+1);
    if (width === 320) expect(bounds.labelLines).toBeGreaterThan(1);
    await verifyTechnicalTable(page,preview);
    await expect(preview.getByRole('button',{name:/Publish revision/})).toBeVisible();
    await preview.evaluate(element => element.scrollIntoView({block:'start'}));
    await page.screenshot({path:path.join(OUT,`map-${width}-${theme}.png`),fullPage:true});
    if (width === 320) {
        await map.locator('[data-workflow-step="end"]').evaluate(element => element.scrollIntoView({block:'center'}));
        await page.screenshot({path:path.join(OUT,`map-routes-${width}-${theme}.png`),fullPage:true});
    }
    return {width,theme,focus,bounds,drawing:width !== 320,drawingChecks};
}

async function previewMap(page, company, workflow, reviewer) {
    await page.goto(`${BASE}/ui/workflows?company_id=${company}&workflow_id=${workflow}`);
    await page.locator('#workflow-source').fill(mapSource(workflow,reviewer));
    await page.getByRole('button',{name:'Save and validate',exact:true}).focus();
    await page.keyboard.press('Enter');
    const preview = page.locator('#workflow-preview');
    await expect(preview.getByRole('heading',{name:/Revision .+ is valid/})).toBeVisible();
    const map = preview.locator('[data-workflow-map]');
    const layouts = [];
    for (const width of [1400,320]) {
        for (const theme of ['dark','light']) {
            layouts.push(await verifyMapLayout(page,preview,map,theme,width));
        }
    }
    expect(layouts[0].bounds.contentColor).not.toBe(layouts[1].bounds.contentColor);
    await publishPreview(page,preview);
    return layouts;
}

(async () => {
    const browser = await chromium.launch({ channel: 'chrome', headless: true });
    const page = await browser.newPage({viewport:{width:1400,height:1000}});
    await page.addInitScript(() => {
        document.addEventListener('htmx:load', event => {
            if (event.target === document.body) document.body.setAttribute('data-browser-htmx-ready','');
        });
    });
    const errors=[];page.on('pageerror',error=>errors.push(error.message));
    let dialogAnswer='accept';const dialogs=[];
    page.on('dialog',dialog=>{dialogs.push(dialog.message());return dialogAnswer==='accept'?dialog.accept():dialog.dismiss();});
    try {
        const user='p09sample'+crypto.randomBytes(4).toString('hex');
        const password='P09!Aa1_'+crypto.randomBytes(20).toString('base64url');
        await page.goto(BASE+'/register');
        await expect(page.locator('body')).toHaveAttribute('data-browser-htmx-ready','');
        await page.locator('[name=username]').fill(user);
        await page.locator('[name=email]').fill(user+'@example.test');
        await page.locator('[name=password]').fill(password);
        if(await page.locator('[name=confirm_password]').count()) await page.locator('[name=confirm_password]').fill(password);
        await submitAuthForm(page,'/api/user/register');
        if(page.url().includes('/login')||page.url().endsWith('/register')) {
            await page.goto(BASE+'/login');
            await expect(page.locator('body')).toHaveAttribute('data-browser-htmx-ready','');
            await page.locator('[name=email_or_username]').fill(user);
            await page.locator('[name=password]').fill(password);
            await submitAuthForm(page,'/api/user/login');
        }
        await page.goto(BASE+'/ui/companies');
        await expect(page).not.toHaveURL(/\/login/);
        await page.evaluate(async slug=>{const response=await fetch('/ui/companies',{method:'POST',body:new URLSearchParams({name:'Sample browser',slug,connection_0_provider:'openai',connection_0_models:'gpt-test',connection_0_api_key:'fixture-only-not-a-key',default_model_provider:'0'}),headers:{'HX-Request':'true'}});if(!response.ok||response.redirected)throw Error(`company creation failed (${response.status})`);},user);
        await page.goto(BASE+'/ui/companies');
        const company=(await page.content()).match(/company_id=([0-9a-f-]{36})/)[1];
        await page.goto(`${BASE}/ui/companies?company_id=${company}`);
        const connections=page.locator('#typesafe-connections');
        await expect(connections.getByRole('heading',{name:'New connection'})).toBeVisible();
        const createConnection=connections.locator('form').last();
        await createConnection.locator('[name=api_key]').fill('browser-typesafe-secret');
        await createConnection.getByRole('button',{name:'Create connection'}).click();
        await expect(connections.getByText(/ready · revision 1/)).toBeVisible();
        expect(await connections.innerHTML()).not.toContain('browser-typesafe-secret');
        const rotateConnection=connections.locator('form[hx-post$="/rotate"]');
        await rotateConnection.locator('[name=api_key]').fill('browser-typesafe-rotated');
        await rotateConnection.getByRole('button',{name:'Rotate API key'}).click();
        await expect(connections.getByText(/ready · revision 2/)).toBeVisible();
        expect(await connections.innerHTML()).not.toContain('browser-typesafe-rotated');
        const updateConnection=connections.locator('form').first();
        await updateConnection.locator('[name=enabled]').uncheck();
        await updateConnection.getByRole('button',{name:'Save models and availability'}).click();
        await expect(connections.getByText(/not ready · revision 3/)).toBeVisible();
        await page.evaluate(async company=>{
            const response=await fetch(`/ui/agents?company_id=${company}`,{method:'POST',body:new URLSearchParams({name:'Assistant',slug:'assistant',provider:'openai',model:'gpt-test',system_prompt:'Draft a helpful response.',native_permissions:'accept_edits'})});
            if(!response.ok)throw Error(`agent setup failed (${response.status})`);
        },company);
        await page.goto(`${BASE}/ui/workflows?company_id=${company}&new=1`);
        await page.locator('form[hx-post*="templates/reviewed-support/copy"] button').focus();
        await page.keyboard.press('Enter');await expect(page.locator('#workflow-source')).toBeVisible();
        const route=await page.locator('form[data-workflow-editor]').getAttribute('hx-post');
        const workflow=route.match(/workflows\/([0-9a-f-]{36})/)[1];
        const source=(await page.locator('#workflow-source').inputValue())+'\n# Browser authoring journey\n';
        const sourceMessage=crypto.randomUUID();
        const sampleInput=JSON.stringify({message:'Please help',source_message:sourceMessage});
        const sampleParams=JSON.stringify({reviewer:crypto.randomUUID()});
        const scripts=JSON.stringify([
            {workflow_id:workflow,step:'context',responses:[{output:{items:[],token_count:0,omitted:0}}]},
            {workflow_id:workflow,step:'draft',responses:[{output:{body:'First draft'}}]},
            {workflow_id:workflow,step:'review',responses:[{output:{choice:'approve',data:{body:'Browser sample passed'},feedback:''}}]}
        ]);
        // Keyboard-only editor diagnostics, disclosure and dirty confirmation in each theme.
        for(const theme of ['dark','light']) {
            await page.evaluate(theme=>{const toggle=document.getElementById('theme-toggle');toggle.checked=theme==='light';toggle.dispatchEvent(new Event('change',{bubbles:true}));},theme);
            await page.locator('#workflow-source').fill(source.replace('type: agent.run','type: missing.step'));
            await page.getByRole('button',{name:'Save and validate',exact:true}).focus();await page.keyboard.press('Enter');
            const go=page.getByRole('button',{name:/Go to line/});await expect(go).toBeVisible();
            await go.focus();await page.keyboard.press('Enter');await expect(page.locator('#workflow-source')).toBeFocused();
            const selected=await page.locator('#workflow-source').evaluate(field=>field.selectionEnd>field.selectionStart);
            expect(selected).toBe(true);
            const reference=page.locator('#workflow-reference > summary');await reference.focus();await page.keyboard.press('Enter');
            await expect(page.locator('#workflow-reference')).toHaveAttribute('open','');
            await expect(page.locator('#workflow-reference-body')).toContainText('data.map');
            await page.locator('#workflow-source').fill(source);
            const beforeDialogs=dialogs.length;dialogAnswer='dismiss';
            await page.getByRole('tab',{name:'Sample',exact:true}).focus();await page.keyboard.press('Enter');
            await expect.poll(()=>dialogs.length).toBe(beforeDialogs+1);
            await expect(page.locator('#workflow-source')).toHaveValue(source);
            await expect(page.getByRole('tab',{name:'Editor',exact:true})).toHaveAttribute('aria-selected','true');
            dialogAnswer='accept';
            await page.getByRole('button',{name:'Save and validate',exact:true}).focus();await page.keyboard.press('Enter');
            await expect(page.getByText(/Revision \d+ is valid/)).toBeVisible();
        }
        await page.locator('[name=title]').fill('Sample journey');
        await page.locator('#workflow-source').fill(source);
        await page.getByRole('button',{name:'Save and validate',exact:true}).focus();await page.keyboard.press('Enter');
        await expect(page.getByText(/Revision \d+ is valid/)).toBeVisible();
        await page.getByRole('tab',{name:'Sample',exact:true}).focus();await page.keyboard.press('Enter');
        await expect(page.locator('#workflow-sample-form')).toBeVisible();
        await page.locator('#workflow-sample-form [name=params]').fill(sampleParams);
        await page.locator('#workflow-sample-form [name=scripts]').fill(scripts);
        const colors=[];
        for(const theme of ['dark','light']) {
            await page.evaluate(theme=>{const toggle=document.getElementById('theme-toggle');toggle.checked=theme==='light';toggle.dispatchEvent(new Event('change',{bubbles:true}));},theme);
            const input=page.locator('#workflow-sample-form [name=input]');await input.focus();await page.keyboard.press('Tab');
            await expect(page.locator('#workflow-sample-form [name=params]')).toBeFocused();
            colors.push(await page.locator('#workflow-sample-form [name=params]').evaluate(element=>({theme:document.documentElement.dataset.theme,color:getComputedStyle(element).color,radius:getComputedStyle(element).borderRadius,outline:getComputedStyle(element).outlineOffset})));
            await input.fill('\n</textarea><img src=x onerror=alert(1)>');
            await page.getByRole('button',{name:'Run sample',exact:true}).click();
            await expect(page.getByText(/Invalid sample JSON/)).toBeVisible();
            await expect(input).toHaveValue('\n</textarea><img src=x onerror=alert(1)>');
            await expect(page.locator('#workflow-pane img')).toHaveCount(0);
            await input.fill(sampleInput);
            // Hold a real response to inspect progress, then allow the real server report through.
            let release;
            await page.route('**/ui/workflows/*/sample?*',async route=>{const response=await route.fetch();await new Promise(resolve=>release=resolve);await route.fulfill({response});},{times:1});
            await page.getByRole('button',{name:'Run sample',exact:true}).focus();await page.keyboard.press('Enter');
            await expect(page.locator('#workflow-sample-form')).toHaveAttribute('aria-busy','true');
            await expect(page.locator('#workflow-sample-form button[type=submit]')).toBeDisabled();
            await expect.poll(()=>typeof release).toBe('function');release();
            await expect(page.getByRole('status').filter({hasText:'Sample completed'})).toBeVisible();
            await expect(page.locator('#sample-report')).toContainText('Browser sample passed');
            await page.screenshot({path:path.join(OUT,`sample-${theme}.png`)});
        }
        expect(colors[0].color).not.toBe(colors[1].color);
        expect(colors.every(style=>style.outline==='-1px')).toBe(true);
        // A delayed sample must not undo a later tab selection.
        let release;
        await page.route('**/ui/workflows/*/sample?*',async route=>{const response=await route.fetch();await new Promise(resolve=>release=resolve);await route.fulfill({response});},{times:1});
        await page.getByRole('button',{name:'Run sample',exact:true}).click();await expect.poll(()=>typeof release).toBe('function');
        await page.getByRole('tab',{name:'Versions and usage',exact:true}).click();
        await expect(page.locator('#workflow-sample-form')).toHaveCount(0);release();await page.waitForTimeout(200);
        await expect(page.getByRole('tab',{name:'Versions and usage'})).toHaveAttribute('aria-selected','true');
        await page.getByRole('tab',{name:'Editor',exact:true}).click();
        await page.getByRole('button',{name:'Save and validate',exact:true}).click();
        await expect(page.getByText(/Revision \d+ is valid/)).toBeVisible();
        await publishPreview(page,page.locator('#workflow-preview'));
        await page.getByRole('tab',{name:'Bindings',exact:true}).click();
        await expect(page.locator('#binding-people')).toBeAttached();
        await workflowPaneReady(page);
        const reviewer=await page.locator('#binding-people option').first().getAttribute('value');
        await page.locator('[name="param:reviewer"]').fill(reviewer);
        await page.getByRole('button',{name:'Save binding',exact:true}).focus();await page.keyboard.press('Enter');
        await expect(page.getByRole('button',{name:'Activate',exact:true})).toBeVisible();
        await workflowPaneReady(page);
        await page.getByRole('button',{name:'Activate',exact:true}).focus();await page.keyboard.press('Enter');
        await expect(page.getByRole('button',{name:'Deactivate',exact:true})).toBeVisible();
        const layouts = await previewMap(page,company,workflow,reviewer);
        expect(errors).toEqual([]);
        fs.writeFileSync(path.join(OUT,'result.json'),JSON.stringify({ok:true,company,workflow,colors,layouts},null,2));
        console.log('PASS copy/edit/validate/sample/publish/activate; keyboard, both themes, progress, escaping, stale response');
        console.log('PASS responsive map, contained wide action labels, exact terminal/step/error routes, native disclosures and focus return, publish from the narrow preview');
    } catch(error) {
        console.error('Page errors:',errors);
        await page.screenshot({path:path.join(OUT,'failure.png')});fs.writeFileSync(path.join(OUT,'failure.html'),await page.content());throw error;
    } finally {await browser.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
