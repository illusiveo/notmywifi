//! The few Windows calls the tool needs: ICMP, routing and the console.

use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

type Handle = *mut c_void;

#[repr(C)]
struct IpOptions {
    ttl: u8,
    tos: u8,
    flags: u8,
    size: u8,
    data: *const u8,
}

#[repr(C)]
struct EchoReply {
    address: u32,
    status: u32,
    rtt: u32,
    data_size: u16,
    reserved: u16,
    data: *const c_void,
    options: IpOptions,
}

/// MIB_IPFORWARDROW: fourteen DWORDs. Index 3 is the next hop, 4 the interface.
type ForwardRow = [u32; 14];

/// MIB_IFROW.
#[repr(C)]
struct IfRow {
    name: [u16; 256],
    index: u32,
    kind: u32,
    middle: [u32; 3],
    phys_addr: [u8; 8],
    counters: [u32; 15],
    descr_len: u32,
    descr: [u8; 256],
}

#[repr(C)]
#[derive(Default)]
struct ScreenInfo {
    size: [i16; 2],
    cursor: [i16; 2],
    attributes: u16,
    window: [i16; 4],
    max: [i16; 2],
}

#[link(name = "iphlpapi")]
extern "system" {
    fn IcmpCreateFile() -> Handle;
    fn IcmpCloseHandle(handle: Handle) -> i32;
    fn IcmpSendEcho(
        handle: Handle,
        destination: u32,
        data: *const c_void,
        data_size: u16,
        options: *const IpOptions,
        reply: *mut c_void,
        reply_size: u32,
        timeout: u32,
    ) -> u32;
    fn GetBestRoute(destination: u32, source: u32, row: *mut ForwardRow) -> u32;
    fn GetIfEntry(row: *mut IfRow) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetStdHandle(which: u32) -> Handle;
    fn GetConsoleMode(handle: Handle, mode: *mut u32) -> i32;
    fn SetConsoleMode(handle: Handle, mode: u32) -> i32;
    fn SetConsoleOutputCP(code_page: u32) -> i32;
    fn GetConsoleScreenBufferInfo(handle: Handle, info: *mut ScreenInfo) -> i32;
    fn SetConsoleCtrlHandler(handler: extern "system" fn(u32) -> i32, add: i32) -> i32;
    fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
    fn GetLocalTime(time: *mut [u16; 8]);
}

extern "C" {
    fn _kbhit() -> i32;
    fn _getwch() -> u16;
}

const STATUS_OK: u32 = 0;
const STATUS_TTL_EXPIRED: u32 = 11013;

pub struct Echo {
    pub from: Ipv4Addr,
    pub ms: f32,
    /// True when the target itself answered, false when a router on the way did.
    pub arrived: bool,
}

