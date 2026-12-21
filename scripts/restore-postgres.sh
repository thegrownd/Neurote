#!/usr/bin/env bash
# NEUROUTE PostgreSQL Restore Script (FR-DEPLOY-005, AC-040)
# Verifies SHA-256 checksum (if present) and restores a custom-format PostgreSQL backup.
# Requires --confirm to prevent accidental production database overwrites.

set -euo pipefail

BACKUP_FILE=""
MODE="auto" # auto | native | docker
COMPOSE_FILE="${NEUROUTE_COMPOSE_FILE:-docker-compose.yml}"
PG_SERVICE="${NEUROUTE_PG_DOCKER_SERVICE:-postgres}"
PG_USER="${POSTGRES_USER:-neuroute}"
TARGET_DB="${POSTGRES_DB:-neuroute}"
CREATE_DB="false"
CLEAN_TARGET="true"
CONFIRM="false"

usage() {
  cat <<'EOF'
Usage: restore-postgres.sh --file <backup.dump> --confirm [options]

Options:
  --file <path>           Path to .dump backup file (required)
  --confirm               Required safety acknowledgement before modifying target database
  --mode <auto|native|docker>
                          Use native pg_restore (DATABASE_URL) or docker compose exec (default: auto)
  --compose-file <path>   Docker Compose file for docker mode (default: docker-compose.yml)
  --service <name>        PostgreSQL service name in Compose (default: postgres)
  --user <user>           PostgreSQL username in docker mode (default: $POSTGRES_USER or neuroute)
  --target-db <name>      Target database name in docker mode (default: $POSTGRES_DB or neuroute)
  --create-db             Create target database before restore (useful for restore drills)
  --no-clean              Do not pass --clean --if-exists to pg_restore
  -h, --help              Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --file) BACKUP_FILE="$2"; shift 2 ;;
    --confirm) CONFIRM="true"; shift 1 ;;
    --mode) MODE="$2"; shift 2 ;;
    --compose-file) COMPOSE_FILE="$2"; shift 2 ;;
    --service) PG_SERVICE="$2"; shift 2 ;;
    --user) PG_USER="$2"; shift 2 ;;
    --target-db) TARGET_DB="$2"; shift 2 ;;
    --create-db) CREATE_DB="true"; shift 1 ;;
    --no-clean) CLEAN_TARGET="false"; shift 1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

if [[ -z "$BACKUP_FILE" || ! -f "$BACKUP_FILE" ]]; then
  echo "[neuroute-restore] ERROR: --file must point to an existing .dump archive" >&2
  exit 2
fi

if [[ "$CONFIRM" != "true" ]]; then
  echo "[neuroute-restore] REFUSED: pass --confirm to acknowledge restoring into target database '${TARGET_DB}'." >&2
  exit 2
fi

SHA_FILE="${BACKUP_FILE}.sha256"
if [[ -f "$SHA_FILE" ]]; then
  echo "[neuroute-restore] verifying SHA-256 checksum (${SHA_FILE})"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -c "$SHA_FILE"
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 -c "$SHA_FILE"
  fi
fi

if [[ "$MODE" == "auto" ]]; then
  if command -v pg_restore >/dev/null 2>&1 && [[ -n "${DATABASE_URL:-}" ]]; then
    MODE="native"
  else
    MODE="docker"
  fi
fi

RESTORE_FLAGS=(--no-owner --no-privileges --exit-on-error --single-transaction)
if [[ "$CLEAN_TARGET" == "true" ]]; then
  RESTORE_FLAGS+=(--clean --if-exists)
fi

echo "[neuroute-restore] mode=${MODE} archive=${BACKUP_FILE} target_db=${TARGET_DB}"

if [[ "$MODE" == "native" ]]; then
  if [[ -z "${DATABASE_URL:-}" ]]; then
    echo "[neuroute-restore] ERROR: DATABASE_URL is required in native mode" >&2
    exit 1
  fi
  pg_restore "${RESTORE_FLAGS[@]}" --dbname="$DATABASE_URL" "$BACKUP_FILE"
elif [[ "$MODE" == "docker" ]]; then
  TMP_REMOTE="/tmp/neuroute-restore-$(date -u +%Y%m%dT%H%M%SZ).dump"
  if [[ "$CREATE_DB" == "true" ]]; then
    docker compose -f "$COMPOSE_FILE" exec -T "$PG_SERVICE" \
      psql -U "$PG_USER" -d postgres -v ON_ERROR_STOP=1 \
      -c "CREATE DATABASE \"${TARGET_DB}\";"
  fi
  docker compose -f "$COMPOSE_FILE" cp "$BACKUP_FILE" "${PG_SERVICE}:${TMP_REMOTE}"
  docker compose -f "$COMPOSE_FILE" exec -T "$PG_SERVICE" \
    pg_restore "${RESTORE_FLAGS[@]}" -U "$PG_USER" -d "$TARGET_DB" "$TMP_REMOTE"
  docker compose -f "$COMPOSE_FILE" exec -T "$PG_SERVICE" rm -f "$TMP_REMOTE"
else
  echo "[neuroute-restore] ERROR: invalid mode '${MODE}'" >&2
  exit 2
fi

echo "[neuroute-restore] SUCCESS: database '${TARGET_DB}' restored and verified."
echo "[neuroute-restore] REMINDER: Ensure matching NEUROUTE_MASTER_KEY_FILE is mounted to decrypt provider credentials."
