//! Native research mode (off unless the environment variable `COOP_NATIVE_TRACE=1` is set).
//!
//! Only about 70 of GTA VI's 6,820 script natives have known ids. Guessing more is unsafe:
//! a wrong id can crash the game. This module finds them from evidence instead:
//!
//! * **Tracing.** Every native handler gets a small hook that counts its calls and keeps
//!   samples of the arguments, the text they point to ("RAIN", model names ...) and the
//!   return values. `logs\native-trace.tsv` is rewritten every 15 s, in address order,
//!   which is the game's alphabetical order of native names inside each family.
//! * **Probes.** Lines appended to `logs\coop-probe.txt` while the game runs call a native
//!   on the co-op script thread and log what it returned (`logs\coop-mod.log`, "PROBE").
//!   Used to confirm a candidate before the co-op code relies on it.
//!
//! Nothing here runs in normal play.

use crate::natives::{seh_read_mem, Entity, NativeContext, NativeTable};
use std::ffi::c_void;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const MAX_ARGS: usize = 12;
/// Samples kept per native (the ones carrying text are kept first).
const MAX_SAMPLES: usize = 12;

struct Slot {
    id: u64,
    addr: usize,
    orig: AtomicUsize,
    calls: AtomicU64,
    argc_min: AtomicI32,
    argc_max: AtomicI32,
}

#[derive(Clone)]
struct Sample {
    argc: i32,
    args: [u64; MAX_ARGS],
    strs: Vec<(u8, String)>,
    ret: [u64; 3],
}

static SLOTS: OnceLock<Vec<Slot>> = OnceLock::new();
static SAMPLES: Mutex<Vec<Vec<Sample>>> = Mutex::new(Vec::new());
static IMAGE_BASE: AtomicUsize = AtomicUsize::new(0);

pub fn requested() -> bool {
    matches!(
        std::env::var("COOP_NATIVE_TRACE").ok().as_deref().map(str::trim),
        Some("1") | Some("on") | Some("yes") | Some("true")
    )
}

