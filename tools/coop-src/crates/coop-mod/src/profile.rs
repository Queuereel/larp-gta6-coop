use crate::natives::{seh_wallet_read_i64, seh_wallet_set_bucket};
use coop_proto::hash::{model_key, DEFAULT_P2_VEHICLE_MODEL};
use coop_proto::packet::{PeerSaveRestore, ProfileSync};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};

// Verified GTA VI Xbox Series 1.0.2.1 wallet RVAs & currency bucket hashes (Kerosene/src/wallet.cpp)
const K_BANK_RVA: usize = 0x00B7_C910;
const K_STASH_RVA: usize = 0x00B7_C990;
const K_CASH_RVA: usize = 0x00B7_C9E0;
const K_BUCKET_WALLET: u32 = 0x96F2_DE61;
const K_BUCKET_BANK: u32 = 0x545A_A73A;
const K_BUCKET_STASH: u32 = 0xA176_8710;
const K_WALLET_CAP: i64 = 20_000;
const K_BANK_CAP: i64 = 999_999_999;

#[derive(Debug, Clone)]
pub struct WalletBalances {
    pub wallet_cash: i64,
    pub bank_cash: i64,
    pub stash_cash: i64,
}

pub fn read_live_wallet(base: usize) -> Option<WalletBalances> {
    if base == 0 {
        return None;
    }
    let mut wallet_cash: i64 = 0;
    let mut bank_cash: i64 = 0;
    let mut stash_cash: i64 = 0;
    let ok1 = unsafe { seh_wallet_read_i64((base + K_CASH_RVA) as *mut c_void, &mut wallet_cash) };
    let ok2 = unsafe { seh_wallet_read_i64((base + K_BANK_RVA) as *mut c_void, &mut bank_cash) };
    let ok3 = unsafe { seh_wallet_read_i64((base + K_STASH_RVA) as *mut c_void, &mut stash_cash) };
    if ok1 != 0 || ok2 != 0 || ok3 != 0 {
        Some(WalletBalances {
            wallet_cash: wallet_cash.max(0),
            bank_cash: bank_cash.max(0),
            stash_cash: stash_cash.max(0),
        })
    } else {
        None
    }
}

pub fn set_exact_live_balances(
    base: usize,
    wallet_cash: i64,
    bank_cash: i64,
    stash_cash: i64,
) -> Option<WalletBalances> {
    if base == 0 {
        return None;
    }
    if wallet_cash >= 1 {
        let w = wallet_cash.min(K_WALLET_CAP);
        unsafe {
            let _ = seh_wallet_set_bucket(base as u64, K_BUCKET_WALLET, w, 1);
        }
    }
    if bank_cash >= 1 {
        let b = bank_cash.min(K_BANK_CAP);
        unsafe {
            let _ = seh_wallet_set_bucket(base as u64, K_BUCKET_BANK, b, 0);
        }
    }
    if stash_cash >= 1 {
        let s = stash_cash.min(K_BANK_CAP);
        unsafe {
            let _ = seh_wallet_set_bucket(base as u64, K_BUCKET_STASH, s, 0);
        }
    }
    read_live_wallet(base)
}

pub fn adjust_live_cash(base: usize, delta: i64) -> Result<WalletBalances, String> {
    let cur = read_live_wallet(base).ok_or_else(|| "live wallet not ready yet".to_string())?;
    if delta < 0 {
        let need = -delta;
        if cur.wallet_cash >= need + 1 {
            let target = (cur.wallet_cash - need).max(1);
            let ok = unsafe { seh_wallet_set_bucket(base as u64, K_BUCKET_WALLET, target, 1) };
            if ok == 0 {
                return Err("failed to update in-game wallet bucket".to_string());
            }
        } else if cur.bank_cash >= need + 1 {
            let target = (cur.bank_cash - need).max(1);
            let ok = unsafe { seh_wallet_set_bucket(base as u64, K_BUCKET_BANK, target, 0) };
            if ok == 0 {
                return Err("failed to update in-game bank bucket".to_string());
            }
        } else {
            return Err(format!(
                "insufficient funds (wallet=${}, bank=${}, need=${})",
                cur.wallet_cash, cur.bank_cash, need
            ));
        }
    } else if delta > 0 {
        let new_wallet = cur.wallet_cash.saturating_add(delta);
        if new_wallet <= K_WALLET_CAP {
            let ok = unsafe { seh_wallet_set_bucket(base as u64, K_BUCKET_WALLET, new_wallet, 1) };
            if ok == 0 {
                return Err("failed to credit in-game wallet bucket".to_string());
            }
        } else {
            let new_bank = cur.bank_cash.saturating_add(delta).min(K_BANK_CAP);
            let ok = unsafe { seh_wallet_set_bucket(base as u64, K_BUCKET_BANK, new_bank, 0) };
            if ok == 0 {
                return Err("failed to credit in-game bank bucket".to_string());
            }
        }
    }
    Ok(read_live_wallet(base).unwrap_or(cur))
}

