---
name: matcha-cli
description: Operate Matcha on macOS through its terminal CLI, including sessions, saved settings, process and network triggers, and schedules.
---

# Matcha CLI

Use this skill when an agent needs to inspect or operate an installed Matcha app from the terminal.

## Find the command

Prefer `matcha` when it is on `PATH`. If it is unavailable but the app is installed, use the executable directly:

```sh
"$HOME/Applications/Matcha.app/Contents/MacOS/Matcha" help
```

Run `matcha` or `matcha help` for the current full help output. Use command help when details matter, such as `matcha config --help`.

## Session controls

- `matcha status` reports CLI-managed sessions only. It does not report a session started in the app.
- `matcha start` uses the duration saved in Matcha settings. `matcha start --duration 30m` overrides it for this session.
- `matcha quit` gracefully closes the GUI app but leaves CLI-managed sessions running. Use `matcha stop` when the session should end too.
- `matcha stop` ends a CLI-managed session. Check status first when the user asks about the current session.
- `matcha restart` gracefully relaunches the installed GUI app so it reloads saved settings. It does not stop a CLI-managed session.
- `matcha reset` and `matcha config reset` restore saved preferences, triggers, and schedules to defaults while preserving Terms acceptance, activity history, and active sessions. They ask for confirmation in a terminal; use `--confirm` for a non-interactive reset only when the user requested it. Run `matcha restart` to reload the reset settings in the GUI.
- Durations accept seconds (`900s`), minutes (`30m`), or hours (`2h`).
- Starting a session requires Terms of Service acceptance in the app. The CLI cannot accept terms.

Starting and stopping sessions affect the Mac's sleep behavior. Do these only when requested or clearly implied by the user's task.

## Saved settings

Inspect settings with `matcha config show` or `matcha config get KEY`. Changes are written to `~/.matcha/config.toml`.

Supported `config set` keys:

- `keep_display_awake` and `dim_display_instead_of_sleep`: booleans (`true`/`false`, `on`/`off`, `yes`/`no`, `1`/`0`)
- `duration`: duration or `indefinite`/`off`
- `battery_cutoff`: percentage or `off`
- `require_ac`: boolean
- `max_log_size_bytes`: integer of at least 1024
- `thermal_protection`: boolean
- `schedule_duration`: duration

Manage triggers with `matcha config add process NAME [--disabled]`, `matcha config add interface NAME [--disabled]`, `matcha config enable|disable process|interface NAME`, and `matcha config remove process|interface NAME`. Quote names that contain spaces.

Terms acceptance is read-only from the CLI. `scheduled_at_epoch` is managed with the schedule commands.

The GUI loads settings at launch. If it is already open when CLI settings change, restart Matcha to refresh the GUI state. CLI sessions are separate from GUI sessions.

## Schedules

- `matcha schedule in 15m [--duration 1h]` writes a one-time schedule.
- `matcha schedule cancel` clears it.
- After creating or changing a schedule through the CLI, restart Matcha. Keep Matcha running and the Mac awake until the schedule is due.

## Project changes

When changing Matcha CLI behavior in this repository, inspect `src/cli.rs`, `src/config.rs`, and the Command line section in `README.md`. Keep CLI help and README examples aligned. Run `cargo check --locked` after Rust changes. The local installer runs the doctor and exposes the command through a PATH symlink.
