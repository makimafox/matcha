use std::{
    fs,
    io::{self, IsTerminal, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{config, display, logs, power};

const TERMS_VERSION: u32 = 1;
static STOP_REQUESTED: AtomicBool = AtomicBool::new(false);

extern "C" fn request_stop(_signal: i32) {
    STOP_REQUESTED.store(true, Ordering::SeqCst);
}

unsafe extern "C" {
    fn signal(signal: i32, handler: extern "C" fn(i32)) -> extern "C" fn(i32);
}

fn pid_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".matcha/cli-session.pid"))
}

fn log_session(message: &str) {
    let config = config::load();
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|value| value.as_secs())
        .unwrap_or_default();
    logs::append(timestamp, "Session", message, config.max_log_size_bytes);
}

fn running_pid() -> Option<i32> {
    let path = pid_path()?;
    let pid = fs::read_to_string(&path).ok()?.trim().parse::<i32>().ok()?;
    let command = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "command="])
        .output()
        .ok()?;
    let command = String::from_utf8_lossy(&command.stdout);
    let running = command.contains("_daemon");
    if running {
        Some(pid)
    } else {
        let _ = fs::remove_file(path);
        None
    }
}

fn parse_duration(value: &str) -> Result<u64, String> {
    let split = value
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(value.len());
    let (number, unit) = value.split_at(split);
    let number = number
        .parse::<u64>()
        .map_err(|_| format!("Invalid duration: {value}"))?;
    let multiplier = match unit {
        "s" | "sec" | "secs" => 1,
        "m" | "min" | "mins" => 60,
        "h" | "hr" | "hrs" => 3600,
        _ => return Err(format!("Use a duration such as 30m, 2h, or 900s: {value}")),
    };
    number
        .checked_mul(multiplier)
        .filter(|seconds| *seconds > 0)
        .ok_or_else(|| "Duration must be greater than zero and fit in seconds".to_string())
}

fn print_help() {
    println!(
        "Matcha command line\n\nUSAGE:\n  matcha [COMMAND] [OPTIONS]\n\nCOMMANDS:\n  start, s [OPTIONS]  Start a keep-awake session\n  quit                Quit the Matcha app\n  stop                End the active CLI session\n  status              Show whether a CLI session is active\n  reset [--confirm]   Reset saved settings to defaults\n  restart             Restart the Matcha app and reload settings\n  config              View or change saved settings\n  schedule            Schedule or cancel a session\n  help [COMMAND]      Show general or command-specific help\n\nSTART OPTIONS:\n  -d, --duration TIME  Session length, for example 30m, 2h, or 900s\n                       Without this option, use the duration saved in Matcha settings\n                       A saved indefinite duration keeps running until stopped\n\nDURATION UNITS:\n  s, sec, secs         Seconds\n  m, min, mins         Minutes\n  h, hr, hrs           Hours\n\nEXAMPLES:\n  matcha\n  matcha start --duration 30m\n  matcha quit\n  matcha status\n  matcha reset\n  matcha restart\n  matcha config show\n  matcha config set require_ac true\n  matcha config add process Safari\n  matcha schedule in 15m --duration 1h\n\nCLI sessions are managed separately from sessions started in the Matcha app."
    );
}