extern "system" {
    fn VirtualAlloc(addr: *mut c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
}

/// Reads a NUL-terminated printable ASCII string (3..=63 chars) at `p`, if there is one.
fn read_text(p: u64) -> Option<String> {
    if p < 0x10000 || p > 0x7FFF_FFFF_FFFF {
        return None;
    }
    let mut buf = [0u8; 64];
    // Read what is readable: a string near the end of a page may not have 64 bytes after it.
    let mut got = 0usize;
    for len in [64usize, 32, 16, 8] {
        if unsafe { seh_read_mem(p, buf.as_mut_ptr().cast(), len) } != 0 {
            got = len;
            break;
        }
    }
    if got == 0 {
        return None;
    }
    let end = buf[..got].iter().position(|&b| b == 0)?;
    if end < 3 {
        return None;
    }
    let s = &buf[..end];
    if s.iter().all(|&b| (0x20..0x7F).contains(&b)) {
        Some(String::from_utf8_lossy(s).into_owned())
    } else {
        None
    }
}

unsafe extern "C" fn trace_entry(ctx: *mut NativeContext, idx: u32) {
    let Some(slots) = SLOTS.get() else { return };
    let Some(s) = slots.get(idx as usize) else { return };
    let orig = s.orig.load(Ordering::Acquire);
    let n = s.calls.fetch_add(1, Ordering::Relaxed) + 1;
    let mut pre: Option<(i32, [u64; MAX_ARGS])> = None;
    if !ctx.is_null() && (*ctx).argc >= 0 {
        let argc = (*ctx).argc;
        s.argc_min.fetch_min(argc, Ordering::Relaxed);
        s.argc_max.fetch_max(argc, Ordering::Relaxed);
        if n <= 64 || n % 256 == 0 {
            let mut args = [0u64; MAX_ARGS];
            let a = (*ctx).args;
            if !a.is_null() {
                for (i, slot) in args.iter_mut().enumerate().take((argc as usize).min(MAX_ARGS)) {
                    *slot = *a.add(i);
                }
            }
            pre = Some((argc, args));
        }
    }
    if orig != 0 {
        let f: unsafe extern "C" fn(*mut NativeContext) = std::mem::transmute(orig);
        f(ctx);
    }
    if let Some((argc, args)) = pre {
        let mut ret = [0u64; 3];
        if !(*ctx).ret.is_null() {
            let _ = seh_read_mem((*ctx).ret as u64, ret.as_mut_ptr().cast(), 24);
        }
        let mut strs = Vec::new();
        for (i, &v) in args.iter().enumerate().take((argc as usize).min(MAX_ARGS)) {
            if let Some(t) = read_text(v) {
                strs.push((i as u8, t));
            }
        }
        if let Some(t) = read_text(ret[0]) {
            strs.push((200, t));
        }
        let sample = Sample { argc, args, strs, ret };
        if let Ok(mut all) = SAMPLES.try_lock() {
            if let Some(v) = all.get_mut(idx as usize) {
                keep_sample(v, sample);
            }
        }
    }
}

fn keep_sample(v: &mut Vec<Sample>, s: Sample) {
    let same = |a: &Sample| a.argc == s.argc && a.args[..] == s.args[..] && a.ret == s.ret;
    if v.iter().any(same) {
        return;
    }
    let new_text = s
        .strs
        .iter()
        .any(|(_, t)| !v.iter().any(|o| o.strs.iter().any(|(_, ot)| ot == t)));
    if v.len() < MAX_SAMPLES {
        v.push(s);
    } else if new_text {
        // Text tells the most about a native: drop the oldest sample without any.
        if let Some(i) = v.iter().position(|o| o.strs.is_empty()) {
            v.remove(i);
            v.push(s);
        }
    } else if let Some(i) = v.iter().position(|o| o.strs.is_empty()) {
        // Keep a rolling window of plain samples so later calls show up too.
        if i + 1 < v.len() {
            v.remove(i);
            v.push(s);
        }
    }
}

/// Hooks every native except `skip` (already hooked by the engine). Our own calls keep using
/// the original code: the table is pointed at each hook's trampoline.
pub fn install(table: &mut NativeTable, image_base: usize, skip: &[u64], out: PathBuf) -> Result<usize, String> {
    let mut entries = table.entries();
    entries.sort_by_key(|e| e.1);
    // COOP_NATIVE_TRACE_RANGES=1016-1573,4263-6128 hooks only those places in address order
    // (the research tool's idx). Fewer hooks, less work on the game's script threads.
    let ranges = trace_ranges();
    let entries: Vec<(u64, usize)> = entries
        .into_iter()
        .enumerate()
        .filter(|(i, _)| ranges.is_empty() || ranges.iter().any(|&(a, b)| (a..=b).contains(i)))
        .map(|(_, e)| e)
        .filter(|(id, _)| !skip.contains(id))
        .collect();
    IMAGE_BASE.store(image_base, Ordering::Release);
    let hooked = install_with_layout(table, entries, 24)?;
    write_loop(out);
    Ok(hooked)
}

fn trace_ranges() -> Vec<(usize, usize)> {
    let v = std::env::var("COOP_NATIVE_TRACE_RANGES").unwrap_or_default();
    v.split(',')
        .filter_map(|r| {
            let (a, b) = r.trim().split_once('-')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        })
        .collect()
}

fn install_with_layout(table: &mut NativeTable, entries: Vec<(u64, usize)>, stub: usize) -> Result<usize, String> {
    let n = entries.len();
    let mem = unsafe { VirtualAlloc(std::ptr::null_mut(), n * stub, 0x3000, 0x40) } as *mut u8;
    if mem.is_null() {
        return Err("VirtualAlloc for trace stubs failed".into());
    }
    let entry = trace_entry as *const () as usize as u64;
    let mut slots = Vec::with_capacity(n);
    for (i, (id, addr)) in entries.iter().enumerate() {
        // mov edx, imm32 (BA xx xx xx xx) ; mov rax, imm64 (48 B8 ...) ; jmp rax (FF E0)
        let mut code = vec![0xCCu8; stub];
        code[0] = 0xBA;
        code[1..5].copy_from_slice(&(i as u32).to_le_bytes());
        code[5] = 0x48;
        code[6] = 0xB8;
        code[7..15].copy_from_slice(&entry.to_le_bytes());
        code[15] = 0xFF;
        code[16] = 0xE0;
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), mem.add(i * stub), stub) };
        slots.push(Slot {
            id: *id,
            addr: *addr,
            orig: AtomicUsize::new(0),
            calls: AtomicU64::new(0),
            argc_min: AtomicI32::new(i32::MAX),
            argc_max: AtomicI32::new(i32::MIN),
        });
    }
    if let Ok(mut s) = SAMPLES.lock() {
        *s = vec![Vec::new(); n];
    }
    if SLOTS.set(slots).is_err() {
        return Err("trace already installed".into());
    }
    let slots = SLOTS.get().unwrap();
    let mut hooked = 0usize;
    for (i, s) in slots.iter().enumerate() {
        let mut orig: *mut c_void = std::ptr::null_mut();
        let st = unsafe {
            minhook_sys::MH_CreateHook(
                s.addr as *mut c_void as _,
                mem.add(i * stub) as *mut c_void as _,
                (&mut orig as *mut *mut c_void).cast(),
            )
        };
        if st != minhook_sys::MH_OK || orig.is_null() {
            continue;
        }
        s.orig.store(orig as usize, Ordering::Release);
        if unsafe { minhook_sys::MH_QueueEnableHook(s.addr as *mut c_void as _) } == minhook_sys::MH_OK {
            table.override_handler(s.id, orig as usize);
            hooked += 1;
        }
    }
    let st = unsafe { minhook_sys::MH_ApplyQueued() };
    if st != minhook_sys::MH_OK {
        return Err(format!("MH_ApplyQueued failed (status={})", st));
    }
    Ok(hooked)
}

