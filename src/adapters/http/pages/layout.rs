//! Page chrome shared by every view: the HTML shell, markdown rendering and alerts.

use super::*;

/// Every colour here is a daisyUI theme token rather than a fixed slate/indigo, because the
/// markdown this styles is rendered inside theme-aware containers: a literal `bg-slate-800` on
/// `code` painted a black box behind `base-content`'s near-black ink under the light theme, which
/// is unreadable. Tokens track whichever theme `data-theme` selects, so `code` and `pre` sit one
/// step off the surface (`base-300` on a `base-200` bubble) in both.
pub(crate) const MARKDOWN_CONTENT_STYLES: &str = "[&_p]:mb-2 [&_p:last-child]:mb-0 [&_h1]:mb-2 [&_h1]:text-base [&_h1]:font-bold [&_h2]:mb-2 [&_h2]:text-sm [&_h2]:font-bold [&_h3]:mb-2 [&_h3]:font-bold [&_ul]:list-disc [&_ul]:pl-5 [&_ol]:list-decimal [&_ol]:pl-5 [&_li]:my-1 [&_blockquote]:my-2 [&_blockquote]:border-l-2 [&_blockquote]:border-base-content/20 [&_blockquote]:pl-3 [&_blockquote]:text-base-content/70 [&_a]:underline [&_a]:text-primary [&_strong]:font-bold [&_code]:rounded [&_code]:bg-base-300 [&_code]:text-base-content [&_code]:px-1 [&_pre]:my-2 [&_pre]:overflow-x-auto [&_pre]:rounded [&_pre]:bg-base-300 [&_pre]:text-base-content [&_pre]:p-3 [&_pre_code]:bg-transparent [&_pre_code]:p-0 [&_table]:my-2 [&_table]:w-full [&_th]:border [&_th]:border-base-300 [&_th]:p-2 [&_th]:text-left [&_td]:border [&_td]:border-base-300 [&_td]:p-2";

/// Makes daisyUI's `loading` indicators actually move.
///
/// daisyUI paints `loading` as a `mask-image` whose animation is SMIL *inside* the data URI, and a
/// masked image is a decorative context that Chrome never animates: every spinner in the app was
/// painting the motionless dot its `stroke-dasharray: 0,150` starts on. Verified in Chrome -- the
/// same data URI is frozen as an `<img>` too, so this is the mask, not the mask alone.
///
/// The spinner is redrawn as a border arc on a real CSS animation, keeping daisyUI's own sizing
/// (`width` plus `aspect-ratio: 1`) and `currentColor`, so `loading-xs` / `loading-sm` and every
/// button variant keep working with no markup change. The dots keep their mask -- frozen, three
/// dots read as a plain ellipsis -- and are given their motion separately.
pub(crate) const SPINNER_STYLES: &str = r#"
        .loading-spinner {
            -webkit-mask-image: none;
            mask-image: none;
            background-color: transparent;
            box-sizing: border-box;
            border: 2px solid currentColor;
            border-right-color: transparent;
            border-radius: 50%;
            animation: spinner-rotate 0.7s linear infinite;
        }
        @keyframes spinner-rotate { to { transform: rotate(360deg); } }

        .loading-dots { animation: loading-fade 1.2s ease-in-out infinite; }
        @keyframes loading-fade { 50% { opacity: 0.35; } }

        /* An icon-only button has no room beside its glyph, so the spinner stands in for it
           rather than crowding in next to it. */
        [data-busy-icon-only] > :not([data-request-spinner]) { display: none !important; }

        @media (prefers-reduced-motion: reduce) {
            .loading-spinner { animation-duration: 2s; }
            .loading-dots { animation-duration: 3s; }
        }
"#;

pub(crate) fn render_markdown(markdown: &str) -> String {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let parser = Parser::new_ext(markdown, options);
    let mut rendered = String::new();
    html::push_html(&mut rendered, parser);

    ammonia::Builder::default()
        .link_rel(Some("noopener noreferrer"))
        .clean(&rendered)
        .to_string()
}