fn print_command_help(command: &str) {
    match command {
        "start" | "s" => println!(
            "USAGE:\n  matcha start [--duration TIME]\n  matcha start -d TIME\n\nOPTIONS:\n  -d, --duration TIME  Positive duration using s/sec, m/min, or h/hr units\n                       Examples: 900s, 30m, 2h\n                       Default: duration saved in Matcha settings\n\nMatcha must have been opened and its Terms of Service accepted."
        ),
        "stop" => {
            println!("USAGE:\n  matcha stop\n\nStops the active CLI session, if one is running.")
        }
        "status" => {
            println!("USAGE:\n  matcha status\n\nShows whether a CLI-managed session is active.")
        }
        "quit" => println!(
            "USAGE:\n  matcha quit\n\nGracefully quits the Matcha app if it is running. CLI-managed sessions keep running; use `matcha stop` to end one."
        ),
        "restart" => println!(
            "USAGE:\n  matcha restart\n\nGracefully quits and reopens the installed Matcha app so it reloads saved settings. A CLI-managed keep-awake session continues running."
        ),
        "reset" => println!(
            "USAGE:\n  matcha reset [--confirm]\n  matcha config reset [--confirm]\n\nResets saved preferences, triggers, and schedules to defaults. It preserves Terms acceptance, activity history, and active sessions. In a terminal, it asks for confirmation; use --confirm for non-interactive use. Run `matcha restart` to reload the reset settings in the GUI."
        ),
        "config" => println!(
            "USAGE:\n  matcha config show\n  matcha config get KEY\n  matcha config set KEY VALUE\n  matcha config reset [--confirm]\n  matcha config add process|interface NAME [--disabled]\n  matcha config remove process|interface NAME\n  matcha config enable|disable process|interface NAME\n\nSETTABLE KEYS:\n  keep_display_awake, dim_display_instead_of_sleep, duration, battery_cutoff,\n  require_ac, max_log_size_bytes, thermal_protection, schedule_duration\n\n`config reset` restores saved settings, triggers, and schedules to defaults while preserving Terms acceptance, history, and active sessions. Boolean values: true/false, on/off, yes/no, 1/0. Duration values use s/sec, m/min, or h/hr. Use `matcha config show` to view all settings and trigger entries."
        ),
        "schedule" => println!(
            "USAGE:\n  matcha schedule in TIME [--duration TIME]\n  matcha schedule cancel\n\nTIME uses s/sec, m/min, or h/hr units. Restart Matcha after scheduling from the CLI, then keep it running and the Mac awake until the scheduled time."
        ),
        _ => print_help(),
    }
}

/// Run a CLI request. `None` means start the regular graphical application.
pub fn run(args: &[String]) -> Option<i32> {
    let command = args.first()?.as_str();
    let result = match command {
        "help" => {
            if args.len() > 2 {
                eprintln!("matcha: help accepts at most one command name");
                return Some(1);
            }
            if let Some(command) = args.get(1) {
                print_command_help(command);
            } else {
                print_help();
            }
            return Some(0);
        }
        "--help" | "-h" => {
            print_help();
            return Some(0);
        }
        "start" | "s"
            if args
                .get(1)
                .is_some_and(|arg| arg == "--help" || arg == "-h") =>
        {
            if args.len() != 2 {
                eprintln!("matcha: start --help does not accept additional arguments");
                return Some(1);
            }
            print_command_help(command);
            return Some(0);
        }
        "stop" | "status" | "restart" | "quit"
            if args
                .get(1)
                .is_some_and(|arg| arg == "--help" || arg == "-h") =>
        {
            if args.len() != 2 {
                eprintln!("matcha: command help does not accept additional arguments");
                return Some(1);
            }
            print_command_help(command);
            return Some(0);
        }
        "config" | "schedule"
            if args
                .get(1)
                .is_some_and(|arg| arg == "--help" || arg == "-h") =>
        {
            if args.len() != 2 {
                eprintln!("matcha: command help does not accept additional arguments");
                return Some(1);
            }
            print_command_help(command);
            return Some(0);
        }
        "reset"
            if args
                .get(1)
                .is_some_and(|arg| arg == "--help" || arg == "-h") =>
        {
            if args.len() != 2 {
                eprintln!("matcha: reset --help does not accept additional arguments");
                return Some(1);
            }
            print_command_help(command);
            return Some(0);
        }
        "status" => {
            if args.len() != 1 {
                eprintln!("matcha: status does not accept arguments; use `matcha status --help`");
                return Some(1);
            }
            if let Some(pid) = running_pid() {
                println!("Session active (PID {pid})");
            } else {
                println!("No CLI session active");
            }
            return Some(0);
        }
        "restart" => {
            if args.len() != 1 {
                eprintln!("matcha: restart does not accept arguments; use `matcha restart --help`");
                return Some(1);
            }
            restart_app()
        }
        "quit" => {
            if args.len() != 1 {
                eprintln!("matcha: quit does not accept arguments; use `matcha quit --help`");
                return Some(1);
            }
            quit_app()
        }
        "reset" => {
            if args.len() > 2 || args.get(1).is_some_and(|arg| arg != "--confirm") {
                Err("Use `matcha reset [--confirm]`".into())
            } else {
                reset_config(args.get(1).is_some_and(|arg| arg == "--confirm"))
            }
        }
        "stop" => {
            if args.len() != 1 {
                eprintln!("matcha: stop does not accept arguments; use `matcha stop --help`");
                return Some(1);
            }
            if let Some(pid) = running_pid() {
                let status = Command::new("/bin/kill")
                    .args(["-TERM", &pid.to_string()])
                    .status();
                match status {
                    Ok(status) if status.success() => {
                        for _ in 0..20 {
                            if running_pid().is_none() {
                                break;
                            }
                            thread::sleep(Duration::from_millis(100));
                        }
                        println!("CLI session stopped");
                        return Some(0);
                    }
                    _ => Err("Could not stop the CLI session".to_string()),
                }
            } else {
                println!("No CLI session active");
                return Some(0);
            }
        }
        "start" | "s" => start(args),
        "config" => config_command(args),
        "schedule" => schedule_command(args),
        "_daemon" => {
            let seconds = args.get(1).and_then(|value| value.parse::<u64>().ok());
            return Some(daemon(seconds));
        }
        _ => Err(format!(
            "Unknown command: {command}\nRun `matcha help` for usage."
        )),
    };
    match result {
        Ok(()) => Some(0),
        Err(error) => {
            eprintln!("matcha: {error}");
            Some(1)
        }
    }
}

