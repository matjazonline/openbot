(() => {
    const bodySelector = '#run-body[data-run-id]';
    const executionSelector = 'details[data-run-execution]';
    const historySelector = 'details[data-run-disclosure="agent-history"]';
    const historyLoaderSelector = '[data-run-history-loader]';
    const disclosureSelector = 'details[data-run-disclosure], details[data-workflow-stage], details[data-workflow-step], details[data-run-execution]';
    const focusAttributes = ['data-workflow-mode', 'data-workflow-reveal', 'data-workflow-activation', 'data-run-control'];
    const swaps = new WeakMap();
    const stepReads = new WeakMap();
    const historyReads = new WeakMap();
    const historySelections = new WeakMap();
    const historyRequests = new WeakMap();
    const supersededHistory = new WeakSet();
    let focusGeneration = 0;
    document.addEventListener('focusin', () => { focusGeneration++; });
    document.addEventListener('pointerdown', () => {
        if (document.activeElement === document.body) focusGeneration++;
    }, true);

    function selectorFor(attr, value) {
        return '[' + attr + '="' + CSS.escape(value) + '"]';
    }

    function disclosureKey(details) {
        for (const attr of ['data-run-execution', 'data-workflow-stage', 'data-workflow-step', 'data-run-disclosure']) {
            if (details.hasAttribute(attr)) return selectorFor(attr, details.getAttribute(attr));
        }
    }

    function focusKey(body) {
        const node = document.activeElement;
        if (!body.contains(node)) return;
        const disclosure = node.closest(disclosureSelector);
        if (node.matches('summary') && disclosure && node.parentElement === disclosure) {
            const row = disclosure.parentElement.closest(executionSelector);
            return (row ? disclosureKey(row) + ' ' : '') + disclosureKey(disclosure) + ' > summary';
        }
        for (const attr of focusAttributes) {
            if (node.hasAttribute(attr)) return selectorFor(attr, node.getAttribute(attr));
        }
        if (node.matches('[data-run-map-back]')) {
            return disclosureKey(disclosure) + ' [data-run-map-back]';
        }
        const history = node.closest(historySelector);
        const historyRow = history?.closest(executionSelector);
        if (historyRow && node.matches('button[hx-get]')) {
            return disclosureKey(historyRow) + ' ' + selectorFor('hx-get', node.getAttribute('hx-get'));
        }
        if (node.id) return '#' + CSS.escape(node.id);
        const parent = node.closest('[id]');
        if (parent && parent !== body && node.name) {
            return '#' + CSS.escape(parent.id) + ' ' + selectorFor('name', node.name);
        }
    }

    function openDisclosures(scope) {
        return new Set(Array.from(scope.querySelectorAll(disclosureSelector))
            .filter(details => details.open).map(disclosureKey));
    }

    function captureStep(loader) {
        const pending = stepReads.get(loader);
        if (pending) return pending;
        const history = loader.querySelector(historySelector + '[open]');
        const waiting = history && historyReads.get(history);
        return {
            open: openDisclosures(loader),
            historyOpen: waiting?.historyOpen || (history ? openDisclosures(history) : new Set()),
            exchange: historySelections.has(history) ? historySelections.get(history) :
                history?.querySelector('[data-run-history-exchange]')?.dataset.runHistoryExchange,
            focus: historyRequests.get(history)?.focus || waiting?.focus,
            top: waiting?.top,
            scrollTop: waiting?.scrollTop,
        };
    }

    function capture(body) {
        const map = body.querySelector('[data-workflow-map]');
        const open = new Set();
        const openedDetails = new Map();
        const focused = focusKey(body);
        let focus = focused && {
            key: focused,
            generation: focusGeneration,
            history: Boolean(document.activeElement.closest(historySelector)),
        };
        const currentTop = body.querySelector('[data-run-scroll]')?.scrollTop;
        let scrollTop = currentTop;
        body.querySelectorAll(disclosureSelector).forEach(details => {
            if (!details.open || details.parentElement.closest(executionSelector)) return;
            open.add(disclosureKey(details));
            const loader = details.matches(executionSelector) && details.querySelector('[data-run-step-body]');
            if (loader) {
                const read = captureStep(loader);
                openedDetails.set(details.dataset.runExecution, read);
                if (!focus && document.activeElement === document.body && read.focus?.generation === focusGeneration) {
                    focus = read.focus;
                }
                if (read.top !== undefined && currentTop === read.top) scrollTop = read.scrollTop;
            }
        });
        return {
            run: body.dataset.runId,
            company: body.dataset.runCompany,
            visibility: body.dataset.runVisibility,
            mode: map?.dataset.workflowView,
            activation: body.dataset.runMapActivation,
            returnTop: body.dataset.runMapReturnTop,
            scrollTop,
            mapLeft: map?.querySelector('.workflow-map-drawing')?.scrollLeft,
            open,
            openedDetails,
            focus,
        };
    }

    function restoreMode(body, state) {
        const map = body.querySelector('[data-workflow-map]');
        const mode = state.mode;
        if (!map || !mode || !map.querySelector(selectorFor('data-workflow-mode', mode))) return;
        map.dataset.workflowView = mode;
        map.querySelectorAll('[data-workflow-mode]').forEach(button => {
            button.setAttribute('aria-pressed', String(button.dataset.workflowMode === mode));
        });
        const drawing = map.querySelector('.workflow-map-drawing');
        if (drawing && state.mapLeft !== undefined) drawing.scrollLeft = state.mapLeft;
    }

    function restoreFocus(body, focus) {
        if (focus?.generation === focusGeneration && document.activeElement === document.body) {
            body.querySelector(focus.key)?.focus({ preventScroll: true });
        }
    }

    function restoreDisclosures(scope, open) {
        scope.querySelectorAll(disclosureSelector).forEach(details => {
            details.open = open.has(disclosureKey(details));
        });
    }

    function restoreReadPosition(body, read) {
        restoreFocus(body, read.focus);
        const scroller = body.querySelector('[data-run-scroll]');
        if (scroller && scroller.scrollTop === read.top && read.scrollTop !== undefined) {
            scroller.scrollTop = read.scrollTop;
            read.top = scroller.scrollTop;
        }
    }

    function restoreBody(body, state) {
        restoreMode(body, state);
        const sameVisibility = body.dataset.runVisibility === state.visibility;
        const scroller = body.querySelector('[data-run-scroll]');
        const reads = [];
        body.querySelectorAll(disclosureSelector).forEach(details => {
            const execution = details.dataset.runExecution;
            if (execution && !sameVisibility) return;
            details.open = state.open.has(disclosureKey(details));
            if (!details.open || !execution) return;
            const loader = details.querySelector('[data-run-step-body]');
            const prior = state.openedDetails.get(execution);
            if (!loader || !prior) return;
            const focus = state.focus?.key.startsWith(disclosureKey(details) + ' ') ? state.focus : undefined;
            const read = { open: prior.open, historyOpen: prior.historyOpen, exchange: prior.exchange, focus, scrollTop: state.scrollTop };
            stepReads.set(loader, read);
            reads.push(read);
        });
        if (sameVisibility && state.activation &&
            body.querySelector(selectorFor('data-workflow-activation', state.activation)) &&
            body.querySelector(selectorFor('data-run-execution', state.activation))) {
            selectRunMapActivation(body, state.activation, state.returnTop);
        }
        const privateFocus = state.focus?.key.startsWith('[data-run-execution=') ||
            state.focus?.key.startsWith('[data-workflow-activation=');
        restoreFocus(body, sameVisibility || !privateFocus ? state.focus : undefined);
        if (scroller && state.scrollTop !== undefined) scroller.scrollTop = state.scrollTop;
        reads.forEach(read => { read.top = scroller?.scrollTop; });
    }

    function restoreStep(loader, read) {
        stepReads.delete(loader);
        if (!loader.closest(executionSelector)?.open) return;
        restoreDisclosures(loader, read.open);
        restoreReadPosition(loader.closest(bodySelector), read);
        const history = loader.querySelector(historySelector + '[open]');
        if (history) {
            historyReads.set(history, { ...read, focus: read.focus?.history ? read.focus : undefined });
            if (read.exchange) historySelections.set(history, read.exchange);
        }
    }

    function historyIsOpen(history) {
        return history?.open && history.closest(executionSelector)?.open;
    }

    function getHistory(source, path, target) {
        htmx.ajax('GET', path, { source, target, swap: 'outerHTML' }).catch(() => {});
    }

    function forgetHistorySelection(history) {
        historyReads.delete(history);
        historySelections.delete(history);
    }

    function restoreHistory(element, target) {
        const history = element?.closest(historySelector);
        if (!history) return;
        const read = historyReads.get(history);
        const open = historyIsOpen(history);
        if (element.matches('[data-run-history-exchange]')) {
            const exchange = element.dataset.runHistoryExchange;
            if (!exchange) forgetHistorySelection(history);
            else if (open && read) {
                restoreDisclosures(element, read.historyOpen);
                restoreReadPosition(history.closest(bodySelector), read);
            }
        } else if (element.matches('[data-run-history-page]')) {
            if (!open || !read) return;
            restoreReadPosition(history.closest(bodySelector), read);
            if (!element.querySelector('[data-history-order]')) {
                forgetHistorySelection(history);
                return;
            }
            const inspection = element.querySelector('[data-run-history-inspection]');
            if (inspection && read.exchange) {
                const endpoint = new URL(element.dataset.runHistoryPage, location.origin);
                endpoint.searchParams.set('exchange', read.exchange);
                getHistory(element, endpoint.pathname + endpoint.search, inspection);
                return;
            }
        } else if (target?.matches(historyLoaderSelector + ', [data-run-history-page]') && target.id === element.id) {
            forgetHistorySelection(history);
        } else {
            return;
        }
        historyReads.delete(history);
    }

    function abortHistoryRequest(history) {
        const xhr = historyRequests.get(history)?.xhr;
        if (!xhr) return;
        historyRequests.delete(history);
        supersededHistory.add(xhr);
        if (xhr.readyState !== XMLHttpRequest.DONE) xhr.abort();
    }

    function closeHistory(history) {
        forgetHistorySelection(history);
        // A list can finish while closed. The initial loader's intersection trigger fires only once.
        if (historyRequests.get(history)?.exchange) abortHistoryRequest(history);
    }

    function retryHistoryList(history) {
        if (!historyIsOpen(history)) return;
        const loader = history.querySelector(historyLoaderSelector + '[data-run-history-retry]');
        if (!loader) return;
        loader.removeAttribute('data-run-history-retry');
        const status = loader.querySelector('[role="status"]');
        if (status) status.textContent = 'Loading agent history…';
        getHistory(loader, loader.getAttribute('hx-get'), loader);
    }

    function finishHistoryRequest(history, { xhr, target, successful }) {
        const request = historyRequests.get(history);
        if (request?.xhr !== xhr) return;
        historyRequests.delete(history);
        if (successful && xhr.status !== 204) return;
        forgetHistorySelection(history);
        if (request.loader?.isConnected) {
            request.loader.setAttribute('data-run-history-retry', '');
            const status = request.loader.querySelector('[role="status"]');
            if (status) status.textContent = 'Agent history is unavailable. Reopen Agent history to retry.';
        }
        if (![403, 404].includes(xhr.status)) return;
        const inspection = history.querySelector('[data-run-history-exchange]');
        if (inspection && target?.contains(inspection)) {
            inspection.removeAttribute('data-run-history-exchange');
            inspection.replaceChildren();
        }
    }

    document.addEventListener('toggle', event => {
        const details = event.target;
        const row = details.matches(executionSelector);
        if (!row && !details.matches(historySelector)) return;
        const history = row ? details.querySelector(historySelector) : details;
        if (details.open) retryHistoryList(history);
        else {
            if (row) stepReads.delete(details.querySelector('[data-run-step-body]'));
            closeHistory(history);
        }
    }, true);

    // Capture focus before the shared busy handler disables the source button.
    document.addEventListener('htmx:beforeRequest', event => {
        const { elt, xhr, requestConfig } = event.detail;
        const history = elt.closest(historySelector);
        if (!history || requestConfig.verb.toLowerCase() !== 'get') return;
        abortHistoryRequest(history);
        const endpoint = new URL(requestConfig.path, location.origin);
        const exchange = endpoint.searchParams.get('exchange');
        const loader = elt.matches(historyLoaderSelector) ? elt : undefined;
        if (loader) loader.dataset.requestError = 'local';
        const button = elt.matches('button');
        const body = history.closest(bodySelector);
        const key = button && body && elt === document.activeElement && focusKey(body);
        const focus = key ? { key, generation: focusGeneration, history: true } : undefined;
        historyRequests.set(history, { xhr, exchange, loader, focus, source: elt });
        if (button) {
            historyReads.delete(history);
            historySelections.set(history, exchange);
        }
        // The source can be detached by the response before the event reaches the document.
        elt.addEventListener('htmx:afterRequest', function onHistoryReadSettled(done) {
            if (done.detail.xhr !== xhr) return;
            elt.removeEventListener('htmx:afterRequest', onHistoryReadSettled);
            finishHistoryRequest(history, done.detail);
        });
    }, true);

    document.addEventListener('focusout', event => {
        const source = event.target;
        if (source.disabled || !source.isConnected) return;
        const request = historyRequests.get(source.closest(historySelector));
        if (request?.focus && request.source === source) focusGeneration++;
    });

    document.addEventListener('htmx:afterRequest', event => {
        const { elt, xhr } = event.detail;
        if ([403, 404].includes(xhr.status)) stepReads.delete(elt);
    });

    document.addEventListener('htmx:beforeSwap', event => {
        const { target, xhr } = event.detail;
        if (supersededHistory.has(xhr)) {
            event.detail.shouldSwap = false;
            return;
        }
        if (!target?.isConnected || !target.matches('#run-pane, ' + bodySelector)) return;
        const body = target.matches(bodySelector) ? target : target.querySelector(bodySelector);
        if (!body) return;
        if (target === body && [403, 404].includes(xhr.status)) {
            event.detail.serverResponse = '<div id="run-body" class="p-4" role="status">This run is unavailable.</div>';
            event.detail.shouldSwap = true;
        } else if (event.detail.shouldSwap) {
            swaps.set(xhr, capture(body));
        }
        if (event.detail.shouldSwap) {
            body.querySelectorAll(historySelector).forEach(abortHistoryRequest);
            body.querySelectorAll('[data-run-step-body][data-step-load="loading"]').forEach(loader => {
                htmx.trigger(loader, 'htmx:abort');
            });
        }
    });

    document.addEventListener('htmx:afterSwap', event => {
        const { target, xhr } = event.detail;
        const state = swaps.get(xhr);
        if (state) {
            const body = document.querySelector(bodySelector);
            if (!body || body.dataset.runId !== state.run || body.dataset.runCompany !== state.company || state.restored) return;
            state.restored = body;
            restoreBody(body, state);
            return;
        }
        const read = stepReads.get(target);
        if (read && target.isConnected) restoreStep(target, read);
        restoreHistory(event.detail.elt, target);
    });

    // A native toggle can arrive before htmx has bound the freshly inserted loader.
    document.addEventListener('htmx:afterSettle', event => {
        const state = swaps.get(event.detail.xhr);
        if (!state) {
            const target = event.detail.target;
            if (target?.isConnected && target.matches('[data-run-step-body]')) {
                const history = target.querySelector(historySelector + '[open]');
                const loader = history?.querySelector(historyLoaderSelector);
                if (loader && historyReads.has(history)) htmx.trigger(loader, 'intersect');
            }
            return;
        }
        swaps.delete(event.detail.xhr);
        const body = state.restored;
        if (!body?.isConnected) return;
        body.querySelectorAll('details[data-run-execution][open] [data-run-step-body]').forEach(loader => {
            if (!loader.dataset.stepLoad) htmx.trigger(loader, 'load-run-step');
        });
    });
})();
