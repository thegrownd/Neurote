#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

MODE="${1:-auto}"

echo "============================================================"
echo "   NEUROUTE v1.1.0 — Intelligent AI Model Router & Gateway  "
echo "============================================================"

mkdir -p .local
if [ ! -f .local/dev-master.key ]; then
  openssl rand -base64 32 > .local/dev-master.key
  chmod 600 .local/dev-master.key
  echo "[OK] Generated local 32-byte master key at .local/dev-master.key"
fi

if [ ! -f .env ]; then
  cat > .env <<'EOF'
NEUROUTE_ENV=development
NEUROUTE_HOST=127.0.0.1
NEUROUTE_PORT=8080
DATABASE_URL=postgres://neuroute:neuroute_dev_password@127.0.0.1:5432/neuroute
NEUROUTE_LOG_LEVEL=info
NEUROUTE_MASTER_KEY_FILE=.local/dev-master.key
NEUROUTE_SSRF_ALLOW_HTTP=true
NEUROUTE_SSRF_ALLOW_PRIVATE_NETWORKS=true
NEUROUTE_DASHBOARD_DIR=apps/dashboard/dist
EOF
  echo "[OK] Created default local .env (first-run admin setup happens inside the UI)"
fi

open_browser() {
  local url="$1"
  if command -v xdg-open >/dev/null 2>&1; then
    xdg-open "$url" >/dev/null 2>&1 &
  elif command -v open >/dev/null 2>&1; then
    open "$url" >/dev/null 2>&1 &
  fi
}

wait_ready() {
  local url="$1"
  local max_tries="${2:-90}"
  for ((i=1; i<=max_tries; i++)); do
    if curl -fsS "$url" 2>/dev/null | grep -q '"status":"ready"'; then
      return 0
    fi
    sleep 1
  done
  return 1
}

if [ "$MODE" = "docker" ] || { [ "$MODE" = "auto" ] && command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; }; then
  echo "[INFO] Starting NEUROUTE stack with Docker Compose..."
  docker compose -f docker-compose.yml up -d --build
  echo "[INFO] Waiting for http://127.0.0.1:8080/ready ..."
  wait_ready "http://127.0.0.1:8080/ready" 120
  echo "[READY] NEUROUTE Gateway:   http://127.0.0.1:8080/v1"
  echo "[READY] NEUROUTE Dashboard: http://127.0.0.1:3000"
  open_browser "http://127.0.0.1:3000"
  exit 0
fi

echo "[INFO] Starting NEUROUTE in Single-Port Local App Mode..."
if [ ! -f apps/dashboard/dist/index.html ]; then
  (cd apps/dashboard && ([ -d node_modules ] || npm ci) && npm run build)
fi

export NEUROUTE_DASHBOARD_DIR="$REPO_ROOT/apps/dashboard/dist"
if [ -x target/release/neuroute-server ]; then
  BIN="target/release/neuroute-server"
elif [ -x target/debug/neuroute-server ]; then
  BIN="target/debug/neuroute-server"
else
  cargo build --bin neuroute-server
  BIN="target/debug/neuroute-server"
fi

"$BIN" &
SERVER_PID=$!
trap 'kill "$SERVER_PID" 2>/dev/null || true' EXIT INT TERM

if wait_ready "http://127.0.0.1:8080/ready" 30; then
  echo "[READY] NEUROUTE App & API: http://127.0.0.1:8080"
  open_browser "http://127.0.0.1:8080"
  wait "$SERVER_PID"
else
  echo "[ERROR] Server failed to become ready. Ensure PostgreSQL is running." >&2
  exit 1
fi