fn config_command(args: &[String]) -> Result<(), String> {
    let Some(action) = args.get(1).map(String::as_str) else {
        print_command_help("config");
        return Ok(());
    };
    match action {
        "show" if args.len() == 2 => {
            print_config(&config::load());
            Ok(())
        }
        "get" if args.len() == 3 => {
            let config = config::load();
            print_config_key(&config, &args[2])
        }
        "set" if args.len() == 4 => {
            let mut config = config::load();
            set_config_value(&mut config, &args[2], &args[3])?;
            config::save_checked(&config)?;
            log_session(&format!("CLI setting changed: {}", args[2]));
            println!("Updated {}", args[2]);
            Ok(())
        }
        "reset" if args.len() == 2 => reset_config(false),
        "reset" if args.len() == 3 && args[2] == "--confirm" => reset_config(true),
        "add" if args.len() == 4 || (args.len() == 5 && args[4] == "--disabled") => {
            update_watch_entry(&args[2], &args[3], Some(args.len() == 4))
        }
        "remove" if args.len() == 4 => update_watch_entry(&args[2], &args[3], None),
        "enable" | "disable" if args.len() == 4 => {
            update_watch_state(&args[2], &args[3], action == "enable")
        }
        _ => Err("Invalid config command. Run `matcha config --help` for usage.".into()),
    }
}

fn restart_app() -> Result<(), String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| "HOME is not set".to_string())?;
    let mut candidates = vec![home.join("Applications/Matcha.app")];
    if let Some(applications_dir) = std::env::var_os("MATCHA_APPLICATIONS_DIR") {
        candidates.insert(0, PathBuf::from(applications_dir).join("Matcha.app"));
    }
    candidates.push(PathBuf::from("/Applications/Matcha.app"));
    let app_path = candidates
        .into_iter()
        .find(|path| path.join("Contents/Info.plist").is_file())
        .ok_or_else(|| {
            "Could not find Matcha.app in ~/Applications or /Applications".to_string()
        })?;

    // AppleScript waits for the app's graceful quit handlers, including its
    // clamshell lease cleanup. It may return an error when Matcha is closed.
    let _ = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "if application id \"com.matcha.app\" is running then tell application id \"com.matcha.app\" to quit",
        ])
        .status();
    let status = Command::new("/usr/bin/open")
        .arg("-a")
        .arg(&app_path)
        .status()
        .map_err(|error| format!("Could not open Matcha: {error}"))?;
    if !status.success() {
        return Err("macOS could not reopen Matcha".into());
    }
    println!("Restarted {}", app_path.display());
    Ok(())
}

