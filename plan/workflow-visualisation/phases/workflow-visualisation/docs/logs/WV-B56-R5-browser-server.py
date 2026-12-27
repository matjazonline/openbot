from pathlib import Path
import base64
import os
import json
import secrets

base = Path('/tmp/wviz-01a2b1b4/b4-server')
workspace = Path('/Volumes/ssd1tb/dev/orca-workspaces/openbot/workflow-viz')
key_path = base / 'fixture-keys.json'
if not key_path.exists():
    with os.fdopen(os.open(key_path, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), 'w') as file:
        json.dump({
            'JWT_SECRET': secrets.token_hex(32),
            'AUTH_ATTEMPT_SECRET': secrets.token_hex(32),
            'CREDENTIAL_ENCRYPTION_KEYS': '1:' + base64.b64encode(secrets.token_bytes(32)).decode(),
        }, file)
vars = {
    **json.loads(key_path.read_text()),
    'PATH': '/opt/homebrew/bin:/usr/bin:/bin',
    'DATABASE_URL': f'postgresql://wviz_test@localhost:53614/{os.environ["WV_TRIAGE_DB"]}?host=/tmp/wviz-01a2b1b4/pg-socket',
    'CREDENTIAL_ENCRYPTION_ACTIVE_VERSION': '1',
    'APP_DOMAIN_NAME': '127.0.0.1:' + os.environ.get('WV_BROWSER_PORT', '53615'),
    'COOKIE_SECURE': 'false',
    'ALLOW_UNVERIFIED_EMAIL_WITHOUT_SMTP': 'true',
    'INCOMING_SMTP_ENABLED': 'false',
    'RUST_LOG': 'open_bots=info,sqlx=warn',
    'WORKFLOW_WORKER_SLOTS': '1',
    'KNOWLEDGE_MODEL_DIR': str(base / 'model'),
    'DYLD_INSERT_LIBRARIES': os.environ.get('WV_BIND_LIBRARY', str(base / 'local-bind.dylib')),
}
os.chdir(base)
os.execve(workspace / 'target/debug/open_bots.wv-b56-r5-focus', ['open_bots'], vars)
