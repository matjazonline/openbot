---
name: init-local-dev-server
description: "Start the OpenBot app locally for manual testing in a fresh worktree: create a dev .env with generated secrets and its own Postgres database, prepare the knowledge model, build offline, launch the server in the background, smoke-check it, and stop it. Use when asked to start, run, or stop the app locally."
---

# Init local dev server

Launches the real server (`target/debug/open_bots`) from the current worktree. The HTTP port
is fixed at **3001** (`src/main.rs`, `TcpListener::bind("0.0.0.0:3001")`) and incoming SMTP is
on **2525**, so only one server can run on this machine at a time.

Run every step from the worktree root. `$J` is a scratch dir for the PID and log; use
`$CLAUDE_JOB_DIR/tmp` when it is set, otherwise the session scratchpad.

## 0. Preflight

```bash
df -h /System/Volumes/Data | tail -1          # a debug build needs several GB free; stop and tell the user under ~10 GB
pg_isready -h localhost -p 5432               # Homebrew Postgres 18; README "Database Setup" starts it
lsof -iTCP:3001 -iTCP:2525 -sTCP:LISTEN -P    # must be empty; another worktree's server holds the ports otherwise
```

If the ports are taken, ask the user before stopping the other server.

## 1. `.env` (skip if `.env` already exists — never overwrite it)

`.env` is gitignored. Database name: `open_bots_<worktree dir name>` (dashes → underscores).

```bash
DB=open_bots_$(basename "$PWD" | tr -- '-.' '__')
createdb -h localhost "$DB"
sed -e "s#^DATABASE_URL=.*#DATABASE_URL=postgres://$(whoami)@localhost:5432/$DB#" \
 -e "s#^JWT_SECRET=.*#JWT_SECRET=$(openssl rand -base64 48 | tr -d '\n')#" \
 -e "s#^AUTH_ATTEMPT_SECRET=.*#AUTH_ATTEMPT_SECRET=$(openssl rand -base64 48 | tr -d '\n')#" \
 -e "s#^CREDENTIAL_ENCRYPTION_KEYS=.*#CREDENTIAL_ENCRYPTION_KEYS=1:$(openssl rand -base64 32 | tr -d '\n')#" \
 -e "s#^APP_DOMAIN_NAME=.*#APP_DOMAIN_NAME=localhost:3001#" \
 -e "s#^CORS_ALLOWED_ORIGINS=.*#CORS_ALLOWED_ORIGINS=http://localhost:3001#" \
 -e "s#^ALLOW_UNVERIFIED_EMAIL_WITHOUT_SMTP=.*#ALLOW_UNVERIFIED_EMAIL_WITHOUT_SMTP=true#" \
 -e "s#^SMTP_HOST=.*#SMTP_HOST=#" \
 .env.example > .env
echo "KNOWLEDGE_MODEL_DIR=./target/knowledge-model" >> .env
```

Why these values:
- `SMTP_HOST` empty + `ALLOW_UNVERIFIED_EMAIL_WITHOUT_SMTP=true`: password sign-up works
  without a mail relay. Addresses stay unverified, so email-based invites, restricted channels
  and operator privileges are unavailable — tell the user.
- `KNOWLEDGE_MODEL_DIR`: without it startup looks in `/app/models/...` (the production image
  path) and exits with "Knowledge artifact missing or invalid".
- The schema is created by the server's embedded migrations on first start. If the database
  already holds an older migration history, reset it (`scripts/reset-db.sh`, asks first) — the
  repo does not migrate old data.

## 2. Knowledge model (once per worktree, ~500 MB, network)

```bash
[ -f target/knowledge-model/onnx/model.onnx ] || python3 scripts/prepare-knowledge-model.py
```

## 3. Build

```bash
SQLX_OFFLINE=true cargo build --bin open_bots 2>&1 | tail -5
```

`SQLX_OFFLINE` uses the committed `.sqlx` metadata, so the build does not need the database.
Incremental from an existing `target/` takes a few minutes; a cold build is much longer and
much larger on disk.

## 4. Launch and smoke-check

```bash
nohup ./target/debug/open_bots > "$J/server.log" 2>&1 & echo $! > "$J/server.pid"
for i in $(seq 1 90); do
  c=$(curl -s -o /dev/null -w "%{http_code}" http://localhost:3001/); [ "$c" != 000 ] && break
  kill -0 "$(cat "$J/server.pid")" 2>/dev/null || break; sleep 1
done
curl -s -o /dev/null -w "/ -> %{http_code} %{redirect_url}\n" http://localhost:3001/
curl -s http://localhost:3001/login | grep -oE "<title>[^<]*</title>"
grep -E "ERROR|^Error|listening" "$J/server.log" | tail -8
```

Healthy: `/ -> 303 http://localhost:3001/login`, title `Login - Mail Agents`, and log lines
`Backend listening at 0.0.0.0:3001` and `Incoming SMTP server listening on 0.0.0.0:2525`.
If the process exited, the cause is at the end of `$J/server.log`.

Report the URL, PID file, log path, and the stop command.

## 5. Stop

```bash
kill "$(cat "$J/server.pid")"; sleep 2
lsof -iTCP:3001 -iTCP:2525 -sTCP:LISTEN -P    # should print nothing
```

Leave the database and `.env` in place for the next run unless the user asks to remove them
(`dropdb -h localhost "$DB"`).