fn quit_app() -> Result<(), String> {
    let status = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "if application id \"com.matcha.app\" is running then tell application id \"com.matcha.app\" to quit",
        ])
        .status()
        .map_err(|error| format!("Could not ask Matcha to quit: {error}"))?;
    if !status.success() {
        return Err("macOS could not quit Matcha".into());
    }
    println!("Quit Matcha app if it was running; CLI sessions are unchanged");
    Ok(())
}

fn reset_config(confirmed: bool) -> Result<(), String> {
    if !confirmed {
        if !io::stdin().is_terminal() {
            return Err("Reset needs confirmation; run `matcha reset --confirm`".into());
        }
        print!("Reset Matcha settings, triggers, and schedules to defaults? [y/N] ");
        io::stdout()
            .flush()
            .map_err(|error| format!("Could not show confirmation prompt: {error}"))?;
        let mut answer = String::new();
        io::stdin()
            .read_line(&mut answer)
            .map_err(|error| format!("Could not read confirmation: {error}"))?;
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            println!("Reset canceled");
            return Ok(());
        }
    }

    let previous = config::load();
    let mut defaults = config::Config::default();
    defaults.terms_version = previous.terms_version;
    defaults.onboarding_version = previous.onboarding_version;
    config::save_checked(&defaults)?;
    logs::append(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or_default(),
        "App",
        "CLI reset saved settings to defaults",
        defaults.max_log_size_bytes,
    );
    println!("Saved settings reset to defaults; Terms acceptance was kept");
    println!("Run `matcha restart` to reload settings in the app");
    Ok(())
}

fn print_config(config: &config::Config) {
    println!("keep_display_awake = {}", config.keep_display_awake);
    println!(
        "dim_display_instead_of_sleep = {}",
        config.dim_display_instead_of_sleep
    );
    println!(
        "duration = {}",
        config
            .duration_secs
            .map(|seconds| format!("{seconds}s"))
            .unwrap_or_else(|| "indefinite".into())
    );
    println!(
        "battery_cutoff = {}",
        config
            .battery_cutoff
            .map(|percent| format!("{percent}%"))
            .unwrap_or_else(|| "off".into())
    );
    println!("require_ac = {}", config.require_ac);
    println!("max_log_size_bytes = {}", config.max_log_size_bytes);
    println!("thermal_protection = {}", config.thermal_protection);
    println!("schedule_duration = {}s", config.schedule_duration_secs);
    println!(
        "scheduled_at_epoch = {}",
        config
            .scheduled_at_epoch
            .map(|epoch| epoch.to_string())
            .unwrap_or_else(|| "off".into())
    );
    println!(
        "terms = {} (read-only; accept in the app)",
        if config.terms_version >= TERMS_VERSION {
            "accepted"
        } else {
            "not accepted"
        }
    );
    println!(
        "onboarding_version = {} (read-only)",
        config.onboarding_version
    );
    print_watch_list("process", &config.watch_apps);
    print_watch_list("interface", &config.watch_interfaces);
}

fn print_watch_list(label: &str, entries: &[config::WatchEntryConfig]) {
    println!("{label}s:");
    if entries.is_empty() {
        println!("  (none)");
    } else {
        for entry in entries {
            println!(
                "  {} [{}]",
                entry.name,
                if entry.enabled { "enabled" } else { "disabled" }
            );
        }
    }
}

