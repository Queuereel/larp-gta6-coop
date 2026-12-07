//! While the co-op menu is open the game should not react to the keys, mouse or pad
//! buttons that drive the menu. Two layers:
//!
//! - Keyboard and mouse: low-level hooks, installed only while the menu is open, on a
//!   thread of their own. While the game (any window of this process) is in front they
//!   swallow key presses, clicks, the wheel and mouse moves. Releases always pass, so
//!   nothing sticks down. Alt, Win, Alt+Tab, Alt+F4, the menu key, Print Screen and media
//!   keys pass too. Larp reads keys with `GetAsyncKeyState` and the mouse with raw input;
//!   neither sees what a low-level hook swallows. The menu reads the swallowed keys from
//!   [`held`].
//! - Gamepad: Larp's `LARP_TRAINER=1` page at `0x5A52_4F58_0000`. While `menu_open == 1`
//!   and the heartbeat keeps changing, Larp holds D-pad, A, B, LB and RB back from the game
//!   and publishes the pad's buttons, which drive the menu ([`pad_buttons`]). Without the
//!   switch the page is not there and only the keyboard/mouse layer works.
//!
//! Safety net: the hooks pass everything when the overlay has not refreshed the open
//! state for a second (the overlay thread stuck or gone).

use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

const WH_KEYBOARD_LL: i32 = 13;
const WH_MOUSE_LL: i32 = 14;
const WM_QUIT: u32 = 0x0012;
const WM_USER: u32 = 0x0400;
const WM_APP_WAKE: u32 = 0x8000 + 0x31;
const PM_NOREMOVE: u32 = 0x0000;
const LLKHF_ALTDOWN: u32 = 0x20;
const LLKHF_UP: u32 = 0x80;

const WM_MOUSEMOVE: usize = 0x0200;
const WM_LBUTTONDOWN: usize = 0x0201;
const WM_RBUTTONDOWN: usize = 0x0204;
const WM_MBUTTONDOWN: usize = 0x0207;
const WM_MOUSEWHEEL: usize = 0x020A;
const WM_XBUTTONDOWN: usize = 0x020B;
const WM_MOUSEHWHEEL: usize = 0x020E;

const VK_TAB: u32 = 0x09;
const VK_MENU: u32 = 0x12;
const VK_ESCAPE: u32 = 0x1B;
const VK_SNAPSHOT: u32 = 0x2C;
const VK_LWIN: u32 = 0x5B;
const VK_RWIN: u32 = 0x5C;
const VK_APPS: u32 = 0x5D;
const VK_F4: u32 = 0x73;
const VK_LCONTROL: usize = 0xA2;
const VK_RCONTROL: usize = 0xA3;
const VK_LMENU: u32 = 0xA4;
const VK_RMENU: u32 = 0xA5;

/// The overlay must refresh the open state at least this often, or the hooks let go.
const STALE_MS: u64 = 1000;

/// Larp's trainer page (see `larp-hle` `gameinput.rs`, `mod menu_share`).
const PAGE_ADDR: usize = 0x5A52_4F58_0000;
const PAGE_MAGIC: u32 = 0x5A52_4F58;
const PAGE_BUTTONS: usize = 2;
const PAGE_MENU_OPEN: usize = 3;
const PAGE_HEARTBEAT: usize = 4;
const MEM_COMMIT: u32 = 0x1000;
const PAGE_READWRITE: u32 = 0x04;
const PAGE_EXECUTE_READWRITE: u32 = 0x40;
const PAGE_GUARD: u32 = 0x100;

/// Larp's pad button bits, as the trainer page publishes them.
pub const PAD_A: u32 = 0x4;
pub const PAD_B: u32 = 0x8;
pub const PAD_UP: u32 = 0x40;
pub const PAD_DOWN: u32 = 0x80;
pub const PAD_LEFT: u32 = 0x100;
pub const PAD_RIGHT: u32 = 0x200;

#[repr(C)]
struct KbdLlHookStruct {
    vk_code: u32,
    scan_code: u32,
    flags: u32,
    time: u32,
    extra_info: usize,
}

