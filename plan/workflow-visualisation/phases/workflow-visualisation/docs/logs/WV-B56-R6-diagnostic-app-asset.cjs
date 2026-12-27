const { appendFileSync, readFileSync } = require('node:fs');
const assert = require('node:assert/strict');
const { chromium } = require(process.cwd() + '/node_modules/@playwright/test');
const fixture = process.env.WV_GMAIL_ORIGINAL_APP_FIXTURE;
const appBundle = readFileSync(fixture);
assert(appBundle.includes(readFileSync('assets/workflow-runs-exploration.js')));
const launch = chromium.launch.bind(chromium);
chromium.launch = async (...options) => {
    const browser = await launch(...options);
    const createPage = browser.newPage.bind(browser);
    browser.newPage = async (...contextOptions) => {
        const page = await createPage(...contextOptions);
        const goto = page.goto.bind(page);
        let registered = false;
        page.goto = async (...arguments_) => {
            if (!registered) {
                registered = true;
                await page.route(url => url.origin === process.env.GMAIL_BROWSER_ORIGIN && url.pathname === '/assets/app.js', async route => {
                    const underlying = await route.fetch();
                    const status = underlying.status();
                    await underlying.dispose();
                    appendFileSync(process.env.WV_GMAIL_DIAG_REPORT, `Original fixture GET /assets/app.js returned ${status}.\n`);
                    assert.equal(status, 404);
                    await route.fulfill({ contentType: 'text/javascript', body: appBundle });
                });
            }
            return goto(...arguments_);
        };
        return page;
    };
    return browser;
};
