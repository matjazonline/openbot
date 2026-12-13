//! The room composer's mention and reply contract (09R-P05-D1 r4 D1.6): a combobox on the
//! textarea over the member directory, a hidden `mentions` value written in `htmx:configRequest`
//! from the text htmx is about to send, a recipients line, and the reply target.
//!
//! Offsets are UTF-8 byte offsets of `text_body` exactly as the form transmits it. These forms post
//! through htmx urlencoded encoding, which sends the textarea value as is (LF newlines), so no
//! newline normalisation happens anywhere.
use uuid::Uuid;

use super::{escape_html_attr, escape_html_text};

/// What a re-rendered room form starts with after the server refused a send (D1.6, S1.2).
#[derive(Debug, Clone, Default)]
pub struct RoomComposerState {
    /// The mentions that still validate, as JSON `[{start, end, principal, handle, label}]` in
    /// byte offsets of the text.
    pub mentions: String,
    /// The reply target and its author's label.
    pub reply_to: Option<(Uuid, String)>,
    /// Why some mentions were dropped, for the recipients line.
    pub dropped: Option<String>,
}

/// One room form's composer: which room, a key unique on the page, and its starting state.
pub struct RoomComposer<'a> {
    pub company_id: Uuid,
    pub room_id: Uuid,
    pub key: &'a str,
    pub state: Option<&'a RoomComposerState>,
    /// The form can carry a reply target (the thread composer and the reply pane).
    pub replies: bool,
}

impl RoomComposer<'_> {
    fn list_id(&self) -> String {
        format!("room-mentions-{}", self.key)
    }

    /// The textarea's combobox attributes.
    pub fn textarea_attributes(&self) -> String {
        let state = self.state;
        format!(
            r#" data-room-composer role="combobox" aria-controls="{list}" aria-expanded="false" aria-autocomplete="list" aria-haspopup="listbox" data-directory="{directory}" data-initial-mentions="{mentions}" data-dropped="{dropped}""#,
            list = self.list_id(),
            directory = escape_html_attr(&format!(
                "/ui/rooms/{}/members/directory?company_id={}",
                self.room_id, self.company_id
            )),
            mentions = escape_html_attr(state.map_or("", |state| state.mentions.as_str())),
            dropped = escape_html_attr(
                state
                    .and_then(|state| state.dropped.as_deref())
                    .unwrap_or("")
            ),
        )
    }

    /// The listbox, the hidden fields, the reply target and the recipients line, under the
    /// textarea.
    pub fn extras(&self) -> String {
        let reply = if self.replies {
            let (id, author) = self
                .state
                .and_then(|state| state.reply_to.as_ref())
                .map_or((String::new(), String::new()), |(id, author)| {
                    (id.to_string(), author.clone())
                });
            let disabled = if id.is_empty() { " disabled" } else { "" };
            let hidden = if id.is_empty() { " hidden" } else { "" };
            format!(
                r#"<input type="hidden" name="reply_to_message_id" value="{id}" data-author="{author_attr}"{disabled}>
                <div class="mt-1 flex items-center gap-2 text-xs" data-room-reply-target{hidden}>
                    <span>Replying to <span data-room-reply-author>{author}</span></span>
                    <button type="button" class="btn btn-ghost btn-xs" data-action="room-reply-cancel">Cancel reply</button>
                </div>"#,
                author_attr = escape_html_attr(&author),
                author = escape_html_text(&author),
            )
        } else {
            String::new()
        };
        format!(
            r#"<ul id="{list}" role="listbox" aria-label="Room members" class="menu z-10 max-h-56 w-full overflow-y-auto rounded-box border border-base-300 bg-base-100 p-1 text-sm shadow" hidden></ul>
            <input type="hidden" name="mentions" value="[]">
            {reply}
            <p class="mt-1 text-xs opacity-70" data-room-recipients aria-live="polite"></p>"#,
            list = self.list_id(),
        )
    }
}

