//! Menu-bar badge and popover in the right-hand system menu (the status area
//! next to the clock). GPUI has no tray/status-item/popover API, so this
//! module talks to AppKit directly with the same `objc2` crates GPUI's macOS
//! driver uses.
//!
//! The item shows the Matcha logo from `src/public` while a keep-awake
//! session runs, and the same logo with a red crossed-circle badge when idle.
//! The badge carries real colors, so the images are not template images;
//! instead each state has a light/dark variant picked from the app's
//! effective appearance. The trigger poller calls [`set_status`] every couple
//! of seconds, so appearance changes (e.g. switching to light mode) are
//! picked up shortly after they happen.
//!
//! Clicking the item opens a transient [`NSPopover`] anchored to the status
//! button: a status line, a start/end session button, and a quit button.
//! Those controls are plain AppKit views whose actions run through
//! [`MenuDelegate`], which forwards session toggles into GPUI via the
//! [`AsyncApp`] and entity handle captured at [`install`].
//! All entry points are main-thread-only; calls from other threads are ignored.

use std::cell::{Cell, RefCell};

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread as _, MainThreadOnly as _, msg_send, sel};
use objc2_app_kit::{
    NSAppearanceNameDarkAqua, NSApplication, NSBezelStyle, NSButton, NSImage, NSPopover,
    NSPopoverBehavior, NSStatusBar, NSStatusBarButton, NSStatusItem, NSTextField,
    NSVariableStatusItemLength, NSView, NSViewController,
};
use objc2_core_foundation::{CGRect, CGSize};
use objc2_foundation::{NSData, NSObject, NSObjectProtocol, NSPoint, NSRectEdge, NSString};

use crate::Matcha;

/// Menu-bar icon square; the logo artwork fills most of its viewBox, so this
/// lands the visible glyph at roughly the size of system status icons.
const ICON_SIZE: f64 = 20.0;

/// Popover content size in points. AppKit views use a bottom-left origin.
const POPOVER_WIDTH: f64 = 280.0;
const POPOVER_HEIGHT: f64 = 150.0;

/// Popover status line while no session runs.
const IDLE_DETAIL: &str = "No active session";

const LOGO_ACTIVE_DARK: &[u8] = include_bytes!("public/matcha-logo.svg");
const LOGO_ACTIVE_LIGHT: &[u8] = include_bytes!("public/matcha-logo-light.svg");
const LOGO_INACTIVE_DARK: &[u8] = include_bytes!("public/matcha-logo-inactive.svg");
const LOGO_INACTIVE_LIGHT: &[u8] = include_bytes!("public/matcha-logo-inactive-light.svg");
const APP_ICON: &[u8] = include_bytes!("public/matcha.icns");

// SAFETY (`define_class!`):
// - The superclass `NSObject` only requires standard memory management, which
//   the `init` call upholds.
// - `MenuDelegate` does not implement `Drop`.
// - The actions only run on the main thread (AppKit invokes them from the
//   main run loop), and the quit path re-checks with `MainThreadMarker`.
objc2::define_class!(
    #[unsafe(super(NSObject))]
    #[name = "MatchaMenuBarDelegate"]
    struct MenuDelegate;

    impl MenuDelegate {
        #[unsafe(method(togglePopover:))]
        fn toggle_popover(&self, _sender: &AnyObject) {
            toggle_popover();
        }

        #[unsafe(method(toggleSession:))]
        fn toggle_session(&self, _sender: &AnyObject) {
            toggle_session();
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: &AnyObject) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            NSApplication::sharedApplication(mtm).terminate(None);
        }
    }

    unsafe impl NSObjectProtocol for MenuDelegate {}
);

impl MenuDelegate {
    fn new(_mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

struct StatusBadge {
    /// Keeps the status item alive; the button is what we repaint.
    _item: Retained<NSStatusItem>,
    button: Retained<NSStatusBarButton>,
    /// `[dark, light]` variants, indexed by the current menu-bar appearance.
    active: [Retained<NSImage>; 2],
    inactive: [Retained<NSImage>; 2],
    /// The transient popover anchored to the status button; it retains the
    /// content controller, views, and subviews.
    popover: Retained<NSPopover>,
    /// Action target of the button and the popover controls; AppKit only
    /// holds targets weakly, so we must keep it alive.
    _delegate: Retained<MenuDelegate>,
    status_label: Retained<NSTextField>,
    session_button: Retained<NSButton>,
}

thread_local! {
    static BADGE: RefCell<Option<StatusBadge>> = const { RefCell::new(None) };
    /// Last painted state `(running, dark)`, so redundant updates skip the
    /// AppKit round-trip.
    static PAINTED: Cell<Option<(bool, bool)>> = const { Cell::new(None) };
    /// GPUI handles the menu actions route through; installed once.
    static APP: RefCell<Option<(AsyncApp, Entity<Matcha>)>> = const { RefCell::new(None) };
}

/// Create the badge and its popover, and show the idle state. The GPUI
/// handles let menu actions reach the app; safe to call more than once.
pub fn install(async_app: AsyncApp, matcha: Entity<Matcha>) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let app_icon_data = NSData::from_vec(APP_ICON.to_vec());
    if let Some(app_icon) = NSImage::initWithData(NSImage::alloc(), &app_icon_data) {
        unsafe {
            NSApplication::sharedApplication(mtm).setApplicationIconImage(Some(&app_icon));
        }
    }
    APP.with(|app| {
        if app.borrow().is_none() {
            *app.borrow_mut() = Some((async_app, matcha));
        }
    });
    BADGE.with(|badge| {
        if badge.borrow().is_none() {
            *badge.borrow_mut() = Some(build_badge(mtm));
        }
    });
    set_status(false, IDLE_DETAIL.to_string());
}

/// Show the active logo (running) or the badged logo (idle) on the badge, in
/// the variant matching the current appearance, and refresh the popover text.
/// Cheap enough to call on every poll tick; the icon swap is skipped when
/// nothing changed, but the popover detail always refreshes so the elapsed
/// time stays current.
pub fn set_status(running: bool, detail: String) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let dark = is_dark_menu_bar(mtm);
    BADGE.with(|badge| {
        if let Some(status) = badge.borrow().as_ref() {
            if PAINTED.with(|painted| painted.get()) != Some((running, dark)) {
                let variants = if running {
                    &status.active
                } else {
                    &status.inactive
                };
                status.button.setImage(Some(&variants[usize::from(dark)]));
                PAINTED.with(|painted| painted.set(Some((running, dark))));
            }
            status
                .status_label
                .setStringValue(&NSString::from_str(&detail));
            status
                .session_button
                .setTitle(&NSString::from_str(if running {
                    "End session"
                } else if detail.starts_with("Session paused for thermal protection") {
                    "Cancel paused session"
                } else {
                    "Start session"
                }));
        }
    });
}

