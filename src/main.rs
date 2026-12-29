mod agent_skill;
mod cli;
mod config;
mod display;
mod logs;
mod menu_bar;
mod pickers;
mod pmset;
mod power;
mod theme;
mod triggers;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, AsyncApp, Bounds, Context, Entity, Focusable as _,
    FontWeight, IntoElement, ParentElement as _, Pixels, Render, SharedString, Styled as _, Task,
    TaskExt as _, ThermalState, TitlebarOptions, WeakEntity, Window, WindowBounds, WindowOptions,
    assets::IconName,
    component::{
        ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, Theme,
        WindowExt as _,
        button::{Button, ButtonVariants},
        checkbox::Checkbox,
        dialog::DialogContent,
        h_flex,
        input::{Input, InputState},
        label::Label,
        scroll::ScrollableElement as _,
        sidebar::{Sidebar, SidebarCollapsible, SidebarGroup, SidebarMenu, SidebarMenuItem},
        switch::Switch,
        v_flex,
    },
    div, hsla, point, px, size, svg,
};

const APP_NAME: &str = "Matcha";
const SESSION_REASON: &str = "Matcha keep-awake session";
const TERMS_VERSION: u32 = 1;
const ONBOARDING_VERSION: u32 = 1;
const POLL_INTERVAL: Duration = Duration::from_secs(2);
const SIDEBAR_WIDTH: Pixels = px(216.);

const DURATIONS: [(&str, Option<Duration>); 6] = [
    ("Indefinite", None),
    ("15 min", Some(Duration::from_secs(15 * 60))),
    ("30 min", Some(Duration::from_secs(30 * 60))),
    ("1 hour", Some(Duration::from_secs(3600))),
    ("3 hours", Some(Duration::from_secs(3 * 3600))),
    ("8 hours", Some(Duration::from_secs(8 * 3600))),
];

const CUTOFFS: [(&str, Option<u8>); 4] = [
    ("Off", None),
    ("10%", Some(10)),
    ("20%", Some(20)),
    ("50%", Some(50)),
];

const SCHEDULE_DELAYS: [(&str, u64); 4] = [
    ("5 min", 5 * 60),
    ("15 min", 15 * 60),
    ("30 min", 30 * 60),
    ("1 hour", 60 * 60),
];

const SCHEDULE_DURATIONS: [(&str, u64); 4] = [
    ("30 min", 30 * 60),
    ("1 hour", 60 * 60),
    ("3 hours", 3 * 60 * 60),
    ("8 hours", 8 * 60 * 60),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Session,
    Power,
    Triggers,
    Schedule,
    Battery,
    Logs,
    About,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnboardingPage {
    Terms,
    AgentSkills,
}

impl Section {
    const ALL: [Section; 7] = [
        Section::Session,
        Section::Power,
        Section::Triggers,
        Section::Schedule,
        Section::Battery,
        Section::Logs,
        Section::About,
    ];

    fn title(self) -> &'static str {
        match self {
            Section::Session => "Session",
            Section::Power => "Power & Sleep",
            Section::Triggers => "Triggers",
            Section::Schedule => "Schedule",
            Section::Battery => "Battery",
            Section::Logs => "Logs",
            Section::About => "About",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Section::Session => IconName::Play,
            Section::Power => IconName::Battery,
            Section::Triggers => IconName::Network,
            Section::Schedule => IconName::Calendar,
            Section::Battery => IconName::BatteryCharging,
            Section::Logs => IconName::FileText,
            Section::About => IconName::Info,
        }
    }
}

struct Session {
    _system_assertion: power::Assertion,
    display_assertion: Option<power::Assertion>,
    display_dimmer: Option<display::DisplayDimmer>,
    started_at: Instant,
    deadline: Option<Instant>,
}

struct ThermalResume {
    remaining: Option<Duration>,
    trigger: Option<String>,
}

#[derive(Clone)]
struct WatchEntry {
    name: String,
    enabled: bool,
}

struct Matcha {
    active: Section,
    session: Option<Session>,
    keep_display_awake: bool,
    dim_display_instead_of_sleep: bool,
    duration: Option<Duration>,
    battery_cutoff: Option<u8>,
    require_ac: bool,
    /// True while Matcha owns the system-wide `disablesleep` override.
    clamshell: bool,
    /// Inline two-step confirmation state for the reset panic button.
    confirming_reset: bool,
    /// Latest system thermal state, refreshed by the poller.
    thermal: ThermalState,
    thermal_protection: bool,
    thermal_resume: Option<ThermalResume>,
    /// Edge-trigger latch so the thermal breaker fires once per escalation.
    thermal_breaker_tripped: bool,
    watch_apps: Vec<WatchEntry>,
    watch_interfaces: Vec<WatchEntry>,
    session_trigger: Option<String>,
    trigger_match: Option<String>,
    trigger_suppressed: bool,
    app_search: Option<Entity<InputState>>,
    iface_search: Option<Entity<InputState>>,
    app_options: Vec<String>,
    iface_options: Vec<pickers::IfaceEntry>,
    apps_loading: bool,
    ifaces_loading: bool,
    max_log_size_bytes: usize,
    terms_version: u32,
    terms_accepted: bool,
    terms_checked: bool,
    onboarding_page: OnboardingPage,
    onboarding_complete: bool,
    detected_harnesses: Vec<agent_skill::HarnessStatus>,
    skill_install_message: Option<SharedString>,
    scheduled_at: Option<SystemTime>,
    schedule_delay: Duration,
    schedule_duration: Duration,
    power: power::PowerState,
    online_displays: usize,
    events: Vec<logs::Event>,
    error: Option<SharedString>,
    _poller: Task<()>,
    _reconciler: Task<()>,
    _app_loader: Option<Task<()>>,
    _iface_loader: Option<Task<()>>,
}

