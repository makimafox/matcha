//! Enumeration for the Triggers pickers: running processes and network
//! interfaces. Both are cheap enough to run off the main thread with
//! `smol::unblock`.

use std::collections::{HashMap, HashSet};
use std::process::Command;

/// A network interface plus its friendly hardware-port name, when macOS
/// knows one (`networksetup` maps devices like `en0` to names like `Wi-Fi`).
#[derive(Clone, Debug)]
pub struct IfaceEntry {
    pub name: String,
    pub port: Option<String>,
}

impl IfaceEntry {
    /// Display name for the picker, e.g. `Wi-Fi (en0)`.
    pub fn label(&self) -> String {
        match &self.port {
            Some(port) => format!("{port} ({})", self.name),
            None => self.name.clone(),
        }
    }
}

/// Executable names of every process currently running, deduped
/// case-insensitively and sorted alphabetically. This is the exact source
/// the trigger matcher compares against, so any name offered here is one
/// Matcha can actually detect — including CLI tools such as `codex` that are
/// not installed as `.app` bundles.
pub fn running_processes() -> Vec<String> {
    let mut names = crate::triggers::running_process_names();
    let mut seen = HashSet::new();
    names.retain(|name| seen.insert(name.to_lowercase()));
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Every network interface the system knows about. `ifconfig -l` gives the
/// raw list; `networksetup -listallhardwareports` adds friendly names for
/// the hardware ports. Devices that only `networksetup` knows about are
/// included as well.
pub fn network_interfaces() -> Vec<IfaceEntry> {
    let mut ports: HashMap<String, String> = HashMap::new();
    if let Ok(output) = Command::new("/usr/sbin/networksetup")
        .arg("-listallhardwareports")
        .output()
        && output.status.success()
    {
        parse_hardware_ports(&String::from_utf8_lossy(&output.stdout), &mut ports);
    }

    let mut names: Vec<String> = Vec::new();
    if let Ok(output) = Command::new("/sbin/ifconfig").arg("-l").output()
        && output.status.success()
    {
        for name in String::from_utf8_lossy(&output.stdout).split_whitespace() {
            if !names.iter().any(|existing| existing == name) {
                names.push(name.to_string());
            }
        }
    }
    for device in ports.keys() {
        if !names.iter().any(|existing| existing == device) {
            names.push(device.clone());
        }
    }
    names.sort();
    names
        .into_iter()
        .map(|name| IfaceEntry {
            port: ports.get(&name).cloned(),
            name,
        })
        .collect()
}

fn parse_hardware_ports(text: &str, ports: &mut HashMap<String, String>) {
    let mut port: Option<String> = None;
    for line in text.lines() {
        if let Some(value) = line.strip_prefix("Hardware Port:") {
            port = Some(value.trim().to_string());
        } else if let Some(value) = line.strip_prefix("Device:")
            && let Some(port) = &port
        {
            ports.insert(value.trim().to_string(), port.clone());
        }
    }
}
