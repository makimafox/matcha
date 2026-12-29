#!/bin/sh
set -eu

ROOT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$ROOT_DIR"

scripts/doctor.sh

APPLICATIONS_DIR=${MATCHA_APPLICATIONS_DIR:-"$HOME/Applications"}
APP_PATH="$APPLICATIONS_DIR/Matcha.app"
TEMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/matcha-install.XXXXXX")
BACKUP_PATH="$TEMP_DIR/Matcha.previous.app"

cleanup() {
    rm -rf "$TEMP_DIR"
}
trap cleanup EXIT HUP INT TERM

scripts/build-macos-app.sh "$TEMP_DIR/Matcha.app"
mkdir -p "$APPLICATIONS_DIR"

if [ -e "$APP_PATH" ]; then
    mv "$APP_PATH" "$BACKUP_PATH"
fi

if ! ditto "$TEMP_DIR/Matcha.app" "$APP_PATH"; then
    if [ -e "$BACKUP_PATH" ]; then
        mv "$BACKUP_PATH" "$APP_PATH"
    fi
    exit 1
fi

printf 'Installed %s\n' "$APP_PATH"
printf 'Launch with: open -a "%s"\n' "$APP_PATH"

APP_EXECUTABLE="$APP_PATH/Contents/MacOS/Matcha"
CLI_DIR=
for PATH_ENTRY in "$HOME/.local/bin" "$HOME/bin" /opt/homebrew/bin /usr/local/bin; do
    case ":${PATH:-}:" in
        *":$PATH_ENTRY:"*) ;;
        *) continue ;;
    esac
    if [ -d "$PATH_ENTRY" ] && [ -w "$PATH_ENTRY" ]; then
        CANDIDATE="$PATH_ENTRY/matcha"
        if [ ! -e "$CANDIDATE" ] && [ ! -L "$CANDIDATE" ]; then
            CLI_DIR=$PATH_ENTRY
            break
        elif [ -L "$CANDIDATE" ] && [ "$(readlink "$CANDIDATE")" = "$APP_EXECUTABLE" ]; then
            CLI_DIR=$PATH_ENTRY
            break
        fi
    fi
done

if [ -z "$CLI_DIR" ]; then
    CLI_DIR="$HOME/.local/bin"
    mkdir -p "$CLI_DIR"
    case "$(basename "${SHELL:-/bin/zsh}")" in
        zsh)
            SHELL_CONFIG="$HOME/.zprofile"
            PATH_LINE='export PATH="$HOME/.local/bin:$PATH"'
            ;;
        bash)
            SHELL_CONFIG="$HOME/.bash_profile"
            PATH_LINE='export PATH="$HOME/.local/bin:$PATH"'
            ;;
        fish)
            SHELL_CONFIG="$HOME/.config/fish/config.fish"
            PATH_LINE='fish_add_path --path "$HOME/.local/bin"'
            mkdir -p "$(dirname "$SHELL_CONFIG")"
            ;;
        *)
            SHELL_CONFIG="$HOME/.profile"
            PATH_LINE='export PATH="$HOME/.local/bin:$PATH"'
            ;;
    esac
    if ! { [ -f "$SHELL_CONFIG" ] && grep -Fqx "$PATH_LINE" "$SHELL_CONFIG"; }; then
        printf '\n%s\n' "$PATH_LINE" >> "$SHELL_CONFIG"
    fi
    printf 'Added %s to %s; open a new terminal to use the command.\n' "$CLI_DIR" "$SHELL_CONFIG"
fi

CLI_PATH="$CLI_DIR/matcha"
if [ ! -e "$CLI_PATH" ] && [ ! -L "$CLI_PATH" ]; then
    ln -s "$APP_EXECUTABLE" "$CLI_PATH"
    printf 'CLI command installed: %s\n' "$CLI_PATH"
else
    printf 'CLI command already exists: %s\n' "$CLI_PATH"
fi