impl Matcha {
    fn new(cx: &mut Context<Self>) -> Self {
        let _poller = cx.spawn(async |view: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                smol::Timer::after(POLL_INTERVAL).await;
                let thermal = cx.update(|app| app.thermal_state());
                let alive = view
                    .update(cx, |this, cx| {
                        this.power = power::read_power_state();
                        this.online_displays = power::online_display_count();
                        this.thermal = thermal;
                        this.enforce_session_policy();
                        this.enforce_thermal_policy();
                        this.enforce_schedule();
                        this.evaluate_triggers();
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });

        // Fail-safe reconciliation in the background: a raised SleepDisabled
        // flag with no live Matcha lease (crash, force quit, leftover manual
        // change) is lowered again without blocking window construction.
        let _reconciler = cx.spawn(async |view: WeakEntity<Self>, cx: &mut AsyncApp| {
            let message = smol::unblock(pmset::reconcile_on_startup).await;
            let message = message.unwrap_or_else(|| {
                "Power safety check: no orphaned sleep override found".to_string()
            });
            let _ = view.update(cx, |this, cx| {
                this.log(message);
                cx.notify();
            });
        });

        let saved = config::load();
        let mut this = Self {
            active: Section::Session,
            session: None,
            keep_display_awake: saved.keep_display_awake,
            dim_display_instead_of_sleep: saved.dim_display_instead_of_sleep,
            duration: saved.duration_secs.map(Duration::from_secs),
            battery_cutoff: saved.battery_cutoff,
            require_ac: saved.require_ac,
            clamshell: false,
            confirming_reset: false,
            thermal: ThermalState::Nominal,
            thermal_protection: saved.thermal_protection,
            thermal_resume: None,
            thermal_breaker_tripped: false,
            watch_apps: saved
                .watch_apps
                .into_iter()
                .map(|entry| WatchEntry {
                    name: entry.name,
                    enabled: entry.enabled,
                })
                .collect(),
            watch_interfaces: saved
                .watch_interfaces
                .into_iter()
                .map(|entry| WatchEntry {
                    name: entry.name,
                    enabled: entry.enabled,
                })
                .collect(),
            session_trigger: None,
            trigger_match: None,
            trigger_suppressed: false,
            app_search: None,
            iface_search: None,
            app_options: Vec::new(),
            iface_options: Vec::new(),
            apps_loading: false,
            ifaces_loading: false,
            max_log_size_bytes: saved.max_log_size_bytes,
            terms_version: saved.terms_version,
            terms_accepted: saved.terms_version >= TERMS_VERSION,
            terms_checked: saved.terms_version >= TERMS_VERSION,
            onboarding_page: if saved.terms_version >= TERMS_VERSION {
                OnboardingPage::AgentSkills
            } else {
                OnboardingPage::Terms
            },
            onboarding_complete: saved.onboarding_version >= ONBOARDING_VERSION
                && saved.terms_version >= TERMS_VERSION,
            detected_harnesses: agent_skill::detect(),
            skill_install_message: None,
            scheduled_at: saved.scheduled_at_epoch.and_then(|timestamp| {
                let at = UNIX_EPOCH + Duration::from_secs(timestamp);
                (at > SystemTime::now()).then_some(at)
            }),
            schedule_delay: Duration::from_secs(SCHEDULE_DELAYS[1].1),
            schedule_duration: Duration::from_secs(saved.schedule_duration_secs.max(60)),
            power: power::read_power_state(),
            online_displays: power::online_display_count(),
            events: logs::load(saved.max_log_size_bytes).into_iter().collect(),
            error: None,
            _poller,
            _reconciler,
            _app_loader: None,
            _iface_loader: None,
        };
        this.refresh_app_options(cx);
        this.refresh_iface_options(cx);
        this
    }

    fn log(&mut self, message: impl Into<SharedString>) {
        let message = message.into();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or_default();
        let category = logs::category(message.as_ref());
        logs::append(now, category, message.as_ref(), self.max_log_size_bytes);
        self.events.insert(
            0,
            logs::Event {
                timestamp: now,
                category: category.to_string(),
                message: message.to_string(),
            },
        );
        self.events.truncate(100);
    }

    fn toggle_session(&mut self, cx: &mut Context<Self>) {
        if self.thermal_resume.take().is_some() {
            self.error = None;
            self.trigger_suppressed = self.trigger_match.is_some();
            self.session_trigger = None;
            self.log("Paused session canceled");
        } else if let Some(session) = self.session.take() {
            self.error = None;
            if self.trigger_match.is_some() {
                // The user ended a session manually while a trigger still
                // matches; don't restart until the trigger clears.
                self.trigger_suppressed = true;
            }
            self.session_trigger = None;
            self.log(format!(
                "Session ended manually (elapsed: {})",
                format_duration(session.started_at.elapsed())
            ));
        } else {
            match self.start_session(self.duration) {
                Ok(()) => {
                    self.error = None;
                    self.thermal_resume = None;
                    self.log(format!(
                        "Session started (duration: {})",
                        format_duration_option(self.duration)
                    ));
                }
                Err(error) => self.error = Some(error.into()),
            }
        }
        let (running, detail) = self.menu_status();
        menu_bar::set_status(running, detail);
        cx.notify();
    }

    /// Text for the menu-bar popover: whether a session runs, plus the
    /// detail line shown under the status.
    fn menu_status(&self) -> (bool, String) {
        if self.thermal_resume.is_some() {
            return (false, "Session paused for thermal protection".to_string());
        }
        match self.session.as_ref() {
            Some(session) => {
                let mut detail = format!(
                    "Session active · {}",
                    format_duration(session.started_at.elapsed())
                );
                match session.deadline {
                    Some(deadline) => {
                        let remaining = deadline.saturating_duration_since(Instant::now());
                        detail.push_str(&format!(" · {} left", format_duration(remaining)));
                    }
                    None => {
                        if let Some(trigger) = self.session_trigger.as_deref() {
                            detail.push_str(&format!(" · until {trigger} stops"));
                        }
                    }
                }
                (true, detail)
            }
            None => (false, "No active session".to_string()),
        }
    }

    /// Start a keep-awake session. `duration` is `Some` for manual sessions,
    /// which end after that long, and `None` for trigger sessions, which
    /// ignore the duration and run until their trigger clears.
    fn start_session(&mut self, duration: Option<Duration>) -> Result<(), String> {
        if !self.terms_accepted {
            return Err("Please agree to the Terms of Service before starting a session".into());
        }
        if self.thermal_protection
            && matches!(self.thermal, ThermalState::Serious | ThermalState::Critical)
        {
            return Err("Thermal protection is waiting for your Mac to cool down".into());
        }
        let system_assertion =
            power::Assertion::create(power::AssertionKind::PreventSleep, SESSION_REASON)?;
        let display_assertion = if self.keep_display_awake || self.dim_display_instead_of_sleep {
            Some(power::Assertion::create(
                power::AssertionKind::PreventDisplaySleep,
                SESSION_REASON,
            )?)
        } else {
            None
        };
        let display_dimmer = if self.dim_display_instead_of_sleep {
            Some(display::DisplayDimmer::dim()?)
        } else {
            None
        };
        self.session = Some(Session {
            _system_assertion: system_assertion,
            display_assertion,
            display_dimmer,
            started_at: Instant::now(),
            deadline: duration.map(|duration| Instant::now() + duration),
        });
        Ok(())
    }

    /// End the session when it hit its duration, lost AC power, or the
    /// battery dropped to the cutoff level.
    fn enforce_session_policy(&mut self) {
        let mut reason: Option<String> = None;
        if let Some(deadline) = self.session.as_ref().and_then(|session| session.deadline) {
            if Instant::now() >= deadline {
                reason = Some("duration reached".to_string());
            }
        }
        if reason.is_none() && self.require_ac {
            if matches!(self.power, power::PowerState::Battery { .. }) {
                reason = Some("AC power required".to_string());
            }
        }
        if reason.is_none() {
            if let (
                Some(cutoff),
                power::PowerState::Battery {
                    percent: Some(percent),
                    ..
                },
            ) = (self.battery_cutoff, &self.power)
            {
                if *percent <= cutoff {
                    reason = Some(format!("battery at {percent}% (cutoff {cutoff}%)"));
                }
            }
        }
        if let Some(reason) = reason {
            let elapsed = self
                .session
                .as_ref()
                .map(|session| format_duration(session.started_at.elapsed()))
                .unwrap_or_else(|| "unknown".to_string());
            if self.session_trigger.is_some() {
                // A trigger-started session that ended by policy (duration,
                // battery cutoff, AC requirement) must not immediately
                // restart while the trigger still matches.
                self.trigger_suppressed = true;
            }
            self.session = None;
            self.session_trigger = None;
            self.error = None;
            self.log(format!("Session ended ({reason}; elapsed: {elapsed})"));
        }
        let (running, detail) = self.menu_status();
        menu_bar::set_status(running, detail);
    }

    /// Auto-start or auto-end the session from watched apps/interfaces.
    /// Only sessions this function started are ended when the trigger
    /// clears; manually started sessions are left alone.
    fn evaluate_triggers(&mut self) {
        if !self.terms_accepted {
            return;
        }
        let mut matched: Option<String> = None;
        if self.watch_apps.iter().any(|entry| entry.enabled) {
            let running = triggers::running_process_names();
            if let Some(entry) =
                self.watch_apps
                    .iter()
                    .filter(|entry| entry.enabled)
                    .find(|entry| {
                        running
                            .iter()
                            .any(|name| name.eq_ignore_ascii_case(&entry.name))
                    })
            {
                matched = Some(format!("process {}", entry.name));
            }
        }
        if matched.is_none() && self.watch_interfaces.iter().any(|entry| entry.enabled) {
            let interfaces = triggers::up_interfaces();
            if let Some(entry) = self
                .watch_interfaces
                .iter()
                .filter(|entry| entry.enabled)
                .find(|entry| {
                    interfaces
                        .iter()
                        .any(|name| name.as_str() == entry.name.as_str())
                })
            {
                matched = Some(format!("interface {}", entry.name));
            }
        }
        self.trigger_match = matched;

        if self.thermal_resume.is_some()
            && self
                .thermal_resume
                .as_ref()
                .is_some_and(|resume| resume.trigger.is_some())
            && self.trigger_match.is_none()
        {
            self.thermal_resume = None;
            self.log("Thermally paused trigger session canceled (trigger cleared)");
        }

        if self.thermal_resume.is_some() {
            return;
        }
        if self.thermal_protection
            && matches!(self.thermal, ThermalState::Serious | ThermalState::Critical)
        {
            return;
        }

        if self.trigger_match.is_none() {
            self.trigger_suppressed = false;
        }

        match self.session_trigger.clone() {
            Some(_) if self.trigger_match.is_none() => {
                let elapsed = self
                    .session
                    .as_ref()
                    .map(|session| format_duration(session.started_at.elapsed()))
                    .unwrap_or_else(|| "unknown".to_string());
                self.session_trigger = None;
                if self.session.take().is_some() {
                    self.log(format!(
                        "Session ended (trigger cleared; elapsed: {elapsed})"
                    ));
                }
            }
            _ if self.trigger_suppressed => {}
            None if self.session.is_none() => {
                if let Some(why) = self.trigger_match.clone() {
                    match self.start_session(None) {
                        Ok(()) => {
                            self.session_trigger = Some(why.clone());
                            self.error = None;
                            self.log(format!("Session started ({why})"));
                        }
                        Err(error) => self.error = Some(error.into()),
                    }
                }
            }
            _ => {}
        }
        let (running, detail) = self.menu_status();
        menu_bar::set_status(running, detail);
    }

    fn set_duration(&mut self, duration: Option<Duration>, cx: &mut Context<Self>) {
        self.duration = duration;
        // Only manual sessions carry a deadline; a trigger session ignores the
        // duration and ends when its trigger clears.
        if self.session_trigger.is_none()
            && let Some(session) = self.session.as_mut()
        {
            session.deadline = duration.map(|value| Instant::now() + value);
        }
        self.persist();
        self.log(format!(
            "Session duration set to {}",
            format_duration_option(duration)
        ));
        cx.notify();
    }

    fn set_battery_cutoff(&mut self, cutoff: Option<u8>, cx: &mut Context<Self>) {
        self.battery_cutoff = cutoff;
        self.persist();
        self.log(match cutoff {
            Some(percent) => format!("Battery cutoff set to {percent}%"),
            None => "Battery cutoff disabled".to_string(),
        });
        cx.notify();
    }

    fn set_require_ac(&mut self, require: bool, cx: &mut Context<Self>) {
        self.require_ac = require;
        self.persist();
        self.log(if require {
            "AC power requirement enabled"
        } else {
            "AC power requirement disabled"
        });
        cx.notify();
    }

    fn schedule_session(&mut self, cx: &mut Context<Self>) {
        self.scheduled_at = Some(SystemTime::now() + self.schedule_delay);
        self.persist();
        self.log(format!(
            "Session scheduled in {} for {}",
            format_duration(self.schedule_delay),
            format_duration(self.schedule_duration)
        ));
        cx.notify();
    }

    fn cancel_scheduled_session(&mut self, cx: &mut Context<Self>) {
        if self.scheduled_at.take().is_some() {
            self.persist();
            self.log("Scheduled session canceled");
            cx.notify();
        }
    }

    fn set_schedule_delay(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.schedule_delay = delay;
        cx.notify();
    }

    fn set_schedule_duration(&mut self, duration: Duration, cx: &mut Context<Self>) {
        self.schedule_duration = duration;
        self.persist();
        self.log(format!(
            "Scheduled session length set to {}",
            format_duration(duration)
        ));
        cx.notify();
    }

    fn set_thermal_protection(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.thermal_protection = enabled;
        self.persist();
        self.log(if enabled {
            "Thermal session protection enabled"
        } else {
            "Thermal session protection disabled"
        });
        if !enabled {
            if let Some(resume) = self.thermal_resume.take() {
                match self.start_session(resume.remaining) {
                    Ok(()) => {
                        self.session_trigger = resume.trigger;
                        self.log("Session resumed (thermal protection disabled)");
                    }
                    Err(error) => {
                        self.error = Some(error.into());
                        self.thermal_resume = Some(resume);
                    }
                }
            }
        }
        cx.notify();
    }

    fn enforce_schedule(&mut self) {
        if !self.terms_accepted {
            return;
        }
        let Some(at) = self.scheduled_at else {
            return;
        };
        if SystemTime::now() < at {
            return;
        }
        if self.thermal_protection
            && matches!(self.thermal, ThermalState::Serious | ThermalState::Critical)
        {
            return;
        }

        self.scheduled_at = None;
        self.persist();
        if self.session.is_some() {
            self.log("Scheduled session skipped (a session is already active)");
        } else {
            match self.start_session(Some(self.schedule_duration)) {
                Ok(()) => self.log(format!(
                    "Scheduled session started (duration: {})",
                    format_duration(self.schedule_duration)
                )),
                Err(error) => {
                    self.error = Some(error.clone().into());
                    self.log(format!("Scheduled session failed: {error}"));
                }
            }
        }
    }

    /// Raise or lower Matcha's clamshell override of `pmset disablesleep`.
    /// Enabling writes the lease file *before* the privileged call; failing
    /// authorization rolls the lease back so no orphan can survive.
    fn set_clamshell(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled {
            if self.clamshell {
                return;
            }
            let previous = pmset::sleep_disabled().unwrap_or(0);
            let started_at = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|value| value.as_secs())
                .unwrap_or_default();
            let lease = pmset::Lease {
                previous_value: previous,
                pid: std::process::id(),
                started_at,
            };
            if let Err(error) = pmset::write_lease(&lease) {
                self.error = Some(error.into());
                cx.notify();
                return;
            }
            match pmset::set_sleep_disabled(true) {
                Ok(()) => {
                    if pmset::sleep_disabled() == Some(1) {
                        self.clamshell = true;
                        self.error = None;
                        self.log("Clamshell mode enabled (system sleep disabled)");
                    } else {
                        pmset::clear_lease();
                        self.error =
                            Some("pmset did not report SleepDisabled=1 after authorization".into());
                    }
                }
                Err(error) => {
                    pmset::clear_lease();
                    self.error = Some(error.into());
                }
            }
        } else {
            if !self.clamshell {
                return;
            }
            match pmset::set_sleep_disabled(false) {
                Ok(()) => {
                    pmset::clear_lease();
                    self.clamshell = false;
                    self.error = None;
                    self.log("Clamshell mode disabled (system sleep re-enabled)");
                }
                Err(error) => {
                    self.error = Some(error.into());
                }
            }
        }
        cx.notify();
    }