fn write_loop(out: PathBuf) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_secs(15));
        let _ = std::fs::write(&out, report());
    });
}

fn report() -> String {
    let Some(slots) = SLOTS.get() else { return String::new() };
    let samples = SAMPLES.lock().map(|s| s.clone()).unwrap_or_default();
    let base = IMAGE_BASE.load(Ordering::Acquire);
    let mut o = String::from("idx\trva\tid\tcalls\targc\tsamples\n");
    for (i, s) in slots.iter().enumerate() {
        let calls = s.calls.load(Ordering::Relaxed);
        if calls == 0 {
            continue;
        }
        let (mn, mx) = (s.argc_min.load(Ordering::Relaxed), s.argc_max.load(Ordering::Relaxed));
        let _ = write!(
            o,
            "{}\t{:X}\t0x{:016X}\t{}\t{}-{}\t",
            i,
            s.addr.wrapping_sub(base),
            s.id,
            calls,
            mn,
            mx
        );
        if let Some(v) = samples.get(i) {
            for sm in v {
                let n = (sm.argc.max(0) as usize).min(MAX_ARGS);
                let args: Vec<String> = sm.args[..n].iter().map(|a| format!("{:X}", a)).collect();
                let _ = write!(o, "[{}] -> {:X},{:X}", args.join(","), sm.ret[0], sm.ret[1]);
                for (k, t) in &sm.strs {
                    let _ = write!(o, " {}=\"{}\"", if *k == 200 { "ret".to_string() } else { format!("a{}", k) }, t.replace('\t', " "));
                }
                o.push_str(" | ");
            }
        }
        o.push('\n');
    }
    o
}

// ---------------------------------------------------------------------------------------
// Probes: `logs\coop-probe.txt`, one per line, read while the game runs.
//   call <id> <args...>     call once, log the result
//   watch <id> <args...>    call every second, log when the result changes
// Arguments: 123, 0x1F, -1, f:1.5 (float bits), s:TEXT (pointer to "TEXT"), me (player ped,
// two cells), veh (vehicle the player is in, two cells), out (pointer to a zeroed 64-byte
// buffer, logged after the call).
// ---------------------------------------------------------------------------------------

pub struct Probes {
    path: PathBuf,
    read_to: usize,
    watches: Vec<(String, u64, Vec<String>, Option<[u64; 4]>)>,
    frame: u64,
}

impl Probes {
    pub fn new(path: PathBuf) -> Self {
        // Lines already in the file are from an earlier session.
        let read_to = std::fs::read(&path).map(|b| b.len()).unwrap_or(0);
        Self { path, read_to, watches: Vec::new(), frame: 0 }
    }

