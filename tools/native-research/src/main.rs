//! Offline research helper for the co-op mod.
//!
//! Reads the larp game image (`cache\images\larp-image-*.dll`), finds every RAGE 9 native
//! handler the same way `coop-mod/src/natives.rs` does (the `argc < 0` cold path that loads the
//! native's 64-bit id), and writes one line per handler, in address order:
//!
//!   rva  len  id  known-name  calls  rip-refs
//!
//! `known-name` comes from the `pub const NAME: u64 = 0x....;` lines of natives.rs. Handlers of
//! one source file sit next to each other in the image, so unknown natives between known ones
//! of the same family (clock, blips, vehicles...) are good candidates for that family.
//!
//! Usage: native-research <image.dll> <natives.rs> <out.tsv>

use std::collections::HashMap;
use std::fs;
mod extra;
mod matcher;

fn u16le(b: &[u8], o: usize) -> usize {
    u16::from_le_bytes([b[o], b[o + 1]]) as usize
}
pub(crate) fn u32le(b: &[u8], o: usize) -> usize {
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) as usize
}

/// Lays the file's sections out at their RVAs, like the loader does.
fn map_image(file: &[u8]) -> Vec<u8> {
    let e = u32le(file, 0x3C);
    let fh = e + 4;
    let nsec = u16le(file, fh + 2);
    let opt_size = u16le(file, fh + 16);
    let opt = fh + 20;
    let size_of_image = u32le(file, opt + 56);
    let size_of_headers = u32le(file, opt + 60);
    let mut img = vec![0u8; size_of_image];
    img[..size_of_headers.min(file.len())].copy_from_slice(&file[..size_of_headers.min(file.len())]);
    let st = opt + opt_size;
    for i in 0..nsec {
        let s = st + i * 40;
        let vsize = u32le(file, s + 8);
        let va = u32le(file, s + 12);
        let rsize = u32le(file, s + 16);
        let raw = u32le(file, s + 20);
        let n = rsize.min(vsize.max(rsize)).min(file.len().saturating_sub(raw));
        if va + n <= img.len() {
            img[va..va + n].copy_from_slice(&file[raw..raw + n]);
        }
    }
    img
}

struct Handler {
    begin: usize,
    end: usize,
    id: u64,
}

fn scan(img: &[u8]) -> (Vec<Handler>, usize, usize) {
    let size = img.len();
    let e = u32le(img, 0x3C);
    let fh = e + 4;
    let nsec = u16le(img, fh + 2);
    let opt_size = u16le(img, fh + 16);
    let opt = fh + 20;
    let pdata_rva = u32le(img, opt + 0x88);
    let pdata_size = u32le(img, opt + 0x8C);
    let (mut ts, mut te) = (0, 0);
    let st = opt + opt_size;
    for i in 0..nsec.min(32) {
        let s = st + i * 40;
        if &img[s..s + 5] == b".text" {
            ts = u32le(img, s + 12);
            te = (ts + u32le(img, s + 8)).min(size);
        }
    }
    let mut out = Vec::new();
    let mut seen: HashMap<u64, u32> = HashMap::new();
    for i in 0..pdata_size / 12 {
        let ent = pdata_rva + i * 12;
        let begin = u32le(img, ent);
        let end = u32le(img, ent + 4);
        if begin < ts || end > te || end <= begin || end - begin < 0x10 {
            continue;
        }
        let f = &img[begin..end];
        let fn_len = end - begin;
        let scan_len = fn_len.min(0x50);
        for o in 0..=scan_len.saturating_sub(4) {
            if f[o] != 0x83 || f[o + 1] != 0x79 || f[o + 2] != 0x10 || f[o + 3] != 0x00 {
                continue;
            }
            let mut tgt = None;
            let kmax = (o + 16).min(fn_len.saturating_sub(6));
            for k in (o + 4)..kmax {
                if f[k] == 0x78 {
                    let t = (begin + k + 2) as isize + f[k + 1] as i8 as isize;
                    if t >= ts as isize {
                        tgt = Some(t as usize);
                    }
                    break;
                }
                if f[k] == 0x0F && f[k + 1] == 0x88 {
                    let rel = i32::from_le_bytes(f[k + 2..k + 6].try_into().unwrap()) as isize;
                    let t = (begin + k + 6) as isize + rel;
                    if t >= ts as isize {
                        tgt = Some(t as usize);
                    }
                    break;
                }
            }
            if let Some(t) = tgt {
                if t + 24 <= te {
                    let cold = &img[t..t + 24];
                    for k in 0..14 {
                        if (cold[k] == 0x48 || cold[k] == 0x49) && (0xB8..=0xBF).contains(&cold[k + 1]) {
                            let id = u64::from_le_bytes(cold[k + 2..k + 10].try_into().unwrap());
                            *seen.entry(id).or_insert(0) += 1;
                            out.push(Handler { begin, end, id });
                            break;
                        }
                    }
                }
            }
            break;
        }
    }
    out.retain(|h| seen.get(&h.id) == Some(&1));
    out.sort_by_key(|h| h.begin);
    (out, ts, te)
}