    /// Panic button: release Matcha's assertions and lease, lower the system
    /// sleep-disable flag, and verify the result. Never touches settings the
    /// user configured elsewhere.
    fn reset_to_defaults(&mut self, cx: &mut Context<Self>) {
        // Ending the session drops the IOKit power assertions automatically.
        self.session = None;
        self.session_trigger = None;
        self.trigger_suppressed = false;
        self.thermal_resume = None;
        self.scheduled_at = None;
        self.persist();

        let mut errors: Vec<String> = Vec::new();
        let owns_lease = pmset::read_lease().is_some();
        if owns_lease || pmset::sleep_disabled() == Some(1) {
            match pmset::set_sleep_disabled(false) {
                Ok(()) => {
                    if pmset::sleep_disabled() == Some(0) {
                        self.log("Reset: SleepDisabled verified at 0");
                    } else {
                        errors.push("SleepDisabled is still not 0 after reset".into());
                    }
                }
                Err(error) => errors.push(error),
            }
        }
        pmset::clear_lease();
        self.clamshell = false;
        self.confirming_reset = false;
        if errors.is_empty() {
            self.error = None;
            self.log("Reset to macOS default power settings");
        } else {
            self.error = Some(errors.join("; ").into());
            self.log("Reset completed with errors");
        }
        let (running, detail) = self.menu_status();
        menu_bar::set_status(running, detail);
        cx.notify();
    }

    /// Thermal circuit breaker: at Serious/Critical thermal state, lower the
    /// clamshell override (bounded, never blocking on the password prompt)
    /// and notify the user. Re-arms once the system cools back down.
    fn enforce_thermal_policy(&mut self) {
        match self.thermal {
            ThermalState::Serious | ThermalState::Critical => {
                let level = if self.thermal == ThermalState::Critical {
                    "critically hot"
                } else {
                    "running hot"
                };
                if !self.thermal_breaker_tripped {
                    self.thermal_breaker_tripped = true;
                    self.log(format!("Thermal protection: system {level}"));
                    let mut notification = format!("System is {level}. ");
                    if self.clamshell {
                        if pmset::try_set_sleep_disabled(false, Duration::from_secs(5)) {
                            self.clamshell = false;
                            pmset::clear_lease();
                            self.log("Thermal protection lowered the clamshell override");
                            notification
                                .push_str("Clamshell mode was disabled to protect your Mac.");
                        } else {
                            self.log(
                                "Thermal protection could not lower clamshell (not authorized); turn it off manually",
                            );
                            notification.push_str("Please disable clamshell mode manually.");
                        }
                        if self.thermal_protection {
                            notification.push_str(" Active sessions will also pause.");
                        }
                    } else if self.thermal_protection {
                        notification.push_str("Matcha will pause active sessions until it cools.");
                    } else {
                        notification
                            .push_str("Thermal protection is off; consider ending your session.");
                    }
                    pmset::notify("Matcha thermal protection", &notification);
                }
                if self.thermal_protection && self.thermal_resume.is_none() {
                    if let Some(session) = self.session.take() {
                        let remaining = session
                            .deadline
                            .map(|deadline| deadline.saturating_duration_since(Instant::now()));
                        let trigger = self.session_trigger.take();
                        self.thermal_resume = Some(ThermalResume { remaining, trigger });
                        self.log("Session paused for thermal protection");
                        let (running, detail) = self.menu_status();
                        menu_bar::set_status(running, detail);
                    }
                }
            }
            ThermalState::Nominal | ThermalState::Fair => {
                self.thermal_breaker_tripped = false;
                if let Some(resume) = self.thermal_resume.take() {
                    if resume
                        .remaining
                        .is_some_and(|remaining| remaining.is_zero())
                    {
                        self.session_trigger = None;
                        self.log("Session ended while paused for thermal protection");
                    } else {
                        match self.start_session(resume.remaining) {
                            Ok(()) => {
                                self.session_trigger = resume.trigger;
                                self.error = None;
                                self.log("Session resumed after thermal cooldown");
                            }
                            Err(error) => {
                                self.error = Some(error.clone().into());
                                self.log(format!("Session could not resume: {error}"));
                            }
                        }
                    }
                    let (running, detail) = self.menu_status();
                    menu_bar::set_status(running, detail);
                }
            }
        }
    }

    fn set_keep_display_awake(&mut self, keep: bool, cx: &mut Context<Self>) {
        self.keep_display_awake = keep;
        if let Some(session) = self.session.as_mut() {
            if (keep || self.dim_display_instead_of_sleep) && session.display_assertion.is_none() {
                match power::Assertion::create(
                    power::AssertionKind::PreventDisplaySleep,
                    SESSION_REASON,
                ) {
                    Ok(assertion) => session.display_assertion = Some(assertion),
                    Err(error) => self.error = Some(error.into()),
                }
            } else if !keep && !self.dim_display_instead_of_sleep {
                session.display_assertion = None;
            }
        }
        self.persist();
        self.log(if keep {
            "Keep display awake enabled"
        } else {
            "Keep display awake disabled"
        });
        cx.notify();
    }