/// Show the popover under the status item, or hide it when it is open.
fn toggle_popover() {
    let handles = APP.with(|app| app.borrow().clone());
    if let Some((async_app, matcha)) = handles {
        let no_open_windows = async_app.update(|cx| cx.windows().is_empty());
        if no_open_windows {
            async_app.update(|cx| crate::open_main_window(cx, matcha));
            return;
        }
    }

    BADGE.with(|badge| {
        let badge = badge.borrow();
        let Some(status) = badge.as_ref() else {
            return;
        };
        if status.popover.isShown() {
            status.popover.close();
        } else {
            status.popover.showRelativeToRect_ofView_preferredEdge(
                status.button.bounds(),
                &status.button,
                NSRectEdge::MinY,
            );
        }
    });
}

/// Forward the popover's session button into GPUI. The handles are cloned
/// out so no borrow is held while the entity update runs.
fn toggle_session() {
    let handles = APP.with(|app| app.borrow().clone());
    if let Some((mut async_app, matcha)) = handles {
        async_app.update_entity(&matcha, |this, cx| this.toggle_session(cx));
    }
}

/// Build the status item, its icon variants, and the popover with its
/// controls. Called once from [`install`] on the main thread.
fn build_badge(mtm: MainThreadMarker) -> StatusBadge {
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    let button = item
        .button(mtm)
        .expect("the status item should have a button");
    let delegate = MenuDelegate::new(mtm);

    // Route status-item clicks to the popover toggle.
    unsafe {
        button.setTarget(Some(&delegate));
        button.setAction(Some(sel!(togglePopover:)));
    }

    let status_label = NSTextField::labelWithString(&NSString::from_str(IDLE_DETAIL), mtm);
    status_label.setFrame(frame(16.0, 114.0, 248.0, 20.0));
    let session_button = NSButton::new(mtm);
    session_button.setTitle(&NSString::from_str("Start session"));
    session_button.setBezelStyle(NSBezelStyle::Push);
    session_button.setFrame(frame(16.0, 66.0, 248.0, 36.0));
    let quit_button = NSButton::new(mtm);
    quit_button.setTitle(&NSString::from_str("Quit Matcha"));
    quit_button.setBezelStyle(NSBezelStyle::Push);
    quit_button.setFrame(frame(16.0, 18.0, 248.0, 36.0));
    unsafe {
        session_button.setTarget(Some(&delegate));
        session_button.setAction(Some(sel!(toggleSession:)));
        quit_button.setTarget(Some(&delegate));
        quit_button.setAction(Some(sel!(quitApp:)));
    }

    let content = NSView::initWithFrame(
        NSView::alloc(mtm),
        CGRect::new(
            NSPoint::new(0.0, 0.0),
            CGSize::new(POPOVER_WIDTH, POPOVER_HEIGHT),
        ),
    );
    content.addSubview(&status_label);
    content.addSubview(&session_button);
    content.addSubview(&quit_button);

    let controller = NSViewController::new(mtm);
    controller.setView(&content);

    let popover = NSPopover::new(mtm);
    popover.setBehavior(NSPopoverBehavior::Transient);
    popover.setContentViewController(Some(&controller));

    StatusBadge {
        _item: item,
        button,
        active: [logo(LOGO_ACTIVE_DARK), logo(LOGO_ACTIVE_LIGHT)],
        inactive: [logo(LOGO_INACTIVE_DARK), logo(LOGO_INACTIVE_LIGHT)],
        popover,
        _delegate: delegate,
        status_label,
        session_button,
    }
}

/// A frame in the popover's bottom-left-origin coordinates.
fn frame(x: f64, y: f64, width: f64, height: f64) -> CGRect {
    CGRect::new(NSPoint::new(x, y), CGSize::new(width, height))
}

/// True when the app currently draws with a dark appearance.
fn is_dark_menu_bar(mtm: MainThreadMarker) -> bool {
    let appearance = NSApplication::sharedApplication(mtm).effectiveAppearance();
    // The constant is an AppKit extern static living for the whole process;
    // reading it is safe in practice, Rust just cannot prove it.
    let dark_aqua = unsafe { NSAppearanceNameDarkAqua };
    appearance.name().isEqualToString(dark_aqua)
}

fn logo(bytes: &[u8]) -> Retained<NSImage> {
    let data = NSData::from_vec(bytes.to_vec());
    let image = NSImage::initWithData(NSImage::alloc(), &data)
        .expect("Matcha logo SVG should load as NSImage");
    image.setSize(CGSize {
        width: ICON_SIZE,
        height: ICON_SIZE,
    });
    image.setTemplate(false);
    image
}