pub fn base_layout(title: &str, content: &str) -> String {
    layout(title, content, true)
}

pub(crate) fn public_layout(title: &str, content: &str) -> String {
    let title = escape_html_text(title);
    let app_css = crate::adapters::http::routes::assets::app_css_url();
    let logo_light = crate::adapters::http::routes::assets::logo_light_url();
    format!(
        r##"<!DOCTYPE html>
<html lang="en" data-theme="dark" class="h-full">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <meta name="htmx-config" content='{{"responseHandling":[{{"code":"204","swap":false}},{{"code":"[23]..","swap":true}},{{"code":"(408|413|429|503)","swap":true,"error":true}},{{"code":"[45]..","swap":false,"error":true}}]}}'>
    <title>{title} - Mail Agents</title>
    <link href="{app_css}" rel="stylesheet" type="text/css" />
    <style>{SPINNER_STYLES}
        [data-theme="dark"] {{
            --color-primary: oklch(50% 0.19 264.05);
            --color-primary-content: oklch(96% 0.02 264.05);
        }}
        :root, [data-theme] {{ --radius-field: .5rem !important; }}
        .input:focus, .input:focus-within {{ outline-offset: -1px; }}
    </style>
    <script src="/assets/htmx-2.0.4.min.js" defer></script>
</head>
<body class="min-h-full bg-base-100 text-base-content">
    <div class="mx-auto flex min-h-screen w-full max-w-5xl flex-col px-4 py-6 sm:px-6 lg:px-8">
        <nav class="navbar min-h-0 px-0">
            <div class="flex-1">
                <a href="/login" title="BusyBots">
                    <img src="{logo_light}" alt="BusyBots" class="h-10 w-auto">
                </a>
            </div>
            <div class="flex-none gap-2">
                <a href="/login" class="btn btn-ghost btn-sm">Sign in</a>
                <a href="/register" class="btn btn-primary btn-sm">Sign up</a>
            </div>
        </nav>

        <main class="flex flex-1 items-center justify-center py-10">
            <div class="card w-full max-w-md border border-base-300 bg-base-200 shadow-2xl">
                <div class="card-body p-6 sm:p-8">
                    {content}
                </div>
            </div>
        </main>
    </div>
</body>
</html>"##
    )
}

/// Navigation shown once a session exists: company-scoped shortcuts plus the account menu.
const AUTHENTICATED_NAV: &str = r##"
                <a id="nav-channels" href="#" class="hidden text-base-content/80 hover:text-base-content transition">Desks</a>
                <a id="nav-agents" href="#" class="hidden text-base-content/80 hover:text-base-content transition">Agents</a>
                <details class="relative">
                    <summary class="list-none text-base-content/80 hover:text-base-content transition cursor-pointer [&::-webkit-details-marker]:hidden">Account</summary>
                    <div class="absolute right-0 z-50 mt-2 w-36 overflow-hidden rounded-lg border border-base-300 bg-base-200 shadow-xl">
                        <a href="/companies" class="block px-4 py-2.5 text-base-content/80 hover:bg-base-300 hover:text-base-content transition">Companies</a>
                        <a href="/ui/invites" class="block px-4 py-2.5 text-base-content/80 hover:bg-base-300 hover:text-base-content transition">My Invites</a>
                        <form method="post" action="/logout" class="border-t border-base-300">
                            <button type="submit" class="w-full px-4 py-2.5 text-left text-base-content/80 hover:bg-base-300 hover:text-base-content transition cursor-pointer">Log Out</button>
                        </form>
                    </div>
                </details>
        "##;

/// Navigation for signed-out visitors.
const PUBLIC_NAV: &str = r##"
                <a href="/login" class="text-base-content/80 hover:text-base-content transition">Sign In</a>
                <a href="/register" class="px-3 py-1.5 bg-primary hover:bg-primary/90 text-primary-content rounded-lg transition">Sign Up</a>
        "##;