    fn set_dim_display_instead_of_sleep(&mut self, dim: bool, cx: &mut Context<Self>) {
        if self.dim_display_instead_of_sleep == dim {
            return;
        }
        if let Some(session) = self.session.as_mut() {
            if dim {
                let dimmer = match display::DisplayDimmer::dim() {
                    Ok(dimmer) => dimmer,
                    Err(error) => {
                        self.error = Some(error.into());
                        cx.notify();
                        return;
                    }
                };
                if session.display_assertion.is_none() {
                    match power::Assertion::create(
                        power::AssertionKind::PreventDisplaySleep,
                        SESSION_REASON,
                    ) {
                        Ok(assertion) => session.display_assertion = Some(assertion),
                        Err(error) => {
                            drop(dimmer);
                            self.error = Some(error.into());
                            cx.notify();
                            return;
                        }
                    }
                }
                session.display_dimmer = Some(dimmer);
            } else {
                session.display_dimmer = None;
                if !self.keep_display_awake {
                    session.display_assertion = None;
                }
            }
        }
        self.dim_display_instead_of_sleep = dim;
        self.persist();
        self.log(if dim {
            "Display dim mode enabled"
        } else {
            "Display dim mode disabled"
        });
        cx.notify();
    }

    fn persist(&self) {
        let to_config = |entries: &[WatchEntry]| {
            entries
                .iter()
                .map(|entry| config::WatchEntryConfig {
                    name: entry.name.clone(),
                    enabled: entry.enabled,
                })
                .collect()
        };
        config::save(&config::Config {
            keep_display_awake: self.keep_display_awake,
            dim_display_instead_of_sleep: self.dim_display_instead_of_sleep,
            duration_secs: self.duration.map(|value| value.as_secs()),
            battery_cutoff: self.battery_cutoff,
            require_ac: self.require_ac,
            watch_apps: to_config(&self.watch_apps),
            watch_interfaces: to_config(&self.watch_interfaces),
            max_log_size_bytes: self.max_log_size_bytes,
            thermal_protection: self.thermal_protection,
            scheduled_at_epoch: self.scheduled_at.and_then(|at| {
                at.duration_since(UNIX_EPOCH)
                    .ok()
                    .map(|duration| duration.as_secs())
            }),
            schedule_duration_secs: self.schedule_duration.as_secs(),
            terms_version: self.terms_version,
            onboarding_version: if self.onboarding_complete {
                ONBOARDING_VERSION
            } else {
                0
            },
        });
    }

    fn set_terms_checked(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.terms_checked = checked;
        cx.notify();
    }

    fn continue_onboarding(&mut self, cx: &mut Context<Self>) {
        if !self.terms_checked {
            return;
        }
        self.terms_version = TERMS_VERSION;
        self.terms_accepted = true;
        self.onboarding_page = OnboardingPage::AgentSkills;
        self.persist();
        self.log("Terms of Service accepted");
        cx.notify();
    }

    fn finish_onboarding(&mut self, cx: &mut Context<Self>) {
        self.onboarding_complete = true;
        self.persist();
        self.log("Onboarding completed");
        cx.notify();
    }

    fn install_agent_skill(&mut self, harness: agent_skill::Harness, cx: &mut Context<Self>) {
        match agent_skill::install(harness) {
            Ok(path) => {
                if let Some(status) = self
                    .detected_harnesses
                    .iter_mut()
                    .find(|status| status.harness == harness)
                {
                    status.installed = true;
                    status.exists = true;
                    status.skill_path = path.clone();
                }
                self.skill_install_message =
                    Some(format!("Installed for {} at {}", harness.name(), path.display()).into());
                self.log(format!(
                    "Global agent skill installed for {}",
                    harness.name()
                ));
            }
            Err(error) => self.skill_install_message = Some(error.into()),
        }
        cx.notify();
    }

    fn nav_item(&self, section: Section, cx: &mut Context<Self>) -> SidebarMenuItem {
        let entity = cx.entity();
        SidebarMenuItem::new(section.title())
            .icon(Icon::new(section.icon()).text_color(cx.theme().sidebar_foreground))
            .active(self.active == section)
            .on_click(move |_, _, cx| {
                cx.update_entity(&entity, |this, cx| {
                    this.active = section;
                    cx.notify();
                });
            })
    }

