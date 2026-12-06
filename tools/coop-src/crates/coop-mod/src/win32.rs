use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr;

pub const DLL_PROCESS_DETACH: u32 = 0;
pub const DLL_PROCESS_ATTACH: u32 = 1;

const TH32CS_SNAPMODULE: u32 = 0x0000_0008;
const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;

pub const VK_BACK: i32 = 0x08;
pub const VK_RETURN: i32 = 0x0D;
pub const VK_LEFT: i32 = 0x25;
pub const VK_UP: i32 = 0x26;
pub const VK_RIGHT: i32 = 0x27;
pub const VK_DOWN: i32 = 0x28;
pub const VK_NUMPAD0: i32 = 0x60;
pub const VK_NUMPAD2: i32 = 0x62;
pub const VK_NUMPAD4: i32 = 0x64;
pub const VK_NUMPAD5: i32 = 0x65;
pub const VK_NUMPAD6: i32 = 0x66;
pub const VK_NUMPAD8: i32 = 0x68;
pub const VK_F5: i32 = 0x74;
pub const VK_F6: i32 = 0x75;
pub const VK_F7: i32 = 0x76;
pub const VK_F8: i32 = 0x77;
pub const VK_F9: i32 = 0x78;

#[repr(C)]
struct ModuleEntry32W {
    dw_size: u32,
    th32_module_id: u32,
    th32_process_id: u32,
    glblcnt_usage: u32,
    proccnt_usage: u32,
    mod_base_addr: *mut u8,
    mod_base_size: u32,
    h_module: *mut c_void,
    sz_module: [u16; 256],
    sz_exe_path: [u16; 260],
}

#[link(name = "kernel32")]
extern "system" {
    pub fn DisableThreadLibraryCalls(h_lib_module: *mut c_void) -> i32;
    pub fn GetCurrentProcessId() -> u32;
    pub fn GetModuleHandleW(lp_module_name: *const u16) -> *mut c_void;
    fn GetEnvironmentVariableW(lp_name: *const u16, lp_buffer: *mut u16, n_size: u32) -> u32;
    fn GetModuleFileNameW(h_module: *mut c_void, lp_filename: *mut u16, n_size: u32) -> u32;
    fn CreateThread(
        lp_thread_attributes: *mut c_void,
        dw_stack_size: usize,
        lp_start_address: unsafe extern "system" fn(*mut c_void) -> u32,
        lp_parameter: *mut c_void,
        dw_creation_flags: u32,
        lp_thread_id: *mut u32,
    ) -> *mut c_void;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> *mut c_void;
    fn Module32FirstW(h_snapshot: *mut c_void, lpme: *mut ModuleEntry32W) -> i32;
    fn Module32NextW(h_snapshot: *mut c_void, lpme: *mut ModuleEntry32W) -> i32;
    fn OutputDebugStringW(lp_output_string: *const u16);
    fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
    fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(h_mem: *mut c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(v_key: i32) -> i16;
    fn OpenClipboard(h_wnd_new_owner: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(u_format: u32) -> *mut c_void;
    fn SetClipboardData(u_format: u32, h_mem: *mut c_void) -> *mut c_void;
}

pub unsafe fn has_non_empty_env_var(name_utf16_nul: &[u16]) -> bool {
    let mut buf = [0u16; 64];
    let n = GetEnvironmentVariableW(name_utf16_nul.as_ptr(), buf.as_mut_ptr(), buf.len() as u32);
    n > 0
}

pub fn module_path(hmodule: usize) -> Option<PathBuf> {
    let mut buf = vec![0u16; 1024];
    let len = unsafe {
        GetModuleFileNameW(
            hmodule as *mut c_void,
            buf.as_mut_ptr(),
            buf.len() as u32,
        )
    } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..len]);
    Some(PathBuf::from(s))
}

#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub name: String,
    pub full_path: String,
    pub base: usize,
    pub size: usize,
}

pub fn find_larp_image_module() -> Option<LoadedModule> {
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, 0) };
    if snap.is_null() || snap == INVALID_HANDLE_VALUE {
        return None;
    }

    let mut entry: ModuleEntry32W = unsafe { std::mem::zeroed() };
    entry.dw_size = std::mem::size_of::<ModuleEntry32W>() as u32;

    let mut found = None;
    let mut ok = unsafe { Module32FirstW(snap, &mut entry) } != 0;
    while ok {
        let name = utf16_nul_to_string(&entry.sz_module);
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("larp-image-") && lower.ends_with(".dll") {
            found = Some(LoadedModule {
                name,
                full_path: utf16_nul_to_string(&entry.sz_exe_path),
                base: entry.mod_base_addr as usize,
                size: entry.mod_base_size as usize,
            });
            break;
        }
        entry.dw_size = std::mem::size_of::<ModuleEntry32W>() as u32;
        ok = unsafe { Module32NextW(snap, &mut entry) } != 0;
    }

    unsafe {
        let _ = CloseHandle(snap);
    }
    found
}

pub fn is_key_down(vkey: i32) -> bool {
    let state = unsafe { GetAsyncKeyState(vkey) } as u16;
    (state & 0x8000) != 0
}

pub fn is_key_pressed_edge(vkey: i32, was_down: &mut bool) -> bool {
    let down = is_key_down(vkey);
    let triggered = down && !*was_down;
    *was_down = down;
    triggered
}

pub fn clipboard_set_text(text: &str) -> bool {
    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * 2;
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return false;
        }
        let _ = EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        if hmem.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        let dst = GlobalLock(hmem) as *mut u16;
        if !dst.is_null() {
            ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(hmem);
            let res = SetClipboardData(CF_UNICODETEXT, hmem);
            let _ = CloseClipboard();
            !res.is_null()
        } else {
            let _ = CloseClipboard();
            false
        }
    }
}

pub fn clipboard_get_text() -> Option<String> {
    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        if h.is_null() {
            let _ = CloseClipboard();
            return None;
        }
        let p = GlobalLock(h) as *const u16;
        let out = if !p.is_null() {
            let mut len = 0usize;
            while len < 512 && *p.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(p, len);
            let s = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(h);
            Some(s)
        } else {
            None
        };
        let _ = CloseClipboard();
        out
    }
}

pub fn debug_output(msg: &str) {
    let mut wide: Vec<u16> = msg.encode_utf16().collect();
    wide.push(0);
    unsafe {
        OutputDebugStringW(wide.as_ptr());
    }
}

pub fn spawn_raw_thread(
    entry: unsafe extern "system" fn(*mut c_void) -> u32,
    param: *mut c_void,
) -> bool {
    let handle = unsafe { CreateThread(ptr::null_mut(), 0, entry, param, 0, ptr::null_mut()) };
    if handle.is_null() {
        return false;
    }
    unsafe {
        let _ = CloseHandle(handle);
    }
    true
}

fn utf16_nul_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}