fn print_config_key(config: &config::Config, key: &str) -> Result<(), String> {
    match key.replace('-', "_").as_str() {
        "keep_display_awake" => println!("{}", config.keep_display_awake),
        "dim_display_instead_of_sleep" => println!("{}", config.dim_display_instead_of_sleep),
        "duration" | "duration_secs" => println!(
            "{}",
            config
                .duration_secs
                .map(|seconds| format!("{seconds}s"))
                .unwrap_or_else(|| "indefinite".into())
        ),
        "battery_cutoff" => println!(
            "{}",
            config
                .battery_cutoff
                .map(|percent| format!("{percent}%"))
                .unwrap_or_else(|| "off".into())
        ),
        "require_ac" => println!("{}", config.require_ac),
        "max_log_size_bytes" => println!("{}", config.max_log_size_bytes),
        "thermal_protection" => println!("{}", config.thermal_protection),
        "schedule_duration" | "schedule_duration_secs" => {
            println!("{}s", config.schedule_duration_secs)
        }
        "scheduled_at_epoch" => println!(
            "{}",
            config
                .scheduled_at_epoch
                .map(|epoch| epoch.to_string())
                .unwrap_or_else(|| "off".into())
        ),
        "terms_version" => println!("{} (read-only)", config.terms_version),
        "onboarding_version" => println!("{} (read-only)", config.onboarding_version),
        "watch_apps" => print_watch_list("process", &config.watch_apps),
        "watch_interfaces" => print_watch_list("interface", &config.watch_interfaces),
        _ => return Err(format!("Unknown setting: {key}")),
    }
    Ok(())
}

fn set_config_value(config: &mut config::Config, key: &str, value: &str) -> Result<(), String> {
    let invalid = || format!("Invalid value for {key}: {value}");
    match key.replace('-', "_").as_str() {
        "keep_display_awake" => {
            config.keep_display_awake = parse_bool(value).ok_or_else(invalid)?
        }
        "dim_display_instead_of_sleep" => {
            config.dim_display_instead_of_sleep = parse_bool(value).ok_or_else(invalid)?
        }
        "duration" | "duration_secs" => {
            config.duration_secs = if matches!(value, "off" | "indefinite") {
                None
            } else {
                Some(parse_config_duration(value)?)
            }
        }
        "battery_cutoff" => {
            config.battery_cutoff = if matches!(value, "off" | "none" | "0") {
                None
            } else {
                Some(
                    value
                        .trim_end_matches('%')
                        .parse::<u8>()
                        .ok()
                        .filter(|percent| (1..=100).contains(percent))
                        .ok_or_else(invalid)?,
                )
            }
        }
        "require_ac" => config.require_ac = parse_bool(value).ok_or_else(invalid)?,
        "max_log_size_bytes" => {
            config.max_log_size_bytes = value
                .parse::<usize>()
                .ok()
                .filter(|size| *size >= 1024)
                .ok_or_else(|| "max_log_size_bytes must be at least 1024".to_string())?
        }
        "thermal_protection" => {
            config.thermal_protection = parse_bool(value).ok_or_else(invalid)?
        }
        "schedule_duration" | "schedule_duration_secs" => {
            config.schedule_duration_secs = parse_config_duration(value)?
        }
        "terms_version" => return Err("Terms acceptance can only be changed in the app".into()),
        "onboarding_version" => return Err("Onboarding version is managed by the app".into()),
        "scheduled_at_epoch" => {
            return Err("Use `matcha schedule in` or `matcha schedule cancel`".into());
        }
        "watch_apps" | "watch_interfaces" => {
            return Err("Manage trigger lists with config add/remove/enable/disable".into());
        }
        _ => return Err(format!("Unknown setting: {key}")),
    }
    Ok(())
}

fn parse_bool(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" => Some(true),
        "false" | "off" | "no" | "0" => Some(false),
        _ => None,
    }
}

fn parse_config_duration(value: &str) -> Result<u64, String> {
    if let Ok(seconds) = value.parse::<u64>() {
        return (seconds > 0)
            .then_some(seconds)
            .ok_or_else(|| "Duration must be greater than zero".into());
    }
    parse_duration(value)
}

