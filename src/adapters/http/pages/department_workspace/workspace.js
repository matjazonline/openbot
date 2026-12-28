(() => {
    let dw = null;
    const requests = new WeakMap();
    const sectionRequests = new WeakMap();
    const abortedRequests = new WeakSet();
    const dirtyForms = new WeakSet();
    const current = () => document.getElementById('department-workspace');
    const stopBuilding = () => {
        if (!dw) return;
        dw.buildingToken++;
        dw.building?.stop();
        dw.building = null;
        dw.buildingHost = null;
    };
    const stop = () => {
        if (!dw) return;
        dw.generation++;
        dw.stopped = true;
        clearTimeout(dw.timer);
        clearTimeout(dw.search);
        dw.observer?.disconnect();
        stopBuilding();
        if (window.htmx) window.htmx.trigger(dw.root, 'htmx:abort');
        dw = null;
    };
    const status = (message, failed = false) => {
        if (!dw) return;
        // A failure keeps saying when the data on screen was read.
        dw.root.querySelector('[data-dw-status]').textContent = failed && dw.updated ? `${message} Last updated ${dw.updated}.` : message;
        dw.root.querySelector('[data-dw-retry]').hidden = !failed;
    };
    // The Building view has no poll: its stream and the stream's recheck keep the floor current,
    // and the region refreshes on selection, floor, Refresh, a changed structure and the tab's return.
    const schedule = () => {
        if (!dw) return;
        clearTimeout(dw.timer);
        if (!document.hidden && !dw.stopped && !dw.root.querySelector('[data-dw-building]')) dw.timer = setTimeout(() => refresh('poll'), 30000);
    };
    const ackStructure = (meta, outcome) => {
        if (!meta?.host?.isConnected) return;
        meta.host.dispatchEvent(new CustomEvent('dw:building-structure-ack', {
            detail: {requestId: meta.requestId, key: meta.key, outcome}
        }));
    };
    const drainPendingStructure = () => {
        if (!dw || dw.stopped || !dw.pendingStructure || dw.busy || dw.searchPending || dw.pendingSections > 0) return false;
        const meta = dw.pendingStructure;
        dw.pendingStructure = null;
        if (!meta.host?.isConnected || !dw.root.contains(meta.host)) {
            ackStructure(meta, 'superseded');
            return false;
        }
        refresh('structure', null, meta);
        return true;
    };
    const refresh = (kind = 'refresh', url = null, structureMeta = null) => {
        // A poll waits for a typed search: the search's own read schedules the next one.
        if (!dw || dw.stopped || (kind === 'poll' && (dw.busy || dw.searchPending))) return;
        url ||= kind === 'history' ? location.pathname + location.search : dw.root.dataset.dwCurrent;
        dw.nextKind = kind;
        dw.nextUrl = url;
        dw.nextStructure = structureMeta;
        const source = dw.root.querySelector('[data-dw-refresh]');
        window.htmx.ajax('GET', url + (url.includes('?') ? '&' : '?') + 'part=workspace', {
            source, target: dw.root, swap: 'none'
        }).catch(() => { /* request events own the visible error and retry */ });
    };
    const key = node => node.nodeType === 1 ? (node.id || node.dataset.dwKey || '') : '';
    const isEditable = field => field.matches('input:not([type=hidden]),select,textarea') && !field.disabled;
    const canKeepValue = (field, next) => next && !next.disabled && field.type === next.type &&
        (field.tagName !== 'SELECT' || [...next.options].some(option => option.value === field.value && !option.disabled));
    const preserveDraft = (form, nextForm) => {
        if (!dirtyForms.has(form)) return false;
        const matchingFields = [...form.elements].filter(isEditable)
            .every(field => canKeepValue(field, nextForm.elements.namedItem(field.name)));
        if (!matchingFields) dirtyForms.delete(form);
        return matchingFields;
    };
    const markDirty = event => {
        const field = event.target;
        if (field.form?.matches('[data-dw-draft]') && isEditable(field)) dirtyForms.add(field.form);
    };
    document.addEventListener('input', markDirty);
    document.addEventListener('change', markDirty);
    // Keep editable state and DOM identity, while every successful reading replaces
    // protected resource data, including the contents of focused links and open menus.
    const morph = (oldNode, nextNode, poll, draft = null) => {
        if (oldNode.isEqualNode(nextNode) && !oldNode.closest?.('[data-dw-draft]')) return oldNode;
        if (oldNode.nodeType !== nextNode.nodeType || oldNode.nodeName !== nextNode.nodeName) {
            const replacement = nextNode.cloneNode(true); oldNode.replaceWith(replacement); return replacement;
        }
        if (oldNode.nodeType !== 1) { oldNode.textContent = nextNode.textContent; return oldNode; }
        const control = oldNode.matches('input,select,textarea') && oldNode.id === nextNode.id && oldNode.name === nextNode.name && oldNode.type === nextNode.type;
        if (oldNode.matches('form[data-dw-draft]') && nextNode.matches('form[data-dw-draft]')) {
            const sameForm = poll && oldNode.getAttribute('action') === nextNode.getAttribute('action');
            draft = {keep: sameForm && preserveDraft(oldNode, nextNode), sameForm};
            if (!sameForm) dirtyForms.delete(oldNode);
        }
        // A dirty form submits against the same revision the user saw when editing began.
        const preserveValue = control && (draft
            ? (draft.keep && (isEditable(oldNode) || oldNode.name === 'expected_revision')) ||
              (draft.sameForm && oldNode.name === 'command_key')
            : oldNode.type !== 'hidden' && (poll || oldNode === document.activeElement));
        const value = preserveValue ? oldNode.value : null;
        const selection = preserveValue && typeof oldNode.selectionStart === 'number'
            ? [oldNode.selectionStart, oldNode.selectionEnd, oldNode.selectionDirection] : null;
        const preserveBuildingStage = oldNode.hasAttribute('data-dw-building-stage');
        const preserveBuildingFallback = oldNode.hasAttribute('data-dw-building-fallback');
        const preserveBuildingControls = oldNode.classList?.contains('dw-building-controls');
        const keepStyle = oldNode.matches('.dw-tree,.dw-map-stage,[popover]:popover-open');
        const retainedOpen = oldNode.tagName === 'DETAILS' ? oldNode.open : null;
        const retainedExpanded = oldNode.hasAttribute('popovertarget') ? oldNode.getAttribute('aria-expanded') : null;
        const keepAttr = name =>
            (keepStyle && name === 'style') ||
            (oldNode.hasAttribute('data-dw-building') && name === 'data-dw-building-mounted') ||
            ((preserveBuildingStage || preserveBuildingFallback || preserveBuildingControls) && name === 'hidden');
        for (const attribute of [...oldNode.attributes]) if (!keepAttr(attribute.name) && !nextNode.hasAttribute(attribute.name)) oldNode.removeAttribute(attribute.name);
        for (const attribute of nextNode.attributes) if (!keepAttr(attribute.name) && oldNode.getAttribute(attribute.name) !== attribute.value) oldNode.setAttribute(attribute.name, attribute.value);
        if (retainedOpen !== null) oldNode.open = retainedOpen;
        if (retainedExpanded !== null) oldNode.setAttribute('aria-expanded', retainedExpanded);
        if (preserveBuildingStage) return oldNode;
        let cursor = oldNode.firstChild;
        for (const child of [...nextNode.childNodes]) {
            const childKey = key(child);
            let match = childKey ? [...oldNode.childNodes].find(node => key(node) === childKey) : cursor;
            if (match && !childKey && key(match)) match = null;
            if (!match) { match = child.cloneNode(true); oldNode.insertBefore(match, cursor); }
            else { if (match !== cursor) oldNode.insertBefore(match, cursor); match = morph(match, child, poll, draft); }
            cursor = match.nextSibling;
        }
        while (cursor) { const next = cursor.nextSibling; cursor.remove(); cursor = next; }
        if (control) {
            const allowedValue = preserveValue && (oldNode.tagName !== 'SELECT' || [...oldNode.options].some(option => option.value === value));
            oldNode.value = allowedValue ? value : nextNode.value;
            if (allowedValue && selection) oldNode.setSelectionRange(...selection);
        }
        return oldNode;
    };
    const map = () => {
        if (!dw) return;
        const tree = dw.root.querySelector('.dw-tree');
        if (!tree) return;
        const stage = tree.parentElement;
        const viewport = stage.parentElement;
        const width = tree.offsetWidth, height = tree.offsetHeight;
        tree.style.transform = `scale(${dw.zoom})`;
        stage.style.width = `${width * dw.zoom}px`;
        stage.style.height = `${height * dw.zoom}px`;
        tree.style.left = `${Math.max(0, (viewport.clientWidth - width * dw.zoom) / 2)}px`;
        const svg = tree.querySelector('svg');
        const bounds = tree.getBoundingClientRect();
        svg.setAttribute('width', tree.offsetWidth); svg.setAttribute('height', tree.offsetHeight);
        svg.replaceChildren();
        for (const node of tree.querySelectorAll('[data-dw-parent]')) {
            if (!node.getClientRects().length) continue;
            const parent = [...tree.querySelectorAll('[data-dw-node]')].find(candidate => candidate.dataset.dwNode === node.dataset.dwParent);
            if (!parent?.getClientRects().length) continue;
            const a = parent.getBoundingClientRect(), b = node.getBoundingClientRect();
            const x1 = (a.left + a.width / 2 - bounds.left) / dw.zoom, y1 = (a.bottom - bounds.top) / dw.zoom;
            const x2 = (b.left + b.width / 2 - bounds.left) / dw.zoom, y2 = (b.top - bounds.top) / dw.zoom;
            const line = document.createElementNS('http://www.w3.org/2000/svg', 'path');
            line.setAttribute('d', `M ${x1} ${y1} V ${(y1 + y2) / 2} H ${x2} V ${y2}`);
            svg.append(line);
        }
        dw.root.querySelector('[data-dw-zoom-label]').value = `${Math.round(dw.zoom * 100)}%`;
        dw.root.querySelector('[data-dw-zoom="in"]').disabled = dw.zoom >= 1.5;
        dw.root.querySelector('[data-dw-zoom="out"]').disabled = dw.zoom <= 0.5;
    };
    const syncBuilding = () => {
        if (!dw || dw.stopped) return;
        const host = dw.root.querySelector('[data-dw-building]');
        if (!host || document.hidden) {
            stopBuilding();
            return;
        }
        if (dw.building && dw.buildingHost === host) {
            dw.building.update(host);
            return;
        }
        stopBuilding();
        const modUrl = host.dataset.dwBuildingModule;
        if (!modUrl) return;
        const owner = dw;
        const token = ++dw.buildingToken;
        dw.buildingHost = host;
        import(modUrl).then(mod => {
            if (!dw || dw !== owner || dw.stopped || document.hidden || dw.buildingToken !== token || !host.isConnected) return;
            dw.building = mod.mountBuilding(host);
        }).catch(() => {
            if (!dw || dw !== owner || dw.stopped || dw.buildingToken !== token || !host.isConnected) return;
            const notice = host.querySelector('[data-dw-building-fallback]');
            if (notice) notice.hidden = false;
        });
    };
    const observe = () => {
        if (!dw) return;
        dw.observer?.disconnect();
        const tree = dw.root.querySelector('.dw-tree');
        if (tree) { dw.observer = new ResizeObserver(map); dw.observer.observe(tree); dw.observer.observe(tree.closest('.dw-map-scroll')); }
        map();
        syncBuilding();
    };
    const mount = () => {
        const root = current();
        if (dw?.root === root && !dw.stopped) return;
        stop();
        if (!root?.dataset.dwCurrent) return;
        const updated = root.querySelector('[data-dw-status] time')?.textContent || null;
        dw = {root, generation: 0, buildingToken: 0, building: null, buildingHost: null, zoom: 1, sectionGeneration: 0, pendingSections: 0, busy: false, stopped: false, nextKind: null, nextUrl: null, nextStructure: null, activeXhr: null, activeStructure: null, pendingStructure: null, searchPending: false, updated};
        observe(); schedule();
    };
    document.addEventListener('htmx:beforeRequest', event => {
        mount();
        if (!dw || !dw.root.contains(event.detail.elt)) return;
        const {elt: source, requestConfig, target, xhr} = event.detail;
        if (target !== dw.root) {
            const section = target?.closest('[data-dw-section]');
            if (section && (target === section || requestConfig.verb !== 'get')) {
                sectionRequests.set(xhr, dw);
                dw.sectionGeneration++;
                dw.pendingSections++;
            }
            return;
        }
        const form = source.closest('form[data-dw-form]');
        let url = source.dataset.dwUrl;
        if (form) {
            const target = new URL(form.action, location.href);
            target.search = new URLSearchParams(new FormData(form)).toString();
            url = target.pathname + target.search;
        }
        const kind = url ? 'navigate' : (dw.nextKind || 'refresh');
        url ||= dw.nextUrl || dw.root.dataset.dwCurrent;
        const structureMeta = kind === 'structure' ? dw.nextStructure : null;
        // If a newer workspace request (e.g. same-floor navigation via hx-sync:replace)
        // supersedes/aborts an in-flight structural refresh, promote it to pendingStructure
        // immediately so it drains after a same-floor navigation or supersedes on floor/view change.
        if (dw.activeStructure && dw.activeStructure !== structureMeta) {
            if (!dw.pendingStructure) {
                dw.pendingStructure = dw.activeStructure;
                ackStructure(dw.activeStructure, 'deferred');
            }
        }
        dw.activeXhr = xhr;
        dw.activeStructure = structureMeta;
        requests.set(xhr, {owner: dw, generation: ++dw.generation, sectionGeneration: dw.sectionGeneration, url, kind, structureMeta});
        dw.nextKind = null; dw.nextUrl = null; dw.nextStructure = null; dw.busy = true;
        clearTimeout(dw.timer);
        if (kind === 'navigate') {clearTimeout(dw.search); dw.searchPending = false;}
        dw.root.setAttribute('aria-busy', 'true'); status(kind === 'navigate' ? 'Loading…' : 'Refreshing…');
    });
    document.addEventListener('htmx:beforeOnLoad', event => {
        const info = requests.get(event.detail.xhr);
        if (!info) return;
        event.preventDefault();
        if (!dw || info.owner !== dw || info.generation !== dw.generation || !dw.root.isConnected) {
            // If a structure read was superseded in flight, retain it so a same-floor navigation
            // can still drain it once finished (or supersede it if floor/view changed).
            if (dw && info.owner === dw && info.structureMeta && !dw.pendingStructure) {
                dw.pendingStructure = info.structureMeta;
                ackStructure(info.structureMeta, 'deferred');
            }
            return;
        }
        if (info.structureMeta && dw.activeStructure === info.structureMeta) dw.activeStructure = null;
        const response = event.detail.xhr;
        const loggedOut = response.getResponseHeader('HX-Redirect') === '/login' ||
            (response.responseURL && new URL(response.responseURL).origin === location.origin && new URL(response.responseURL).pathname === '/login');
        if (loggedOut || [401,403,404].includes(response.status)) {
            const root = dw.root;
            stop();
            root.replaceChildren();
            delete root.dataset.dwCurrent;
            root.removeAttribute('aria-busy');
            if (loggedOut) { location.assign('/login'); return; }
            const heading = document.createElement('h1'); heading.textContent = 'Department unavailable';
            heading.tabIndex = -1;
            const link = document.createElement('a'); link.href = '/ui/departments'; link.textContent = 'Return to Departments'; link.className = 'btn btn-primary';
            root.append(heading, link);
            heading.focus({preventScroll:true});
            return;
        }
        if (response.status < 200 || response.status >= 300) {
            status('Could not refresh. Showing the last successful reading.', true);
            if (info.structureMeta) ackStructure(info.structureMeta, 'failed');
            return;
        }
        const next = new DOMParser().parseFromString(response.responseText, 'text/html').getElementById('department-workspace');
        const company = new URL(info.url, location.href).searchParams.get('company_id');
        if (!next || (company && next.dataset.company !== company)) {
            status('Could not refresh. Retry to load current data.', true);
            if (info.structureMeta) ackStructure(info.structureMeta, 'failed');
            return;
        }
        const sameScope = next.dataset.company === dw.root.dataset.company;
        if (!sameScope) {
            const destination = new URL(next.dataset.dwCurrent || '', location.href);
            if (destination.origin !== location.origin || destination.pathname !== '/ui/departments' || destination.searchParams.get('company_id') !== next.dataset.company) {
                status('Could not refresh this company. Return to Departments.', true);
                if (info.structureMeta) ackStructure(info.structureMeta, 'failed');
                return;
            }
            // Company changes need the shared shell's rail and header as well as this region.
            const root = dw.root;stop();root.replaceChildren();delete root.dataset.dwCurrent;
            location.assign(destination.href);return;
        }
        const preserveControls = info.kind === 'poll' || info.kind === 'refresh' || info.kind === 'structure';
        // A section response owns its target. A background read that overlaps it
        // could contain the previous section or remove the form before its response.
        if (preserveControls && (dw.pendingSections || info.sectionGeneration !== dw.sectionGeneration)) {
            status(dw.updated ? `Updated ${dw.updated}` : '');
            if (info.structureMeta) {
                dw.pendingStructure = dw.pendingStructure || info.structureMeta;
                ackStructure(dw.pendingStructure, 'deferred');
            }
            return;
        }
        const previousFocus = document.activeElement;
        const ownedFocus = dw.root.contains(previousFocus);
        morph(dw.root, next, preserveControls);
        dw.updated = dw.root.querySelector('[data-dw-status] time')?.textContent || dw.updated;
        window.htmx.process(dw.root);
        if (ownedFocus && !previousFocus.isConnected) {
            const fallback = dw.root.querySelector('[data-dw-focus-fallback]') || dw.root;
            fallback.focus({preventScroll:true});
        }
        if (info.kind === 'navigate' && location.pathname + location.search !== info.url) history.pushState({}, '', info.url);
        observe();
        // Acknowledge structural application AFTER observe() -> building.update(host) updated pageKey.
        if (info.structureMeta) ackStructure(info.structureMeta, 'applied');
        if (dw.pendingStructure) {
            const nextHost = dw.root.querySelector('[data-dw-building]');
            const pending = dw.pendingStructure;
            if (!nextHost || nextHost !== pending.host || String(nextHost.dataset.dwFloor ?? '') !== pending.floor) {
                dw.pendingStructure = null;
                ackStructure(pending, 'superseded');
            } else if (pending.key != null && dw.building?.getPageStructureKey?.() === pending.key) {
                dw.pendingStructure = null;
                ackStructure(pending, 'applied');
            }
        }
    });
    document.addEventListener('htmx:afterRequest', event => {
        const sectionOwner = sectionRequests.get(event.detail.xhr);
        if (sectionOwner) {
            sectionOwner.pendingSections--;
            sectionRequests.delete(event.detail.xhr);
            if (sectionOwner === dw && sectionOwner.pendingSections === 0) {
                drainPendingStructure();
            }
        }
        const info = requests.get(event.detail.xhr);
        if (!dw || !info || info.owner !== dw) return;
        if (dw.activeXhr === event.detail.xhr) dw.activeXhr = null;
        if (info.structureMeta && dw.activeStructure === info.structureMeta) dw.activeStructure = null;
        if (abortedRequests.has(event.detail.xhr)) {
            abortedRequests.delete(event.detail.xhr);
            if (info.generation === dw.generation) {
                dw.busy = false;
                dw.root.removeAttribute('aria-busy');
            }
            return;
        }
        if (info.generation !== dw.generation) {
            if (info.structureMeta && !dw.pendingStructure) {
                dw.pendingStructure = info.structureMeta;
                ackStructure(info.structureMeta, 'deferred');
            }
            return;
        }
        dw.busy = false; dw.root.removeAttribute('aria-busy');
        if (event.detail.xhr.status === 0) {
            status('Could not refresh. Showing the last successful reading.', true);
            if (info.structureMeta) ackStructure(info.structureMeta, 'failed');
        }
        // Drain deferred structural refresh once the in-flight request finishes.
        if (drainPendingStructure()) return;
        schedule();
    });
    // When hx-sync="#department-workspace:replace" aborts an in-flight structural refresh before
    // issuing a replacing navigation, promote the structure request so it drains after a same-floor
    // navigation (or supersedes cleanly on floor/view change) without flagging a network failure.
    // Use capture phase because HTMX dispatches `htmx:abort` directly on the sync element without bubbling.
    document.addEventListener('htmx:abort', event => {
        if (!dw || dw.stopped || !dw.root.contains(event.target)) return;
        if (dw.activeXhr) abortedRequests.add(dw.activeXhr);
        if (dw.activeStructure) {
            if (!dw.pendingStructure) {
                dw.pendingStructure = dw.activeStructure;
                ackStructure(dw.activeStructure, 'deferred');
            }
            dw.activeStructure = null;
        }
    }, true);
    // The Building view saw a structure the region's HTML does not show (`plan/building-3d/05` D2.4, `plan/improve-3d` Item 2).
    document.addEventListener('dw:building-structure', event => {
        if (!dw || dw.stopped || !dw.root.contains(event.target)) return;
        const detail = event.detail || {};
        const meta = {
            host: event.target,
            key: detail.key ?? null,
            floor: String(detail.floor ?? event.target.dataset.dwFloor ?? ''),
            requestId: detail.requestId ?? null,
        };
        dw.pendingStructure = meta;
        if (dw.busy || dw.searchPending || dw.pendingSections > 0) {
            ackStructure(meta, 'deferred');
            return;
        }
        dw.pendingStructure = null;
        refresh('structure', null, meta);
    });
    document.addEventListener('click', event => {
        if (!dw || !dw.root.contains(event.target)) return;
        const button = event.target.closest('button');
        if (button?.hasAttribute('data-dw-retry')) refresh();
        if (button?.hasAttribute('data-dw-reveal')) {
            const selected = dw.root.querySelector('.dw-department-card.selected');
            for (let ancestor = selected?.parentElement; ancestor && ancestor !== dw.root; ancestor = ancestor.parentElement) {
                if (ancestor.tagName === 'DETAILS') ancestor.open = true;
            }
            requestAnimationFrame(() => {
                if (!dw || !selected || !dw.root.contains(selected)) return;
                map(); selected.scrollIntoView({block:'nearest',inline:'center'});
            });
        }
        if (button?.hasAttribute('data-dw-zoom')) {
            const action = button.dataset.dwZoom;
            if (action === 'fit') {
                const scroll = dw.root.querySelector('.dw-map-scroll'), tree = dw.root.querySelector('.dw-tree');
                dw.zoom = Math.max(0.5, Math.min(1.5, Math.floor(Math.min(scroll.clientWidth/tree.offsetWidth, scroll.clientHeight/tree.offsetHeight)*4)/4));
            } else dw.zoom = Math.max(0.5, Math.min(1.5, dw.zoom + (action === 'in' ? .25 : -.25)));
            map();
            if (action === 'fit') {
                const viewport = dw.root.querySelector('.dw-map-scroll');
                viewport.scrollLeft = 0; viewport.scrollTop = 0;
            }
        }
    });
    document.addEventListener('input', event => {
        if (!dw || !event.target.matches('[data-dw-search]')) return;
        clearTimeout(dw.search); dw.searchPending = true;
        dw.search = setTimeout(() => {if (dw) dw.searchPending = false; event.target.form.requestSubmit();}, 250);
    });
    document.addEventListener('change', event => {if (event.target.matches('[data-dw-submit-change]')) event.target.form.requestSubmit();});
    document.addEventListener('beforetoggle', event => {
        if (!event.target.matches('.dw-menu') || event.newState !== 'open') return;
        const anchor = document.getElementById(event.target.dataset.dwAnchor), rect = anchor.getBoundingClientRect();
        event.target.style.left = `${Math.max(8,Math.min(innerWidth-224,rect.right-216))}px`;
        event.target.style.top = `${Math.min(innerHeight-150,rect.bottom+6)}px`;
    }, true);
    document.addEventListener('toggle', event => {
        if (event.target.matches('.dw-menu')) document.getElementById(event.target.dataset.dwAnchor)?.setAttribute('aria-expanded', String(event.newState === 'open'));
        if (event.target.matches('.dw-branch-toggle')) requestAnimationFrame(map);
    }, true);
    document.addEventListener('keydown', event => {
        if (event.key !== 'Escape') return;
        const menu = dw?.root.querySelector('.dw-menu:popover-open');
        if (menu) {menu.hidePopover();document.getElementById(menu.dataset.dwAnchor)?.focus();event.preventDefault();}
    });
    document.addEventListener('visibilitychange', () => {
        if (!dw) return;
        clearTimeout(dw.timer);
        if (document.hidden) {
            stopBuilding();
        } else {
            syncBuilding();
            refresh('poll');
        }
    });
    document.addEventListener('workspace:navigation', stop);
    document.addEventListener('htmx:beforeCleanupElement', event => {if (event.detail.elt === dw?.root) stop();});
    document.addEventListener('htmx:afterSwap', mount);
    window.addEventListener('pagehide', stop);
    window.addEventListener('pageshow', event => {mount();if (event.persisted && dw) refresh();});
    window.addEventListener('popstate', () => {if (current() && /^\/ui\/departments(?:\/[0-9a-f-]+)?$/.test(location.pathname)) refresh('history');});
    if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', mount, {once:true}); else mount();
})();