    pub fn tick(&mut self, natives: &NativeTable, me: Entity, veh: Entity, events: &mut Vec<String>) {
        self.frame += 1;
        if self.frame % 15 == 0 {
            if let Ok(bytes) = std::fs::read(&self.path) {
                if bytes.len() > self.read_to {
                    let text = String::from_utf8_lossy(&bytes[self.read_to..]).into_owned();
                    // Only whole lines.
                    if let Some(last_nl) = text.rfind('\n') {
                        self.read_to += last_nl + 1;
                        for line in text[..last_nl].lines() {
                            self.run_line(line.trim(), natives, me, veh, events);
                        }
                    }
                }
            }
        }
        if self.frame % 30 == 0 {
            let mut ws = std::mem::take(&mut self.watches);
            for (label, id, toks, last) in ws.iter_mut() {
                let (args, _bufs, outp) = build_args(toks, me, veh);
                let r = natives.call(*id, &args);
                let now = r.unwrap_or([u64::MAX; 4]);
                if last.as_ref() != Some(&now) {
                    events.push(format!(
                        "PROBE watch {} -> {}{}",
                        label,
                        fmt_ret(r),
                        fmt_out(outp)
                    ));
                    *last = Some(now);
                }
            }
            self.watches = ws;
        }
    }

    fn run_line(&mut self, line: &str, natives: &NativeTable, me: Entity, veh: Entity, events: &mut Vec<String>) {
        if line.is_empty() || line.starts_with('#') {
            return;
        }
        let mut it = line.split_whitespace();
        let verb = it.next().unwrap_or("");
        let Some(id) = it.next().and_then(parse_u64) else {
            events.push(format!("PROBE bad line: {}", line));
            return;
        };
        let toks: Vec<String> = it.map(String::from).collect();
        if !verb.starts_with("scan") && natives.get(id).is_none() {
            events.push(format!("PROBE no native 0x{:016X}", id));
            return;
        }
        match verb {
            "call" => {
                let (args, _bufs, outp) = build_args(&toks, me, veh);
                let r = natives.call(id, &args);
                events.push(format!("PROBE {} -> {}{}", line, fmt_ret(r), fmt_out(outp)));
            }
            "watch" => {
                events.push(format!("PROBE watching {}", line));
                self.watches.push((line.to_string(), id, toks, None));
            }
            "unwatch" => {
                self.watches.retain(|w| w.1 != id);
            }
            // scanw 0            : find the weather-type table (joaat of known names) in memory
            // scanptr <lo> <hi>  : globals in the game image holding a pointer into [lo, hi)
            // scan32 <v> [v...]  : every place holding these 32-bit values
            // All run on their own thread (a full scan takes seconds; the game must not wait).
            "scanw" => {
                let names = [
                    "EXTRASUNNY", "CLEAR", "CLOUDS", "SMOG", "FOGGY", "OVERCAST", "RAIN", "THUNDER",
                    "CLEARING", "NEUTRAL", "SNOW", "BLIZZARD", "SNOWLIGHT", "XMAS", "HALLOWEEN",
                    "SUNNY", "CLOUDY", "HURRICANE", "STORM", "FOG", "MIST", "HAZE", "DRIZZLE",
                    "HEAVY_RAIN", "LIGHT_RAIN", "TROPICAL_STORM", "PARTLY_CLOUDY", "HUMID",
                ];
                let vals: Vec<(u32, String)> =
                    names.iter().map(|n| (coop_proto::hash::joaat(n), n.to_string())).collect();
                // scanw 1: only the game image's own data (fast); scanw 0: all memory (slow).
                let mode = id;
                std::thread::spawn(move || scan_values(vals, true, mode));
                events.push("PROBE scanw started".into());
            }
            // scandump <rva> <len>: hex of the game image's memory at rva (len <= 512)
            "scandump" => {
                let base = IMAGE_BASE.load(Ordering::Acquire) as u64;
                let len = toks.first().and_then(|t| parse_u64(t)).unwrap_or(64).min(512) as usize;
                let mut buf = vec![0u8; len];
                if unsafe { seh_read_mem(base + id, buf.as_mut_ptr().cast(), len) } != 0 {
                    for (i, row) in buf.chunks(32).enumerate() {
                        let hex: Vec<String> = row.chunks(4).map(|w| {
                            let mut b = [0u8; 4];
                            b[..w.len()].copy_from_slice(w);
                            format!("{:08X}", u32::from_le_bytes(b))
                        }).collect();
                        events.push(format!("DUMP img+0x{:X}: {}", id as usize + i * 32, hex.join(" ")));
                    }
                } else {
                    events.push(format!("DUMP img+0x{:X}: unreadable", id));
                }
            }
            // scanderef <rva> <len>: follow the pointer stored at img+rva and dump len bytes there
            "scanderef" => {
                let base = IMAGE_BASE.load(Ordering::Acquire) as u64;
                let len = toks.first().and_then(|t| parse_u64(t)).unwrap_or(64).min(512) as usize;
                let mut p = [0u8; 8];
                let mut ptr = if unsafe { seh_read_mem(base.wrapping_add(id), p.as_mut_ptr().cast(), 8) } != 0 {
                    u64::from_le_bytes(p)
                } else {
                    0
                };
                // scanderef <rva> <len> <off>: then follow the pointer at ptr+off as well
                if let Some(off) = toks.get(1).and_then(|t| parse_u64(t)) {
                    ptr = if ptr > 0x10000
                        && unsafe { seh_read_mem(ptr + off, p.as_mut_ptr().cast(), 8) } != 0
                    {
                        u64::from_le_bytes(p)
                    } else {
                        0
                    };
                }
                let mut buf = vec![0u8; len];
                if ptr > 0x10000 && unsafe { seh_read_mem(ptr, buf.as_mut_ptr().cast(), len) } != 0 {
                    for (i, row) in buf.chunks(32).enumerate() {
                        let hex: Vec<String> = row.chunks(4).map(|w| {
                            let mut b = [0u8; 4];
                            b[..w.len()].copy_from_slice(w);
                            format!("{:08X}", u32::from_le_bytes(b))
                        }).collect();
                        events.push(format!("DUMP *img+0x{:X} (0x{:X}) +0x{:X}: {}", id, ptr, i * 32, hex.join(" ")));
                    }
                } else {
                    events.push(format!("DUMP *img+0x{:X} = 0x{:X}: unreadable", id, ptr));
                }
            }
            // scanhashes <rva> <count> <stride>: the u32 at the start of each of <count> entries
            // of the array whose pointer is stored at img+rva (8 per line, with indices)
            "scanhashes" => {
                let base = IMAGE_BASE.load(Ordering::Acquire) as u64;
                let count = toks.first().and_then(|t| parse_u64(t)).unwrap_or(16).min(512);
                let stride = toks.get(1).and_then(|t| parse_u64(t)).unwrap_or(8).clamp(4, 0x1000);
                let mut p = [0u8; 8];
                let ptr = if unsafe { seh_read_mem(base.wrapping_add(id), p.as_mut_ptr().cast(), 8) } != 0 {
                    u64::from_le_bytes(p)
                } else {
                    0
                };
                if ptr <= 0x10000 {
                    events.push(format!("HASHES *img+0x{:X} = 0x{:X}: unreadable", id, ptr));
                    return;
                }
                let mut line = Vec::new();
                for i in 0..count {
                    let mut b = [0u8; 4];
                    if unsafe { seh_read_mem(ptr + i * stride, b.as_mut_ptr().cast(), 4) } == 0 {
                        break;
                    }
                    line.push(format!("{:08X}", u32::from_le_bytes(b)));
                    if line.len() == 8 || i + 1 == count {
                        events.push(format!("HASHES *img+0x{:X} [{}..]: {}", id, i + 1 - line.len() as u64, line.join(" ")));
                        line.clear();
                    }
                }
            }
            "scan32" => {
                let mut vals: Vec<(u32, String)> = vec![(id as u32, format!("0x{:08X}", id as u32))];
                for t in &toks {
                    if let Some(v) = parse_u64(t) {
                        vals.push((v as u32, format!("0x{:08X}", v as u32)));
                    }
                }
                std::thread::spawn(move || scan_values(vals, false, 2));
                events.push("PROBE scan32 started".into());
            }
            "scanptr" => {
                let hi = toks.first().and_then(|t| parse_u64(t)).unwrap_or(id + 0x1000);
                std::thread::spawn(move || scan_image_ptrs(id, hi));
                events.push(format!("PROBE scanptr 0x{:X}..0x{:X} started", id, hi));
            }
            _ => events.push(format!("PROBE unknown verb: {}", line)),
        }
    }
}