/// Client-side behaviour shared by every page: remembering the selected company and
/// participant/team autocomplete.
///
/// Kept out of the `format!` above so its braces need no escaping and it reads as plain JavaScript.
pub(crate) const APP_SCRIPT: &str = r##"        function getCachedCompanyId() {
            return localStorage.getItem('cached_company_id');
        }

        function selectCompany(companyId) {
            if (!companyId) return;
            localStorage.setItem('cached_company_id', companyId);
            updateNavChannels();
        }

        function clearCachedCompanyIfMatch(companyId) {
            if (getCachedCompanyId() === companyId) {
                localStorage.removeItem('cached_company_id');
                updateNavChannels();
            }
        }

        function updateNavChannels() {
            const navChannels = document.getElementById('nav-channels');
            const navAgents = document.getElementById('nav-agents');
            const companyId = getCachedCompanyId();
            if (navChannels) {
                if (companyId) {
                    navChannels.href = '/companies/' + companyId + '/channels';
                    navChannels.classList.remove('hidden');
                } else {
                    navChannels.classList.add('hidden');
                }
            }
            if (navAgents) {
                if (companyId) {
                    navAgents.href = '/companies/' + companyId + '/agents';
                    navAgents.classList.remove('hidden');
                } else {
                    navAgents.classList.add('hidden');
                }
            }
            document.querySelectorAll('[id^="selected-badge-"]').forEach(el => {
                if (el.id === 'selected-badge-' + companyId) {
                    el.classList.remove('hidden');
                } else {
                    el.classList.add('hidden');
                }
            });
        }

        function autoDetectAndSyncCompany() {
            const match = window.location.pathname.match(/\/companies\/([a-f0-9\-]{36})/i);
            if (match && match[1]) {
                selectCompany(match[1]);
            } else {
                updateNavChannels();
            }
        }

        document.addEventListener('DOMContentLoaded', autoDetectAndSyncCompany);
        document.addEventListener('htmx:afterSettle', autoDetectAndSyncCompany);
        autoDetectAndSyncCompany();

        window.companyTeamCache = window.companyTeamCache || {};

        async function fetchCompanyTeam(companyId) {
            if (!companyId) return [];
            if (window.companyTeamCache[companyId]) {
                return window.companyTeamCache[companyId];
            }
            try {
                const res = await fetch('/api/companies/' + companyId + '/team', { credentials: 'same-origin' });
                if (!res.ok) return [];
                const data = await res.json();
                if (data && data.success && Array.isArray(data.members)) {
                    const members = data.members.filter(m => m.email && m.email.trim().length > 0);
                    window.companyTeamCache[companyId] = members;
                    return members;
                }
            } catch (e) {
                console.error('Error fetching team members:', e);
            }
            return [];
        }

        async function initTeamAutocomplete() {
            const inputs = document.querySelectorAll('input[name="participant_emails"]');
            if (!inputs.length) return;

            for (const input of inputs) {
                if (input.dataset.teamAutocompleteInitialized === 'true') continue;
                input.dataset.teamAutocompleteInitialized = 'true';
                input.setAttribute('autocomplete', 'off');

                let companyId = input.dataset.companyId ||
                                input.closest('[data-company-id]')?.dataset.companyId;
                if (!companyId) {
                    const match = window.location.pathname.match(/\/companies\/([a-f0-9\-]{36})/i);
                    if (match && match[1]) companyId = match[1];
                }
                if (!companyId && typeof getCachedCompanyId === 'function') {
                    companyId = getCachedCompanyId();
                }

                if (!companyId) continue;

                const members = await fetchCompanyTeam(companyId);
                if (!members.length) continue;

                const parent = input.parentElement;
                if (!parent) continue;

                let wrapper = parent.querySelector('.team-autocomplete-wrapper');
                if (!wrapper) {
                    wrapper = document.createElement('div');
                    wrapper.className = 'team-autocomplete-wrapper relative';
                    input.parentNode.insertBefore(wrapper, input);
                    wrapper.appendChild(input);
                }

                let chipsContainer = parent.querySelector('.team-chips-container');
                if (!chipsContainer) {
                    chipsContainer = document.createElement('div');
                    chipsContainer.className = 'team-chips-container mt-2 flex flex-wrap items-center gap-1.5 text-xs';
                    parent.appendChild(chipsContainer);
                }

                let dropdown = wrapper.querySelector('.team-dropdown');
                if (!dropdown) {
                    dropdown = document.createElement('div');
                    dropdown.className = 'team-dropdown absolute left-0 right-0 top-full mt-1 z-50 bg-base-200 border border-base-300 rounded-lg shadow-xl hidden max-h-48 overflow-y-auto font-sans';
                    wrapper.appendChild(dropdown);
                }

                function getParsedEmails() {
                    return input.value
                        .split(',')
                        .map(s => s.trim().toLowerCase())
                        .filter(Boolean);
                }

                function updateChips() {
                    const currentEmails = getParsedEmails();
                    chipsContainer.innerHTML = '<span class="text-[11px] font-medium text-base-content/70 mr-1">Team:</span>';
                    members.forEach(member => {
                        const emailLower = member.email.toLowerCase();
                        const isSelected = currentEmails.includes(emailLower);
                        const btn = document.createElement('button');
                        btn.type = 'button';
                        btn.className = isSelected
                            ? 'px-2 py-0.5 rounded-md bg-success/10 text-base-content border border-success/40 text-[11px] font-mono cursor-pointer hover:bg-success/20 transition flex items-center gap-1'
                            : 'px-2 py-0.5 rounded-md bg-base-200 text-base-content/80 border border-base-300 text-[11px] font-mono cursor-pointer hover:bg-base-300 hover:text-base-content transition flex items-center gap-1';
                        // The glyph is markup, the email is not: it goes in as text so an
                        // address containing angle brackets stays an address.
                        btn.innerHTML = (isSelected ? CHIP_SELECTED_MARK : CHIP_ADD_MARK) + '<span></span>';
                        btn.lastChild.textContent = member.email;
                        btn.title = (member.username ? member.username + ' (' + member.role + ')' : member.role);
                        btn.addEventListener('click', (e) => {
                            e.preventDefault();
                            let emails = input.value.split(',').map(s => s.trim()).filter(Boolean);
                            if (isSelected) {
                                emails = emails.filter(e => e.toLowerCase() !== emailLower);
                            } else {
                                if (!emails.some(e => e.toLowerCase() === emailLower)) {
                                    emails.push(member.email);
                                }
                            }
                            input.value = emails.join(', ');
                            input.dispatchEvent(new Event('input', { bubbles: true }));
                            updateChips();
                        });
                        chipsContainer.appendChild(btn);
                    });
                }

                function getCurrentToken() {
                    const val = input.value;
                    const pos = input.selectionStart || val.length;
                    const left = val.slice(0, pos);
                    const lastComma = left.lastIndexOf(',');
                    const token = lastComma >= 0 ? left.slice(lastComma + 1) : left;
                    return { token: token.trim(), pos, lastComma };
                }

                function renderDropdown() {
                    const { token, lastComma } = getCurrentToken();
                    if (!token) {
                        dropdown.classList.add('hidden');
                        return;
                    }
                    const tokenLower = token.toLowerCase();
                    const currentEmails = getParsedEmails();
                    const matches = members.filter(m => {
                        const emailLower = m.email.toLowerCase();
                        const nameLower = (m.username || '').toLowerCase();
                        return (emailLower.includes(tokenLower) || nameLower.includes(tokenLower)) &&
                               !currentEmails.includes(emailLower);
                    });

                    if (!matches.length) {
                        dropdown.classList.add('hidden');
                        return;
                    }

                    dropdown.innerHTML = '';
                    matches.forEach(m => {
                        const item = document.createElement('div');
                        item.className = 'px-3 py-2 hover:bg-base-300 cursor-pointer text-xs flex items-center justify-between border-b border-base-300 last:border-b-0 text-base-content';
                        // Team API fields are plain strings: create the markup here, then add
                        // each field as text so names and addresses cannot become elements.
                        const email = document.createElement('span');
                        email.className = 'font-mono text-base-content font-medium';
                        email.textContent = m.email;
                        const identity = document.createElement('span');
                        identity.className = 'text-base-content/70 text-[11px]';
                        identity.textContent = m.username ? m.username + ' (' + m.role + ')' : m.role;
                        item.append(email, identity);

                        item.addEventListener('mousedown', (e) => {
                            e.preventDefault();
                            const val = input.value;
                            const before = lastComma >= 0 ? val.slice(0, lastComma + 1) : '';
                            const after = val.slice(input.selectionStart || val.length);
                            const afterClean = after.replace(/^[^,]*/, '');
                            const prefix = before ? before.trim() + ' ' : '';
                            input.value = prefix + m.email + ', ' + afterClean.trim();
                            input.dispatchEvent(new Event('input', { bubbles: true }));
                            dropdown.classList.add('hidden');
                            updateChips();
                        });
                        dropdown.appendChild(item);
                    });

                    dropdown.classList.remove('hidden');
                }

                input.addEventListener('input', () => {
                    updateChips();
                    renderDropdown();
                });

                input.addEventListener('focus', () => {
                    updateChips();
                    renderDropdown();
                });

                input.addEventListener('blur', () => {
                    setTimeout(() => dropdown.classList.add('hidden'), 200);
                });

                updateChips();
            }
        }

        function syncAgentMembers(group) {
            const members = group.querySelector('[data-agent-members]');
            if (!members.querySelector('input')) return;
            group.querySelector('[name="selected_user_ids"]').value =
                Array.from(members.querySelectorAll('input:checked'), item => item.value).join(',');
        }

        async function renderAgentAccess(group) {
            const mode = group.querySelector('[name="direct_access"]').value;
            group.querySelector('[data-agent-selection]').hidden = mode !== 'selected';
            group.querySelector('[data-agent-shared]').hidden = mode === 'selected';
            group.querySelector('[data-agent-spam]').hidden = mode !== 'public';
            const list = group.querySelector('[data-agent-members]');
            if (mode !== 'selected' || list.childElementCount || list.hasAttribute('aria-busy')) return;
            list.setAttribute('aria-busy', 'true');
            list.textContent = 'Loading team…';
            const team = await fetchCompanyTeam(group.dataset.agentAccess);
            list.removeAttribute('aria-busy');
            list.textContent = team.length ? '' : 'Team unavailable. Reload to try again.';
            const selected = group.querySelector('[name="selected_user_ids"]').value.split(',');
            for (const member of team) {
                const label = document.createElement('label');
                label.className = 'flex items-center gap-2 text-sm';
                const input = document.createElement('input');
                input.type = 'checkbox';
                input.className = 'checkbox checkbox-sm';
                input.autocomplete = 'off';
                input.value = member.user_id;
                input.checked = selected.includes(member.user_id);
                label.append(input, member.email);
                list.append(label);
            }
        }

        function initAgentAccess() {
            document.querySelectorAll('[data-agent-access]').forEach(renderAgentAccess);
        }
        document.addEventListener('change', event => {
            const group = event.target.closest('[data-agent-access]');
            if (!group) return;
            syncAgentMembers(group);
            renderAgentAccess(group);
        });
        document.addEventListener('htmx:configRequest', event => {
            const group = event.detail.elt.querySelector('[data-agent-access]');
            if (!group) return;
            syncAgentMembers(group);
            for (const field of ['direct_access', 'selected_user_ids']) {
                event.detail.parameters[field] = group.querySelector('[name="' + field + '"]').value;
            }
        });
        window.addEventListener('pageshow', initAgentAccess);
        document.addEventListener('DOMContentLoaded', initAgentAccess);
        document.addEventListener('htmx:afterSwap', initAgentAccess);

        document.addEventListener('DOMContentLoaded', initTeamAutocomplete);
        document.addEventListener('htmx:afterSettle', initTeamAutocomplete);"##;