#[derive(Debug, Clone)]
pub struct LocalCoopProfile {
    path: PathBuf,
    pub personal_vehicle_name: String,
    pub personal_vehicle_key: u64,
    pub weapon_loadout_idx: u8,
    pub storage_items: Vec<String>,
    pub last_wallet_cash: i64,
    pub last_bank_cash: i64,
    pub last_stash_cash: i64,
}

impl LocalCoopProfile {
    pub fn load_or_create(data_dir: &Path, player_name: &str) -> Self {
        let safe_name = sanitize_name(player_name);
        let path = data_dir.join(format!("coop-profile-{}.ini", safe_name));

        let mut prof = Self {
            path: path.clone(),
            personal_vehicle_name: DEFAULT_P2_VEHICLE_MODEL.to_string(),
            personal_vehicle_key: model_key(DEFAULT_P2_VEHICLE_MODEL),
            weapon_loadout_idx: 0,
            storage_items: vec![
                "Basic Weapon Loadout".to_string(),
                "Personal Trunk Stash".to_string(),
                "Co-op Repair Kit".to_string(),
            ],
            last_wallet_cash: 0,
            last_bank_cash: 0,
            last_stash_cash: 0,
        };

        if let Ok(text) = fs::read_to_string(&path) {
            for line in text.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with(';') || t.starts_with('[') {
                    continue;
                }
                if let Some((k, v)) = t.split_once('=') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim();
                    match key.as_str() {
                        "personal_vehicle_name" if !val.is_empty() => {
                            prof.personal_vehicle_name = val.to_string();
                        }
                        "personal_vehicle_key" => {
                            if let Some(parsed) = parse_u64_hex_or_dec(val) {
                                if parsed != 0 {
                                    prof.personal_vehicle_key = parsed;
                                }
                            }
                        }
                        "weapon_loadout_idx" => {
                            if let Ok(n) = val.parse::<u8>() {
                                prof.weapon_loadout_idx = n;
                            }
                        }
                        "storage_items" if !val.is_empty() => {
                            prof.storage_items = val
                                .split(',')
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .collect();
                        }
                        "last_wallet_cash" => {
                            if let Ok(n) = val.parse::<i64>() {
                                prof.last_wallet_cash = n;
                            }
                        }
                        "last_bank_cash" => {
                            if let Ok(n) = val.parse::<i64>() {
                                prof.last_bank_cash = n;
                            }
                        }
                        "last_stash_cash" => {
                            if let Ok(n) = val.parse::<i64>() {
                                prof.last_stash_cash = n;
                            }
                        }
                        _ => {}
                    }
                }
            }
        } else {
            prof.save();
        }
        prof
    }

    pub fn set_personal_vehicle(&mut self, key: u64, label: String) {
        if key != 0 {
            self.personal_vehicle_key = key;
            self.personal_vehicle_name = label;
            self.save();
        }
    }

    pub fn set_weapon_loadout(&mut self, idx: u8) {
        self.weapon_loadout_idx = idx;
        self.save();
    }

    pub fn switch_player_name(&mut self, data_dir: &Path, new_name: &str) {
        let safe_name = sanitize_name(new_name);
        let new_path = data_dir.join(format!("coop-profile-{}.ini", safe_name));
        if new_path != self.path {
            self.path = new_path;
            self.save();
        }
    }

    pub fn update_balances(&mut self, b: &WalletBalances) {
        let changed = self.last_wallet_cash != b.wallet_cash
            || self.last_bank_cash != b.bank_cash
            || self.last_stash_cash != b.stash_cash;
        self.last_wallet_cash = b.wallet_cash;
        self.last_bank_cash = b.bank_cash;
        self.last_stash_cash = b.stash_cash;
        if changed {
            self.save();
        }
    }

    pub fn to_sync(&self) -> ProfileSync {
        ProfileSync {
            wallet_cash: self.last_wallet_cash,
            bank_cash: self.last_bank_cash,
            stash_cash: self.last_stash_cash,
            personal_vehicle_key: self.personal_vehicle_key,
            personal_vehicle_name: self.personal_vehicle_name.clone(),
            weapon_loadout_idx: self.weapon_loadout_idx,
            storage_items_count: self.storage_items.len() as u32,
            storage_summary: self.storage_items.join(", "),
            // Filled in by the engine from the live character.
            health: 0,
            max_health: 0,
        }
    }

    pub fn save(&self) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let body = format!(
            "; Independent per-player co-op vehicle, wallet snapshot & storage\r\n\
             [profile]\r\n\
             personal_vehicle_name = {}\r\n\
             personal_vehicle_key = 0x{:016X}\r\n\
             weapon_loadout_idx = {}\r\n\
             storage_items = {}\r\n\
             last_wallet_cash = {}\r\n\
             last_bank_cash = {}\r\n\
             last_stash_cash = {}\r\n",
            self.personal_vehicle_name,
            self.personal_vehicle_key,
            self.weapon_loadout_idx,
            self.storage_items.join(", "),
            self.last_wallet_cash,
            self.last_bank_cash,
            self.last_stash_cash
        );
        let _ = fs::write(&self.path, body);
    }
}

