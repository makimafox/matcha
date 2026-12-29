//! Process and network-interface detection for session triggers.
//!
//! Processes are listed with libproc (`proc_listpids` + `proc_pidpath`),
//! interfaces with `getifaddrs`. Both are public C APIs from the macOS
//! libc/libproc, no third-party crates needed.

use std::ffi::{CStr, c_char, c_void};

const PROC_ALL_PIDS: u32 = 1;
const PROC_PIDPATHINFO_MAXSIZE: u32 = 4 * 1024;

/// `struct ifaddrs` as declared by macOS libc. The layout is six pointers
/// on both arm64 and x86_64.
#[repr(C)]
struct IfAddrs {
    next: *mut IfAddrs,
    name: *const c_char,
    addr: *const c_void,
    netmask: *const c_void,
    dstaddr: *const c_void,
    data: *mut c_void,
}

#[link(name = "c")]
unsafe extern "C" {
    fn proc_listpids(types: u32, type_all: u32, buffer: *mut c_void, buffersize: u32) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_char, buffersize: u32) -> i32;
    fn getifaddrs(ifap: *mut *mut IfAddrs) -> i32;
    fn freeifaddrs(ifap: *mut IfAddrs);
}

/// Basename of a NUL-terminated-or-not path, e.g. `/Applications/Safari.app/Contents/MacOS/Safari` -> `Safari`.
fn basename(bytes: &[u8]) -> Option<String> {
    let end = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    let path = &bytes[..end];
    let start = path
        .iter()
        .rposition(|&byte| byte == b'/')
        .map(|index| index + 1)
        .unwrap_or(0);
    if start >= path.len() {
        return None;
    }
    Some(String::from_utf8_lossy(&path[start..]).to_string())
}

/// Executable names of every process currently running.
pub fn running_process_names() -> Vec<String> {
    unsafe {
        let mut buffer = vec![0u8; 16 * 1024];
        let mut needed = proc_listpids(
            PROC_ALL_PIDS,
            0,
            buffer.as_mut_ptr() as *mut c_void,
            buffer.len() as u32,
        );
        if needed <= 0 {
            return Vec::new();
        }
        if needed as usize > buffer.len() {
            buffer = vec![0u8; needed as usize];
            needed = proc_listpids(
                PROC_ALL_PIDS,
                0,
                buffer.as_mut_ptr() as *mut c_void,
                buffer.len() as u32,
            );
            if needed <= 0 {
                return Vec::new();
            }
        }
        let needed = needed as usize;
        let mut names = Vec::new();
        let pid_size = std::mem::size_of::<i32>();
        let mut offset = 0;
        while offset + pid_size <= needed {
            let pid = i32::from_ne_bytes(buffer[offset..offset + pid_size].try_into().unwrap());
            offset += pid_size;
            if pid <= 0 {
                continue;
            }
            let mut path = [0u8; PROC_PIDPATHINFO_MAXSIZE as usize];
            let length = proc_pidpath(
                pid,
                path.as_mut_ptr() as *mut c_char,
                PROC_PIDPATHINFO_MAXSIZE,
            );
            if length <= 0 {
                continue;
            }
            if let Some(name) = basename(&path[..length as usize]) {
                names.push(name);
            }
        }
        names
    }
}

/// Names of interfaces that have an address assigned (i.e. are usable).
/// Covers `en0`, `utun*`, `tailscale0`, ... depending on what is active.
pub fn up_interfaces() -> Vec<String> {
    unsafe {
        let mut head: *mut IfAddrs = std::ptr::null_mut();
        if getifaddrs(&mut head) != 0 {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut current = head;
        while !current.is_null() {
            let interface = &*current;
            if !interface.addr.is_null() && !interface.name.is_null() {
                let name = CStr::from_ptr(interface.name).to_string_lossy().to_string();
                if !names.contains(&name) {
                    names.push(name);
                }
            }
            current = interface.next;
        }
        freeifaddrs(head);
        names
    }
}
