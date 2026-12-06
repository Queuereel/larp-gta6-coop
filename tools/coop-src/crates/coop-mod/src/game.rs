use crate::win32::{self, LoadedModule};
use coop_proto::EXPECTED_GAME_HASH_PREFIX;

#[derive(Debug, Clone)]
pub struct PeSectionInfo {
    pub name: String,
    pub virtual_addr: u32,
    pub virtual_size: u32,
    pub characteristics: u32,
}

#[derive(Debug, Clone)]
pub struct GameImageInfo {
    pub module_name: String,
    pub full_path: String,
    pub hash_prefix: String,
    pub matches_v1021: bool,
    pub base: usize,
    pub size: usize,
    pub pe_timestamp: u32,
    pub sections: Vec<PeSectionInfo>,
}

pub struct GameImageDetector {
    pub image: Option<GameImageInfo>,
}

impl GameImageDetector {
    pub fn new() -> Self {
        Self { image: None }
    }

    pub fn poll(&mut self) -> Option<&GameImageInfo> {
        if self.image.is_some() {
            return None;
        }
        let module = win32::find_larp_image_module()?;
        self.image = Some(inspect_loaded_image(module));
        self.image.as_ref()
    }

    pub fn detected_hash_prefix(&self) -> &str {
        self.image
            .as_ref()
            .map(|i| i.hash_prefix.as_str())
            .unwrap_or("pending")
    }
}

fn inspect_loaded_image(module: LoadedModule) -> GameImageInfo {
    let hash_prefix = extract_hash_prefix(&module.name);
    let matches_v1021 = hash_prefix.eq_ignore_ascii_case(EXPECTED_GAME_HASH_PREFIX);
    let (pe_timestamp, sections) = parse_pe_sections(module.base, module.size);

    GameImageInfo {
        module_name: module.name,
        full_path: module.full_path,
        hash_prefix,
        matches_v1021,
        base: module.base,
        size: module.size,
        pe_timestamp,
        sections,
    }
}

fn extract_hash_prefix(module_name: &str) -> String {
    let lower = module_name.to_ascii_lowercase();
    lower
        .strip_prefix("larp-image-")
        .and_then(|s| s.strip_suffix(".dll"))
        .unwrap_or("unknown")
        .to_string()
}

fn parse_pe_sections(base: usize, size: usize) -> (u32, Vec<PeSectionInfo>) {
    if base == 0 || size < 0x1000 {
        return (0, Vec::new());
    }
    let header_len = size.min(0x4000);
    let bytes = unsafe { std::slice::from_raw_parts(base as *const u8, header_len) };

    if bytes.len() < 0x40 || &bytes[0..2] != b"MZ" {
        return (0, Vec::new());
    }
    let e_lfanew = u32::from_le_bytes([bytes[0x3C], bytes[0x3D], bytes[0x3E], bytes[0x3F]]) as usize;
    if e_lfanew < 0x40 || e_lfanew + 24 > bytes.len() {
        return (0, Vec::new());
    }
    if &bytes[e_lfanew..e_lfanew + 4] != b"PE\0\0" {
        return (0, Vec::new());
    }

    let fh = e_lfanew + 4;
    let num_sections = u16::from_le_bytes([bytes[fh + 2], bytes[fh + 3]]) as usize;
    let timestamp = u32::from_le_bytes([bytes[fh + 4], bytes[fh + 5], bytes[fh + 6], bytes[fh + 7]]);
    let opt_size = u16::from_le_bytes([bytes[fh + 16], bytes[fh + 17]]) as usize;

    let sec_table = fh + 20 + opt_size;
    let max_sections = num_sections.min(32);
    let mut sections = Vec::with_capacity(max_sections);

    for i in 0..max_sections {
        let off = sec_table + i * 40;
        if off + 40 > bytes.len() {
            break;
        }
        let raw_name = &bytes[off..off + 8];
        let name_end = raw_name.iter().position(|&b| b == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&raw_name[..name_end]).into_owned();
        let virtual_size = u32::from_le_bytes([
            bytes[off + 8],
            bytes[off + 9],
            bytes[off + 10],
            bytes[off + 11],
        ]);
        let virtual_addr = u32::from_le_bytes([
            bytes[off + 12],
            bytes[off + 13],
            bytes[off + 14],
            bytes[off + 15],
        ]);
        let characteristics = u32::from_le_bytes([
            bytes[off + 36],
            bytes[off + 37],
            bytes[off + 38],
            bytes[off + 39],
        ]);
        sections.push(PeSectionInfo {
            name,
            virtual_addr,
            virtual_size,
            characteristics,
        });
    }

    (timestamp, sections)
}