/// Host-Authoritative Player 2 Save Store (`<data-coop>\peers\<player_name>.ini`).
/// Every time Player 2 earns/receives money, changes character/clothes, or picks a car,
/// the Host persists it here and restores it automatically whenever Player 2 rejoins!
pub struct HostPeerStore {
    peers_dir: PathBuf,
}

impl HostPeerStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            peers_dir: data_dir.join("peers"),
        }
    }

    /// A store in another folder (the joiner keeps its own backup of what the host saved).
    pub fn in_dir(dir: PathBuf) -> Self {
        Self { peers_dir: dir }
    }

    pub fn peer_file(&self, peer_name: &str) -> PathBuf {
        self.peers_dir
            .join(format!("{}.ini", sanitize_name(peer_name)))
    }

    pub fn load(&self, peer_name: &str) -> Option<PeerSaveRestore> {
        let path = self.peer_file(peer_name);
        let text = fs::read_to_string(&path).ok()?;
        let mut r = PeerSaveRestore::default();
        for line in text.lines() {
            let t = line.trim();
            if t.is_empty() || t.starts_with(';') || t.starts_with('[') {
                continue;
            }
            let Some((k, v)) = t.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "wallet_cash" => {
                    if let Ok(n) = val.parse::<i64>() {
                        r.wallet_cash = n;
                    }
                }
                "bank_cash" => {
                    if let Ok(n) = val.parse::<i64>() {
                        r.bank_cash = n;
                    }
                }
                "stash_cash" => {
                    if let Ok(n) = val.parse::<i64>() {
                        r.stash_cash = n;
                    }
                }
                "char_hash" => {
                    if let Some(n) = parse_u64_hex_or_dec(val) {
                        r.char_hash = n as u32;
                    }
                }
                "model_key" => {
                    if let Some(n) = parse_u64_hex_or_dec(val) {
                        r.model_key = n;
                    }
                }
                "outfit_hash" => {
                    if let Some(n) = parse_u64_hex_or_dec(val) {
                        r.outfit_hash = n as u32;
                    }
                }
                "worn_items" if !val.is_empty() => {
                    r.worn_items = val
                        .split(',')
                        .filter_map(|s| parse_u64_hex_or_dec(s.trim()).map(|n| n as u32))
                        .collect();
                }
                "personal_vehicle_key" => {
                    if let Some(n) = parse_u64_hex_or_dec(val) {
                        r.personal_vehicle_key = n;
                    }
                }
                "personal_vehicle_name" => {
                    r.personal_vehicle_name = val.to_string();
                }
                "weapon_loadout_idx" => {
                    if let Ok(n) = val.parse::<u8>() {
                        r.weapon_loadout_idx = n;
                    }
                }
                "storage_summary" => {
                    r.storage_summary = val.to_string();
                }
                "last_pos" => {
                    let parts: Vec<f32> = val
                        .split(',')
                        .filter_map(|s| s.trim().parse::<f32>().ok())
                        .collect();
                    if parts.len() == 3 {
                        r.last_pos = [parts[0], parts[1], parts[2]];
                        r.has_last_pos = true;
                    }
                }
                "last_heading" => {
                    if let Ok(h) = val.parse::<f32>() {
                        r.last_heading = h;
                    }
                }
                "weapon_hash" => {
                    if let Some(n) = parse_u64_hex_or_dec(val) {
                        r.weapon_hash = n as u32;
                    }
                }
                "health" => {
                    if let Ok(n) = val.parse::<u16>() {
                        r.health = n;
                    }
                }
                "last_vehicle_key" => {
                    if let Some(n) = parse_u64_hex_or_dec(val) {
                        r.last_vehicle_key = n;
                    }
                }
                _ => {}
            }
        }
        Some(r)
    }

    pub fn save(&self, peer_name: &str, data: &PeerSaveRestore) -> Result<PathBuf, String> {
        fs::create_dir_all(&self.peers_dir)
            .map_err(|e| format!("failed to create {}: {}", self.peers_dir.display(), e))?;
        let path = self.peer_file(peer_name);
        let worn_str: String = data
            .worn_items
            .iter()
            .map(|id| format!("0x{:08X}", id))
            .collect::<Vec<_>>()
            .join(", ");
        let pos_line = if data.has_last_pos {
            format!(
                "last_pos = {:.3}, {:.3}, {:.3}\r\nlast_heading = {:.4}\r\n",
                data.last_pos[0], data.last_pos[1], data.last_pos[2], data.last_heading
            )
        } else {
            String::new()
        };
        let body = format!(
            "; Host-Authoritative Player 2 Save for '{}'\r\n\
             ; Automatically restored when this player reconnects to your host!\r\n\
             [peer_save]\r\n\
             wallet_cash = {}\r\n\
             bank_cash = {}\r\n\
             stash_cash = {}\r\n\
             char_hash = 0x{:08X}\r\n\
             model_key = 0x{:016X}\r\n\
             outfit_hash = 0x{:08X}\r\n\
             worn_items = {}\r\n\
             personal_vehicle_key = 0x{:016X}\r\n\
             personal_vehicle_name = {}\r\n\
             weapon_loadout_idx = {}\r\n\
             storage_summary = {}\r\n\
             weapon_hash = 0x{:08X}\r\n\
             last_vehicle_key = 0x{:016X}\r\n\
             health = {}\r\n\
             {}",
            peer_name,
            data.wallet_cash,
            data.bank_cash,
            data.stash_cash,
            data.char_hash,
            data.model_key,
            data.outfit_hash,
            worn_str,
            data.personal_vehicle_key,
            data.personal_vehicle_name,
            data.weapon_loadout_idx,
            data.storage_summary,
            data.weapon_hash,
            data.last_vehicle_key,
            data.health,
            pos_line
        );
        fs::write(&path, body)
            .map_err(|e| format!("failed to write {}: {}", path.display(), e))?;
        Ok(path)
    }
}

