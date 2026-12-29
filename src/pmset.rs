//! Clamshell (closed-display) control through `pmset`, built as a *leased
//! state* so a stuck `disablesleep 1` can never survive Matcha.
//!
//! `pmset -a disablesleep 1` removes the hardware lid-close sleep protection.
//! If that flag is ever left set — a crash, a force quit, a laptop sealed in
//! a bag — the Mac can overheat or drain its battery. Matcha therefore:
//!
//! - writes a lease file (`~/.matcha/active_session.json`) *before* raising
//!   the flag, recording the pre-session value and the owning PID;
//! - releases the lease and lowers the flag on graceful quit;
//! - reconciles at startup: a raised flag without a live lease is reset.
//!
//! Reading `pmset -g` needs no privileges; changing the flag does, so writes
//! go through `osascript … with administrator privileges` (macOS shows the
//! system password prompt — Matcha itself never runs as root).

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Write-ahead lease describing an active Matcha clamshell override.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Lease {
    /// The `SleepDisabled` value before Matcha touched it (normally 0).
    pub previous_value: u8,
    /// PID of the Matcha process that raised the flag.
    pub pid: u32,
    /// Unix epoch seconds when the lease was taken.
    pub started_at: u64,
}

fn matcha_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".matcha"))
}

fn lease_path() -> Option<PathBuf> {
    Some(matcha_dir()?.join("active_session.json"))
}

/// Read the on-disk lease, if one exists and parses.
pub fn read_lease() -> Option<Lease> {
    let path = lease_path()?;
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

/// Write the lease before raising the system flag (write-ahead ordering).
pub fn write_lease(lease: &Lease) -> Result<(), String> {
    let path = lease_path().ok_or("HOME is not set")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    }
    let text = serde_json::to_string_pretty(lease).map_err(|error| error.to_string())?;
    std::fs::write(path, text).map_err(|error| error.to_string())
}

/// Remove the lease file; a missing file is not an error.
pub fn clear_lease() {
    if let Some(path) = lease_path() {
        let _ = std::fs::remove_file(path);
    }
}

/// Current system-wide `SleepDisabled` flag, parsed from `pmset -g`.
/// Read-only and unprivileged; `None` when pmset is unavailable.
pub fn sleep_disabled() -> Option<u8> {
    let output = Command::new("pmset").arg("-g").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        if let (Some(key), Some(value)) = (fields.next(), fields.next()) {
            if key == "SleepDisabled" {
                return value.parse().ok();
            }
        }
    }
    None
}

/// Raise or lower the system-wide sleep-disable flag. Requires admin rights;
/// macOS shows its own password prompt. User cancellation surfaces as an Err.
pub fn set_sleep_disabled(enabled: bool) -> Result<(), String> {
    run_privileged(&format!(
        "pmset -a disablesleep {}",
        if enabled { 1 } else { 0 }
    ))
}

/// [`set_sleep_disabled`] bounded by `timeout`, executed on a worker thread
/// so callers (thermal breaker, quit handler) never hang on the password
/// prompt. Returns `false` on failure, cancellation, or timeout.
pub fn try_set_sleep_disabled(enabled: bool, timeout: Duration) -> bool {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(set_sleep_disabled(enabled));
    });
    matches!(receiver.recv_timeout(timeout), Ok(Ok(())))
}

/// Show a macOS user notification (unprivileged, fire-and-forget).
pub fn notify(title: &str, message: &str) {
    let escape = |text: &str| text.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        escape(message),
        escape(title)
    );
    let _ = Command::new("osascript").arg("-e").arg(script).output();
}

/// Fail-safe startup reconciliation: if the sleep-disable flag is raised
/// without a live Matcha lease (crash, force quit, leftover manual change),
/// lower it again. Returns a human-readable outcome for the session log.
pub fn reconcile_on_startup() -> Option<String> {
    match sleep_disabled() {
        Some(1) => {
            let had_lease = read_lease().is_some();
            clear_lease();
            if try_set_sleep_disabled(false, Duration::from_secs(20)) {
                Some(format!(
                    "Safety reset: SleepDisabled was 1 with {} and has been set back to 0",
                    if had_lease {
                        "no active Matcha lease"
                    } else {
                        "no Matcha lease on disk"
                    }
                ))
            } else {
                Some(
                    "Safety warning: SleepDisabled is 1 with no Matcha lease, \
                     but the reset was not authorized. Set it manually: \
                     pmset -a disablesleep 0"
                        .to_string(),
                )
            }
        }
        Some(_) => {
            // Flag already clear: drop any stale lease so a later run does
            // not mistake it for an active override.
            clear_lease();
            None
        }
        None => None,
    }
}

/// Graceful-shutdown release. Only lowers the flag when a Matcha lease
/// exists, so settings the user applied manually are left untouched.
pub fn release_on_quit() {
    if read_lease().is_none() {
        return;
    }
    let lowered = try_set_sleep_disabled(false, Duration::from_secs(10));
    if lowered && sleep_disabled() == Some(0) {
        clear_lease();
    }
}

fn run_privileged(shell_command: &str) -> Result<(), String> {
    let script = format!(
        "do shell script \"{}\" with administrator privileges",
        shell_command
    );
    let output = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|error| format!("could not run osascript: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if message.is_empty() {
        Err("administrator authorization failed".to_string())
    } else {
        Err(message)
    }
}