/// Helpers for the legacy (non-`/ui`) page shell. These used to live in inline `onclick` /
/// `oninput` attributes and one inline `<script>`; the strict `script-src 'self'` CSP blocks
/// both, so they are served from `/assets/app.js` and reached through the delegated
/// `data-action` / `data-input` / `data-keydown` dispatch in `EVENT_DELEGATION_SCRIPT`.
pub(crate) const LEGACY_FORMS_SCRIPT: &str = r##"        function slugifyValue(value) {
            return value.toLowerCase().trim().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '');
        }

        // Mirror a typed name into its slug field: an explicit target id when one is named,
        // otherwise the sibling `slug` field of the same form.
        function syncSlugField(input) {
            var slug = input.dataset.slugTarget
                ? document.getElementById(input.dataset.slugTarget)
                : (input.form ? input.form.slug : null);
            if (slug) {
                slug.value = slugifyValue(input.value);
                slug.dispatchEvent(new Event('input', { bubbles: true }));
            }
        }

        // Suggest an HTTP connection slug from a typed origin's hostname until edited manually.
        function syncOriginSlugField(input) {
            var slug = input.dataset.slugTarget
                ? document.getElementById(input.dataset.slugTarget)
                : (input.form ? input.form.slug : null);
            if (!slug || slug.dataset.edited === 'true') return;
            var host = input.value;
            try {
                var parsed = new URL(input.value.trim());
                if (parsed.hostname) host = parsed.hostname;
            } catch (_) {}
            slug.value = slugifyValue(host).slice(0, 100).replace(/-+$/, '');
        }

        function toggleFormCard(button) {
            var card = document.getElementById(button.dataset.card);
            if (!card) return;
            var opening = card.classList.contains('hidden');
            card.classList.toggle('hidden');
            button.setAttribute('aria-expanded', opening);
        }

        // Collapse a create-form card after htmx reports a successful submit.
        function resetAndCollapseForm(form) {
            form.reset();
            var card = document.getElementById(form.dataset.card);
            if (card) card.classList.add('hidden');
            var toggle = document.getElementById(form.dataset.toggle);
            if (toggle) {
                toggle.classList.remove('hidden');
                toggle.setAttribute('aria-expanded', 'false');
            }
        }

        function togglePromptGenerator(button) {
            var box = document.getElementById(button.dataset.box);
            if (!box) return;
            box.classList.toggle('hidden');
            if (box.classList.contains('hidden')) return;
            var input = document.getElementById(button.dataset.focus);
            if (input) input.focus();
        }

        // Mark a form as in-flight so a double submit cannot fire a second request.
        function markSubmitBusy(form) {
            if (form.dataset.busy) return false;
            form.dataset.busy = 'true';
            form.setAttribute('aria-busy', 'true');
            var progress = form.querySelector('[data-progress]');
            if (progress) progress.classList.remove('hidden');
            var button = form.querySelector('[type=submit]');
            if (button) {
                button.classList.add('pointer-events-none');
                button.setAttribute('aria-disabled', 'true');
                var label = button.querySelector('[data-label]');
                if (label) label.textContent = form.dataset.pendingLabel || '';
            }
            return true;
        }

        // An input source copies its value. Without the clipboard API (or when it refuses), an
        // input source is selected so it can be copied by hand.
        function copyTextFrom(button) {
            var source = document.getElementById(button.dataset.copyFrom);
            if (!source) return;
            var isInput = source.tagName === 'INPUT';
            var text = isInput ? source.value : source.textContent;
            var selectSource = function () { if (isInput) { source.focus(); source.select(); } };
            if (!navigator.clipboard) { selectSource(); return; }
            navigator.clipboard.writeText(text).then(function () {
                button.textContent = button.dataset.copiedLabel || 'Copied';
            }, selectSource);
        }

        // Applied to the htmx fragment that carries a freshly generated system prompt, which
        // previously shipped as an inline `<script>` in the response body.
        function applyGeneratedPrompt(holder) {
            var target = document.getElementById(holder.dataset.targetId);
            if (target) {
                target.value = holder.dataset.generatedPrompt || '';
                target.dispatchEvent(new Event('input', { bubbles: true }));
                target.dispatchEvent(new Event('change', { bubbles: true }));
            }
            var genBox = document.getElementById(holder.dataset.genBox);
            if (genBox) {
                setTimeout(function () { genBox.classList.add('hidden'); }, 1000);
            }
        }"##;

