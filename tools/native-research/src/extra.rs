//! Function bounds from .pdata and a body scan for any address range.

pub struct Funcs {
    pub ranges: Vec<(usize, usize)>,
}

impl Funcs {
    pub fn load(img: &[u8]) -> Self {
        let e = crate::u32le(img, 0x3C);
        let opt = e + 4 + 20;
        let pr = crate::u32le(img, opt + 0x88);
        let ps = crate::u32le(img, opt + 0x8C);
        let mut ranges = Vec::with_capacity(ps / 12);
        for i in 0..ps / 12 {
            let b = crate::u32le(img, pr + i * 12);
            let en = crate::u32le(img, pr + i * 12 + 4);
            if en > b {
                ranges.push((b, en));
            }
        }
        ranges.sort();
        Funcs { ranges }
    }
    /// The function that starts exactly at `addr` (pdata may split a function into chunks;
    /// we only take the first chunk).
    pub fn at(&self, addr: usize) -> Option<(usize, usize)> {
        match self.ranges.binary_search_by_key(&addr, |r| r.0) {
            Ok(i) => Some(self.ranges[i]),
            Err(_) => None,
        }
    }
}

pub fn body_refs(img: &[u8], begin: usize, end: usize, ts: usize, te: usize) -> (Vec<usize>, Vec<usize>) {
    let end = end.min(begin + 0x600).min(img.len());
    let f = &img[begin..end];
    let mut calls = Vec::new();
    let mut data = Vec::new();
    let mut i = 0;
    while i + 5 <= f.len() {
        if f[i] == 0xE8 || f[i] == 0xE9 {
            let rel = i32::from_le_bytes(f[i + 1..i + 5].try_into().unwrap()) as isize;
            let t = (begin + i + 5) as isize + rel;
            if t >= ts as isize && (t as usize) < te {
                calls.push(t as usize);
                i += 5;
                continue;
            }
        }
        // optional REX (40-4F) + opcode (8B 8D 89 3B 39 80 83 C7 C6 0F-xx skipped) + modrm mod=00 rm=101
        let (rex, op_at) = if (0x40..=0x4F).contains(&f[i]) { (true, i + 1) } else { (false, i) };
        if op_at + 6 <= f.len()
            && matches!(f[op_at], 0x8B | 0x8D | 0x89 | 0x3B | 0x39 | 0x88 | 0x8A | 0x80 | 0x83 | 0xC7 | 0xC6 | 0xFF | 0x38 | 0x85)
            && (f[op_at + 1] & 0xC7) == 0x05
        {
            let rel = i32::from_le_bytes(f[op_at + 2..op_at + 6].try_into().unwrap()) as isize;
            // immediates after disp32 for 80/83/C6 (1 byte) and C7 (4 bytes)
            let imm = match f[op_at] { 0x80 | 0x83 | 0xC6 => 1, 0xC7 => 4, _ => 0 };
            let next = op_at + 6 + imm;
            let t = (begin + next) as isize + rel;
            if t > 0 && (t as usize) < img.len() && !(t as usize >= ts && (t as usize) < te) {
                data.push(t as usize);
            }
            let _ = rex;
            i = next;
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