fn list_mut<'a>(
    config: &'a mut config::Config,
    kind: &str,
) -> Result<&'a mut Vec<config::WatchEntryConfig>, String> {
    match kind {
        "process" | "app" | "apps" => Ok(&mut config.watch_apps),
        "interface" | "network" | "interfaces" => Ok(&mut config.watch_interfaces),
        _ => Err("Trigger kind must be `process` or `interface`".into()),
    }
}

fn update_watch_entry(kind: &str, name: &str, enabled: Option<bool>) -> Result<(), String> {
    let mut config = config::load();
    let list = list_mut(&mut config, kind)?;
    if let Some(enabled) = enabled {
        if list
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(name))
        {
            return Err(format!("Trigger already exists: {name}"));
        }
        list.push(config::WatchEntryConfig {
            name: name.to_string(),
            enabled,
        });
        println!("Added {kind} trigger: {name}");
    } else {
        let old_len = list.len();
        list.retain(|entry| !entry.name.eq_ignore_ascii_case(name));
        if list.len() == old_len {
            return Err(format!("Trigger not found: {name}"));
        }
        println!("Removed {kind} trigger: {name}");
    }
    config::save_checked(&config)?;
    log_session(&format!("CLI {kind} trigger configuration changed: {name}"));
    Ok(())
}

fn update_watch_state(kind: &str, name: &str, enabled: bool) -> Result<(), String> {
    let mut config = config::load();
    let list = list_mut(&mut config, kind)?;
    let entry = list
        .iter_mut()
        .find(|entry| entry.name.eq_ignore_ascii_case(name))
        .ok_or_else(|| format!("Trigger not found: {name}"))?;
    entry.enabled = enabled;
    config::save_checked(&config)?;
    log_session(&format!(
        "CLI {kind} trigger {}: {name}",
        if enabled { "enabled" } else { "disabled" }
    ));
    println!(
        "{} {kind} trigger: {name}",
        if enabled { "Enabled" } else { "Disabled" }
    );
    Ok(())
}

fn schedule_command(args: &[String]) -> Result<(), String> {
    match args.get(1).map(String::as_str) {
        Some("cancel") if args.len() == 2 => {
            let mut config = config::load();
            if config.scheduled_at_epoch.take().is_some() {
                config::save_checked(&config)?;
                log_session("CLI scheduled session canceled");
                println!("Scheduled session canceled");
            } else {
                println!("No session is scheduled");
            }
            Ok(())
        }
        Some("in") if args.len() == 3 || args.len() == 5 => {
            let delay = parse_duration(&args[2])?;
            let mut config = config::load();
            if args.len() == 5 {
                if args[3] != "--duration" && args[3] != "-d" {
                    return Err("Expected --duration TIME".into());
                }
                config.schedule_duration_secs = parse_duration(&args[4])?;
            }
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|error| format!("System clock error: {error}"))?
                .as_secs();
            config.scheduled_at_epoch = Some(now.saturating_add(delay));
            config::save_checked(&config)?;
            log_session(&format!("CLI session scheduled in {delay}s"));
            println!(
                "Session scheduled in {delay}s for {}s",
                config.schedule_duration_secs
            );
            Ok(())
        }
        _ => Err(
            "Use `matcha schedule in TIME [--duration TIME]` or `matcha schedule cancel`".into(),
        ),
    }
}