pub(crate) fn layout(title: &str, content: &str, authenticated: bool) -> String {
    use super::mailbox::{BRAND_LOGO_STYLES, REQUEST_ERROR_TOAST, THEME_CONTROLLER, brand_logo};

    let title = escape_html_text(title);
    let home_href = if authenticated {
        "/companies"
    } else {
        "/login"
    };
    let navigation = if authenticated {
        AUTHENTICATED_NAV
    } else {
        PUBLIC_NAV
    };
    let app_css = crate::adapters::http::routes::assets::app_css_url();
    let app_js = crate::adapters::http::routes::assets::app_js_url();
    let theme_init_js = crate::adapters::http::routes::assets::theme_init_js_url();
    let brand_logo = brand_logo();

    format!(
        r##"<!DOCTYPE html>
<html lang="en" data-theme="dark" class="h-full bg-base-100">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>{title} - Mail Agents</title>
    <link href="{app_css}" rel="stylesheet" type="text/css" />
    <style>{SPINNER_STYLES}{BRAND_LOGO_STYLES}</style>
    <script src="{theme_init_js}"></script>
    <script src="/assets/htmx-2.0.4.min.js" defer></script>
</head>
<body class="h-full font-sans antialiased text-base-content flex flex-col items-center p-4 md:p-8">
    {REQUEST_ERROR_TOAST}
    <div class="w-full max-w-4xl">
        <nav class="flex items-center justify-between mb-8 pb-4 border-b border-base-300">
            <a href="{home_href}" class="flex items-center" title="BusyBots">
                {brand_logo}
            </a>
            <div class="flex items-center gap-4 text-sm font-medium">
                {navigation}
                {THEME_CONTROLLER}
            </div>
        </nav>
        <div class="bg-base-200 backdrop-blur-md border border-base-300 rounded-2xl shadow-2xl p-6 md:p-8">
            {content}
        </div>
    </div>
    <script src="{app_js}"></script>
</body>
</html>"##
    )
}