    fn render_sidebar(&self, width: Pixels, cx: &mut Context<Self>) -> AnyElement {
        Sidebar::new("matcha-sidebar")
            .collapsible(SidebarCollapsible::None)
            .w(width)
            .header(
                div().px_3().pt_12().pb_3().child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .child(
                            svg()
                                .data(include_bytes!("public/matcha-logo.svg"))
                                .text_color(cx.theme().foreground)
                                .size(px(24.)),
                        )
                        .child(
                            div()
                                .text_base()
                                .font_semibold()
                                .child(Label::new(APP_NAME)),
                        ),
                ),
            )
            .child(
                SidebarGroup::new("Session")
                    .child(SidebarMenu::new().child(self.nav_item(Section::Session, cx))),
            )
            .child(
                SidebarGroup::new("Settings").child(
                    SidebarMenu::new().children(
                        Section::ALL[1..]
                            .iter()
                            .map(|section| self.nav_item(*section, cx)),
                    ),
                ),
            )
            .into_any_element()
    }

    fn render_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match self.active {
            Section::Session => self.render_session(cx),
            Section::Power => self.render_power(cx),
            Section::Triggers => self.render_triggers(window, cx),
            Section::Schedule => self.render_schedule(cx),
            Section::Battery => self.render_battery(cx),
            Section::Logs => self.render_logs(cx),
            Section::About => self.render_about(cx),
        }
        .into_any_element()
    }

    fn render_session(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let running = self.session.is_some() || self.thermal_resume.is_some();
        let toggle = cx.entity();

        let status_title = self.menu_status().1;
        let status_description = if self.thermal_resume.is_some() {
            "Paused while your Mac cools down. Click End session to cancel it."
        } else if running {
            "Your Mac will stay awake until the session ends."
        } else {
            "Your Mac can sleep normally."
        };

        let button = if running {
            Button::new("toggle-session")
                .secondary()
                .label("End session")
        } else {
            Button::new("toggle-session")
                .primary()
                .label("Start session")
        };

        let status_card = setting_row(
            theme,
            status_title,
            status_description.to_string(),
            Some(
                button
                    .on_click(move |_, _, cx| {
                        cx.update_entity(&toggle, |this, cx| this.toggle_session(cx));
                    })
                    .into_any_element(),
            ),
        );

        let power_value = match &self.power {
            power::PowerState::Ac => "AC adapter".to_string(),
            power::PowerState::Battery { percent, charging } => {
                let level = percent
                    .map(|value| format!("{value}%"))
                    .unwrap_or_else(|| "?%".to_string());
                if *charging {
                    format!("Battery {level} · charging")
                } else {
                    format!("Battery {level}")
                }
            }
            power::PowerState::Unknown => "Unknown".to_string(),
        };

        let clamshell = if matches!(self.power, power::PowerState::Battery { .. }) {
            "On battery: closing the lid puts your Mac to sleep."
        } else if self.online_displays > 1 {
            "External display connected: clamshell mode is ready."
        } else {
            "Clamshell mode needs an external display; otherwise keep the lid open."
        };

        let duration_entity = cx.entity();
        let duration_buttons: Vec<AnyElement> = DURATIONS
            .iter()
            .enumerate()
            .map(|(index, (label, value))| {
                let entity = duration_entity.clone();
                let selected = self.duration == *value;
                let mut button = Button::new(format!("duration-{index}"))
                    .ghost()
                    .rounded_full();
                if selected {
                    button = button.secondary();
                } else {
                    button = button.text_color(theme.muted_foreground);
                }
                button
                    .label(*label)
                    .on_click(move |_, _, cx| {
                        cx.update_entity(&entity, move |this, cx| {
                            this.set_duration(DURATIONS[index].1, cx)
                        });
                    })
                    .into_any_element()
            })
            .collect();

        let mut rows =
            vec![
                status_card,
                div()
                    .px_4()
                    .py_4()
                    .child(
                        v_flex()
                            .gap_1()
                            .pb_2()
                            .child(div().text_sm().font_medium().child(Label::new("Duration")))
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                Label::new("End the session automatically after this long."),
                            )),
                    )
                    .child(div().flex().gap_1().children(duration_buttons))
                    .into_any_element(),
                setting_row(theme, "Power source", power_value, None),
                setting_row(theme, "Clamshell", clamshell, None),
            ];
        if let Some(error) = self.error.clone() {
            rows.push(setting_row(theme, "Last error", error.to_string(), None));
        }
        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "Session",
                "Keep your Mac awake while a session is running.",
            ))
            .child(setting_list(&theme, rows))
            .into_any_element()
    }

    fn render_power(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let keep = cx.entity();
        let dim = cx.entity();
        let clamshell = cx.entity();
        let reset_control: AnyElement = if self.confirming_reset {
            let cancel = cx.entity();
            let confirm = cx.entity();
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    Button::new("cancel-reset")
                        .ghost()
                        .rounded_full()
                        .label("Cancel")
                        .on_click(move |_, _, cx| {
                            cx.update_entity(&cancel, |this, cx| {
                                this.confirming_reset = false;
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                )
                .child(
                    Button::new("confirm-reset")
                        .danger()
                        .rounded_full()
                        .label("Confirm reset")
                        .on_click(move |_, _, cx| {
                            cx.update_entity(&confirm, |this, cx| {
                                this.reset_to_defaults(cx);
                            });
                        })
                        .into_any_element(),
                )
                .into_any_element()
        } else {
            let reset = cx.entity();
            Button::new("reset-defaults")
                .secondary()
                .rounded_full()
                .label("Reset…")
                .on_click(move |_, _, cx| {
                    cx.update_entity(&reset, |this, cx| {
                        this.confirming_reset = true;
                        cx.notify();
                    });
                })
                .into_any_element()
        };
        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "Power & Sleep",
                "Control how Matcha treats the display and power.",
            ))
            .child(setting_list(
                &theme,
                vec![
                    setting_row(
                        &theme,
                        "Keep display awake",
                        "Prevent the display from sleeping while a session is active.",
                        Some(
                            Switch::new("keep-display-awake")
                                .checked(self.keep_display_awake)
                                .color(hsla(0.583, 0.96, 0.52, 1.0))
                                .accessibility_label("Keep display awake")
                                .on_change(move |checked, _, cx| {
                                    cx.update_entity(&keep, |this, cx| {
                                        this.set_keep_display_awake(*checked, cx)
                                    });
                                })
                                .into_any_element(),
                        ),
                    ),
                    setting_row(
                        &theme,
                        "Prevent sleep when lid is closed",
                        "Keep the Mac awake in clamshell mode. Requires administrator authorization.",
                        Some(
                            Switch::new("clamshell-mode")
                                .checked(self.clamshell)
                                .color(hsla(0.583, 0.96, 0.52, 1.0))
                                .accessibility_label("Prevent sleep when lid is closed")
                                .on_change(move |checked, _, cx| {
                                    cx.update_entity(&clamshell, |this, cx| {
                                        this.set_clamshell(*checked, cx)
                                    });
                                })
                                .into_any_element(),
                        ),
                    ),
                    setting_row(
                        theme,
                        "Dim display instead of sleeping",
                        "Lower supported displays to 15% during sessions, then restore brightness.",
                        Some(
                            Switch::new("dim-display-instead-of-sleep")
                                .checked(self.dim_display_instead_of_sleep)
                                .color(hsla(0.583, 0.96, 0.52, 1.0))
                                .accessibility_label("Dim display instead of sleeping")
                                .on_change(move |checked, _, cx| {
                                    cx.update_entity(&dim, |this, cx| {
                                        this.set_dim_display_instead_of_sleep(*checked, cx)
                                    });
                                })
                                .into_any_element(),
                        ),
                    ),
                    setting_row(
                        &theme,
                        "Reset to macOS Default Settings",
                        "Release all Matcha power assertions and restore the system sleep setting.",
                        Some(reset_control),
                    ),
                ],
            ))
            .into_any_element()
    }

    fn render_triggers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();

        let status = match (&self.session_trigger, &self.trigger_match) {
            (Some(why), _) => format!("Active session was started by {why}."),
            (None, Some(what)) if self.session.is_some() => {
                format!("Trigger matched ({what}) but a manual session is running.")
            }
            (None, Some(what)) if self.trigger_suppressed => {
                format!("Trigger matched ({what}) but auto-start is paused.")
            }
            (None, Some(what)) => format!("Waiting to start: {what} is active."),
            (None, None) if self.watch_apps.is_empty() && self.watch_interfaces.is_empty() => {
                "Add a process or interface below to arm the triggers.".to_string()
            }
            (None, None) => "No trigger is currently matched.".to_string(),
        };

        let app_chips: Vec<AnyElement> = self
            .watch_apps
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                self.watched_entry(&theme, format!("remove-app-{index}"), entry, true, cx)
            })
            .collect();
        let iface_chips: Vec<AnyElement> = self
            .watch_interfaces
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                self.watched_entry(&theme, format!("remove-iface-{index}"), entry, false, cx)
            })
            .collect();

        let app_picker = self.picker_dialog_button(true, window, cx);
        let iface_picker = self.picker_dialog_button(false, window, cx);

        let apps_group = v_flex()
            .gap_2()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_1()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(Label::new("Watched processes")),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                Label::new(
                                    "Start a session while these process names are running.",
                                ),
                            )),
                    )
                    .child(app_picker),
            )
            .child(if app_chips.is_empty() {
                empty_watch_list(&theme, "No processes added yet.")
            } else {
                setting_list(&theme, app_chips)
            })
            .into_any_element();
        let iface_group = v_flex()
            .gap_2()
            .py_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .child(
                        v_flex()
                            .gap_1()
                            .flex_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(Label::new("Watched network interfaces")),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                Label::new(
                                    "Start a session while an interface is up, e.g. tailscale0.",
                                ),
                            )),
                    )
                    .child(iface_picker),
            )
            .child(if iface_chips.is_empty() {
                empty_watch_list(&theme, "No network interfaces added yet.")
            } else {
                setting_list(&theme, iface_chips)
            })
            .into_any_element();
        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "Triggers",
                "Start a session automatically from processes or network interfaces.",
            ))
            .child(setting_list(
                &theme,
                vec![
                    setting_row(&theme, "Status", status, None),
                    apps_group,
                    iface_group,
                ],
            ))
            .into_any_element()
    }

    fn watched_entry(
        &self,
        theme: &Theme,
        id: String,
        entry: &WatchEntry,
        app: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let name = entry.name.clone();
        let enabled = entry.enabled;
        let toggle_entity = entity.clone();
        let toggle_name = name.clone();
        let remove_entity = entity;
        let remove_name = name.clone();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .py_3()
            .child(
                h_flex()
                    .items_center()
                    .gap_3()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(34.))
                            .rounded_lg()
                            .bg(theme.secondary)
                            .child(if app {
                                IconName::SquareTerminal
                            } else {
                                IconName::Network
                            }),
                    )
                    .child(
                        v_flex()
                            .gap_1()
                            .flex_1()
                            .min_w(px(0.))
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(Label::new(name.clone())),
                            )
                            .child(div().text_xs().text_color(theme.muted_foreground).child(
                                Label::new(if app { "Process" } else { "Network interface" }),
                            )),
                    ),
            )
            .child(
                h_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Switch::new(format!("toggle-{id}"))
                            .small()
                            .checked(enabled)
                            .color(hsla(0.583, 0.96, 0.52, 1.0))
                            .accessibility_label(format!("Enable {name}"))
                            .on_change(move |checked, _, cx| {
                                let name = toggle_name.clone();
                                cx.update_entity(&toggle_entity, move |this, cx| {
                                    let list = if app {
                                        &mut this.watch_apps
                                    } else {
                                        &mut this.watch_interfaces
                                    };
                                    if let Some(entry) =
                                        list.iter_mut().find(|entry| entry.name == name)
                                    {
                                        entry.enabled = *checked;
                                    }
                                    this.log(format!(
                                        "{} trigger {}: {name}",
                                        if app { "Process" } else { "Network interface" },
                                        if *checked { "enabled" } else { "disabled" }
                                    ));
                                    this.evaluate_triggers();
                                    this.persist();
                                    cx.notify();
                                });
                            }),
                    )
                    .child(
                        Button::new(id)
                            .ghost()
                            .icon(IconName::Close)
                            .accessibility_label(format!("Remove {name}"))
                            .on_click(move |_, _, cx| {
                                let name = remove_name.clone();
                                cx.update_entity(&remove_entity, move |this, cx| {
                                    if app {
                                        this.watch_apps.retain(|entry| entry.name != name);
                                    } else {
                                        this.watch_interfaces.retain(|entry| entry.name != name);
                                    }
                                    this.log(format!(
                                        "{} trigger removed: {name}",
                                        if app { "Process" } else { "Network interface" }
                                    ));
                                    this.evaluate_triggers();
                                    this.persist();
                                    cx.notify();
                                });
                            }),
                    ),
            )
            .into_any_element()
    }

    /// Reload the list of running process names in the background.
    fn refresh_app_options(&mut self, cx: &mut Context<Self>) {
        if self.apps_loading {
            return;
        }
        self.apps_loading = true;
        self._app_loader = Some(cx.spawn(async |view: WeakEntity<Self>, cx: &mut AsyncApp| {
            let processes = smol::unblock(pickers::running_processes).await;
            let _ = view.update(cx, |this, cx| {
                this.app_options = processes;
                this.apps_loading = false;
                cx.notify();
            });
        }));
    }

    /// Reload the network-interface list in the background.
    fn refresh_iface_options(&mut self, cx: &mut Context<Self>) {
        if self.ifaces_loading {
            return;
        }
        self.ifaces_loading = true;
        self._iface_loader = Some(cx.spawn(async |view: WeakEntity<Self>, cx: &mut AsyncApp| {
            let interfaces = smol::unblock(pickers::network_interfaces).await;
            let _ = view.update(cx, |this, cx| {
                this.iface_options = interfaces;
                this.ifaces_loading = false;
                cx.notify();
            });
        }));
    }

    fn add_watch_entry(&mut self, name: String, app: bool, cx: &mut Context<Self>) {
        let list = if app {
            &mut self.watch_apps
        } else {
            &mut self.watch_interfaces
        };
        if !list
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(&name))
        {
            list.push(WatchEntry {
                name: name.clone(),
                enabled: true,
            });
            self.persist();
            self.log(format!(
                "{} trigger added: {name}",
                if app { "Process" } else { "Network interface" }
            ));
        }
        cx.notify();
    }

    /// A modal searchable picker for process names or network interfaces.
    fn picker_dialog_button(
        &mut self,
        app: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = if app { "app" } else { "iface" };
        let search = if app {
            &mut self.app_search
        } else {
            &mut self.iface_search
        };
        if search.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder(if app {
                    "Search process names…"
                } else {
                    "Search interface names…"
                })
            });
            cx.observe(&input, |_, _, cx| cx.notify()).detach();
            *search = Some(input);
        }
        let search = search.clone().unwrap();
        let entity = cx.entity();
        let title = if app {
            "Add a process trigger"
        } else {
            "Add a network trigger"
        };
        let helper = if app {
            "Choose a running process or enter a name to watch when it starts."
        } else {
            "Choose a detected interface or enter a device name such as tailscale0."
        };

        Button::new(format!("{kind}-picker-trigger"))
            .secondary()
            .icon(IconName::Plus)
            .label(if app { "Add process" } else { "Add interface" })
            .on_click(move |_, window, cx| {
                search.update(cx, |state, cx| {
                    state.set_value("", window, cx);
                });
                cx.update_entity(&entity, |this, cx| {
                    if app {
                        this.refresh_app_options(cx);
                    } else {
                        this.refresh_iface_options(cx);
                    }
                });

                let dialog_search = search.clone();
                let dialog_entity = entity.clone();
                let initial_focus = Rc::new(Cell::new(true));
                window.open_dialog(cx, move |dialog, _, _| {
                    let content_search = dialog_search.clone();
                    let content_entity = dialog_entity.clone();
                    let content_initial_focus = initial_focus.clone();
                    dialog.title(title).width(px(480.)).content(
                        move |content: DialogContent, window, cx| {
                            if content_initial_focus.replace(false) {
                                content_search.focus_handle(cx).focus(window, cx);
                            }
                            let raw_query = content_search
                                .read_with(cx, |state, _| state.value().trim().to_string());
                            let query = raw_query.to_lowercase();
                            let theme = cx.theme().clone();
                            let (entries, loading, watched) =
                                content_entity.read_with(cx, |this, _| {
                                    let entries: Vec<(String, String)> = if app {
                                        this.app_options
                                            .iter()
                                            .map(|name| (name.clone(), name.clone()))
                                            .collect()
                                    } else {
                                        this.iface_options
                                            .iter()
                                            .map(|iface| (iface.name.clone(), iface.label()))
                                            .collect()
                                    };
                                    let watched: Vec<String> = (if app {
                                        &this.watch_apps
                                    } else {
                                        &this.watch_interfaces
                                    })
                                    .iter()
                                    .map(|entry| entry.name.clone())
                                    .collect();
                                    let loading = if app {
                                        this.apps_loading
                                    } else {
                                        this.ifaces_loading
                                    };
                                    (entries, loading, watched)
                                });

                            let entries_empty = entries.is_empty();
                            let can_add_custom = !raw_query.is_empty()
                                && !entries.iter().any(|(name, label)| {
                                    name.eq_ignore_ascii_case(&raw_query)
                                        || label.eq_ignore_ascii_case(&raw_query)
                                })
                                && !watched
                                    .iter()
                                    .any(|name| name.eq_ignore_ascii_case(&raw_query));
                            let mut rows: Vec<AnyElement> = entries
                                .into_iter()
                                .filter(|(_, label)| {
                                    query.is_empty() || label.to_lowercase().contains(&query)
                                })
                                .map(|(name, label)| {
                                    let added = watched
                                        .iter()
                                        .any(|watched| watched.eq_ignore_ascii_case(&name));
                                    let icon = if app {
                                        IconName::SquareTerminal
                                    } else {
                                        IconName::Network
                                    };
                                    let row = Button::new(format!("pick-{kind}-{name}"))
                                        .ghost()
                                        .w_full()
                                        .justify_start()
                                        .icon(icon)
                                        .label(if added {
                                            format!("{label} · Added")
                                        } else {
                                            label
                                        });
                                    if added {
                                        row.disabled(true).into_any_element()
                                    } else {
                                        let row_entity = content_entity.clone();
                                        let row_search = content_search.clone();
                                        row.on_click(move |_, window, cx| {
                                            let name = name.clone();
                                            row_search.update(cx, |state, cx| {
                                                state.set_value("", window, cx);
                                            });
                                            cx.update_entity(&row_entity, move |this, cx| {
                                                this.add_watch_entry(name, app, cx);
                                            });
                                            window.close_dialog(cx);
                                        })
                                        .into_any_element()
                                    }
                                })
                                .collect();

                            if can_add_custom {
                                let custom_name = raw_query.clone();
                                let custom_entity = content_entity.clone();
                                let custom_search = content_search.clone();
                                rows.push(
                                    Button::new(format!("add-custom-{kind}"))
                                        .ghost()
                                        .w_full()
                                        .justify_start()
                                        .icon(IconName::Plus)
                                        .label(format!("Add ‘{custom_name}’"))
                                        .on_click(move |_, window, cx| {
                                            let name = custom_name.clone();
                                            custom_search.update(cx, |state, cx| {
                                                state.set_value("", window, cx);
                                            });
                                            cx.update_entity(&custom_entity, move |this, cx| {
                                                this.add_watch_entry(name, app, cx);
                                            });
                                            window.close_dialog(cx);
                                        })
                                        .into_any_element(),
                                );
                            }

                            let list = if loading && entries_empty && raw_query.is_empty() {
                                div()
                                    .w_full()
                                    .px_2()
                                    .py_3()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(Label::new(if app {
                                        "Loading running processes…"
                                    } else {
                                        "Loading network interfaces…"
                                    }))
                                    .into_any_element()
                            } else if rows.is_empty() {
                                div()
                                    .w_full()
                                    .px_2()
                                    .py_3()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(Label::new(if query.is_empty() {
                                        if app {
                                            "No running processes found."
                                        } else {
                                            "No network interfaces found."
                                        }
                                    } else {
                                        "No matches"
                                    }))
                                    .into_any_element()
                            } else {
                                div()
                                    .w_full()
                                    .max_h(px(320.))
                                    .overflow_y_scrollbar()
                                    .children(rows)
                                    .into_any_element()
                            };

                            content.child(
                                v_flex()
                                    .w_full()
                                    .gap_3()
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child(Label::new(helper)),
                                    )
                                    .child(Input::new(&content_search))
                                    .child(list),
                            )
                        },
                    )
                });
            })
            .into_any_element()
    }

    fn render_schedule(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let delay_entity = cx.entity();
        let delay_buttons: Vec<AnyElement> = SCHEDULE_DELAYS
            .iter()
            .enumerate()
            .map(|(index, (label, seconds))| {
                let entity = delay_entity.clone();
                let seconds = *seconds;
                let selected = self.schedule_delay.as_secs() == seconds;
                let mut button = Button::new(format!("schedule-delay-{index}"))
                    .ghost()
                    .rounded_full();
                if selected {
                    button = button.secondary();
                } else {
                    button = button.text_color(theme.muted_foreground);
                }
                button
                    .label(*label)
                    .on_click(move |_, _, cx| {
                        cx.update_entity(&entity, |this, cx| {
                            this.set_schedule_delay(Duration::from_secs(seconds), cx)
                        });
                    })
                    .into_any_element()
            })
            .collect();
        let duration_entity = cx.entity();
        let duration_buttons: Vec<AnyElement> = SCHEDULE_DURATIONS
            .iter()
            .enumerate()
            .map(|(index, (label, seconds))| {
                let entity = duration_entity.clone();
                let seconds = *seconds;
                let selected = self.schedule_duration.as_secs() == seconds;
                let mut button = Button::new(format!("schedule-duration-{index}"))
                    .ghost()
                    .rounded_full();
                if selected {
                    button = button.secondary();
                } else {
                    button = button.text_color(theme.muted_foreground);
                }
                button
                    .label(*label)
                    .on_click(move |_, _, cx| {
                        cx.update_entity(&entity, |this, cx| {
                            this.set_schedule_duration(Duration::from_secs(seconds), cx)
                        });
                    })
                    .into_any_element()
            })
            .collect();

        let schedule_control = if let Some(at) = self.scheduled_at {
            let remaining = at.duration_since(SystemTime::now()).unwrap_or_default();
            let cancel = cx.entity();
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(Label::new(format!(
                            "Starts in {} for {}",
                            format_duration(remaining),
                            format_duration(self.schedule_duration)
                        ))),
                )
                .child(
                    Button::new("cancel-scheduled-session")
                        .secondary()
                        .label("Cancel")
                        .on_click(move |_, _, cx| {
                            cx.update_entity(&cancel, |this, cx| this.cancel_scheduled_session(cx));
                        }),
                )
                .into_any_element()
        } else {
            let schedule = cx.entity();
            Button::new("schedule-session")
                .primary()
                .label("Schedule session")
                .on_click(move |_, _, cx| {
                    cx.update_entity(&schedule, |this, cx| this.schedule_session(cx));
                })
                .into_any_element()
        };

        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "Schedule",
                "Start a one-time session after a short delay.",
            ))
            .child(setting_list(
                &theme,
                vec![
                    setting_row(
                        &theme,
                        "Start after",
                        "Matcha starts the session after this delay.",
                        Some(
                            div()
                                .flex()
                                .gap_1()
                                .children(delay_buttons)
                                .into_any_element(),
                        ),
                    ),
                    setting_row(
                        &theme,
                        "Session length",
                        "The scheduled session ends automatically.",
                        Some(
                            div()
                                .flex()
                                .gap_1()
                                .children(duration_buttons)
                                .into_any_element(),
                        ),
                    ),
                    setting_row(
                        &theme,
                        "Scheduled session",
                        "The schedule is saved and restored when Matcha reopens.",
                        Some(schedule_control),
                    ),
                ],
            ))
            .into_any_element()
    }

    fn render_battery(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let thermal_detail = match self.thermal {
            ThermalState::Nominal => "Normal".to_string(),
            ThermalState::Fair => "Warm".to_string(),
            ThermalState::Serious if self.thermal_protection => {
                "Hot; sessions will pause".to_string()
            }
            ThermalState::Critical if self.thermal_protection => {
                "Critical; sessions are paused".to_string()
            }
            ThermalState::Serious | ThermalState::Critical => "Hot; protection is off".to_string(),
        };
        let detail = match &self.power {
            power::PowerState::Ac => "Running on AC power.".to_string(),
            power::PowerState::Battery { percent, charging } => {
                let level = percent
                    .map(|value| format!("{value}%"))
                    .unwrap_or_else(|| "?%".to_string());
                if *charging {
                    format!("Running on battery ({level}), charging.")
                } else {
                    format!("Running on battery ({level}).")
                }
            }
            power::PowerState::Unknown => "Power state unknown.".to_string(),
        };

        let cutoff_entity = cx.entity();
        let cutoff_buttons: Vec<AnyElement> = CUTOFFS
            .iter()
            .enumerate()
            .map(|(index, (label, value))| {
                let entity = cutoff_entity.clone();
                let selected = self.battery_cutoff == *value;
                let mut button = Button::new(format!("cutoff-{index}"))
                    .ghost()
                    .rounded_full();
                if selected {
                    button = button.secondary();
                } else {
                    button = button.text_color(theme.muted_foreground);
                }
                button
                    .label(*label)
                    .on_click(move |_, _, cx| {
                        cx.update_entity(&entity, move |this, cx| {
                            this.set_battery_cutoff(CUTOFFS[index].1, cx)
                        });
                    })
                    .into_any_element()
            })
            .collect();

        let ac_entity = cx.entity();
        let thermal_entity = cx.entity();
        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "Battery",
                "End sessions automatically when the battery runs low.",
            ))
            .child(setting_list(
                &theme,
                vec![
                    setting_row(theme, "Current power", detail, None),
                    setting_row(
                        &theme,
                        "Battery cutoff",
                        "End the session automatically when the battery drops to this level.",
                        Some(div().flex().gap_1().children(cutoff_buttons).into_any_element()),
                    ),
                    setting_row(
                        &theme,
                        "Require AC power",
                        "Only run sessions while plugged into AC power.",
                        Some(
                            Switch::new("require-ac")
                                .checked(self.require_ac)
                                .color(hsla(0.583, 0.96, 0.52, 1.0))
                                .accessibility_label("Require AC power")
                                .on_change(move |checked, _, cx| {
                                    cx.update_entity(&ac_entity, |this, cx| {
                                        this.set_require_ac(*checked, cx)
                                    });
                                })
                                .into_any_element(),
                        ),
                    ),
                    setting_row(
                        theme,
                        "Thermal protection",
                        format!(
                            "{thermal_detail}. Matcha pauses sessions when macOS reports serious or critical thermal pressure, then resumes after it eases. macOS does not provide a fixed temperature threshold."
                        ),
                        Some(
                            Switch::new("thermal-protection")
                                .checked(self.thermal_protection)
                                .color(hsla(0.583, 0.96, 0.52, 1.0))
                                .accessibility_label("Thermal protection")
                                .on_change(move |checked, _, cx| {
                                    cx.update_entity(&thermal_entity, |this, cx| {
                                        this.set_thermal_protection(*checked, cx)
                                    });
                                })
                                .into_any_element(),
                        ),
                    ),
                ],
            ))
            .into_any_element()
    }

    fn render_logs(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let body = if self.events.is_empty() {
            div()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(Label::new("No events yet."))
                .into_any_element()
        } else {
            v_flex()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .overflow_hidden()
                .children(self.events.iter().map(|event| {
                    div()
                        .flex()
                        .items_start()
                        .gap_3()
                        .px_3()
                        .py_3()
                        .border_b_1()
                        .border_color(theme.border)
                        .child(
                            v_flex()
                                .w(px(156.))
                                .flex_shrink_0()
                                .gap_1()
                                .child(
                                    div()
                                        .self_start()
                                        .px_2()
                                        .py_1()
                                        .rounded_full()
                                        .bg(theme.secondary)
                                        .text_xs()
                                        .text_color(theme.secondary_foreground)
                                        .child(Label::new(event.category.clone())),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(Label::new(logs::format_timestamp(event.timestamp))),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .text_sm()
                                .child(Label::new(event.message.clone())),
                        )
                }))
                .into_any_element()
        };
        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "Logs",
                "Event categories, full local timestamps, and session and settings details.",
            ))
            .child(body)
            .into_any_element()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        v_flex()
            .gap_3()
            .child(page_heading(
                &theme,
                "About",
                "A keep-awake utility for macOS.",
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_3()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(240.))
                            .gap_2()
                            .p_4()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme.border)
                            .child(div().text_base().font_medium().child(Label::new(APP_NAME)))
                            .child(div().text_sm().text_color(theme.muted_foreground).child(
                                Label::new("Keep your Mac awake while sessions are running."),
                            )),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(140.))
                            .gap_1()
                            .p_4()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(Label::new("VERSION")),
                            )
                            .child(div().text_sm().font_medium().child(Label::new("0.1.0"))),
                    ),
            )
            .into_any_element()
    }

    fn render_onboarding(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.onboarding_page {
            OnboardingPage::Terms => self.render_terms_page(cx),
            OnboardingPage::AgentSkills => self.render_agent_skills_page(cx),
        }
    }

    fn render_terms_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let entity = cx.entity();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.background)
            .px_6()
            .py_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(600.))
                    .gap_3()
                    .p_5()
                    .max_h(px(540.))
                    .overflow_y_scrollbar()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_3()
                            .child(
                                svg()
                                    .data(include_bytes!("public/matcha-logo.svg"))
                                    .text_color(theme.foreground)
                                    .size(px(36.)),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .child(Label::new("Welcome to Matcha · 1 of 2")),
                                    )
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child(Label::new("Review the Terms of Service to continue.")),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_3()
                            .max_h(px(240.))
                            .overflow_y_scrollbar()
                            .p_4()
                            .rounded_lg()
                            .border_1()
                            .border_color(theme.border)
                            .child(
                                div()
                                    .text_base()
                                    .font_medium()
                                    .child(Label::new("Terms of Service")),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(Label::new(
                                        "Matcha provides session, trigger, scheduling, display, and power-management controls for macOS. You are responsible for choosing and monitoring the settings you enable. Matcha depends on macOS, your hardware, and connected displays, and cannot guarantee uninterrupted operation, that every power action will succeed, or that use will be safe. Monitor temperature, power, and ventilation, and stop using Matcha if conditions become unsafe.",
                                    )),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(Label::new(
                                        "Clamshell mode changes your Mac's system-wide sleep behavior and requires administrator authorization. It can increase heat and battery use. Use it only with suitable ventilation and an external display, and do not place an awake Mac in an enclosed space.",
                                    )),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.muted_foreground)
                                    .child(Label::new(
                                        "Matcha is provided as is, to the extent permitted by law. You are responsible for saving your work and checking that your Mac is in a safe operating environment. These terms do not limit rights that cannot be limited under applicable law.",
                                    )),
                            ),
                    )
                    .child(
                        Checkbox::new("terms-of-service-agreement")
                            .checked(self.terms_checked)
                            .label("I have read and agree to the Terms of Service.")
                            .on_change(move |checked, _, cx| {
                                cx.update_entity(&entity, |this, cx| {
                                    this.set_terms_checked(*checked, cx)
                                });
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .child({
                                let entity = cx.entity();
                                Button::new("continue-onboarding")
                                    .primary()
                                    .disabled(!self.terms_checked)
                                    .label("Agree and continue")
                                    .on_click(move |_, _, cx| {
                                        cx.update_entity(&entity, |this, cx| {
                                            this.continue_onboarding(cx)
                                        });
                                    })
                            }),
                    ),
            )
            .into_any_element()
    }

    fn render_agent_skills_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let rows: Vec<_> = self
            .detected_harnesses
            .iter()
            .map(|status| {
                let harness = status.harness;
                let entity = cx.entity();
                let action = if status.detected {
                    Button::new(format!("install-agent-skill-{}", harness.id()))
                        .small()
                        .disabled(status.installed)
                        .label(if status.installed {
                            "Added globally"
                        } else if status.exists {
                            "Replace global skill"
                        } else {
                            "Add skill globally"
                        })
                        .on_click(move |_, _, cx| {
                            cx.update_entity(&entity, |this, cx| {
                                this.install_agent_skill(harness, cx)
                            });
                        })
                        .into_any_element()
                } else {
                    div()
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(Label::new("Install the CLI to enable"))
                        .into_any_element()
                };
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap_3()
                    .p_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_medium()
                                    .child(Label::new(harness.name())),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(theme.secondary)
                                    .text_color(if status.detected {
                                        theme.foreground
                                    } else {
                                        theme.muted_foreground
                                    })
                                    .child(Label::new(match (status.detected, status.installed) {
                                        (true, true) => "Detected · skill installed",
                                        (true, false) => "Detected",
                                        (false, _) => "Not detected",
                                    })),
                            ),
                    )
                    .child(action)
                    .into_any_element()
            })
            .collect();
        let entity = cx.entity();
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.background)
            .px_6()
            .py_6()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(600.))
                    .gap_3()
                    .p_5()
                    .max_h(px(540.))
                    .overflow_y_scrollbar()
                    .rounded_xl()
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_3()
                            .child(
                                svg()
                                    .data(include_bytes!("public/matcha-logo.svg"))
                                    .text_color(theme.foreground)
                                    .size(px(36.)),
                            )
                            .child(
                                v_flex()
                                    .gap_1()
                                    .child(
                                        div()
                                            .text_xl()
                                            .font_semibold()
                                            .child(Label::new("Agent skills · 2 of 2")),
                                    )
                                    .child(
                                        div().text_sm().text_color(theme.muted_foreground).child(
                                            Label::new(
                                                "Add Matcha's CLI guide to any detected harness.",
                                            ),
                                        ),
                                    ),
                            ),
                    )
                    .children(rows)
                    .when_some(self.skill_install_message.clone(), |element, message| {
                        element.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(Label::new(message)),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child({
                                let entity = entity.clone();
                                Button::new("onboarding-back")
                                    .ghost()
                                    .label("Back")
                                    .on_click(move |_, _, cx| {
                                        cx.update_entity(&entity, |this, cx| {
                                            this.onboarding_page = OnboardingPage::Terms;
                                            cx.notify();
                                        });
                                    })
                            })
                            .child(
                                Button::new("finish-onboarding")
                                    .primary()
                                    .label("Finish")
                                    .on_click(move |_, _, cx| {
                                        cx.update_entity(&entity, |this, cx| {
                                            this.finish_onboarding(cx)
                                        });
                                    }),
                            ),
                    ),
            )
            .into_any_element()
    }
}