fn start(args: &[String]) -> Result<(), String> {
    let config = config::load();
    if config.terms_version < TERMS_VERSION {
        return Err(
            "Open Matcha and accept the Terms of Service before starting a CLI session".into(),
        );
    }
    if let Some(pid) = running_pid() {
        return Err(format!("A CLI session is already active (PID {pid})"));
    }
    let power = power::read_power_state();
    if config.require_ac && matches!(power, power::PowerState::Battery { .. }) {
        return Err("Matcha is configured to require AC power".into());
    }
    if let (
        Some(cutoff),
        power::PowerState::Battery {
            percent: Some(percent),
            ..
        },
    ) = (config.battery_cutoff, &power)
        && *percent <= cutoff
    {
        return Err(format!(
            "Battery is at {percent}%, below the configured {cutoff}% cutoff"
        ));
    }

    let mut duration = config.duration_secs;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--duration" | "-d" => {
                let value = args.get(index + 1).ok_or("--duration needs a value")?;
                duration = Some(parse_duration(value)?);
                index += 2;
            }
            other => return Err(format!("Unknown start option: {other}")),
        }
    }

    let executable =
        std::env::current_exe().map_err(|error| format!("Could not find Matcha: {error}"))?;
    let child = Command::new(executable)
        .arg("_daemon")
        .arg(
            duration
                .map(|value| value.to_string())
                .unwrap_or_else(|| "0".to_string()),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| format!("Could not start session: {error}"))?;

    let path = pid_path().ok_or("HOME is not set")?;
    let directory = path
        .parent()
        .ok_or("Could not find Matcha settings folder")?;
    fs::create_dir_all(directory)
        .map_err(|error| format!("Could not create settings folder: {error}"))?;
    fs::write(&path, child.id().to_string())
        .map_err(|error| format!("Could not save session state: {error}"))?;
    thread::sleep(Duration::from_millis(150));
    if running_pid().is_none() {
        return Err("The CLI session could not acquire its power assertions".into());
    }
    log_session(&format!(
        "CLI session started (duration: {})",
        duration
            .map(|seconds| format!("{seconds}s"))
            .unwrap_or_else(|| "indefinite".into())
    ));
    println!(
        "CLI session started{}",
        duration
            .map(|seconds| format!(" for {}s", seconds))
            .unwrap_or_default()
    );
    Ok(())
}

fn daemon(duration_secs: Option<u64>) -> i32 {
    STOP_REQUESTED.store(false, Ordering::SeqCst);
    unsafe {
        signal(2, request_stop);
        signal(15, request_stop);
    }
    let config = config::load();
    let system =
        match power::Assertion::create(power::AssertionKind::PreventSleep, "Matcha CLI session") {
            Ok(assertion) => assertion,
            Err(error) => {
                eprintln!("matcha: {error}");
                return 1;
            }
        };
    let display_assertion = if config.keep_display_awake || config.dim_display_instead_of_sleep {
        match power::Assertion::create(
            power::AssertionKind::PreventDisplaySleep,
            "Matcha CLI session",
        ) {
            Ok(assertion) => Some(assertion),
            Err(error) => {
                eprintln!("matcha: {error}");
                return 1;
            }
        }
    } else {
        None
    };
    let dimmer = if config.dim_display_instead_of_sleep {
        match display::DisplayDimmer::dim() {
            Ok(dimmer) => Some(dimmer),
            Err(error) => {
                eprintln!("matcha: {error}");
                return 1;
            }
        }
    } else {
        None
    };

    let started_at = std::time::Instant::now();
    let mut end_reason = "stopped manually";
    loop {
        if STOP_REQUESTED.load(Ordering::SeqCst) {
            break;
        }
        thread::sleep(Duration::from_secs(2));
        let power = power::read_power_state();
        let reason = if config.require_ac && matches!(power, power::PowerState::Battery { .. }) {
            Some("AC power requirement")
        } else if let (
            Some(cutoff),
            power::PowerState::Battery {
                percent: Some(percent),
                ..
            },
        ) = (config.battery_cutoff, &power)
            && *percent <= cutoff
        {
            Some("battery cutoff")
        } else if duration_secs.is_some_and(|seconds| {
            seconds > 0 && started_at.elapsed() >= Duration::from_secs(seconds)
        }) {
            Some("duration reached")
        } else {
            None
        };
        if let Some(reason) = reason {
            end_reason = reason;
            break;
        }
    }
    drop(dimmer);
    drop(display_assertion);
    drop(system);
    log_session(&format!("CLI session ended ({end_reason})"));
    if let Some(path) = pid_path() {
        let _ = fs::remove_file(path);
    }
    0
}
