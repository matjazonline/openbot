(() => {
    "use strict";

    function api(company, suffix = "") {
        return `/api/companies/${company}/meetings${suffix}`;
    }

    async function request(url, options = {}) {
        const response = await fetch(url, { cache: "no-store", ...options });
        if (!response.ok) {
            const error = new Error(response.status === 404 ? "This meeting is unavailable." : "This action could not be completed.");
            error.status = response.status;
            throw error;
        }
        return response;
    }

    function post(url, body, key, options) {
        const headers = { "Content-Type": "application/json" };
        if (key) headers["Idempotency-Key"] = key;
        return request(url, { method: "POST", headers, body: JSON.stringify(body), ...options });
    }

    function status(scope, text) {
        const node = scope.querySelector("[data-meeting-status]");
        if (node) {
            node.hidden = false;
            node.textContent = text;
        }
    }

    function busy(button, value) {
        if (!button) return;
        button.disabled = value;
        button.setAttribute("aria-busy", String(value));
    }

    function makeKey(form, body) {
        const fingerprint = JSON.stringify(body);
        if (form.meetingFingerprint !== fingerprint) {
            form.meetingFingerprint = fingerprint;
            form.meetingOperation = crypto.randomUUID();
        }
        return form.meetingOperation;
    }

    function clearIntent(form) {
        form.meetingFingerprint = null;
        form.elements.consent.checked = false;
    }

    let pageEpoch = 0;
    window.addEventListener("pagehide", () => { pageEpoch += 1; });

    function target(form) {
        return { channel_id: form.elements.target.value || null, thread_id: null, access_level: 0 };
    }

    function showErasure(button, receipt) {
        const main = button.closest("main");
        if (!main) return;
        const { company, meeting } = button.dataset;
        const title = document.createElement("h1");
        title.className = "text-3xl font-semibold";
        title.textContent = "Meeting deletion";
        const message = document.createElement("p");
        message.setAttribute("role", "status");
        const back = document.createElement("a");
        back.className = "link";
        back.href = `/ui/meetings?company_id=${company}`;
        back.textContent = "Back to meetings";
        main.replaceChildren(title, message, back);
        const cancel = new AbortController();
        window.addEventListener("pagehide", () => cancel.abort(), { once: true });
        async function render(current) {
            if (cancel.signal.aborted || !message.isConnected) return;
            if (current.status === "deleted") {
                message.textContent = "OpenBots has deleted the meeting.";
                return;
            }
            message.textContent = current.status === "attention_required"
                ? "Cleanup needs attention. OpenBots still hides the meeting."
                : "Deletion pending. OpenBots is removing controlled copies.";
            await new Promise(resolve => setTimeout(resolve, 2000));
            if (cancel.signal.aborted || !message.isConnected) return;
            try {
                const next = await request(api(company, `/${meeting}/erasure/${receipt.id}`), { signal: cancel.signal });
                await render(await next.json());
            } catch (error) {
                if (!cancel.signal.aborted) message.textContent = error.message;
            }
        }
        void render(receipt);
    }

    function mountActions() {
        document.addEventListener("submit", async event => {
                const form = event.target.closest("[data-meeting-create], [data-meeting-share]");
                if (!form) return;
                event.preventDefault();
                const button = event.submitter || form.querySelector('[type="submit"]');
                if (!button || button.disabled) return;
                const sharing = form.hasAttribute("data-meeting-share");
                const destination = target(form);
                if (sharing) destination.access_level = Number(form.dataset.level);
                const body = sharing ? destination : {
                    title: form.elements.title.value,
                    target: destination,
                    join_url: form.elements.join_url.value,
                    consent_confirmed: form.elements.consent.checked
                };
                const { company, meeting } = form.dataset;
                const url = api(company, sharing ? `/${meeting}/share` : "");
                const epoch = pageEpoch;
                busy(button, true);
                status(form, sharing ? "Sharing transcript…" : "Scheduling meeting…");
                try {
                    const result = await (await post(url, body, makeKey(form, body))).json();
                    if (form.isConnected && pageEpoch === epoch) {
                        window.location.assign(`/ui/meetings/${result.id}?company_id=${company}`);
                    }
                } catch (error) {
                    if (form.isConnected && pageEpoch === epoch) status(form, error.message);
                } finally {
                    busy(button, false);
                }
        });

        document.addEventListener("click", async event => {
            const button = event.target.closest("[data-meeting-action]");
            if (!button || button.disabled) return;
            const scope = button.closest("li") || button.parentElement;
            const { company, meeting, meetingAction: action } = button.dataset;
            busy(button, true);
            status(scope, action === "delete" ? "Requesting deletion…" : "Stopping capture…");
            try {
                if (action === "delete") {
                    const result = await (await request(api(company, `/${meeting}`), { method: "DELETE" })).json();
                    showErasure(button, result);
                } else {
                    await post(api(company, `/${meeting}/${action}`), {});
                    status(scope, "Capture stop requested.");
                }
            } catch (error) {
                status(scope, error.message);
                busy(button, false);
            }
        });
    }

    const mountedLists = new Map();

    function mountList(scope) {
        if (mountedLists.has(scope)) return;
        const list = scope.querySelector("[data-meeting-list]");
        const feed = new EventSource(scope.dataset.meetingStream);
        let pending;
        feed.addEventListener("meetings", async () => {
            pending?.abort();
            const attempt = new AbortController();
            pending = attempt;
            try {
                const response = await request(list.dataset.source, { signal: attempt.signal });
                const html = await response.text();
                if (pending === attempt && list.isConnected && !attempt.signal.aborted) list.innerHTML = html;
            } catch (error) {
                if (error.status === 404 && pending === attempt && list.isConnected) list.replaceChildren();
            }
        });
        feed.addEventListener("access", () => {
            mountedLists.get(scope)?.();
            const workspace = scope.closest("[data-meeting-workspace]");
            if (workspace) workspace.textContent = "Meetings are unavailable.";
            else list.textContent = "Meetings are unavailable.";
        });
        mountedLists.set(scope, () => {
            pending?.abort();
            feed.close();
            clearInterval(timer);
            mountedLists.delete(scope);
        });
        function updateTimes() {
            for (const item of list.querySelectorAll("[data-meeting-since]")) {
                const minutes = Math.max(0, Math.floor((Date.now() - Date.parse(item.dataset.meetingSince)) / 60000));
                item.textContent = ` · ${minutes}m`;
            }
        }
        updateTimes();
        const timer = setInterval(updateTimes, 15000);
    }

    const mountedCalendars = new WeakSet();

    function mountCalendar(drawer) {
        if (mountedCalendars.has(drawer)) return;
        mountedCalendars.add(drawer);
        const form = drawer.querySelector("form");
        const select = form.elements.account;
        const fieldset = form.querySelector("[data-calendar-events]");
        const save = form.querySelector('[type="submit"]');
        const load = form.querySelector("[data-calendar-load]");
        const revoke = form.querySelector("[data-calendar-revoke]");
        const company = drawer.dataset.company;
        let accountsLoaded = false;
        let page;
        let pending;

        drawer.addEventListener("toggle", async () => {
            if (!drawer.open || accountsLoaded) return;
            try {
                const accounts = await (await request(api(company, "/calendar-accounts"))).json();
                for (const account of accounts) {
                    const label = account.provider === "google_calendar" ? "Google Calendar" : "Outlook";
                    select.add(new Option(`${label} · ${account.label}`, account.id));
                }
                accountsLoaded = true;
                if (!accounts.length) status(form, "Connect Google Calendar or Outlook in your Vault.");
            } catch (error) {
                status(form, error.message);
            }
        });

        function invalidate() {
            pending?.abort();
            pending = null;
            page = null;
            form.elements.target.selectedIndex = 0;
            form.elements.target.disabled = false;
            clearIntent(form);
            fieldset.disabled = true;
            fieldset.querySelectorAll("label,p").forEach(node => node.remove());
            busy(load, false);
            busy(save, false);
            busy(revoke, false);
            save.disabled = true;
            revoke.hidden = true;
        }

        function current(attempt, account) {
            return drawer.isConnected && pending === attempt
                && !attempt.signal.aborted && select.value === account;
        }

        function hasCurrentAccount() {
            if (page.account === select.value) return true;
            invalidate();
            status(form, "Show upcoming meetings for the selected account first.");
            return false;
        }

        function enableSave() {
            save.disabled = !page?.occurrences.length || form.elements.target.selectedIndex < 0;
        }

        function appendChoice(kind, key, label) {
            const row = document.createElement("label");
            const input = document.createElement("input");
            row.className = "flex items-start gap-2";
            input.type = "checkbox";
            input.className = "checkbox";
            input.name = "selection";
            input.dataset.kind = kind;
            input.value = key;
            input.checked = page.current_rule?.selections.some(item => item.kind === kind && item.key === key) || false;
            row.append(input, document.createTextNode(label));
            fieldset.append(row);
        }

        select.addEventListener("change", invalidate);
        window.addEventListener("pagehide", invalidate);
        fieldset.addEventListener("change", () => clearIntent(form));
        form.elements.target.addEventListener("change", () => {
            clearIntent(form);
            if (!pending) enableSave();
        });
        load.addEventListener("click", async () => {
            invalidate();
            if (!select.value) {
                select.reportValidity();
                return;
            }
            const attempt = new AbortController();
            pending = attempt;
            const requested = select.value;
            busy(load, true);
            status(form, "Loading upcoming meetings…");
            try {
                const response = await post(api(company, `/calendar-accounts/${requested}/browse`), {}, null, { signal: attempt.signal });
                const result = await response.json();
                if (!current(attempt, requested)) return;
                page = { ...result, id: result.current_rule?.id || crypto.randomUUID() };
                fieldset.querySelectorAll("label,p").forEach(node => node.remove());
                fieldset.disabled = false;
                const series = new Set();
                for (const entry of page.occurrences) {
                    appendChoice("event", entry.key, `${entry.title} · ${new Date(entry.start).toLocaleString()}`);
                    if (entry.series) {
                        appendChoice("exclude_occurrence", entry.key, `Skip this occurrence if its series is selected · ${entry.title}`);
                    }
                    if (entry.series && !series.has(entry.series)) {
                        series.add(entry.series);
                        appendChoice("series", entry.series, `Recurring series · ${entry.title}`);
                    }
                }
                const saved = page.current_rule;
                const targetControl = form.elements.target;
                if (saved) {
                    const value = saved.target?.channel_id || "";
                    const available = !!saved.target && [...targetControl.options].some(option => option.value === value);
                    if (available) targetControl.value = value;
                    else targetControl.selectedIndex = -1;
                }
                revoke.hidden = !saved?.enabled;
                enableSave();
                const level = saved?.access_level || 0;
                status(form, targetControl.selectedIndex < 0
                    ? "The saved destination is unavailable here. Choose a destination and confirm consent."
                    : !page.occurrences.length ? "No eligible upcoming meetings in the primary calendar."
                        : level ? `This rule keeps access level ${level}.` : "");
            } catch (error) {
                if (current(attempt, requested)) status(form, error.message);
            } finally {
                if (current(attempt, requested)) {
                    pending = null;
                    busy(load, false);
                }
            }
        });

        form.addEventListener("submit", async event => {
            event.preventDefault();
            if (!page || save.disabled || !hasCurrentAccount()) return;
            if (form.elements.target.selectedIndex < 0) {
                clearIntent(form);
                enableSave();
                status(form, "Choose a destination and confirm consent.");
                return;
            }
            if (!form.elements.consent.checked) {
                status(form, "Confirm recording consent before saving.");
                return;
            }
            const choices = [...fieldset.querySelectorAll("input:checked")]
                .map(item => ({ kind: item.dataset.kind, key: item.value }));
            const selectedSeries = new Set(choices.filter(item => item.kind === "series").map(item => item.key));
            const excluded = new Set(choices.filter(item => item.kind === "exclude_occurrence").map(item => item.key));
            const validExclusions = new Set(page.occurrences
                .filter(entry => selectedSeries.has(entry.series) && excluded.has(entry.key)).map(entry => entry.key));
            const selected = choices.filter(item => {
                if (item.kind === "exclude_occurrence") return validExclusions.has(item.key);
                return item.kind !== "event" || !validExclusions.has(item.key);
            });
            const displayed = new Set([...fieldset.querySelectorAll("input")]
                .map(item => `${item.dataset.kind}:${item.value}`));
            for (const saved of page.current_rule?.selections || []) {
                if (!displayed.has(`${saved.kind}:${saved.key}`)) selected.push(saved);
            }
            const submitted = page;
            const requested = select.value;
            const attempt = new AbortController();
            pending = attempt;
            const destination = { ...target(form), access_level: submitted.current_rule?.access_level || 0 };
            busy(save, true);
            fieldset.disabled = true;
            form.elements.target.disabled = true;
            status(form, "Saving Auto-Join…");
            try {
                const response = await post(api(company, "/calendar-rules"), {
                    id: submitted.id, account_id: submitted.account, account_authorization: submitted.account_authorization,
                    provider: submitted.provider, calendar_id: "primary",
                    expected_revision: submitted.current_rule?.revision || null,
                    target: destination, mode: "selected_events_only", title_prefix: null,
                    selections: selected, consent_confirmed: true
                }, null, { signal: attempt.signal });
                const saved = await response.json();
                if (!current(attempt, requested) || page !== submitted) return;
                submitted.current_rule = { ...saved, selections: selected, target: destination, access_level: destination.access_level };
                revoke.hidden = false;
                clearIntent(form);
                status(form, "Auto-Join saved.");
            } catch (error) {
                if (current(attempt, requested)) status(form, error.message);
            } finally {
                if (current(attempt, requested)) {
                    pending = null;
                    busy(save, false);
                    fieldset.disabled = false;
                    form.elements.target.disabled = false;
                    enableSave();
                }
            }
        });

        revoke.addEventListener("click", async () => {
            if (!page?.current_rule || revoke.disabled || pending || !hasCurrentAccount()) return;
            const requested = select.value;
            const { id, revision } = page.current_rule;
            const attempt = new AbortController();
            pending = attempt;
            busy(revoke, true);
            save.disabled = true;
            try {
                await post(api(company, `/calendar-rules/${id}/revoke`), { revision }, null, { signal: attempt.signal });
                if (!current(attempt, requested)) return;
                invalidate();
                status(form, "Auto-Join turned off.");
            } catch (error) {
                if (current(attempt, requested)) status(form, error.message);
            } finally {
                if (current(attempt, requested)) {
                    pending = null;
                    busy(revoke, false);
                    enableSave();
                }
            }
        });
    }

    function mountRecorder() {
        const form = document.querySelector("[data-meeting-recorder]");
        if (!form) return;
        const company = form.dataset.company;
        const chunkSize = Number(form.dataset.chunkSize);
        const byteLimit = Number(form.dataset.byteLimit);
        const chunkLimit = Number(form.dataset.chunkLimit);
        const indicator = document.querySelector("[data-meeting-indicator]");
        const progress = document.querySelector("[data-meeting-progress]");
        const clock = document.querySelector("[data-meeting-clock]");
        const start = form.querySelector("[data-meeting-start]");
        const stop = form.querySelector("[data-meeting-stop]");
        const cancel = form.querySelector("[data-meeting-cancel]");
        let capture;

        function releaseTracks(state) {
            for (const track of state.stream?.getTracks() || []) track.stop();
            state.stream = null;
            state.wake?.release().catch(() => {});
            state.wake = null;
            clearTimeout(state.timer);
            clearInterval(state.clock);
        }

        function stopRecorder(state) {
            if (state.recorder?.state !== "recording") return;
            try {
                state.recorder.stop();
            } catch (_) {
                state.failed = true;
            }
        }

        function resetControls() {
            busy(start, false);
            stop.hidden = true;
            cancel.hidden = true;
        }

        function abandon(state, keepalive) {
            if (state.ended) return;
            state.ended = true;
            stopRecorder(state);
            releaseTracks(state);
            clearTimeout(state.drainTimer);
            state.controller.abort();
            if (state.id) {
                clearIntent(form);
                post(api(company, `/${state.id}/cancel`), {}, null, { keepalive }).catch(() => {});
            }
            indicator.textContent = "Microphone off";
        }

        function interrupts(state, text) {
            if (state.ended) return;
            if (!state.verified) abandon(state, false);
            releaseTracks(state);
            clearTimeout(state.drainTimer);
            state.controller.abort();
            state.ended = true;
            clearIntent(form);
            indicator.textContent = "Recording interrupted";
            status(form, text);
            resetControls();
        }

        async function sendChunk(state, slice) {
            if (state.controller.signal.aborted) return;
            const sequence = state.sequence;
            const endpoint = api(company, `/${state.id}/audio/${sequence}`);
            const options = { method: "PUT", body: slice, signal: state.controller.signal };
            let remaining = 3;
            while (remaining > 0) {
                try {
                    await request(endpoint, options);
                    if (state.ended) return;
                    state.sequence += 1;
                    state.verified += slice.size;
                    progress.value = state.verified / byteLimit;
                    return;
                } catch (error) {
                    remaining -= 1;
                    if (!remaining || state.controller.signal.aborted || [400, 404, 409].includes(error.status)) throw error;
                    await new Promise(resolve => setTimeout(resolve, 300));
                }
            }
        }

        function stopCapture(state) {
            if (state.stopping || state.ended) return;
            state.stopping = true;
            state.drainTimer = setTimeout(() => interrupts(state,
                "Upload interrupted. OpenBots will check the verified audio prefix."), 12000);
            stopRecorder(state);
            releaseTracks(state);
            stop.disabled = true;
            indicator.textContent = "Microphone off · finishing upload";
        }

        function enqueue(state, blob) {
            if (state.ended || state.failed || !blob.size || state.stopReceived) return;
            if (!state.stopping && performance.now() >= state.monotonicDeadline) {
                state.failed = true;
                stopCapture(state);
                return;
            }
            const count = Math.ceil(blob.size / chunkSize);
            if (state.bytes + blob.size > byteLimit || state.chunks + count > chunkLimit || state.queued + blob.size > 4 * chunkSize) {
                state.failed = true;
                stopCapture(state);
                return;
            }
            state.bytes += blob.size;
            state.chunks += count;
            state.queued += blob.size;
            for (let offset = 0; offset < blob.size; offset += chunkSize) {
                const slice = blob.slice(offset, offset + chunkSize);
                state.queue = state.queue.then(async () => {
                    await sendChunk(state, slice);
                    state.queued -= slice.size;
                });
            }
            state.queue.catch(() => {
                if (state.ended) return;
                state.failed = true;
                stopCapture(state);
            });
            if (state.bytes === byteLimit || state.chunks === chunkLimit) stopCapture(state);
        }

        async function finish(state) {
            if (state.ended) return;
            state.stopReceived = true;
            stopCapture(state);
            try {
                await state.queue;
                if (state.ended) return;
                if (!state.verified) {
                    abandon(state, false);
                    status(form, "No audio was received. The recording was cancelled.");
                    resetControls();
                    return;
                }
                if (state.failed) {
                    interrupts(state, "The recording stopped at its upload limit. OpenBots will check the verified audio prefix.");
                    return;
                }
                await post(api(company, `/${state.id}/finish`), {
                    last_sequence: state.sequence - 1, total_bytes: state.verified
                }, null, { signal: state.controller.signal });
                if (state.ended || state !== capture) return;
                state.ended = true;
                clearIntent(form);
                window.location.assign(`/ui/meetings/${state.id}?company_id=${company}`);
            } catch (_) {
                if (!state.ended) interrupts(state, "Upload interrupted. OpenBots will check the verified audio prefix.");
            } finally {
                clearTimeout(state.drainTimer);
            }
        }

        function startRecorder(state, mime, deadline) {
            const recorder = new MediaRecorder(state.stream, { mimeType: mime });
            state.recorder = recorder;
            const started = performance.now();
            state.monotonicDeadline = started + Math.max(0, deadline - Date.now());
            recorder.addEventListener("dataavailable", event => enqueue(state, event.data));
            recorder.addEventListener("error", () => {
                state.failed = true;
                stopCapture(state);
            });
            recorder.addEventListener("stop", () => finish(state), { once: true });
            indicator.textContent = "Recording";
            recorder.start(1000);
            stop.hidden = false;
            const update = () => {
                const remaining = Math.max(0, Math.ceil((state.monotonicDeadline - performance.now()) / 1000));
                clock.textContent = `${Math.floor((performance.now() - started) / 1000)}s elapsed · ${remaining}s remaining`;
                if (!remaining) stopCapture(state);
            };
            state.timer = setTimeout(() => stopCapture(state), Math.max(0, state.monotonicDeadline - performance.now()));
            state.clock = setInterval(update, 500);
            update();
            navigator.wakeLock?.request("screen").then(wake => {
                if (state.ended || state.stopping) wake.release().catch(() => {});
                else state.wake = wake;
            }).catch(() => {});
        }

        const fileInput = form.elements.file;
        fileInput?.addEventListener("change", () => {
            start.textContent = fileInput.files.length ? "Upload audio" : "Start recording";
            form.elements.consent.checked = false;
            form.meetingFingerprint = null;
        });

        form.addEventListener("submit", async event => {
            event.preventDefault();
            if (capture && !capture.ended) return;
            const file = fileInput?.files[0];
            const state = {
                stream: null, recorder: null, controller: new AbortController(), queue: Promise.resolve(),
                id: null, bytes: 0, queued: 0, chunks: 0, verified: 0, sequence: 0, failed: false,
                stopping: false, ended: false
            };
            capture = state;
            const body = {
                title: form.elements.title.value, target: target(form),
                consent_confirmed: form.elements.consent.checked,
                capture: file ? { mode: "file", bytes: file.size } : { mode: "microphone" }
            };
            if (file && (!file.size || file.size > byteLimit || Math.ceil(file.size / chunkSize) > chunkLimit)) {
                state.ended = true;
                status(form, "Choose an audio file within the upload size limit.");
                return;
            }
            if (file && !file.type.startsWith("audio/") && !/\.(webm|mp4|m4a|mp3|wav|ogg|flac)$/i.test(file.name)) {
                state.ended = true;
                status(form, "Choose a supported audio file.");
                return;
            }
            progress.value = 0;
            clock.textContent = "";
            busy(start, true);
            cancel.hidden = false;
            stop.disabled = false;
            status(form, file ? "Preparing upload…" : "Waiting for microphone permission…");
            try {
                let mime;
                if (!file) {
                    mime = ["audio/webm;codecs=opus", "audio/mp4", "audio/ogg;codecs=opus"]
                        .find(type => window.MediaRecorder?.isTypeSupported(type));
                    if (!mime || !navigator.mediaDevices?.getUserMedia) throw new Error("This browser cannot record a supported audio format.");
                    const stream = await navigator.mediaDevices.getUserMedia({ audio: true });
                    if (state.ended) {
                        for (const track of stream.getTracks()) track.stop();
                        return;
                    }
                    state.stream = stream;
                }
                const accepted = await (await post(api(company, "/recordings"), body, makeKey(form, body))).json();
                state.id = accepted.id;
                if (state.ended) {
                    post(api(company, `/${state.id}/cancel`), {}, null, { keepalive: true }).catch(() => {});
                    return;
                }
                if (file) {
                    indicator.textContent = "Uploading audio file";
                    for (let offset = 0; offset < file.size; offset += chunkSize) {
                        if (state.ended) return;
                        await sendChunk(state, file.slice(offset, offset + chunkSize));
                    }
                    await finish(state);
                } else {
                    const current = await (await request(api(company, `/${state.id}`), { signal: state.controller.signal })).json();
                    const deadline = Date.parse(current.capture_deadline_at);
                    if (state.ended || !Number.isFinite(deadline) || deadline <= Date.now()) throw new Error("The recording start expired.");
                    startRecorder(state, mime, deadline);
                    status(form, "Recording in progress.");
                }
            } catch (error) {
                if (state.ended) return;
                abandon(state, false);
                status(form, error.name === "NotAllowedError" ? "Microphone permission was denied." : error.message);
                resetControls();
            }
        });

        stop.addEventListener("click", () => { if (capture) stopCapture(capture); });
        cancel.addEventListener("click", () => {
            if (capture) abandon(capture, false);
            clearIntent(form);
            status(form, "Recording cancelled.");
            resetControls();
        });
        document.addEventListener("visibilitychange", () => {
            if (capture?.recorder && performance.now() >= capture.monotonicDeadline) stopCapture(capture);
        });
        window.addEventListener("pagehide", () => {
            if (!capture || capture.ended) return;
            abandon(capture, true);
            clearIntent(form);
        });
        window.addEventListener("pageshow", () => {
            if (!capture || capture.ended) resetControls();
        });
    }

    for (const form of document.querySelectorAll("[data-transcript-search]")) {
        form.elements.search.addEventListener("input", () => {
            const query = form.elements.search.value.toLocaleLowerCase();
            document.querySelectorAll("[data-transcript-turn]").forEach(turn => {
                turn.hidden = !turn.textContent.toLocaleLowerCase().includes(query);
            });
        });
    }

    function mountWorkspace() {
        document.querySelectorAll('[data-meeting-workspace] input[name="consent"]').forEach(input => {
            input.checked = false;
        });
        document.querySelectorAll("[data-meeting-stream]").forEach(mountList);
        document.querySelectorAll("[data-meeting-calendar]").forEach(mountCalendar);
    }

    window.addEventListener("pageshow", event => {
        if (event.persisted && document.querySelector("[data-transcript-search]")) {
            document.querySelector("main").replaceChildren();
            window.location.reload();
            return;
        }
        for (const input of document.querySelectorAll('input[name="consent"]')) input.checked = false;
        mountWorkspace();
    });
    window.addEventListener("pagehide", () => {
        for (const close of mountedLists.values()) close();
    });
    document.addEventListener("htmx:afterSwap", event => {
        if (event.detail.target.matches("[data-mailbox-meetings]")) mountWorkspace();
    });
    document.addEventListener("htmx:beforeCleanupElement", event => {
        for (const [section, close] of mountedLists) {
            if (event.detail.elt.contains(section)) close();
        }
    });
    document.addEventListener("change", event => {
        if (!["title", "target", "join_url"].includes(event.target.name)) return;
        const form = event.target.closest("[data-meeting-create], [data-meeting-recorder], [data-meeting-calendar] form");
        if (form?.elements.consent) form.elements.consent.checked = false;
        if (form) form.meetingFingerprint = null;
    });
    mountActions();
    mountWorkspace();
    mountRecorder();
})();
