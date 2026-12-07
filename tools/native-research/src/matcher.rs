//! `native-research match <native-trace.tsv> <natives.tsv> <words.txt>`
//! Finds sampled argument / return values that equal joaat(word) (32-bit, lowercased) or
//! the 64-bit model key of a word, and lists every text argument seen, with the native's
//! place in the image (family + alphabetical neighbours from natives.tsv).

use std::collections::HashMap;
use std::fs;

pub fn joaat(name: &str) -> u32 {
    let mut hash: u32 = 0;
    for b in name.bytes() {
        hash = hash.wrapping_add(b.to_ascii_lowercase() as u32);
        hash = hash.wrapping_add(hash << 10);
        hash ^= hash >> 6;
    }
    hash = hash.wrapping_add(hash << 3);
    hash ^= hash >> 11;
    hash = hash.wrapping_add(hash << 15);
    hash
}

pub fn run(trace: &str, natives: &str, words: &str) {
    let trace = fs::read_to_string(trace).expect("trace");
    let nat = fs::read_to_string(natives).expect("natives");
    let words = fs::read_to_string(words).expect("words");
    // id -> (idx, name)
    let mut info: HashMap<String, (usize, String)> = HashMap::new();
    let mut by_idx: Vec<String> = Vec::new();
    for l in nat.lines().skip(1) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 5 {
            continue;
        }
        let idx: usize = f[0].parse().unwrap_or(0);
        info.insert(f[3].to_string(), (idx, f[4].to_string()));
        if by_idx.len() <= idx {
            by_idx.resize(idx + 1, String::new());
        }
        by_idx[idx] = f[4].to_string();
    }
    let near = |idx: usize| -> String {
        let before = (0..idx).rev().find(|&i| !by_idx[i].is_empty()).map(|i| format!("{}@{}", by_idx[i], i));
        let after = (idx + 1..by_idx.len()).find(|&i| !by_idx[i].is_empty()).map(|i| format!("{}@{}", by_idx[i], i));
        format!("after {} / before {}", before.unwrap_or_default(), after.unwrap_or_default())
    };
    let mut hashes: HashMap<u64, String> = HashMap::new();
    for w in words.lines().map(str::trim).filter(|w| !w.is_empty() && !w.starts_with('#')) {
        hashes.insert(joaat(w) as u64, format!("joaat({})", w));
    }
    for l in trace.lines().skip(1) {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 6 {
            continue;
        }
        let id = f[2];
        let (idx, name) = info.get(id).cloned().unwrap_or((usize::MAX, String::new()));
        let mut hits: Vec<String> = Vec::new();
        for sample in f[5].split(" | ") {
            // [a,b,c] -> r0,r1 text...
            let Some(open) = sample.find('[') else { continue };
            let Some(close) = sample.find(']') else { continue };
            for (k, a) in sample[open + 1..close].split(',').enumerate() {
                if let Ok(v) = u64::from_str_radix(a.trim(), 16) {
                    for cand in [v, v & 0xFFFF_FFFF] {
                        if let Some(w) = hashes.get(&cand) {
                            hits.push(format!("a{}={}", k, w));
                        }
                    }
                }
            }
            if let Some(arrow) = sample.find("-> ") {
                let rest = &sample[arrow + 3..];
                let r0 = rest.split(|c| c == ',' || c == ' ').next().unwrap_or("");
                if let Ok(v) = u64::from_str_radix(r0, 16) {
                    for cand in [v, v & 0xFFFF_FFFF] {
                        if let Some(w) = hashes.get(&cand) {
                            hits.push(format!("ret={}", w));
                        }
                    }
                }
            }
            if sample.contains("=\"") {
                let t: Vec<&str> = sample.split(" a").skip(1).collect();
                for x in t {
                    if x.contains("=\"") {
                        hits.push(format!("text a{}", x.trim()));
                    }
                }
                if let Some(p) = sample.find(" ret=\"") {
                    hits.push(sample[p + 1..].to_string());
                }
            }
        }
        hits.sort();
        hits.dedup();
        if !hits.is_empty() {
            println!(
                "{}\t{}\t{}\tcalls={}\targc={}\t{}\t{}",
                if idx == usize::MAX { "?".to_string() } else { idx.to_string() },
                id,
                name,
                f[3],
                f[4],
                if idx == usize::MAX { String::new() } else { near(idx) },
                hits.join(" ; ")
            );
        }
    }
}