/// Direct call targets (E8 rel32) and RIP-relative data references (disp32 with modrm
/// mod=00 rm=101) in a handler's body. A rough byte scan, not a disassembler: good enough
/// to group handlers that touch the same global or call the same engine function.
fn refs(img: &[u8], h: &Handler, ts: usize, te: usize) -> (Vec<usize>, Vec<usize>) {
    let f = &img[h.begin..h.end];
    let mut calls = Vec::new();
    let mut data = Vec::new();
    let mut i = 0;
    while i + 5 <= f.len() {
        if f[i] == 0xE8 {
            let rel = i32::from_le_bytes(f[i + 1..i + 5].try_into().unwrap()) as isize;
            let t = (h.begin + i + 5) as isize + rel;
            if t >= ts as isize && (t as usize) < te {
                calls.push(t as usize);
                i += 5;
                continue;
            }
        }
        // REX.W (48/4C) + opcode 8B/8D/89/3B/39 + modrm with mod=00 rm=101
        if i + 7 <= f.len()
            && (f[i] == 0x48 || f[i] == 0x4C)
            && matches!(f[i + 1], 0x8B | 0x8D | 0x89 | 0x3B | 0x39)
            && (f[i + 2] & 0xC7) == 0x05
        {
            let rel = i32::from_le_bytes(f[i + 3..i + 7].try_into().unwrap()) as isize;
            let t = (h.begin + i + 7) as isize + rel;
            if t > 0 && (t as usize) < img.len() {
                data.push(t as usize);
            }
            i += 7;
            continue;
        }
        i += 1;
    }
    calls.sort();
    calls.dedup();
    data.sort();
    data.dedup();
    (calls, data)
}

fn known_names(src: &str) -> HashMap<u64, String> {
    let mut m = HashMap::new();
    for line in src.lines() {
        let l = line.trim();
        if let Some(rest) = l.strip_prefix("pub const ") {
            if let Some((name, val)) = rest.split_once(": u64 = 0x") {
                let hex: String = val.chars().take_while(|c| c.is_ascii_hexdigit() || *c == '_').filter(|c| *c != '_').collect();
                if let Ok(v) = u64::from_str_radix(&hex, 16) {
                    m.insert(v, name.to_string());
                }
            }
        }
    }
    m
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() == 5 && a[1] == "match" {
        matcher::run(&a[2], &a[3], &a[4]);
        return;
    }
    if a.len() < 4 {
        eprintln!("usage: native-research <image.dll> <natives.rs> <out.tsv>");
        std::process::exit(2);
    }
    let file = fs::read(&a[1]).expect("read image");
    let img = map_image(&file);
    let names = known_names(&fs::read_to_string(&a[2]).expect("read natives.rs"));
    let (hs, ts, te) = scan(&img);
    let funcs = extra::Funcs::load(&img);
    // Call targets shared by many handlers are argument/return helpers, not implementations.
    let mut freq: HashMap<usize, usize> = HashMap::new();
    let all: Vec<(Vec<usize>, Vec<usize>)> = hs.iter().map(|h| refs(&img, h, ts, te)).collect();
    for (c, _) in &all {
        for t in c {
            *freq.entry(*t).or_insert(0) += 1;
        }
    }
    let mut out = String::from("idx\trva\tlen\tid\tname\tcalls\tdata\timpl\timpl_len\timpl_data\timpl_calls\n");
    let mut found = 0;
    for (i, h) in hs.iter().enumerate() {
        let (calls, data) = &all[i];
        let name = names.get(&h.id).cloned().unwrap_or_default();
        if !name.is_empty() {
            found += 1;
        }
        let imp = calls.iter().copied().find(|t| freq.get(t).copied().unwrap_or(0) < 40);
        let leaf = |t: usize| { let mut e = t; while e < (t + 0x100).min(img.len()) && img[e] != 0xC3 { e += 1; } (t, e + 1) };
        let (il, idata, icalls) = match imp.map(|t| funcs.at(t).unwrap_or_else(|| leaf(t))) {
            Some((b, e)) => {
                let (c, d) = extra::body_refs(&img, b, e, ts, te);
                (e - b, d, c)
            }
            None => (0, Vec::new(), Vec::new()),
        };
        let hx = |v: &[usize]| v.iter().map(|x| format!("{:X}", x)).collect::<Vec<_>>().join(",");
        out.push_str(&format!(
            "{}\t{:X}\t{}\t0x{:016X}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            i,
            h.begin,
            h.end - h.begin,
            h.id,
            name,
            hx(calls),
            hx(data),
            imp.map(|x| format!("{:X}", x)).unwrap_or_default(),
            il,
            hx(&idata),
            hx(&icalls)
        ));
    }
    fs::write(&a[3], out).expect("write");
    eprintln!("{} handlers, {} known names matched of {}", hs.len(), found, names.len());
}
