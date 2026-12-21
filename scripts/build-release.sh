#!/usr/bin/env bash
# Builds and packages verified NEUROUTE release artifacts on Linux/macOS (AC-051, NR-SRS-001 §16.2).

set -euo pipefail

VERSION="${1:-1.0.0}"
OUTPUT_ROOT="${NEUROUTE_RELEASE_DIR:-./dist/releases}"
RELEASE_TAG="v${VERSION}"
RELEASE_DIR="${OUTPUT_ROOT%/}/${RELEASE_TAG}"
OS_NAME="$(uname -s | tr '[:upper:]' '[:lower:]')"
ARCH_NAME="$(uname -m)"

rm -rf "$RELEASE_DIR"
mkdir -p "${RELEASE_DIR}/stage"

echo "[neuroute-release] Building neuroute-server (${RELEASE_TAG}, --release --locked)..."
cargo build --release --locked --bin neuroute-server

echo "[neuroute-release] Building Admin Dashboard (${RELEASE_TAG})..."
(cd apps/dashboard && npm ci && npm run build)

SERVER_STAGE="${RELEASE_DIR}/stage/neuroute-server-${RELEASE_TAG}-${OS_NAME}-${ARCH_NAME}"
mkdir -p "$SERVER_STAGE"
cp target/release/neuroute-server "$SERVER_STAGE/"
cp LICENSE CHANGELOG.md config/neuroute.example.toml "$SERVER_STAGE/"
cp -R migrations "$SERVER_STAGE/migrations"

tar -C "${RELEASE_DIR}/stage" -czf "${RELEASE_DIR}/neuroute-server-${RELEASE_TAG}-${OS_NAME}-${ARCH_NAME}.tar.gz" \
  "neuroute-server-${RELEASE_TAG}-${OS_NAME}-${ARCH_NAME}"
tar -C apps/dashboard/dist -czf "${RELEASE_DIR}/neuroute-dashboard-${RELEASE_TAG}-dist.tar.gz" .
cp docs/api/openapi.yaml "${RELEASE_DIR}/neuroute-openapi-${RELEASE_TAG}.yaml"

rm -rf "${RELEASE_DIR}/stage"

(
  cd "$RELEASE_DIR"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum neuroute-* > SHA256SUMS.txt
  else
    shasum -a 256 neuroute-* > SHA256SUMS.txt
  fi
)

echo "[neuroute-release] SUCCESS: release artifacts written to ${RELEASE_DIR}"
cat "${RELEASE_DIR}/SHA256SUMS.txt"
