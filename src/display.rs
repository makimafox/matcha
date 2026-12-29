use std::{ffi::c_char, path::PathBuf};

use serde::{Deserialize, Serialize};

type IoService = u32;
type IoIterator = u32;
type CfStringRef = *const std::ffi::c_void;
type CfDictionaryRef = *const std::ffi::c_void;

const BRIGHTNESS_KEY: &[u8] = b"brightness\0";
const DISPLAY_CLASS: &[u8] = b"IODisplayConnect\0";
const DIM_LEVEL: f32 = 0.15;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut std::ffi::c_void;
    fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: CfDictionaryRef,
        existing: *mut IoIterator,
    ) -> i32;
    fn IOServiceGetMatchingService(main_port: u32, matching: CfDictionaryRef) -> IoService;
    fn IOIteratorNext(iterator: IoIterator) -> IoService;
    fn IOObjectRelease(object: IoService) -> i32;
    fn IORegistryEntryGetRegistryEntryID(entry: IoService, entry_id: *mut u64) -> i32;
    fn IORegistryEntryIDMatching(entry_id: u64) -> *mut std::ffi::c_void;
    fn IODisplayGetFloatParameter(
        service: IoService,
        options: u32,
        parameter: CfStringRef,
        value: *mut f32,
    ) -> i32;
    fn IODisplaySetFloatParameter(
        service: IoService,
        options: u32,
        parameter: CfStringRef,
        value: f32,
    ) -> i32;
    fn CFStringCreateWithCString(
        allocator: *const std::ffi::c_void,
        string: *const c_char,
        encoding: u32,
    ) -> CfStringRef;
    fn CFRelease(value: *const std::ffi::c_void);
}

#[derive(Serialize, Deserialize)]
struct BrightnessLease {
    displays: Vec<SavedDisplay>,
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedDisplay {
    registry_id: u64,
    brightness: f32,
}

struct ActiveDisplay {
    service: IoService,
    saved: SavedDisplay,
}

pub struct DisplayDimmer {
    displays: Vec<ActiveDisplay>,
}

impl DisplayDimmer {
    pub fn dim() -> Result<Self, String> {
        let brightness_key = brightness_key();
        let mut iterator = 0;
        let matching = unsafe { IOServiceMatching(DISPLAY_CLASS.as_ptr().cast()) };
        if matching.is_null() {
            unsafe { CFRelease(brightness_key) };
            return Err("Could not find controllable displays".to_string());
        }
        let result =
            unsafe { IOServiceGetMatchingServices(0, matching.cast_const(), &mut iterator) };
        if result != 0 || iterator == 0 {
            unsafe { CFRelease(brightness_key) };
            return Err("Could not enumerate displays".to_string());
        }

        let mut displays = Vec::new();
        loop {
            let service = unsafe { IOIteratorNext(iterator) };
            if service == 0 {
                break;
            }
            let mut brightness = 0.0;
            let mut registry_id = 0;
            let readable = unsafe {
                IODisplayGetFloatParameter(service, 0, brightness_key, &mut brightness) == 0
                    && IORegistryEntryGetRegistryEntryID(service, &mut registry_id) == 0
            };
            if readable {
                displays.push(ActiveDisplay {
                    service,
                    saved: SavedDisplay {
                        registry_id,
                        brightness,
                    },
                });
            } else {
                unsafe { IOObjectRelease(service) };
            }
        }
        unsafe {
            IOObjectRelease(iterator);
        }
        if displays.is_empty() {
            unsafe { CFRelease(brightness_key) };
            return Err("No display exposes a brightness control".to_string());
        }

        let lease = BrightnessLease {
            displays: displays
                .iter()
                .map(|display| display.saved.clone())
                .collect(),
        };
        if let Err(error) = save_lease(&lease) {
            for display in displays {
                unsafe { IOObjectRelease(display.service) };
            }
            unsafe { CFRelease(brightness_key) };
            return Err(error);
        }

        let mut changed = 0;
        for display in &displays {
            let target = display.saved.brightness.min(DIM_LEVEL);
            if unsafe {
                IODisplaySetFloatParameter(display.service, 0, brightness_key, target) == 0
            } {
                changed += 1;
            }
        }
        unsafe { CFRelease(brightness_key) };
        if changed == 0 {
            if restore_displays(&displays) {
                clear_lease();
            }
            return Err("macOS could not change display brightness".to_string());
        }

        Ok(Self { displays })
    }
}

impl Drop for DisplayDimmer {
    fn drop(&mut self) {
        if restore_displays(&self.displays) {
            clear_lease();
        }
    }
}

pub fn restore_stale() -> bool {
    let Some(path) = lease_path() else {
        return false;
    };
    let Ok(contents) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(lease) = serde_json::from_str::<BrightnessLease>(&contents) else {
        let _ = std::fs::remove_file(path);
        return false;
    };
    let brightness_key = brightness_key();
    let mut restored = false;
    let mut complete = true;
    for display in lease.displays {
        let matching = unsafe { IORegistryEntryIDMatching(display.registry_id) };
        if matching.is_null() {
            continue;
        }
        let service = unsafe { IOServiceGetMatchingService(0, matching.cast_const()) };
        if service != 0 {
            if unsafe {
                IODisplaySetFloatParameter(service, 0, brightness_key, display.brightness) == 0
            } {
                restored = true;
            } else {
                complete = false;
            }
            unsafe { IOObjectRelease(service) };
        }
    }
    unsafe { CFRelease(brightness_key) };
    if complete {
        let _ = std::fs::remove_file(path);
    }
    restored
}

fn restore_displays(displays: &[ActiveDisplay]) -> bool {
    let brightness_key = brightness_key();
    let mut complete = true;
    for display in displays {
        if unsafe {
            IODisplaySetFloatParameter(display.service, 0, brightness_key, display.saved.brightness)
                != 0
        } {
            complete = false;
        }
        unsafe { IOObjectRelease(display.service) };
    }
    unsafe { CFRelease(brightness_key) };
    complete
}

fn brightness_key() -> CfStringRef {
    unsafe {
        CFStringCreateWithCString(
            std::ptr::null(),
            BRIGHTNESS_KEY.as_ptr().cast(),
            0x0800_0100,
        )
    }
}

fn lease_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".matcha/display_brightness.json"))
}

fn save_lease(lease: &BrightnessLease) -> Result<(), String> {
    let path = lease_path().ok_or("HOME is not set")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let contents = serde_json::to_vec(lease).map_err(|error| error.to_string())?;
    std::fs::write(path, contents).map_err(|error| error.to_string())
}

fn clear_lease() {
    if let Some(path) = lease_path() {
        let _ = std::fs::remove_file(path);
    }
}
