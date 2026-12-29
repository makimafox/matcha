# Matcha

Matcha is a small macOS utility that keeps your Mac awake during a session. It provides a main window and a menu bar control for starting and ending sessions.

## Features

- First-launch onboarding with Terms of Service acceptance.
- Start an indefinite session or choose a duration from 15 minutes to 8 hours.
- Keep the display awake during a session, or let macOS dim and sleep the display normally.
- Dim supported displays during a session and restore their brightness when it ends.
- Start sessions automatically when selected processes run or network interfaces come up.
- Schedule a one-time session to start in 5 minutes, 15 minutes, 30 minutes, or an hour. Matcha must be running and the Mac awake when it is due.
- Set a battery cutoff or require AC power for sessions.
- Pause sessions while macOS reports serious or critical thermal pressure, then resume after cooldown.
- View recent activity in the Logs page. History is saved between launches.
- Reopen the main window from the Dock after closing it.
- Start and stop keep-awake sessions from the command line.
- Detect Codex, Claude Code, OpenCode, and Pi during onboarding and offer to install the Matcha skill globally.

## Requirements

- macOS 13 or later
- Rust with the `aarch64-apple-darwin` or `x86_64-apple-darwin` target for your Mac

## Build and run

Install directly from the latest GitHub source:

```sh
/bin/bash -c "$(curl -fsSL https://raw.githubusercontent.com/makimafox/matcha/main/scripts/install.sh)"
```

This downloads a shallow checkout into a temporary folder, runs the install doctor, builds Matcha, and installs it to `~/Applications/Matcha.app`. The temporary source folder is removed when installation finishes.

To install the current local Git checkout instead:

```sh
scripts/doctor.sh
scripts/install-local.sh
```

The installer runs the doctor check automatically, builds the app, and copies it to `~/Applications/Matcha.app`. If Rust or macOS build tools are missing, the doctor prints the commands needed to install them. Install Git through Xcode command-line tools if it is missing. To use another Applications folder, set `MATCHA_APPLICATIONS_DIR` before running the installer. Set `MATCHA_REPOSITORY_REF` to choose a branch or tag, or `MATCHA_REPOSITORY_URL` to use another Git repository.

## Command line

The repository includes an agent usage skill at [`.agents/skills/matcha-cli/SKILL.md`](.agents/skills/matcha-cli/SKILL.md).

The installer places a `matcha` symlink in a writable `PATH` directory, checking `~/.local/bin`, `~/bin`, `/opt/homebrew/bin`, and `/usr/local/bin`. If none is available, it uses `~/.local/bin` and adds that folder to the login shell's startup config. Open a new terminal after that fallback, then use:

```sh
matcha                         # show help
matcha start                  # use the duration saved in Matcha settings
matcha start --duration 30m   # run for 30 minutes
matcha quit                   # close the GUI app; CLI sessions continue
matcha status
matcha stop
matcha reset                   # reset saved settings; asks for confirmation
matcha restart
matcha help start             # show command-specific help
matcha config show
matcha config set require_ac true
matcha config add process Safari
matcha config add interface tailscale0 --disabled
matcha schedule in 15m --duration 1h
matcha schedule cancel
```

`matcha`, `matcha --help`, and `matcha help` show the full command reference. Every command accepts `--help` for its options. Durations accept seconds (`900s`), minutes (`30m`), and hours (`2h`).

`matcha config show` displays every saved setting and trigger. `config set` supports `keep_display_awake`, `dim_display_instead_of_sleep`, `duration`, `battery_cutoff`, `require_ac`, `max_log_size_bytes`, `thermal_protection`, and `schedule_duration`. Use `off` or `indefinite` for session duration and `off` for the battery cutoff. Boolean settings accept `true`/`false`, `on`/`off`, `yes`/`no`, or `1`/`0`. Configure process and network triggers with `config add`, `remove`, `enable`, and `disable`. Terms acceptance stays in onboarding.

CLI configuration changes are saved immediately. Run `matcha restart` to gracefully relaunch the app and reload them. `matcha reset` and `matcha config reset` both restore saved preferences, triggers, and schedules to defaults while preserving Terms acceptance, activity history, and active sessions. They ask for confirmation in a terminal; add `--confirm` for non-interactive use. After scheduling from the CLI, restart Matcha and keep it running with the Mac awake until the due time. CLI sessions are managed separately from sessions started in the app; `matcha status` reports CLI sessions.

Run the development build from the repository:

```sh
cargo run
```

Build a release app bundle:

```sh
scripts/build-macos-app.sh
```

The bundle is written to `target/Matcha.app` by default. To choose another location, pass it as the first argument:

```sh
scripts/build-macos-app.sh /path/to/Matcha.app
```

## Settings and data

Matcha stores its configuration and activity history in `~/.matcha/`:

- `config.toml` stores session, battery, trigger, and log settings.
- `events.jsonl` stores categorized activity history with full timestamps and details as one JSON record per line.
- `active_session.json` tracks a temporary system sleep override used by clamshell mode.
- `display_brightness.json` lets Matcha restore brightness after an unexpected app exit on the current boot.

The Terms of Service version accepted during onboarding is saved in `config.toml`. Matcha shows onboarding again when the terms version changes.

Onboarding has two pages: Terms of Service, then Agent skills. The second page lists Codex, Claude Code, OpenCode, and Pi, marks whether each CLI is detected, and enables a global skill install button only for detected harnesses. Matcha copies the skill only when you press its button.

The default log size limit is 1 MiB. Matcha trims older complete entries when the file reaches the configured limit. To change the limit, add or edit this value in `~/.matcha/config.toml`:

```toml
max_log_size_bytes = 1048576
```

The minimum effective limit is 1024 bytes. Existing configuration files that omit this key use the default.

Clamshell mode changes macOS's system-wide sleep setting and requires administrator authorization. Matcha records the prior setting and restores it when the session ends or the app quits. It also checks for an orphaned override at startup.

## License

Matcha is licensed under the MIT License. See [LICENSE](LICENSE).