fn sanitize_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if s.is_empty() {
        "Player2".to_string()
    } else {
        s
    }
}

fn parse_u64_hex_or_dec(val: &str) -> Option<u64> {
    if let Some(hex) = val.strip_prefix("0x").or_else(|| val.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        val.parse::<u64>().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use coop_proto::hash::CHAR_LUCIA;

    #[test]
    fn peer_save_file_keeps_every_field() {
        let dir = std::env::temp_dir().join(format!(
            "coop-peer-store-test-{}",
            std::process::id()
        ));
        let store = HostPeerStore::in_dir(dir.clone());
        let data = PeerSaveRestore {
            wallet_cash: 1234,
            bank_cash: 56_789,
            stash_cash: 42,
            char_hash: CHAR_LUCIA,
            model_key: 0x0123_4567_89AB_CDEF,
            outfit_hash: 0xDEAD_BEEF,
            worn_items: vec![0x1A6C_4856, 0x3FC7_A60F],
            personal_vehicle_key: 0x1111_2222_3333_4444,
            personal_vehicle_name: "comet7".to_string(),
            weapon_loadout_idx: 2,
            storage_summary: "Heavy Weapons".to_string(),
            has_last_pos: true,
            last_pos: [-2134.5, -5544.0, 5.25],
            last_heading: 1.25,
            weapon_hash: 0x1B06_D571,
            last_vehicle_key: 0x5555_6666_7777_8888,
            health: 140,
        };
        store.save("Show id!", &data).expect("save");
        let back = store.load("Show id!").expect("load");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(back, data);
    }

    #[test]
    fn old_peer_save_file_still_loads() {
        let dir = std::env::temp_dir().join(format!(
            "coop-peer-store-old-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // Written by the previous mod version: no weapon_hash / last_vehicle_key lines.
        std::fs::write(
            dir.join("Buddy.ini"),
            "[peer_save]\r\nwallet_cash = 10\r\nbank_cash = 20\r\nchar_hash = 0x072B3FF4\r\n",
        )
        .unwrap();
        let store = HostPeerStore::in_dir(dir.clone());
        let r = store.load("Buddy").expect("load");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(r.wallet_cash, 10);
        assert_eq!(r.bank_cash, 20);
        assert_eq!(r.weapon_hash, 0);
        assert_eq!(r.last_vehicle_key, 0);
        assert!(!r.has_last_pos);
    }
}