#[repr(C)]
#[derive(Default)]
struct Mbi {
    base: usize,
    alloc_base: usize,
    alloc_protect: u32,
    partition: u32,
    size: usize,
    state: u32,
    protect: u32,
    kind: u32,
    _pad: u32,
}

extern "system" {
    fn VirtualQuery(addr: *const c_void, buf: *mut Mbi, len: usize) -> usize;
}

fn scan_log(lines: Vec<String>) {
    for chunk in lines.chunks(60) {
        // The engine drains at most 128 events per frame: wait for room.
        for _ in 0..200 {
            if let Ok(mut sh) = crate::engine::SHARED.lock() {
                if sh.log_events.len() + chunk.len() <= 120 {
                    for l in chunk {
                        sh.push_event(l.clone());
                    }
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Committed, writable, non-guard memory regions (where game data lives), with their
/// allocation base so image memory can be told apart.
fn rw_regions(only_alloc: Option<usize>) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut a: usize = 0x10000;
    while a < 0x7FFF_FFFF_0000 {
        let mut m = Mbi::default();
        if unsafe { VirtualQuery(a as *const c_void, &mut m, std::mem::size_of::<Mbi>()) } == 0 || m.size == 0 {
            break;
        }
        let writable = matches!(m.protect & 0xFF, 0x04 | 0x08 | 0x40 | 0x80);
        if m.state == 0x1000 && writable && (m.protect & 0x100) == 0 {
            if only_alloc.is_none_or(|b| m.alloc_base == b) {
                out.push((m.base, m.size));
            }
        }
        a = m.base + m.size;
    }
    out
}

fn for_each_chunk(regions: &[(usize, usize)], mut f: impl FnMut(usize, &[u8])) {
    let mut buf = vec![0u8; 1 << 20];
    for &(base, size) in regions {
        let mut off = 0;
        while off < size {
            let n = (size - off).min(buf.len());
            // Page by page if the whole piece can't be read (one page may have gone).
            if unsafe { seh_read_mem((base + off) as u64, buf.as_mut_ptr().cast(), n) } != 0 {
                f(base + off, &buf[..n]);
            }
            off += n;
        }
    }
}

fn where_is(addr: usize) -> String {
    let base = IMAGE_BASE.load(Ordering::Acquire);
    if base != 0 && addr >= base && addr < base + 0x2000_0000 {
        format!("0x{:X} (img+0x{:X})", addr, addr - base)
    } else {
        format!("0x{:X}", addr)
    }
}

fn scan_values(vals: Vec<(u32, String)>, cluster: bool, mode: u64) {
    let t0 = std::time::Instant::now();
    let regions = if mode == 1 {
        rw_regions(Some(IMAGE_BASE.load(Ordering::Acquire)))
    } else {
        // mode 2: the console's own memory (0x1_0000_0000..0x10_0000_0000), where game heaps live.
        rw_regions(None).into_iter().filter(|r| mode != 2 || (r.0 >= 0x1_0000_0000 && r.0 < 0x10_0000_0000)).collect()
    };
    let total: usize = regions.iter().map(|r| r.1).sum();
    let mut hits: Vec<(usize, usize)> = Vec::new(); // (addr, value index)
    for_each_chunk(&regions, |at, data| {
        for (i, w) in data.chunks_exact(4).enumerate() {
            let v = u32::from_le_bytes([w[0], w[1], w[2], w[3]]);
            if let Some(k) = vals.iter().position(|x| x.0 == v) {
                if hits.len() < 2_000_000 {
                    hits.push((at + i * 4, k));
                }
            }
        }
    });
    let mut lines = vec![format!(
        "SCAN done: {} MB in {} regions, {} hits, {:.1} s",
        total >> 20,
        regions.len(),
        hits.len(),
        t0.elapsed().as_secs_f32()
    )];
    if cluster {
        // A weather-type table holds several known names close together.
        hits.sort();
        let mut best: Vec<(usize, usize, Vec<usize>)> = Vec::new();
        let mut j = 0;
        for i in 0..hits.len() {
            while hits[j].0 + 0x4000 < hits[i].0 {
                j += 1;
            }
            let mut ks: Vec<usize> = hits[j..=i].iter().map(|h| h.1).collect();
            ks.sort();
            ks.dedup();
            if ks.len() >= 3 {
                let start = hits[j].0;
                if best.last().is_none_or(|b| start > b.1 + 0x4000) {
                    best.push((start, hits[i].0, ks));
                } else if let Some(b) = best.last_mut() {
                    b.1 = hits[i].0;
                    if ks.len() > b.2.len() {
                        b.2 = ks;
                    }
                }
            }
        }
        for (s, e, ks) in best.iter().take(40) {
            let names: Vec<&str> = ks.iter().map(|&k| vals[k].1.as_str()).collect();
            lines.push(format!("SCAN table {}..{} names: {}", where_is(*s), where_is(*e), names.join(",")));
            for h in hits.iter().filter(|h| h.0 >= *s && h.0 <= *e).take(40) {
                lines.push(format!("SCAN   {} = {}", where_is(h.0), vals[h.1].1));
            }
        }
        if hits.len() <= 80 {
            for h in &hits {
                lines.push(format!("SCAN hit {} = {}", where_is(h.0), vals[h.1].1));
            }
        }
    } else {
        for (k, v) in vals.iter().enumerate() {
            let at: Vec<String> = hits.iter().filter(|h| h.1 == k).take(40).map(|h| where_is(h.0)).collect();
            lines.push(format!("SCAN {}: {}", v.1, at.join(" ")));
        }
    }
    scan_log(lines);
}

fn scan_image_ptrs(lo: u64, hi: u64) {
    let base = IMAGE_BASE.load(Ordering::Acquire);
    let regions = rw_regions(Some(base));
    let mut found = Vec::new();
    for_each_chunk(&regions, |at, data| {
        for (i, w) in data.chunks_exact(8).enumerate() {
            let v = u64::from_le_bytes(w.try_into().unwrap());
            if v >= lo && v < hi && found.len() < 60 {
                found.push(format!("SCAN ptr at {} -> 0x{:X}", where_is(at + i * 8), v));
            }
        }
    });
    found.insert(0, format!("SCAN ptrs into 0x{:X}..0x{:X} from the image: {}", lo, hi, found.len()));
    scan_log(found);
}

fn parse_u64(t: &str) -> Option<u64> {
    let t = t.replace('_', "");
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(n) = t.strip_prefix('-') {
        n.parse::<i64>().ok().map(|v| (-v) as u64)
    } else {
        t.parse::<u64>().ok()
    }
}

#[repr(C, align(16))]
struct OutBuf([u64; 8]);

fn build_args(toks: &[String], me: Entity, veh: Entity) -> (Vec<u64>, Vec<Box<[u8]>>, Option<Box<OutBuf>>) {
    let mut args = Vec::new();
    let mut bufs: Vec<Box<[u8]>> = Vec::new();
    let mut out: Option<Box<OutBuf>> = None;
    for t in toks {
        if t == "me" {
            args.push(me.a);
            args.push(me.b);
        } else if t == "veh" {
            args.push(veh.a);
            args.push(veh.b);
        } else if t == "out" {
            let b = out.get_or_insert_with(|| Box::new(OutBuf([0; 8])));
            args.push(b.0.as_mut_ptr() as usize as u64);
        } else if let Some(s) = t.strip_prefix("s:") {
            let mut v = s.as_bytes().to_vec();
            v.push(0);
            let b = v.into_boxed_slice();
            args.push(b.as_ptr() as usize as u64);
            bufs.push(b);
        } else if let Some(f) = t.strip_prefix("f:") {
            args.push(f.parse::<f32>().map(|x| x.to_bits() as u64).unwrap_or(0));
        } else if let Some(h) = t.strip_prefix("h:") {
            args.push(coop_proto::hash::joaat(h) as u64);
        } else {
            args.push(parse_u64(t).unwrap_or(0));
        }
    }
    (args, bufs, out)
}

fn fmt_ret(r: Option<[u64; 4]>) -> String {
    match r {
        Some(v) => {
            let text = read_text(v[0]).map(|t| format!(" \"{}\"", t)).unwrap_or_default();
            format!(
                "[{:X}, {:X}, {:X}] (i32 {}, f32 {}){}",
                v[0],
                v[1],
                v[2],
                v[0] as i32,
                f32::from_bits(v[0] as u32),
                text
            )
        }
        None => "EXCEPTION".to_string(),
    }
}

fn fmt_out(o: Option<Box<OutBuf>>) -> String {
    match o {
        Some(b) => format!(
            " out=[{}]",
            b.0.iter().map(|x| format!("{:X}", x)).collect::<Vec<_>>().join(",")
        ),
        None => String::new(),
    }
}