impl Render for Matcha {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.terms_accepted || !self.onboarding_complete {
            return self.render_onboarding(cx);
        }
        let window_bg = cx.theme().background;
        let window_fg = cx.theme().foreground;
        let window_width = _window.bounds().size.width;
        let sidebar_width = if window_width < px(680.) {
            px(156.)
        } else {
            SIDEBAR_WIDTH
        };
        let sidebar = self.render_sidebar(sidebar_width, cx);
        let content = self.render_content(_window, cx);
        let content_width = (window_width - sidebar_width).max(px(0.)).min(px(1040.));
        let (session_running, _) = self.menu_status();
        let status_label = if session_running { "Active" } else { "Idle" };
        let status_color = if session_running {
            hsla(0.37, 0.48, 0.54, 1.0)
        } else {
            cx.theme().muted_foreground
        };
        let theme = cx.theme();
        div()
            .relative()
            .flex()
            .size_full()
            .bg(window_bg)
            .text_color(window_fg)
            .child(sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .child(
                        h_flex()
                            .px_6()
                            .pt_12()
                            .pb_4()
                            .justify_between()
                            .items_center()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(Label::new("Settings")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(Label::new("/")),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_medium()
                                            .child(Label::new(self.active.title())),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(div().size(px(7.)).rounded_full().bg(status_color))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(theme.muted_foreground)
                                            .child(Label::new(status_label)),
                                    ),
                            ),
                    )
                    .child(
                        div().flex_1().overflow_y_scrollbar().child(
                            div()
                                .w_full()
                                .flex()
                                .justify_center()
                                .child(div().w(content_width).px_6().pt_6().pb_8().child(content)),
                        ),
                    ),
            )
            .into_any_element()
    }
}