/// Sends one ping. With a low `ttl`, the router that many hops away answers.
pub fn ping(target: Ipv4Addr, ttl: u8, timeout_ms: u32) -> Option<Echo> {
    let payload = [0x61u8; 32];
    let options = IpOptions {
        ttl,
        tos: 0,
        flags: 0,
        size: 0,
        data: null(),
    };
    // u64 storage keeps the reply struct correctly aligned.
    let mut buffer = [0u64; 64];
    unsafe {
        let handle = IcmpCreateFile();
        if handle as isize == -1 || handle.is_null() {
            return None;
        }
        let start = Instant::now();
        let replies = IcmpSendEcho(
            handle,
            u32::from_ne_bytes(target.octets()),
            payload.as_ptr().cast(),
            payload.len() as u16,
            &options,
            buffer.as_mut_ptr().cast(),
            std::mem::size_of_val(&buffer) as u32,
            timeout_ms,
        );
        let ms = start.elapsed().as_secs_f32() * 1000.0;
        IcmpCloseHandle(handle);
        if replies == 0 {
            return None;
        }
        let reply = &*(buffer.as_ptr().cast::<EchoReply>());
        match reply.status {
            STATUS_OK | STATUS_TTL_EXPIRED => Some(Echo {
                from: Ipv4Addr::from(reply.address.to_ne_bytes()),
                ms,
                arrived: reply.status == STATUS_OK,
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Link {
    Wifi,
    Wired,
    /// VPNs, tunnels, mobile broadband.
    Other,
}

pub struct Route {
    /// None when the route has no next hop, which is typical for VPNs.
    pub gateway: Option<Ipv4Addr>,
    pub link: Link,
    pub adapter: String,
}

/// Finds the adapter and router that Windows would use to reach `target`.
pub fn route_to(target: Ipv4Addr) -> Option<Route> {
    let mut row: ForwardRow = [0; 14];
    unsafe {
        if GetBestRoute(u32::from_ne_bytes(target.octets()), 0, &mut row) != 0 {
            return None;
        }
        let mut entry: IfRow = std::mem::zeroed();
        entry.index = row[4];
        let found = GetIfEntry(&mut entry) == 0;
        let len = (entry.descr_len as usize).min(entry.descr.len());
        let adapter = String::from_utf8_lossy(&entry.descr[..len])
            .trim_end_matches('\0')
            .to_string();
        let next = Ipv4Addr::from(row[3].to_ne_bytes());
        Some(Route {
            gateway: (!next.is_unspecified()).then_some(next),
            link: match entry.kind {
                71 if found => Link::Wifi,
                6 if found => Link::Wired,
                _ => Link::Other,
            },
            adapter,
        })
    }
}

/// Local time as (year, month, day, hour, minute, second).
pub fn local_time() -> (u16, u16, u16, u16, u16, u16) {
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(&mut t) };
    (t[0], t[1], t[3], t[4], t[5], t[6])
}

static STOP: AtomicBool = AtomicBool::new(false);

extern "system" fn on_ctrl(_event: u32) -> i32 {
    STOP.store(true, Ordering::Relaxed);
    1
}

/// Makes Ctrl+C end the run cleanly, so the summary is still printed.
pub fn catch_ctrl_c() {
    unsafe { SetConsoleCtrlHandler(on_ctrl, 1) };
}

pub fn stop_requested() -> bool {
    STOP.load(Ordering::Relaxed)
}

fn stdout_handle() -> Handle {
    unsafe { GetStdHandle(-11i32 as u32) }
}

/// Turns on UTF-8 and colour codes. False when stdout is not a console.
pub fn setup_console() -> bool {
    unsafe {
        let mut mode = 0;
        if GetConsoleMode(stdout_handle(), &mut mode) == 0 {
            return false;
        }
        SetConsoleOutputCP(65001);
        SetConsoleMode(stdout_handle(), mode | 0x4) != 0
    }
}

/// Console size as (columns, rows).
pub fn console_size() -> (usize, usize) {
    let mut info = ScreenInfo::default();
    if unsafe { GetConsoleScreenBufferInfo(stdout_handle(), &mut info) } == 0 {
        return (100, 30);
    }
    let [left, top, right, bottom] = info.window;
    (
        (right - left + 1).max(1) as usize,
        (bottom - top + 1).max(1) as usize,
    )
}

pub fn read_key() -> Option<char> {
    unsafe {
        if _kbhit() == 0 {
            return None;
        }
        char::from_u32(_getwch() as u32)
    }
}

/// True when the program was double-clicked, so its window closes on exit.
pub fn owns_console() -> bool {
    let mut list = [0u32; 2];
    unsafe { GetConsoleProcessList(list.as_mut_ptr(), 2) == 1 }
}

// Catch layout mistakes in the structs above at compile time.
const _: () = {
    assert!(std::mem::size_of::<IfRow>() == 860);
    assert!(std::mem::size_of::<ScreenInfo>() == 22);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pings_this_pc() {
        let echo = ping(Ipv4Addr::LOCALHOST, 64, 1000).expect("loopback should answer");
        assert!(echo.arrived);
        assert_eq!(echo.from, Ipv4Addr::LOCALHOST);
        assert!(echo.ms < 1000.0);
    }

    #[test]
    fn unreachable_address_is_a_loss() {
        // Windows refuses to send to this reserved range, so no network is needed.
        assert!(ping(Ipv4Addr::new(240, 0, 0, 1), 64, 300).is_none());
    }
}