#[repr(C)]
struct Msg {
    hwnd: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    pt_x: i32,
    pt_y: i32,
    private: u32,
}

#[repr(C)]
struct MemoryBasicInformation {
    base_address: *mut c_void,
    allocation_base: *mut c_void,
    allocation_protect: u32,
    partition_id: u16,
    region_size: usize,
    state: u32,
    protect: u32,
    kind: u32,
}

type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

// overlay.rs declares PeekMessageW with its own MSG type; the layout is the same.
#[allow(clashing_extern_declarations)]
#[link(name = "user32")]
extern "system" {
    fn SetWindowsHookExW(id_hook: i32, lpfn: HookProc, h_mod: *mut c_void, thread_id: u32) -> *mut c_void;
    fn UnhookWindowsHookEx(hhk: *mut c_void) -> i32;
    fn CallNextHookEx(hhk: *mut c_void, code: i32, wparam: usize, lparam: isize) -> isize;
    #[link_name = "GetMessageW"]
    fn get_message_w(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
    #[link_name = "PeekMessageW"]
    fn peek_message_w(msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
    fn PostThreadMessageW(thread_id: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn GetForegroundWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetCurrentThreadId() -> u32;
    fn GetTickCount64() -> u64;
    fn VirtualQuery(address: *const c_void, buffer: *mut MemoryBasicInformation, length: usize) -> usize;
}

/// Lines for the mod log (the logger lives on the worker thread).
static NOTES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn note(line: &str) {
    if let Ok(mut n) = NOTES.lock() {
        if n.len() < 16 {
            n.push(line.to_string());
        }
    }
}

/// Drains the lines for the mod log.
pub fn take_notes() -> Vec<String> {
    NOTES.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default()
}

/// The menu is open (as the overlay last said).
static WANT: AtomicBool = AtomicBool::new(false);
/// When the overlay last said so (`GetTickCount64`).
static REFRESHED_AT: AtomicU64 = AtomicU64::new(0);
/// The menu key: always passes, so the menu can close.
static PASS_VK: AtomicU32 = AtomicU32::new(0);
/// The hook thread's id once its message queue exists.
static THREAD_ID: AtomicU32 = AtomicU32::new(0);
static THREAD_STARTED: AtomicBool = AtomicBool::new(false);
/// The page was found (it stays for the process' life once mapped).
static PAGE_FOUND: AtomicBool = AtomicBool::new(false);
static PAGE_LAST_PROBE: AtomicU64 = AtomicU64::new(0);
/// We told the page the menu is open.
static PAGE_SAID_OPEN: AtomicBool = AtomicBool::new(false);

#[allow(clippy::declare_interior_mutable_const)]
const UP_KEY: AtomicBool = AtomicBool::new(false);
/// Keys down as the keyboard hook saw them (the swallowed ones never reach `GetAsyncKeyState`).
static HELD: [AtomicBool; 256] = [UP_KEY; 256];

fn now_ms() -> u64 {
    // SAFETY: plain query.
    unsafe { GetTickCount64() }
}

/// Called by the overlay every tick: whether the menu is open and which key opens it.
pub fn set_menu_open(open: bool, menu_vk: i32) {
    PASS_VK.store(menu_vk.clamp(0, 255) as u32, Ordering::Relaxed);
    REFRESHED_AT.store(now_ms(), Ordering::Relaxed);
    let was = WANT.swap(open, Ordering::SeqCst);
    if open && !THREAD_STARTED.swap(true, Ordering::SeqCst) {
        let spawned = std::thread::Builder::new()
            .name("coop-input-hold".into())
            .spawn(hook_thread);
        if spawned.is_err() {
            THREAD_STARTED.store(false, Ordering::SeqCst);
            note("input hold: could not start its thread; the game keeps keyboard/mouse while the menu is open");
        }
    }
    if was != open {
        let tid = THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            // SAFETY: a wake-up message to our own thread; the thread re-reads WANT.
            unsafe { PostThreadMessageW(tid, WM_APP_WAKE, 0, 0) };
        }
    }
    tell_page(open);
}

/// Stops the hook thread (overlay shutting down).
pub fn shutdown() {
    WANT.store(false, Ordering::SeqCst);
    tell_page(false);
    let tid = THREAD_ID.load(Ordering::SeqCst);
    if tid != 0 {
        // SAFETY: ends our own thread's loop.
        unsafe { PostThreadMessageW(tid, WM_QUIT, 0, 0) };
    }
}

/// A key is down as the hook saw it (only while the menu is open).
pub fn held(vk: i32) -> bool {
    (0..256).contains(&vk) && HELD[vk as usize].load(Ordering::Relaxed)
}

/// The host pad buttons Larp published (0 without `LARP_TRAINER=1`).
pub fn pad_buttons() -> u32 {
    page().map_or(0, |p| p[PAGE_BUTTONS].load(Ordering::Acquire))
}

fn blocking() -> bool {
    WANT.load(Ordering::Relaxed) && now_ms().saturating_sub(REFRESHED_AT.load(Ordering::Relaxed)) < STALE_MS
}

fn game_in_front() -> bool {
    // SAFETY: plain queries; a null window gives process 0.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        pid == crate::win32::GetCurrentProcessId()
    }
}

fn swallow_key(vk: u32, flags: u32) -> bool {
    let alt = flags & LLKHF_ALTDOWN != 0;
    let ctrl = HELD[VK_LCONTROL].load(Ordering::Relaxed) || HELD[VK_RCONTROL].load(Ordering::Relaxed);
    if vk == PASS_VK.load(Ordering::Relaxed) {
        return false;
    }
    match vk {
        VK_LWIN | VK_RWIN | VK_APPS | VK_MENU | VK_LMENU | VK_RMENU | VK_SNAPSHOT => false,
        VK_TAB | VK_F4 if alt => false,
        VK_ESCAPE if ctrl => false,
        // Volume, mute and media keys.
        0xAD..=0xB7 => false,
        _ => true,
    }
}

unsafe extern "system" fn keyboard_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code >= 0 && lparam != 0 {
        // SAFETY: for HC_ACTION the system passes a KBDLLHOOKSTRUCT.
        let k = &*(lparam as *const KbdLlHookStruct);
        let vk = k.vk_code & 0xFF;
        let up = k.flags & LLKHF_UP != 0;
        HELD[vk as usize].store(!up, Ordering::Relaxed);
        if !up && blocking() && swallow_key(vk, k.flags) && game_in_front() {
            return 1;
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: usize, lparam: isize) -> isize {
    if code >= 0 {
        // Presses, the wheel and moves; releases pass so no button sticks.
        let press = matches!(
            wparam,
            WM_MOUSEMOVE
                | WM_LBUTTONDOWN
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_MOUSEWHEEL
                | WM_XBUTTONDOWN
                | WM_MOUSEHWHEEL
        );
        if press && blocking() && game_in_front() {
            return 1;
        }
    }
    CallNextHookEx(ptr::null_mut(), code, wparam, lparam)
}

/// Owns the hooks: installs them while WANT is set, removes them when it is not.
/// Messages only wake it; WANT says what to do, so no wake-up can be lost.
fn hook_thread() {
    let mut msg: Msg = unsafe { std::mem::zeroed() };
    // SAFETY: makes this thread's message queue before others post to it.
    unsafe { peek_message_w(&mut msg, ptr::null_mut(), WM_USER, WM_USER, PM_NOREMOVE) };
    // SAFETY: plain query.
    THREAD_ID.store(unsafe { GetCurrentThreadId() }, Ordering::SeqCst);

    let mut kb: *mut c_void = ptr::null_mut();
    let mut ms: *mut c_void = ptr::null_mut();
    let mut warned = false;
    loop {
        let want = WANT.load(Ordering::SeqCst);
        if want && (kb.is_null() || ms.is_null()) {
            let hmod = crate::HMODULE_ADDR.load(Ordering::Acquire) as *mut c_void;
            // SAFETY: global low-level hooks whose procedures live in this DLL. Each one is
            // installed only while missing, so a failed one is retried and none leaks.
            unsafe {
                if kb.is_null() {
                    kb = SetWindowsHookExW(WH_KEYBOARD_LL, keyboard_proc, hmod, 0);
                }
                if ms.is_null() {
                    ms = SetWindowsHookExW(WH_MOUSE_LL, mouse_proc, hmod, 0);
                }
            }
            if (kb.is_null() || ms.is_null()) && !warned {
                warned = true;
                note("input hold: a low-level hook could not be installed; the game may still see keys while the menu is open");
            }
        } else if !want && (!kb.is_null() || !ms.is_null()) {
            unhook(&mut kb, &mut ms);
        }
        // SAFETY: room for a message; returns 0 on WM_QUIT and -1 on error.
        let got = unsafe { get_message_w(&mut msg, ptr::null_mut(), 0, 0) };
        if got <= 0 {
            break;
        }
    }
    unhook(&mut kb, &mut ms);
    THREAD_ID.store(0, Ordering::SeqCst);
    THREAD_STARTED.store(false, Ordering::SeqCst);
}

fn unhook(kb: &mut *mut c_void, ms: &mut *mut c_void) {
    // SAFETY: our own hook handles.
    unsafe {
        if !kb.is_null() {
            UnhookWindowsHookEx(*kb);
        }
        if !ms.is_null() {
            UnhookWindowsHookEx(*ms);
        }
    }
    *kb = ptr::null_mut();
    *ms = ptr::null_mut();
    for k in HELD.iter() {
        k.store(false, Ordering::Relaxed);
    }
}

/// Larp's trainer page, once it is mapped with its magic.
fn page() -> Option<&'static [AtomicU32; 5]> {
    if PAGE_FOUND.load(Ordering::Acquire) {
        // SAFETY: found committed and read-write below; Larp keeps it for the process' life.
        return Some(unsafe { &*(PAGE_ADDR as *const [AtomicU32; 5]) });
    }
    let now = now_ms();
    let last = PAGE_LAST_PROBE.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < 1000 {
        return None;
    }
    PAGE_LAST_PROBE.store(now.max(1), Ordering::Relaxed);
    let mut info: MemoryBasicInformation = unsafe { std::mem::zeroed() };
    // SAFETY: a query about an address; nothing is read unless it is committed read-write.
    let n = unsafe {
        VirtualQuery(
            PAGE_ADDR as *const c_void,
            &mut info,
            std::mem::size_of::<MemoryBasicInformation>(),
        )
    };
    let writable = info.protect & (PAGE_READWRITE | PAGE_EXECUTE_READWRITE) != 0 && info.protect & PAGE_GUARD == 0;
    if n == 0 || info.state != MEM_COMMIT || !writable || info.base_address as usize != PAGE_ADDR {
        return None;
    }
    // SAFETY: committed read-write memory; only atomics are read.
    let p = unsafe { &*(PAGE_ADDR as *const [AtomicU32; 5]) };
    if p[0].load(Ordering::Acquire) != PAGE_MAGIC {
        return None;
    }
    PAGE_FOUND.store(true, Ordering::Release);
    note("input hold: Larp trainer page found - pad D-pad/A/B/LB/RB are held from the game while the menu is open");
    Some(p)
}

fn tell_page(open: bool) {
    if open {
        if let Some(p) = page() {
            p[PAGE_MENU_OPEN].store(1, Ordering::Release);
            p[PAGE_HEARTBEAT].fetch_add(1, Ordering::AcqRel);
            PAGE_SAID_OPEN.store(true, Ordering::Relaxed);
        }
    } else if PAGE_SAID_OPEN.swap(false, Ordering::Relaxed) {
        if let Some(p) = page() {
            p[PAGE_MENU_OPEN].store(0, Ordering::Release);
        }
    }
}
