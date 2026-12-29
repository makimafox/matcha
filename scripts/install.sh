#!/bin/sh
set -eu

REPOSITORY_URL=${MATCHA_REPOSITORY_URL:-https://github.com/makimafox/matcha.git}
REPOSITORY_REF=${MATCHA_REPOSITORY_REF:-main}

if ! command -v git >/dev/null 2>&1; then
    printf 'Git is required to download Matcha. Install Xcode command-line tools with: xcode-select --install\n' >&2
    exit 1
fi

TEMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/matcha-source.XXXXXX")
cleanup() {
    rm -rf "$TEMP_DIR"
}
trap cleanup EXIT HUP INT TERM

CHECKOUT_DIR="$TEMP_DIR/matcha"
printf 'Downloading Matcha (%s)...\n' "$REPOSITORY_REF"
git clone --depth 1 --branch "$REPOSITORY_REF" "$REPOSITORY_URL" "$CHECKOUT_DIR"

cd "$CHECKOUT_DIR"
scripts/install-local.sh
