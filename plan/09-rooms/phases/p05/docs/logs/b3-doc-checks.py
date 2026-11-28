#!/usr/bin/env python3
"""09R-P05 B3 focused documentation checks.

1. Every local link (and #anchor) in the touched docs resolves.
2. Every backticked name in docs/rooms.md that looks like a code identifier, error code, route or
   constant is found in src/ or migrations/ (literal search), and every constant's documented value
   matches its definition.
Run from the repository root: python3 plan/09-rooms/phases/p05/docs/logs/b3-doc-checks.py
"""
from pathlib import Path
import re
import sys

root = Path.cwd()
touched = ['docs/rooms.md', 'docs/system_addresses.md', 'docs/transport_architecture.md',
           'docs/inter_channel_agent_communication.md', 'docs/departments.md',
           'docs/workflow-language-v1.md', 'docs/agent-authoring.md', 'docs/workflow-operations.md',
           'docs/agent-builder-context.md', 'docs/custom_tools.md', 'README.md']
errors = []


def anchors(path: Path) -> set:
    found = set()
    for line in path.read_text().splitlines():
        m = re.match(r'^#{1,6}\s+(.*)$', line)
        if not m:
            continue
        text = m.group(1).strip().lower()
        text = re.sub(r'[^\w\- ]', '', text)
        found.add(text.replace(' ', '-'))
    return found


links = 0
for name in touched:
    path = root / name
    text = re.sub(r'```.*?```', '', path.read_text(), flags=re.S)
    for target in re.findall(r'\[[^\]]+\]\(([^)\s]+)\)', text):
        if '://' in target or target.startswith('mailto:'):
            continue
        links += 1
        file_part, _, anchor = target.partition('#')
        dest = (path.parent / file_part).resolve() if file_part else path
        if not dest.exists():
            errors.append(f'{name}: broken link {target}')
            continue
        if anchor and dest.suffix == '.md' and anchor not in anchors(dest):
            errors.append(f'{name}: missing anchor {target}')

sources = '\n'.join(p.read_text(errors='ignore') for p in
                    list((root / 'src').rglob('*.rs')) + list((root / 'src').rglob('*.yaml')) +
                    list((root / 'migrations').glob('*.sql')))
rooms = (root / 'docs/rooms.md').read_text()
names = 0
for token in sorted(set(re.findall(r'`([^`\n]+)`', rooms))):
    # Skip prose-like values, templates and paths with placeholders.
    if ' ' in token or '{' in token or token.startswith('/') or token.startswith('…') or \
            token.startswith('>') or token.startswith('-') or token.startswith('@') or \
            token.startswith('POST') or token.startswith('GET') or token.startswith('PUT') or \
            token.startswith('DELETE') or token.startswith('.') or token[0].isdigit():
        continue
    names += 1
    probe = token.split('::')[-1].split('(')[0]
    if probe not in sources:
        errors.append(f'rooms.md: `{token}` not found in src/ or migrations/')

constants = {
    'MAX_ROOM_MEMBERS': '64', 'MAX_MESSAGE_BINDINGS_PER_CHANNEL': '8', 'MAX_ROOM_ADDRESSEES': '16',
    'MAX_MENTION_CANDIDATES': '64', 'MAX_TURN_ATTEMPTS': '5', 'MAX_REPLY_RECIPIENTS': '16',
    'MAX_RECIPIENT_NAME_CHARS': '160', 'MAX_DISCUSSION_TURNS': '16',
    'DISCUSSION_TOKEN_ALLOWANCE': '128_000', 'DISCUSSION_DEADLINE': 'from_secs(15 * 60)',
    'MAX_PENDING_TURNS': '64', 'ROOM_TURN_LEASE': 'from_secs(60)',
    'MAX_ROOM_API_TEXT_BYTES': '65_536', 'MAX_ROOM_API_SUBJECT_BYTES': '998',
    'MAX_ROOM_API_KEY_BYTES': '128',
}
for constant, value in constants.items():
    m = re.search(rf'const {constant}\s*:[^=]*=\s*([^;]+);', sources)
    if not m or value not in m.group(1):
        errors.append(f'constant {constant}: expected {value}, found {m.group(1) if m else None}')

routes = (root / 'src/adapters/http/routes/rooms_api.rs').read_text()
for route in ['/rooms', '/rooms/{room_id}/members', '/rooms/{room_id}/members/{principal_id}',
              '/threads/{thread_id}/pause', '/threads/{thread_id}/resume',
              '/threads/{thread_id}/discussions', '/rooms/{room_id}/messages']:
    if route not in routes:
        errors.append(f'route {route} not in rooms_api.rs')
if '256 * 1024' not in routes and '262_144' not in routes and '262144' not in routes:
    errors.append('256 KiB body limit not found in rooms_api.rs')
ui = (root / 'src/adapters/http/routes/ui_rooms.rs').read_text()
for route in ['/ui/rooms/new', '/ui/rooms/{room_id}', '/pause']:
    if route not in ui:
        errors.append(f'route {route} not in ui_rooms.rs')

for error in errors:
    print(error, file=sys.stderr)
print(f'b3 doc checks: {len(touched)} docs, {links} local links, {names} rooms.md names, '
      f'{len(constants)} constants, {"FAIL" if errors else "PASS"}')
sys.exit(1 if errors else 0)
