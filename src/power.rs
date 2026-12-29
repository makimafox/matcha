//! macOS power management through IOKit.
//!
//! Sleep prevention uses power assertions (the same public mechanism
//! Caffeine/KeepingYouAwake-style apps use), and power state is read from
//! IOPS power sources. All bindings target documented public APIs:
//! `IOKit/pwr_mgt/IOPMLib.h`, `IOKit/ps/IOPowerSources.h`.

use std::ffi::{c_char, c_int, c_void};

type CFStringRef = *const c_void;
type CFTypeRef = *const c_void;
type CFArrayRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFIndex = isize;

const CF_ENCODING_UTF8: u32 = 0x0800_0100;
const CF_NUMBER_SINT64_TYPE: c_int = 4;
const ASSERTION_LEVEL_ON: u32 = 255;
const K_IO_RETURN_SUCCESS: c_int = 0;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        alloc: *const c_void,
        bytes: *const u8,
        num_bytes: isize,
        encoding: u32,
        is_external_representation: bool,
    ) -> CFStringRef;
    fn CFStringGetCString(
        string: CFStringRef,
        buffer: *mut c_char,
        size: CFIndex,
        encoding: u32,
    ) -> bool;
    fn CFArrayGetCount(array: CFArrayRef) -> CFIndex;
    fn CFArrayGetValueAtIndex(array: CFArrayRef, index: CFIndex) -> CFTypeRef;
    fn CFDictionaryGetValue(dictionary: CFDictionaryRef, key: CFTypeRef) -> *const c_void;
    fn CFNumberGetValue(number: *const c_void, number_type: c_int, value: *mut c_void) -> bool;
    fn CFBooleanGetValue(boolean: CFTypeRef) -> bool;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPMAssertionCreateWithName(
        assertion_type: CFStringRef,
        assertion_level: u32,
        name: CFStringRef,
        assertion_id: *mut u32,
    ) -> c_int;
    fn IOPMAssertionRelease(assertion_id: u32) -> c_int;
    fn IOPSCopyPowerSourcesInfo() -> CFTypeRef;
    fn IOPSCopyPowerSourcesList(snapshot: CFTypeRef) -> CFArrayRef;
    fn IOPSGetPowerSourceDescription(
        snapshot: CFTypeRef,
        power_source: CFTypeRef,
    ) -> CFDictionaryRef;
    fn IOPSGetProvidingPowerSourceType(snapshot: CFTypeRef) -> CFStringRef;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGGetOnlineDisplayList(max_displays: u32, displays: *mut u32, count: *mut u32) -> c_int;
}

fn cf_string(text: &str) -> CFStringRef {
    // Rust strings are not NUL-terminated, so pass the length explicitly
    // instead of using CFStringCreateWithCString.
    unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            text.as_ptr() as *const u8,
            text.len() as isize,
            CF_ENCODING_UTF8,
            false,
        )
    }
}

fn cf_string_to_string(string: CFStringRef) -> Option<String> {
    if string.is_null() {
        return None;
    }
    let mut buffer = [0u8; 128];
    let ok = unsafe {
        CFStringGetCString(
            string,
            buffer.as_mut_ptr() as *mut c_char,
            buffer.len() as CFIndex,
            CF_ENCODING_UTF8,
        )
    };
    if ok {
        let end = buffer
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(buffer.len());
        Some(String::from_utf8_lossy(&buffer[..end]).to_string())
    } else {
        None
    }
}

/// Dictionary string value; the key is created and released per call.
fn dict_string(dictionary: CFDictionaryRef, key: &str) -> Option<String> {
    unsafe {
        let cf_key = cf_string(key);
        if cf_key.is_null() {
            return None;
        }
        let value = CFDictionaryGetValue(dictionary, cf_key);
        CFRelease(cf_key);
        if value.is_null() {
            return None;
        }
        cf_string_to_rust_string(value)
    }
}

fn cf_string_to_rust_string(value: *const c_void) -> Option<String> {
    cf_string_to_string(value as CFStringRef)
}

/// Dictionary integer value.
fn dict_i64(dictionary: CFDictionaryRef, key: &str) -> Option<i64> {
    unsafe {
        let cf_key = cf_string(key);
        if cf_key.is_null() {
            return None;
        }
        let value = CFDictionaryGetValue(dictionary, cf_key);
        CFRelease(cf_key);
        if value.is_null() {
            return None;
        }
        let mut output: i64 = 0;
        if CFNumberGetValue(
            value,
            CF_NUMBER_SINT64_TYPE,
            &mut output as *mut i64 as *mut c_void,
        ) {
            Some(output)
        } else {
            None
        }
    }
}