/// The room composer's client: span tracking, the member picker, the recipients line and the
/// reply target. Loaded with the application script; inert on pages without a room form.
pub const ROOM_COMPOSER_SCRIPT: &str = r##"
(function () {
    var encoder = new TextEncoder();
    function byteLength(text) { return encoder.encode(text).length; }
    // The UTF-16 index whose prefix is `offset` UTF-8 bytes long, or -1.
    function indexAtByte(text, offset) {
        var count = 0;
        for (var index = 0; index <= text.length; index++) {
            if (count === offset) return index;
            if (index === text.length) break;
            var code = text.codePointAt(index);
            count += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
            if (code >= 0x10000) index++;
        }
        return -1;
    }
    var states = new WeakMap();
    function state(area) {
        var current = states.get(area);
        if (current) return current;
        current = { spans: [], value: area.value, dropped: area.dataset.dropped || '' };
        if (area.dataset.initialMentions) {
            try {
                JSON.parse(area.dataset.initialMentions).forEach(function (mention) {
                    var start = indexAtByte(area.value, mention.start);
                    var end = indexAtByte(area.value, mention.end);
                    if (start >= 0 && end > start) {
                        current.spans.push({ start: start, end: end, principal: mention.principal,
                            handle: mention.handle, label: mention.label });
                    }
                });
            } catch (error) { current.spans = []; }
        }
        states.set(area, current);
        return current;
    }
    function matches(text, span) {
        return text.slice(span.start, span.end).toLowerCase() === ('@' + span.handle).toLowerCase();
    }
    // An edit before a span shifts it; an edit inside it drops it.
    function revalidate(area) {
        var current = state(area), before = current.value, now = area.value;
        if (before !== now) {
            var prefix = 0;
            while (prefix < before.length && prefix < now.length && before[prefix] === now[prefix]) prefix++;
            var suffix = 0;
            while (suffix < before.length - prefix && suffix < now.length - prefix
                && before[before.length - 1 - suffix] === now[now.length - 1 - suffix]) suffix++;
            var editedEnd = before.length - suffix, delta = now.length - before.length;
            current.spans = current.spans.filter(function (span) {
                if (span.end <= prefix) return true;
                if (span.start >= editedEnd) { span.start += delta; span.end += delta; return true; }
                return false;
            });
            current.value = now;
        }
        current.spans = current.spans.filter(function (span) { return matches(now, span); });
        current.spans.sort(function (left, right) { return left.start - right.start; });
    }
    function encoded(area, text) {
        return JSON.stringify(state(area).spans.filter(function (span) { return matches(text, span); })
            .map(function (span) {
                return { start: byteLength(text.slice(0, span.start)),
                    end: byteLength(text.slice(0, span.end)), principal: span.principal };
            }));
    }
    function listbox(area) { return document.getElementById(area.getAttribute('aria-controls')); }
    function options(area) {
        var list = listbox(area);
        return list ? Array.prototype.slice.call(list.querySelectorAll('[role="option"]')) : [];
    }
    function closeList(area) {
        var list = listbox(area);
        if (list) list.hidden = true;
        area.setAttribute('aria-expanded', 'false');
        area.removeAttribute('aria-activedescendant');
    }
    function isOpen(area) { var list = listbox(area); return !!list && !list.hidden; }
    function activate(area, option) {
        options(area).forEach(function (item) { item.setAttribute('aria-selected', item === option ? 'true' : 'false'); item.classList.toggle('bg-base-200', item === option); });
        if (option) { area.setAttribute('aria-activedescendant', option.id); option.scrollIntoView({ block: 'nearest' }); }
        else area.removeAttribute('aria-activedescendant');
    }
    function active(area) {
        var id = area.getAttribute('aria-activedescendant');
        return id ? document.getElementById(id) : null;
    }
    function move(area, step) {
        var items = options(area);
        if (!items.length) return;
        // Moving back up withdraws an ArrowDown still waiting for its page.
        if (step < 0) lookupState(area).activateFirst = false;
        var index = items.indexOf(active(area));
        if (step > 0 && index === items.length - 1 && lookupState(area).next) {
            loadMore(area, true);
            return;
        }
        index = index < 0 ? 0 : (index + step + items.length) % items.length;
        activate(area, items[index]);
    }
    // The `@token` being typed at the caret, if any.
    function token(area) {
        var caret = area.selectionStart, before = area.value.slice(0, caret);
        var match = /(^|\s)@([^\s@]*)$/.exec(before);
        if (!match) return null;
        return { start: caret - match[2].length - 1, end: caret, query: match[2] };
    }
    // One lookup per box at a time (09R-P05-B1-R1-F1): a newer `@token`, Escape, a selection or a
    // token that is gone cancels the pending one, and an answer applies only while its own query is
    // still the token at the caret. `next` is the cursor of the directory's next page.
    var lookups = new WeakMap();
    function lookupState(area) {
        var current = lookups.get(area);
        if (!current) {
            current = { seq: 0, timer: null, controller: null, query: null, next: '', loading: false, activateFirst: false };
            lookups.set(area, current);
        }
        return current;
    }
    function cancelLookup(area) {
        var current = lookupState(area);
        current.seq++;
        window.clearTimeout(current.timer);
        current.timer = null;
        if (current.controller) current.controller.abort();
        current.controller = null;
        current.loading = false;
        current.activateFirst = false;
    }
    function stillAsked(area, current, seq, query) {
        var typed = token(area);
        return current.seq === seq && !!typed && typed.query === query;
    }
    function unavailable(list) {
        var item = document.createElement('li');
        item.className = 'px-2 py-1 text-xs opacity-60';
        item.setAttribute('aria-disabled', 'true');
        item.textContent = 'Members unavailable.';
        list.replaceChildren(item);
    }
    function moreRow() {
        var item = document.createElement('li');
        item.className = 'px-2 py-1 text-xs opacity-60';
        item.setAttribute('aria-disabled', 'true');
        item.setAttribute('data-more', '');
        item.textContent = 'More members: keep going down.';
        return item;
    }
    // One directory page for `query`; `after` asks for the page after that cursor. Resolves to
    // { items, next } or null when the answer no longer applies, and rejects when it failed.
    function fetchPage(area, current, query, after) {
        if (current.controller) current.controller.abort();
        var controller = typeof AbortController === 'function' ? new AbortController() : null;
        current.controller = controller;
        var seq = current.seq;
        var url = area.dataset.directory + '&q=' + encodeURIComponent(query)
            + (after ? '&after=' + encodeURIComponent(after) : '');
        return fetch(url, { credentials: 'same-origin', signal: controller ? controller.signal : undefined })
            .then(function (response) {
                if (!stillAsked(area, current, seq, query)) return null;
                if (!response.ok) throw new Error('directory ' + response.status);
                return response.text();
            })
            .then(function (html) {
                if (html === null || !stillAsked(area, current, seq, query)) return null;
                var holder = document.createElement('div');
                holder.innerHTML = html;
                var page = holder.querySelector('[data-room-directory]');
                return {
                    items: Array.prototype.slice.call(holder.querySelectorAll('li')),
                    next: page ? page.getAttribute('data-next') || '' : ''
                };
            }, function (error) {
                if (!stillAsked(area, current, seq, query)) return null;
                throw error;
            });
    }
    function openList(area, list) {
        list.hidden = false;
        area.setAttribute('aria-expanded', 'true');
    }
    function lookup(area) {
        var typed = token(area), list = listbox(area);
        cancelLookup(area);
        if (!typed || !list) { closeList(area); return; }
        var current = lookupState(area), seq = current.seq, query = typed.query;
        current.query = query;
        current.timer = window.setTimeout(function () {
            if (!stillAsked(area, current, seq, query)) return;
            fetchPage(area, current, query, '').then(function (page) {
                if (!page) return;
                current.next = page.next;
                list.replaceChildren.apply(list, page.items);
                if (page.next) list.appendChild(moreRow());
                openList(area, list);
                activate(area, options(area)[0] || null);
            }, function () {
                if (!stillAsked(area, current, seq, query)) return;
                current.next = '';
                unavailable(list);
                openList(area, list);
            });
        }, 100);
    }
    // The next directory page, appended below the options already shown; `activateFirst` moves to
    // its first option (ArrowDown past the last one). Reaching the last option scrolls the list to
    // its end, which starts this load first; the ArrowDown that follows is kept for that load
    // rather than dropped.
    function loadMore(area, activateFirst) {
        var current = lookupState(area), list = listbox(area);
        if (!list || !current.next || !isOpen(area)) return;
        if (activateFirst) current.activateFirst = true;
        if (current.loading) return;
        var query = current.query, seq = current.seq, before = options(area).length;
        current.loading = true;
        fetchPage(area, current, query, current.next).then(function (page) {
            // A dropped answer still ends this load, or no later scroll could ask again
            // (09R-P05-B1-R2-S1 item 3); a newer lookup has already reset the state.
            var moveInto = current.seq === seq && current.activateFirst;
            if (current.seq === seq) { current.loading = false; current.activateFirst = false; }
            if (!page) return;
            current.next = page.next;
            var more = list.querySelector('[data-more]');
            if (more) more.remove();
            page.items.forEach(function (item) { if (item.getAttribute('role') === 'option') list.appendChild(item); });
            if (page.next) list.appendChild(moreRow());
            if (moveInto) activate(area, options(area)[before] || active(area));
        }, function () {
            if (current.seq !== seq) return;
            current.loading = false;
            current.activateFirst = false;
            current.next = '';
            var more = list.querySelector('[data-more]');
            if (more) more.textContent = 'More members unavailable.';
        });
    }
    function choose(area, option) {
        var typed = token(area);
        cancelLookup(area);
        if (!typed || !option) { closeList(area); return; }
        revalidate(area);
        var current = state(area), handle = option.dataset.handle;
        var inserted = '@' + handle + ' ';
        var value = area.value.slice(0, typed.start) + inserted + area.value.slice(typed.end);
        var delta = inserted.length - (typed.end - typed.start);
        current.spans.forEach(function (span) { if (span.start >= typed.end) { span.start += delta; span.end += delta; } });
        var label = option.querySelector('span') ? option.querySelector('span').textContent : handle;
        current.spans.push({ start: typed.start, end: typed.start + 1 + handle.length,
            principal: option.dataset.principal, handle: handle, label: label });
        area.value = value;
        current.value = value;
        var caret = typed.start + inserted.length;
        area.setSelectionRange(caret, caret);
        closeList(area);
        revalidate(area);
        recipients(area);
        area.focus();
    }
    function recipients(area) {
        var form = area.form, line = form && form.querySelector('[data-room-recipients]');
        if (!line) return;
        var current = state(area), named = [];
        current.spans.forEach(function (span) { if (named.indexOf(span.label) < 0) named.push(span.label); });
        var reply = form.querySelector('input[name="reply_to_message_id"]');
        var replyTo = reply && !reply.disabled && reply.value ? reply.dataset.author : '';
        var covered = function (at) { return current.spans.some(function (span) { return at >= span.start && at < span.end; }); };
        var loose = [], pattern = /(^|\s)(@[^\s@]+)/g, found;
        while ((found = pattern.exec(area.value))) {
            if (!covered(found.index + found[1].length)) loose.push(found[2]);
        }
        var parts = [];
        if (named.length) parts.push('To: ' + named.join(', '));
        else if (replyTo) parts.push('Replying to ' + replyTo);
        else parts.push('Posted to the room; nobody is addressed.');
        if (loose.length) parts.push(loose.join(', ') + ' not addressed (pick from the list)');
        if (current.dropped) parts.push(current.dropped);
        line.textContent = parts.join(' · ');
    }
    document.addEventListener('input', function (event) {
        var area = event.target;
        if (!(area instanceof HTMLTextAreaElement) || !area.hasAttribute('data-room-composer')) return;
        if (area.form && area.form.dataset.composerMode === 'internal-note') return;
        revalidate(area);
        lookup(area);
        recipients(area);
    });
    // Capture phase: with the list open, Enter and Tab select and do not reach the composer's
    // send-on-Enter handler; with it closed, Enter still sends.
    document.addEventListener('keydown', function (event) {
        var area = event.target;
        if (!(area instanceof HTMLTextAreaElement) || !area.hasAttribute('data-room-composer') || !isOpen(area)) return;
        if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
            event.preventDefault();
            event.stopPropagation();
            move(area, event.key === 'ArrowDown' ? 1 : -1);
        } else if (event.key === 'Enter' || event.key === 'Tab') {
            var option = active(area);
            if (option || event.key === 'Enter') {
                event.preventDefault();
                event.stopPropagation();
                if (option) choose(area, option); else closeList(area);
            }
        } else if (event.key === 'Escape') {
            event.preventDefault();
            event.stopPropagation();
            cancelLookup(area);
            closeList(area);
        }
    }, true);
    // Escape while a lookup is still on its way, before the list opened: the answer must not open
    // it, so the next Enter sends.
    document.addEventListener('keydown', function (event) {
        var area = event.target;
        if (event.key !== 'Escape' || !(area instanceof HTMLTextAreaElement)
            || !area.hasAttribute('data-room-composer') || isOpen(area)) return;
        cancelLookup(area);
    }, true);
    // Scrolling to the end of the list asks for the next page.
    document.addEventListener('scroll', function (event) {
        var list = event.target;
        if (!(list instanceof HTMLElement) || list.getAttribute('role') !== 'listbox') return;
        var area = document.querySelector('textarea[aria-controls="' + list.id + '"]');
        if (area && list.scrollTop + list.clientHeight >= list.scrollHeight - 8) loadMore(area, false);
    }, true);
    document.addEventListener('mousedown', function (event) {
        var option = event.target.closest('[role="option"][data-handle]');
        if (!option) return;
        var list = option.closest('[role="listbox"]');
        var area = list && document.querySelector('textarea[aria-controls="' + list.id + '"]');
        if (!area) return;
        event.preventDefault();
        choose(area, option);
    });
    document.addEventListener('focusout', function (event) {
        var area = event.target;
        if (area instanceof HTMLTextAreaElement && area.hasAttribute('data-room-composer')) {
            window.setTimeout(function () {
                if (document.activeElement !== area) { cancelLookup(area); closeList(area); }
            }, 150);
        }
    });
    document.addEventListener('click', function (event) {
        var reply = event.target.closest('[data-action="room-reply"]');
        var cancel = event.target.closest('[data-action="room-reply-cancel"]');
        if (!reply && !cancel) return;
        var form = reply ? document.getElementById('thread-composer-form') : cancel.closest('form');
        if (!form) return;
        var input = form.querySelector('input[name="reply_to_message_id"]');
        var target = form.querySelector('[data-room-reply-target]');
        var area = form.querySelector('textarea[data-room-composer]');
        if (!input || !target || !area) return;
        if (reply) {
            var noteToggle = form.querySelector('[data-action="composer-internal-note"]');
            if (noteToggle && noteToggle.checked) {
                noteToggle.checked = false;
                noteToggle.dispatchEvent(new Event('change', { bubbles: true }));
            }
            input.value = reply.dataset.messageId;
            input.dataset.author = reply.dataset.author;
            input.disabled = false;
            target.querySelector('[data-room-reply-author]').textContent = reply.dataset.author;
            target.hidden = false;
            area.focus();
        } else {
            input.value = '';
            input.disabled = true;
            target.hidden = true;
        }
        recipients(area);
    });
    document.addEventListener('change', function (event) {
        var toggle = event.target.closest('[data-action="composer-internal-note"]');
        if (!toggle || !toggle.form) return;
        var area = toggle.form.querySelector('textarea[data-room-composer]');
        if (!area) return;
        if (toggle.checked) {
            cancelLookup(area);
            closeList(area);
        } else {
            revalidate(area);
            recipients(area);
        }
    });
    // The pair htmx sends always agrees: the spans are encoded against the very `text_body`
    // about to be posted, after htmx has gathered the parameters.
    document.addEventListener('htmx:configRequest', function (event) {
        var form = event.detail.elt && event.detail.elt.closest ? event.detail.elt.closest('form[data-room-form]') : null;
        if (!form || form.dataset.composerMode === 'internal-note') return;
        var area = form.querySelector('textarea[data-room-composer]');
        if (!area) return;
        revalidate(area);
        var text = event.detail.parameters.text_body;
        if (typeof text !== 'string') text = area.value;
        event.detail.parameters.mentions = encoded(area, text);
    });
    function initialize(root) {
        (root.querySelectorAll ? root : document).querySelectorAll('textarea[data-room-composer]').forEach(function (area) {
            state(area);
            recipients(area);
        });
    }
    document.addEventListener('DOMContentLoaded', function () { initialize(document); });
    document.addEventListener('htmx:load', function (event) { initialize(event.target); });
    window.roomComposer = { state: state, encoded: encoded };
})();
"##;