fn page_heading(theme: &Theme, _title: &str, subtitle: &str) -> impl IntoElement {
    v_flex().pb_3().child(
        div()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child(Label::new(subtitle)),
    )
}

fn setting_row(
    theme: &Theme,
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: Option<AnyElement>,
) -> AnyElement {
    let mut row = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_4()
        .px_4()
        .py_4()
        .child(
            v_flex()
                .gap_1()
                .flex_1()
                .min_w(px(0.))
                .child(div().text_sm().font_medium().child(Label::new(title)))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::NORMAL)
                        .text_color(hsla(
                            theme.muted_foreground.h,
                            theme.muted_foreground.s,
                            0.48,
                            theme.muted_foreground.a,
                        ))
                        .child(Label::new(description)),
                ),
        );
    if let Some(control) = control {
        row = row.child(control);
    }
    row.into_any_element()
}

fn row_divider(theme: &Theme) -> AnyElement {
    div().h_px().bg(theme.border).into_any_element()
}

fn setting_list(theme: &Theme, rows: Vec<AnyElement>) -> AnyElement {
    let mut list = v_flex()
        .rounded_lg()
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .overflow_hidden();
    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            list = list.child(row_divider(theme));
        }
        list = list.child(row);
    }
    list.into_any_element()
}

fn empty_watch_list(theme: &Theme, message: &str) -> AnyElement {
    div()
        .w_full()
        .px_3()
        .py_3()
        .rounded_lg()
        .border_1()
        .border_color(theme.border)
        .text_sm()
        .text_color(theme.muted_foreground)
        .child(Label::new(message.to_string()))
        .into_any_element()
}

