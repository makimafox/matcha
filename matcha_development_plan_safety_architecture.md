Matcha — Development Plan & macOS Safety Architecture

A phased development roadmap and safety architecture for Matcha, a Rust + GPUI macOS utility for preventing sleep (including Clamshell / Closed-Display Mode) while running background agents like codex, Zed, and Tailscale.

1. Development Plan

Phase 1: Core Engine & Menu Bar MVP

Set up the Rust + GPUI workspace with a clean separation between UI (src/ui/) and platform power control (src/power/).

Implement IOKit Power Assertions (IOPMAssertionCreateWithName) for PreventUserIdleSystemSleep and PreventUserIdleDisplaySleep (no sudo needed).

Add Menu Bar icon & Popover (NSStatusBar / tray-icon) showing Idle, Active, and Clamshell states with quick duration presets (∞, 30m, 2h, 8h).

Implement the basic pmset -a disablesleep 1/0 toggle with explicit admin authorization via osascript (or a temporary prompt) before moving to a privileged helper.

Phase 2: Triggers & Process Watcher

Build a lightweight background polling loop (every 3–5 seconds) that checks:

GUI Apps: via NSWorkspace / bundle IDs (e.g., Tailscale, Zed).

CLI Processes: via sysinfo crate or pgrep matching names (e.g., codex).

Network Interfaces: checking active utun interfaces for Tailscale.

Persist trigger rules and user preferences in ~/.matcha/config.toml.

Connect trigger events to GPUI state so active PIDs appear live in the Popover and Settings window.

Phase 3: Safety Guardrails & Privileged Helper

Replace ad-hoc osascript prompts with a signed SMAppService / launchd Privileged Helper (or a narrowly scoped sudoers rule for local/open-source installs) so toggling clamshell mode doesn't repeatedly ask for a password.

Implement the Battery Cutoff monitor (AC vs. battery state via IOPSCopyPowerSourcesInfo), Thermal State listener (NSProcessInfo.thermalState), and Dim Display to 0% toggle.

Add a Reset to macOS Default Settings button in the Settings window (under Safety & Guardrails and/or General) as a one-click panic button to immediately restore macOS power settings.

Add Launch at Login (SMAppService) and global hotkey support.

Phase 4: CLI Companion & Polish

Add a local Unix domain socket (~/.matcha/matcha.sock) so a matcha run --clamshell <cmd> CLI wrapper can register itself with the Menu Bar app.

Add the Session Log view (start time, trigger source, exit reason).

2. Safety Architecture for macOS System Settings

Because pmset -a disablesleep 1 overrides macOS's hardware lid-close protection, leaving it stuck at 1 can cause a laptop to overheat inside a bag or drain its battery completely. Treat disablesleep as a leased state, never a permanent toggle.

One-Click Reset to macOS Default Settings

Provide an explicit Reset to macOS Default Settings button in the UI (plus a matcha reset CLI command) that requires a brief confirmation prompt and executes:

Releases all active IOKit Power Assertions held by Matcha.

Runs pmset -a disablesleep 0 (and verifies pmset -g | grep SleepDisabled returns 0).

Restores the saved pre-session display brightness if dimmed.

Clears ~/.matcha/active_session.json and logs the manual reset event.

(Optional toggle in confirmation dialog) Restores all pmset flags to factory macOS defaults via sudo pmset restoredefaults.

Crash & Exit Recovery (Fail-Safe Revert)

Write-ahead lockfile: Before setting disablesleep 1, write a state file (~/.matcha/active_session.json containing the original pmset value and PID) to disk.

Graceful shutdown: Intercept SIGTERM, SIGINT, and the macOS app quit event to release IOKit assertions and run pmset -a disablesleep 0 before exiting.

Startup reconciliation: On every app launch, read pmset -g | grep SleepDisabled. If it is 1 and no active Matcha session exists (e.g., after a crash or kernel panic), immediately reset it to 0 and notify the user.

Watchdog heartbeat (Helper Tool): Have the main GUI app send a heartbeat to the privileged helper every 10 seconds. If the GUI dies unexpectedly and misses 3 heartbeats, the helper automatically restores disablesleep 0.

Least-Privilege Isolation

Never run the GPUI app as root. Keep the UI in standard user space and isolate only the pmset call inside the privileged helper (or scoped sudoers command).

Hardcode allowed commands: The helper should only accept discrete RPC actions (enable_clamshell, disable_clamshell, and restore_defaults), never arbitrary shell strings.

Hardware & Thermal Guardrails

AC Power gate: Default Allow Clamshell Mode to require AC power so unplugging automatically falls back to standard sleep behavior.

Battery floor: Poll battery percentage every 30 seconds when unplugged. If it drops below the user's threshold (default 20%), immediately revert disablesleep 0, release assertions, log the reason, and send a macOS notification.

Thermal circuit breaker: Monitor NSProcessInfo.thermalState (especially important on fanless MacBook Airs). If the state enters Serious or Critical, dim the display if awake, pause the clamshell override or notify the user immediately, and log the event.

Network & Display Restoration

Save the user's previous screen brightness before enabling Dim Display to 0% so it restores cleanly when the session ends or the lid is reopened.

Confirm pmset -g | grep SleepDisabled returns 0 after every revert call rather than assuming success.

3. Verification Checklist Before Overnight Use

Kill test: Start a Clamshell session, verify pmset -g | grep SleepDisabled returns 1, then run kill -9 <matcha-pid> and confirm your watchdog/relaunch resets it to 0.

Reset button test: Activate Clamshell + Dim Display, click Reset to macOS Default Settings, and verify assertions are released, brightness is restored, and pmset -g | grep SleepDisabled returns 0.

Unplug test: Set battery cutoff slightly below current charge (or simulate low battery), unplug AC power, and confirm the session reverts cleanly with a notification.

Lid test: With Allow Clamshell Mode enabled and AC plugged in, close the lid for 2 minutes while running tailscale ping from another device to verify the Mac stays reachable without sleeping.