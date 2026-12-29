#!/bin/sh
set -eu

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
APPLICATIONS_DIR=${MATCHA_APPLICATIONS_DIR:-"$HOME/Applications"}
OK=1

pass() {
    printf '  ✓ %s\n' "$1"
}

fail() {
    printf '  ✗ %s\n' "$1"
    OK=0
}

printf 'Matcha install check\n'

if [ "$(uname -s)" = "Darwin" ]; then
    mac_version=$(sw_vers -productVersion)
    mac_major=${mac_version%%.*}
    case "$mac_major" in
        ''|*[!0-9]*) fail "Could not read the macOS version ($mac_version)" ;;
        *)
            if [ "$mac_major" -ge 13 ]; then
                pass "macOS $mac_version"
            else
                fail "macOS 13 or later is required (found $mac_version)"
            fi
            ;;
    esac
else
    fail "Matcha requires macOS"
fi

if command -v cargo >/dev/null 2>&1 && command -v rustc >/dev/null 2>&1; then
    rust_host=$(rustc -vV | sed -n 's/^host: //p')
    case "$rust_host" in
        *-apple-darwin)
            pass "Rust and Cargo ($rust_host)"
            ;;
        *)
            fail "Rust must target macOS; detected ${rust_host:-unknown}"
            ;;
    esac
else
    fail "Rust and Cargo are required. Install Rust from https://rustup.rs and rerun this check."
fi

if command -v xcrun >/dev/null 2>&1 && xcrun --find clang >/dev/null 2>&1; then
    pass "Xcode command-line tools"
else
    fail "Xcode command-line tools are required. Run: xcode-select --install"
fi

if [ -f "$ROOT_DIR/Cargo.toml" ] && [ -f "$ROOT_DIR/Cargo.lock" ] \
    && [ -x "$ROOT_DIR/scripts/build-macos-app.sh" ]; then
    pass "Local Matcha source and build script"
else
    fail "Run this installer from a complete Matcha Git checkout"
fi

if [ -d "$APPLICATIONS_DIR" ]; then
    if [ -w "$APPLICATIONS_DIR" ]; then
        pass "Install folder is writable ($APPLICATIONS_DIR)"
    else
        fail "Install folder is not writable ($APPLICATIONS_DIR)"
    fi
elif [ -w "$HOME" ]; then
    pass "Can create install folder ($APPLICATIONS_DIR)"
else
    fail "Cannot create install folder under $HOME"
fi

if [ "$OK" -eq 1 ]; then
    printf 'Ready to install Matcha.\n'
else
    printf 'Fix the items above before installing.\n' >&2
    exit 1
fi