fn format_duration(elapsed: Duration) -> String {
    let total = elapsed.as_secs();
    format!(
        "{:02}:{:02}:{:02}",
        total / 3600,
        (total % 3600) / 60,
        total % 60
    )
}

fn format_duration_option(duration: Option<Duration>) -> String {
    duration
        .map(format_duration)
        .unwrap_or_else(|| "Indefinite".to_string())
}

pub(crate) fn open_main_window(cx: &mut App, matcha: Entity<Matcha>) {
    let bounds = Bounds::centered(None, size(px(880.0), px(600.0)), cx);
    gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(APP_NAME.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(16.), px(14.))),
            }),
            ..Default::default()
        },
        cx,
        move |_, _| matcha,
    )
    .detach_and_log_err(cx);
    cx.activate(true);
}

fn main() {
    let mut process_args = std::env::args();
    let invoked_name = process_args
        .next()
        .and_then(|value| {
            std::path::PathBuf::from(value)
                .file_name()
                .map(|name| name.to_owned())
        })
        .and_then(|name| name.into_string().ok())
        .unwrap_or_default();
    let args: Vec<String> = process_args.collect();
    if args.is_empty() && invoked_name == "matcha" {
        let help = vec!["help".to_string()];
        std::process::exit(cli::run(&help).unwrap_or(0));
    }
    if let Some(exit_code) = cli::run(&args) {
        std::process::exit(exit_code);
    }
    let reopen_matcha = Rc::new(RefCell::new(None::<Entity<Matcha>>));
    let reopen_handle = reopen_matcha.clone();
    let app = gpui_kit::application().with_assets(gpui_kit::assets::Assets);
    app.on_reopen(move |cx| {
        if !cx.windows().is_empty() {
            cx.activate(true);
            return;
        }
        if let Some(matcha) = reopen_handle.borrow().clone() {
            open_main_window(cx, matcha);
        }
    });
    app.run(move |cx| {
        gpui_kit::init(cx);
        theme::apply(cx);
        let restored_display_brightness = display::restore_stale();
        // Build the app entity up front so the menu-bar popover can
        // route its actions back into it.
        let matcha = cx.new(|cx| Matcha::new(cx));
        if restored_display_brightness {
            matcha.update(cx, |this, cx| {
                this.log("Restored display brightness after an interrupted session");
                cx.notify();
            });
        }
        *reopen_matcha.borrow_mut() = Some(matcha.clone());
        menu_bar::install(cx.to_async(), matcha.clone());
        // Fail-safe: lower a Matcha-owned `disablesleep` override when
        // the app quits so the lid-close protection is never left off.
        cx.on_app_quit(|_cx| async {
            pmset::release_on_quit();
        })
        .detach();
        open_main_window(cx, matcha);
    });
}