/// Alert messages are plain text. Assemble trusted markup here, never in a caller's message.
pub fn success_alert(message: &str, redirect_url: Option<(&str, &str)>) -> String {
    let redirect_html = redirect_url
        .filter(|(url, _)| {
            url.starts_with('/')
                && !url.starts_with("//")
                && !url.contains('\\')
                && !url.chars().any(char::is_control)
        })
        .map(|(url, label)| {
            let url = escape_html_attr(url);
            let label = escape_html_text(label);
            format!(
                r##"<div class="mt-3"><a href="{url}" class="inline-block text-xs font-semibold uppercase tracking-wider text-base-content hover:text-base-content underline transition">{label} &rarr;</a></div>"##
            )
        })
        .unwrap_or_default();
    let message = escape_html_text(message);

    format!(
        r##"<div class="p-4 mb-4 rounded-xl bg-success/10 border border-success/40 text-base-content text-sm">
            <div class="flex items-center gap-2 font-medium">
                <svg class="w-5 h-5 text-base-content flex-shrink-0" fill="none" stroke="currentColor" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M5 13l4 4L19 7"></path></svg>
                <span>{message}</span>
            </div>
            {redirect_html}
        </div>"##
    )
}

pub fn error_alert(message: &str) -> String {
    let message = escape_html_text(message);
    format!(
        r##"<div class="p-4 mb-4 rounded-xl bg-error/10 border border-error/40 text-base-content text-sm flex items-center gap-2 font-medium">
            <svg class="w-5 h-5 text-base-content flex-shrink-0" fill="none" stroke="currentColor" viewBox="0 0 24 24"><path stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M12 8v4m0 4h.01M21 12a9 9 0 11-18 0 9 19 9 0 0118 0z"></path></svg>
            <span>{message}</span>
        </div>"##
    )
}

