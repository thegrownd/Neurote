#!/usr/bin/env bash
# NEUROUTE PostgreSQL Backup Script (FR-DEPLOY-005, AC-040)
# Produces a compressed PostgreSQL custom-format dump (.dump) plus SHA-256 checksum (.dump.sha256).
# Never logs DATABASE_URL or database passwords.

set -euo pipefail

OUTPUT_DIR="${NEUROUTE_BACKUP_DIR:-./backups}"
MODE="auto" # auto | native | docker
COMPOSE_FILE="${NEUROUTE_COMPOSE_FILE:-docker-compose.yml}"
PG_SERVICE="${NEUROUTE_PG_DOCKER_SERVICE:-postgres}"
PG_USER="${POSTGRES_USER:-neuroute}"
PG_DB="${POSTGRES_DB:-neuroute}"

usage() {
  cat <<'EOF'
Usage: backup-postgres.sh [options]

Options:
  --output-dir <dir>      Directory for backup archives (default: ./backups)
  --mode <auto|native|docker>
                          Use native pg_dump (DATABASE_URL) or docker compose exec (default: auto)
  --compose-file <path>   Docker Compose file for docker mode (default: docker-compose.yml)
  --service <name>        PostgreSQL service name in Compose (default: postgres)
  --user <user>           PostgreSQL username in docker mode (default: $POSTGRES_USER or neuroute)
  --db <name>             PostgreSQL database name in docker mode (default: $POSTGRES_DB or neuroute)
  -h, --help              Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --output-dir) OUTPUT_DIR="$2"; shift 2 ;;
    --mode) MODE="$2"; shift 2 ;;
    --compose-file) COMPOSE_FILE="$2"; shift 2 ;;
    --service) PG_SERVICE="$2"; shift 2 ;;
    --user) PG_USER="$2"; shift 2 ;;
    --db) PG_DB="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage >&2; exit 2 ;;
  esac
done

mkdir -p "$OUTPUT_DIR"
TIMESTAMP="$(date -u +%Y%m%dT%H%M%SZ)"
DUMP_FILE="${OUTPUT_DIR%/}/neuroute-${PG_DB}-${TIMESTAMP}.dump"
SHA_FILE="${DUMP_FILE}.sha256"

if [[ "$MODE" == "auto" ]]; then
  if command -v pg_dump >/dev/null 2>&1 && [[ -n "${DATABASE_URL:-}" ]]; then
    MODE="native"
  else
    MODE="docker"
  fi
fi

echo "[neuroute-backup] mode=${MODE} target=${DUMP_FILE}"

if [[ "$MODE" == "native" ]]; then
  if [[ -z "${DATABASE_URL:-}" ]]; then
    echo "[neuroute-backup] ERROR: DATABASE_URL is required in native mode" >&2
    exit 1
  fi
  pg_dump --format=custom --compress=6 --no-owner --no-privileges \
    --dbname="$DATABASE_URL" --file="$DUMP_FILE"
  if command -v pg_restore >/dev/null 2>&1; then
    pg_restore --list "$DUMP_FILE" >/dev/null
  fi
elif [[ "$MODE" == "docker" ]]; then
  TMP_REMOTE="/tmp/neuroute-backup-${TIMESTAMP}.dump"
  docker compose -f "$COMPOSE_FILE" exec -T "$PG_SERVICE" \
    pg_dump --format=custom --compress=6 --no-owner --no-privileges \
    -U "$PG_USER" -d "$PG_DB" -f "$TMP_REMOTE"
  docker compose -f "$COMPOSE_FILE" exec -T "$PG_SERVICE" \
    pg_restore --list "$TMP_REMOTE" >/dev/null
  docker compose -f "$COMPOSE_FILE" cp "${PG_SERVICE}:${TMP_REMOTE}" "$DUMP_FILE"
  docker compose -f "$COMPOSE_FILE" exec -T "$PG_SERVICE" rm -f "$TMP_REMOTE"
else
  echo "[neuroute-backup] ERROR: invalid mode '${MODE}' (expected auto, native, or docker)" >&2
  exit 2
fi

if [[ ! -s "$DUMP_FILE" ]]; then
  echo "[neuroute-backup] ERROR: generated backup file is empty" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  sha256sum "$DUMP_FILE" > "$SHA_FILE"
elif command -v shasum >/dev/null 2>&1; then
  shasum -a 256 "$DUMP_FILE" > "$SHA_FILE"
else
  echo "[neuroute-backup] WARNING: sha256sum/shasum not found; skipping checksum file" >&2
fi

echo "[neuroute-backup] SUCCESS: backup written to ${DUMP_FILE}"
echo "[neuroute-backup] REMINDER: Back up NEUROUTE_MASTER_KEY_FILE separately in your secret manager."