/// Dictionary boolean value; the key's value must be a CFBoolean.
fn dict_bool(dictionary: CFDictionaryRef, key: &str) -> bool {
    unsafe {
        let cf_key = cf_string(key);
        if cf_key.is_null() {
            return false;
        }
        let value = CFDictionaryGetValue(dictionary, cf_key);
        CFRelease(cf_key);
        if value.is_null() {
            return false;
        }
        CFBooleanGetValue(value)
    }
}

/// A kind of sleep to prevent while the assertion is held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssertionKind {
    /// `PreventUserIdleSystemSleep` — keep the system awake while idle.
    PreventSleep,
    /// `PreventUserIdleDisplaySleep` — keep the display on.
    PreventDisplaySleep,
}

impl AssertionKind {
    fn type_string(self) -> &'static str {
        match self {
            Self::PreventSleep => "PreventUserIdleSystemSleep",
            Self::PreventDisplaySleep => "PreventUserIdleDisplaySleep",
        }
    }
}

/// An active power assertion. Releasing happens automatically on drop.
pub struct Assertion {
    id: u32,
}

impl Assertion {
    /// Create an assertion. `reason` is what the system shows in
    /// `pmset -g assertions`.
    pub fn create(kind: AssertionKind, reason: &str) -> Result<Self, String> {
        let assertion_type = cf_string(kind.type_string());
        let name = cf_string(reason);
        if assertion_type.is_null() || name.is_null() {
            unsafe {
                if !assertion_type.is_null() {
                    CFRelease(assertion_type);
                }
                if !name.is_null() {
                    CFRelease(name);
                }
            }
            return Err("could not allocate assertion strings".into());
        }
        let mut id: u32 = 0;
        let status = unsafe {
            IOPMAssertionCreateWithName(assertion_type, ASSERTION_LEVEL_ON, name, &mut id)
        };
        unsafe {
            CFRelease(assertion_type);
            CFRelease(name);
        }
        if status != K_IO_RETURN_SUCCESS {
            return Err(format!(
                "IOPMAssertionCreateWithName failed (status {status:#x})"
            ));
        }
        Ok(Self { id })
    }
}

impl Drop for Assertion {
    fn drop(&mut self) {
        unsafe { IOPMAssertionRelease(self.id) };
    }
}

/// Current power situation of the machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PowerState {
    Ac,
    Battery { percent: Option<u8>, charging: bool },
    Unknown,
}

/// Read the active power source and internal battery details.
pub fn read_power_state() -> PowerState {
    unsafe {
        let snapshot = IOPSCopyPowerSourcesInfo();
        if snapshot.is_null() {
            return PowerState::Unknown;
        }

        let providing = IOPSGetProvidingPowerSourceType(snapshot);
        let providing_kind = cf_string_to_rust_string(providing);
        if !providing.is_null() {
            CFRelease(providing);
        }

        let mut battery: Option<PowerState> = None;
        let list = IOPSCopyPowerSourcesList(snapshot);
        if !list.is_null() {
            let count = CFArrayGetCount(list);
            for index in 0..count {
                let source = CFArrayGetValueAtIndex(list, index);
                let description = IOPSGetPowerSourceDescription(snapshot, source);
                if description.is_null() {
                    continue;
                }
                // Description dictionaries are owned by the snapshot; do not release.
                if dict_string(description, "Type").as_deref() == Some("InternalBattery") {
                    let current = dict_i64(description, "Current Capacity");
                    let max = dict_i64(description, "Max Capacity");
                    let charging = dict_bool(description, "Is Charging");
                    let percent = match (current, max) {
                        (Some(current), Some(max)) if max > 0 => {
                            Some(((current * 100) / max).clamp(0, 100) as u8)
                        }
                        _ => None,
                    };
                    battery = Some(PowerState::Battery { percent, charging });
                }
            }
            CFRelease(list);
        }
        CFRelease(snapshot);

        match providing_kind.as_deref() {
            Some("AC Power") | Some("UPS Power") => PowerState::Ac,
            Some("Battery Power") => battery.unwrap_or(PowerState::Battery {
                percent: None,
                charging: false,
            }),
            _ => battery.unwrap_or(PowerState::Unknown),
        }
    }
}

/// Number of currently online displays (built-in counts as one).
pub fn online_display_count() -> usize {
    unsafe {
        let mut displays = [0u32; 8];
        let mut count: u32 = 0;
        let status =
            CGGetOnlineDisplayList(displays.len() as u32, displays.as_mut_ptr(), &mut count);
        if status == K_IO_RETURN_SUCCESS {
            count as usize
        } else {
            0
        }
    }
}