/// How big an avatar bubble is drawn, by where it sits rather than by a raw class: the three
/// places `/ui` shows a face should not each pick their own size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AvatarSize {
    /// A sidebar row -- a channel's agents, a company's team.
    Row,
    /// The account button in the top bar.
    Bar,
    /// The header of an open pane.
    Header,
}

impl AvatarSize {
    fn bubble_class(self) -> &'static str {
        match self {
            AvatarSize::Row => "w-8",
            AvatarSize::Bar => "w-9",
            AvatarSize::Header => "w-12",
        }
    }

    fn letter_class(self) -> &'static str {
        match self {
            AvatarSize::Row => "text-xs",
            AvatarSize::Bar => "text-sm",
            AvatarSize::Header => "text-lg",
        }
    }
}

/// The face shown for a user or an agent: their picture when they have one, the first letter of
/// their name when they do not.
///
/// The letter is always rendered underneath, and the picture sits on top of it -- an avatar URL
/// that 404s or is blocked drops its `<img>` and reveals the letter, rather than leaving the hole
/// a bare broken image would.
pub(crate) fn avatar_bubble(
    avatar_url: Option<&AvatarUrl>,
    name: &str,
    size: AvatarSize,
) -> String {
    let picture = match avatar_url {
        Some(url) => format!(
            r##"<img src="{url}" alt="" loading="lazy"
                            class="absolute inset-0 h-full w-full rounded-full object-cover">"##,
            url = escape_html_text(url.as_str()),
        ),
        None => String::new(),
    };

    format!(
        r##"<div class="avatar avatar-placeholder shrink-0">
                    <div class="relative {bubble_class} rounded-full bg-primary text-primary-content">
                        <span class="{letter_class} font-bold">{initial}</span>
                        {picture}
                    </div>
                </div>"##,
        bubble_class = size.bubble_class(),
        letter_class = size.letter_class(),
        initial = escape_html_text(&avatar_initial(name)),
    )
}

/// The letter in an avatar bubble: the first character of whatever the thing is called.
fn avatar_initial(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|first| first.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

pub(crate) fn escape_html_text(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Escape an untrusted value for a quoted HTML attribute.
///
/// The character set is currently the same as text escaping, but the separate name makes the
/// output context explicit at call sites and prevents a future text-only relaxation from opening
/// attributes, `data-*` values, or htmx confirmation prompts.
pub(crate) fn escape_html_attr(value: &str) -> String {
    escape_html_text(value)
}

#[cfg(test)]
mod tests {
    #[test]
    fn legacy_layout_reports_and_dismisses_failed_fragment_requests() {
        let page = super::base_layout("Agents", "<main>Agents</main>");
        assert!(page.contains(r#"id="request-error-toast""#));
        assert!(page.contains(r#"id="request-error-message""#));
        assert!(page.contains(r#"data-action="dismiss-request-error""#));
        assert!(page.contains(crate::adapters::http::routes::assets::app_js_url()));
        let script = super::super::mailbox::application_javascript();
        assert!(script.contains("htmx:responseError"));
        assert!(script.contains("case 'dismiss-request-error': hideRequestError();"));
    }
}
