//! Host story-save sync.
//!
//! The Host's running game serves a snapshot of its current story save over the normal co-op
//! UDP port. Before a Joiner's game starts, the launcher downloads that snapshot and installs
//! it into the Joiner's co-op profile, so every player continues the Host's story progress.
//!
//! Each player's own settings container (graphics, controls) is never sent or replaced.

use crate::packet::{Packet, MAX_SAVE_CHUNK};
use crate::PROTOCOL_VERSION;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const TITLE_ID: &str = "7952987A";
/// Save containers that belong to each player and are never synced.
pub const KEEP_LOCAL_PREFIXES: &[&str] = &["SettingsProfileSettings"];

const BLOB_MAGIC: &[u8; 4] = b"LRPS";
const MAX_BLOB_BYTES: usize = 64 * 1024 * 1024;
const MAX_FILES: usize = 4096;
const MAX_PATH_DEPTH: usize = 10;
/// A new request within this window reuses the last snapshot instead of re-reading files.
const SNAPSHOT_REUSE: Duration = Duration::from_secs(10);
/// Snapshots nobody downloaded from for this long are freed.
const SNAPSHOT_IDLE_DROP: Duration = Duration::from_secs(120);
const MAX_SNAPSHOTS: usize = 2;

/// 64-bit FNV-1a, used to check the downloaded save is byte-identical to the Host's.
pub fn fnv1a64(data: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// `<data_dir>\7952987A\saves`
pub fn saves_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(TITLE_ID).join("saves")
}

fn is_kept_local(name: &str) -> bool {
    KEEP_LOCAL_PREFIXES.iter().any(|p| name.starts_with(p))
}

fn is_reserved_windows_name(component: &str) -> bool {
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit())
}

/// Only plain relative paths made of save-like names are allowed: no `..`, drive letters,
/// absolute paths, device names or odd characters. Protects the Joiner from a hostile Host.
pub fn valid_rel_path(p: &str) -> bool {
    if p.is_empty() || p.len() > 400 {
        return false;
    }
    let comps: Vec<&str> = p.split('/').collect();
    if comps.len() > MAX_PATH_DEPTH {
        return false;
    }
    comps.iter().all(|c| {
        !c.is_empty()
            && *c != "."
            && *c != ".."
            && !c.ends_with('.')
            && c.chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '~' | '.' | '_' | '-'))
            && !is_reserved_windows_name(c)
    })
}

fn rel_to_path(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |acc, c| acc.join(c))
}

fn collect(dir: &Path, rel: &str, out: &mut Vec<(String, Vec<u8>)>) -> io::Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if is_kept_local(&name) {
            continue;
        }
        let rel_path = if rel.is_empty() {
            name
        } else {
            format!("{}/{}", rel, name)
        };
        let ft = e.file_type()?;
        if ft.is_dir() {
            collect(&e.path(), &rel_path, out)?;
        } else if ft.is_file() {
            if !valid_rel_path(&rel_path) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unexpected save file name: {}", rel_path),
                ));
            }
            out.push((rel_path, fs::read(e.path())?));
            if out.len() > MAX_FILES {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "too many save files"));
            }
        }
    }
    Ok(())
}

fn pack_once(saves: &Path) -> io::Result<Vec<u8>> {
    let mut files = Vec::new();
    collect(saves, "", &mut files)?;
    if files.is_empty() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no story save found"));
    }
    let mut blob = Vec::new();
    blob.extend_from_slice(BLOB_MAGIC);
    blob.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (path, data) in &files {
        blob.extend_from_slice(&(path.len() as u16).to_le_bytes());
        blob.extend_from_slice(path.as_bytes());
        blob.extend_from_slice(&(data.len() as u32).to_le_bytes());
        blob.extend_from_slice(data);
        if blob.len() > MAX_BLOB_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "save is too large"));
        }
    }
    Ok(blob)
}

/// Packs every story-save file under `saves` (except each player's own settings) into one blob.
/// Reads twice and requires both reads to match, so a save the game is writing right now is
/// never sent half-written.
pub fn pack_saves(saves: &Path) -> io::Result<Vec<u8>> {
    let mut last: Option<Vec<u8>> = None;
    for _ in 0..4 {
        let blob = pack_once(saves)?;
        if last.as_ref() == Some(&blob) {
            return Ok(blob);
        }
        last = Some(blob);
        std::thread::sleep(Duration::from_millis(150));
    }
    Err(io::Error::new(
        io::ErrorKind::Other,
        "save files kept changing while reading (the game is saving)",
    ))
}

/// Parses and validates a blob from `pack_saves`.
pub fn unpack(blob: &[u8]) -> io::Result<Vec<(String, Vec<u8>)>> {
    let bad = |m: &str| io::Error::new(io::ErrorKind::InvalidData, m.to_string());
    if blob.len() > MAX_BLOB_BYTES || blob.len() < 8 || &blob[0..4] != BLOB_MAGIC {
        return Err(bad("not a host save package"));
    }
    let count = u32::from_le_bytes(blob[4..8].try_into().unwrap()) as usize;
    if count == 0 || count > MAX_FILES {
        return Err(bad("bad file count"));
    }
    let mut pos = 8usize;
    let mut take = |n: usize| -> io::Result<&[u8]> {
        if pos + n > blob.len() {
            return Err(bad("package truncated"));
        }
        let s = &blob[pos..pos + n];
        pos += n;
        Ok(s)
    };
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let plen = u16::from_le_bytes(take(2)?.try_into().unwrap()) as usize;
        let path = std::str::from_utf8(take(plen)?)
            .map_err(|_| bad("bad file name"))?
            .to_string();
        if !valid_rel_path(&path) || path.split('/').any(is_kept_local) {
            return Err(bad("unsafe file name in package"));
        }
        let dlen = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
        let data = take(dlen)?.to_vec();
        out.push((path, data));
    }
    if pos != blob.len() {
        return Err(bad("trailing data in package"));
    }
    Ok(out)
}

fn copy_dir_all(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for e in fs::read_dir(src)? {
        let e = e?;
        let to = dst.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir_all(&e.path(), &to)?;
        } else {
            fs::copy(e.path(), &to)?;
        }
    }
    Ok(())
}

fn move_dir(src: &Path, dst: &Path) -> io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            copy_dir_all(src, dst)?;
            fs::remove_dir_all(src)
        }
    }
}

/// Copies each kept-local container (e.g. settings) from `from` into the same place in `to`.
fn carry_over_local(from: &Path, to: &Path, rel: &Path) -> io::Result<()> {
    for e in fs::read_dir(from.join(rel))? {
        let e = e?;
        if !e.file_type()?.is_dir() {
            continue;
        }
        let name = e.file_name();
        let child = rel.join(&name);
        if is_kept_local(&name.to_string_lossy()) {
            copy_dir_all(&from.join(&child), &to.join(&child))?;
        } else if child.components().count() < MAX_PATH_DEPTH {
            carry_over_local(from, to, &child)?;
        }
    }
    Ok(())
}

fn prune_backups(backup_root: &Path, keep: usize) {
    let Ok(rd) = fs::read_dir(backup_root) else {
        return;
    };
    let mut names: Vec<String> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("host-sync-"))
        .collect();
    names.sort();
    let excess = names.len().saturating_sub(keep);
    for n in names.into_iter().take(excess) {
        let _ = fs::remove_dir_all(backup_root.join(n));
    }
}

#[derive(Debug, Clone)]
pub struct InstallReport {
    pub files: usize,
    pub bytes: usize,
    pub backup: Option<PathBuf>,
}

/// Replaces the story save in `<data_dir>\7952987A\saves` with the Host's, keeping this
/// player's own settings container. The previous saves are moved to
/// `<backup_root>\host-sync-<time>` (newest `keep_backups` are kept).
pub fn install_host_saves(
    blob: &[u8],
    data_dir: &Path,
    backup_root: &Path,
    keep_backups: usize,
) -> io::Result<InstallReport> {
    let files = unpack(blob)?;
    let title = data_dir.join(TITLE_ID);
    fs::create_dir_all(&title)?;
    let saves = title.join("saves");
    let incoming = title.join("saves.incoming");
    if incoming.exists() {
        fs::remove_dir_all(&incoming)?;
    }

    let mut bytes = 0usize;
    for (rel, data) in &files {
        let p = rel_to_path(&incoming, rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&p, data)?;
        bytes += data.len();
    }

    let mut backup = None;
    if saves.exists() {
        carry_over_local(&saves, &incoming, Path::new(""))?;
        fs::create_dir_all(backup_root)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let dst = backup_root.join(format!("host-sync-{:015}", stamp));
        move_dir(&saves, &dst)?;
        backup = Some(dst);
    }
    if let Err(e) = move_dir(&incoming, &saves) {
        // Put the player's old saves back rather than leave them with none.
        if let Some(ref b) = backup {
            let _ = move_dir(b, &saves);
        }
        return Err(e);
    }
    prune_backups(backup_root, keep_backups);
    Ok(InstallReport {
        files: files.len(),
        bytes,
        backup,
    })
}

struct Snapshot {
    id: u64,
    blob: Vec<u8>,
    hash: u64,
    made: Instant,
    last_used: Instant,
}

/// Host side: answers `SaveRequest` / `SaveChunkRequest` packets from the Host's save folder.
pub struct SaveServer {
    saves_dir: PathBuf,
    snaps: Vec<Snapshot>,
}

impl SaveServer {
    pub fn new(saves_dir: PathBuf) -> Self {
        Self {
            saves_dir,
            snaps: Vec::new(),
        }
    }

    pub fn saves_dir(&self) -> &Path {
        &self.saves_dir
    }

    pub fn is_save_packet(pkt: &Packet) -> bool {
        matches!(
            pkt,
            Packet::SaveRequest { .. } | Packet::SaveChunkRequest { .. }
        )
    }

    fn reject(reason: impl Into<String>) -> Packet {
        Packet::SaveInfo {
            accepted: false,
            snapshot_id: 0,
            total_len: 0,
            blob_hash: 0,
            reason: reason.into(),
        }
    }

    /// Returns the reply to send (if any) and a line worth logging (if any).
    pub fn handle(
        &mut self,
        pkt: &Packet,
        expected_token: &str,
        local_game_hash: &str,
        now: Instant,
    ) -> (Option<Packet>, Option<String>) {
        self.snaps
            .retain(|s| now.duration_since(s.last_used) < SNAPSHOT_IDLE_DROP);
        match pkt {
            Packet::SaveRequest {
                protocol,
                game_hash,
                token,
            } => {
                if *protocol != PROTOCOL_VERSION {
                    let r = format!(
                        "protocol mismatch (host=v{}, peer=v{})",
                        PROTOCOL_VERSION, protocol
                    );
                    return (Some(Self::reject(r.clone())), Some(format!("Save request refused: {}", r)));
                }
                if token != expected_token {
                    return (
                        Some(Self::reject("invalid session token")),
                        Some("Save request refused: wrong token".to_string()),
                    );
                }
                if !local_game_hash.is_empty() && !game_hash.is_empty() && game_hash != local_game_hash {
                    return (
                        Some(Self::reject("game version differs from the Host's")),
                        Some(format!("Save request refused: game hash {} != {}", game_hash, local_game_hash)),
                    );
                }
                let fresh = self
                    .snaps
                    .last()
                    .filter(|s| now.duration_since(s.made) < SNAPSHOT_REUSE)
                    .map(|s| s.id);
                let mut log = None;
                let id = match fresh {
                    Some(id) => id,
                    None => match pack_saves(&self.saves_dir) {
                        Ok(blob) => {
                            let hash = fnv1a64(&blob);
                            let nanos = SystemTime::now()
                                .duration_since(UNIX_EPOCH)
                                .map(|d| d.as_nanos() as u64)
                                .unwrap_or(0);
                            let id = (hash ^ nanos.rotate_left(17)) | 1;
                            log = Some(format!(
                                "Serving Host story save to a joining player ({} KB from {})",
                                blob.len() / 1024,
                                self.saves_dir.display()
                            ));
                            self.snaps.push(Snapshot {
                                id,
                                blob,
                                hash,
                                made: now,
                                last_used: now,
                            });
                            while self.snaps.len() > MAX_SNAPSHOTS {
                                self.snaps.remove(0);
                            }
                            id
                        }
                        Err(e) => {
                            let r = format!("Host save unavailable: {}", e);
                            return (Some(Self::reject(r.clone())), Some(r));
                        }
                    },
                };
                let s = self.snaps.iter_mut().find(|s| s.id == id).unwrap();
                s.last_used = now;
                (
                    Some(Packet::SaveInfo {
                        accepted: true,
                        snapshot_id: s.id,
                        total_len: s.blob.len() as u32,
                        blob_hash: s.hash,
                        reason: "ok".to_string(),
                    }),
                    log,
                )
            }
            Packet::SaveChunkRequest {
                snapshot_id,
                offset,
            } => {
                let Some(s) = self.snaps.iter_mut().find(|s| s.id == *snapshot_id) else {
                    return (None, None);
                };
                let off = *offset as usize;
                if off >= s.blob.len() || off % MAX_SAVE_CHUNK != 0 {
                    return (None, None);
                }
                s.last_used = now;
                let end = (off + MAX_SAVE_CHUNK).min(s.blob.len());
                (
                    Some(Packet::SaveChunk {
                        snapshot_id: s.id,
                        offset: *offset,
                        data: s.blob[off..end].to_vec(),
                    }),
                    None,
                )
            }
            _ => (None, None),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum FetchEvent {
    WaitingForHost { waited_secs: u64 },
    Started { total: u32 },
    Progress { received: u32, total: u32 },
}

#[derive(Debug, Clone, PartialEq)]
pub enum FetchError {
    /// The Host's game never answered (not started yet, wrong address, or an old mod).
    HostUnreachable,
    Rejected(String),
    /// The download started but stopped making progress.
    Stalled,
    Corrupt,
    Io(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::HostUnreachable => write!(f, "the Host's game did not answer"),
            Self::Rejected(r) => write!(f, "Host refused: {}", r),
            Self::Stalled => write!(f, "download stalled"),
            Self::Corrupt => write!(f, "downloaded save did not match the Host's"),
            Self::Io(e) => write!(f, "network error: {}", e),
        }
    }
}

const FETCH_WINDOW: usize = 48;
const CHUNK_RETRY: Duration = Duration::from_millis(400);
const STALL_TIMEOUT: Duration = Duration::from_secs(15);

/// Joiner side: downloads the Host's current story save. Keeps asking for up to `wait_for_host`
/// so the Joiner can click Play before the Host's game has finished loading.
pub fn fetch_host_save(
    sock: &UdpSocket,
    target: SocketAddr,
    token: &str,
    game_hash: &str,
    wait_for_host: Duration,
    on_event: &mut dyn FnMut(FetchEvent),
) -> Result<Vec<u8>, FetchError> {
    sock.set_read_timeout(Some(Duration::from_millis(50)))
        .map_err(|e| FetchError::Io(e.to_string()))?;
    let mut buf = [0u8; 2048];
    let request = Packet::SaveRequest {
        protocol: PROTOCOL_VERSION,
        game_hash: game_hash.to_string(),
        token: token.to_string(),
    }
    .encode();

    // 1. Ask for a snapshot until the Host answers.
    let started = Instant::now();
    let mut last_ask: Option<Instant> = None;
    let mut last_notice = 0u64;
    let (id, total, hash) = loop {
        let now = Instant::now();
        if now.duration_since(started) > wait_for_host {
            return Err(FetchError::HostUnreachable);
        }
        if last_ask.map(|t| now.duration_since(t) >= Duration::from_secs(1)).unwrap_or(true) {
            let _ = sock.send_to(&request, target);
            last_ask = Some(now);
            let waited = now.duration_since(started).as_secs();
            if waited >= last_notice + 5 {
                last_notice = waited;
                on_event(FetchEvent::WaitingForHost { waited_secs: waited });
            }
        }
        match sock.recv_from(&mut buf) {
            Ok((n, src)) if src == target => {
                if let Ok(Packet::SaveInfo {
                    accepted,
                    snapshot_id,
                    total_len,
                    blob_hash,
                    reason,
                }) = Packet::decode(&buf[..n])
                {
                    if !accepted {
                        return Err(FetchError::Rejected(reason));
                    }
                    if total_len == 0 || total_len as usize > MAX_BLOB_BYTES {
                        return Err(FetchError::Rejected(format!("bad save size {}", total_len)));
                    }
                    break (snapshot_id, total_len, blob_hash);
                }
            }
            _ => {}
        }
    };
    on_event(FetchEvent::Started { total });

    // 2. Download all chunks with a sliding window of outstanding requests.
    let total_us = total as usize;
    let n_chunks = total_us.div_ceil(MAX_SAVE_CHUNK);
    let mut blob = vec![0u8; total_us];
    let mut have = vec![false; n_chunks];
    let mut have_count = 0usize;
    let mut in_flight: HashMap<usize, Instant> = HashMap::new();
    let mut next = 0usize;
    let mut last_progress = Instant::now();
    let mut last_report = 0usize;

    while have_count < n_chunks {
        let now = Instant::now();
        if now.duration_since(last_progress) > STALL_TIMEOUT {
            return Err(FetchError::Stalled);
        }
        // Re-ask for chunks whose answer got lost.
        for (idx, sent) in in_flight.iter_mut() {
            if now.duration_since(*sent) >= CHUNK_RETRY {
                let req = Packet::SaveChunkRequest {
                    snapshot_id: id,
                    offset: (*idx * MAX_SAVE_CHUNK) as u32,
                };
                let _ = sock.send_to(&req.encode(), target);
                *sent = now;
            }
        }
        while in_flight.len() < FETCH_WINDOW && next < n_chunks {
            if !have[next] {
                let req = Packet::SaveChunkRequest {
                    snapshot_id: id,
                    offset: (next * MAX_SAVE_CHUNK) as u32,
                };
                let _ = sock.send_to(&req.encode(), target);
                in_flight.insert(next, now);
            }
            next += 1;
        }
        match sock.recv_from(&mut buf) {
            Ok((n, src)) if src == target => {
                if let Ok(Packet::SaveChunk {
                    snapshot_id,
                    offset,
                    data,
                }) = Packet::decode(&buf[..n])
                {
                    let off = offset as usize;
                    if snapshot_id != id || off % MAX_SAVE_CHUNK != 0 || off >= total_us {
                        continue;
                    }
                    let idx = off / MAX_SAVE_CHUNK;
                    let expect = (total_us - off).min(MAX_SAVE_CHUNK);
                    if data.len() != expect || have[idx] {
                        continue;
                    }
                    blob[off..off + expect].copy_from_slice(&data);
                    have[idx] = true;
                    have_count += 1;
                    in_flight.remove(&idx);
                    last_progress = Instant::now();
                    if have_count - last_report >= 128 || have_count == n_chunks {
                        last_report = have_count;
                        on_event(FetchEvent::Progress {
                            received: (have_count * MAX_SAVE_CHUNK).min(total_us) as u32,
                            total,
                        });
                    }
                }
            }
            Ok(_) => {}
            Err(e)
                if e.kind() == io::ErrorKind::WouldBlock
                    || e.kind() == io::ErrorKind::TimedOut
                    || crate::is_transient_udp_error(&e) => {}
            Err(e) => return Err(FetchError::Io(e.to_string())),
        }
    }

    if fnv1a64(&blob) != hash {
        return Err(FetchError::Corrupt);
    }
    Ok(blob)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "coop-savesync-{}-{}-{}",
            name,
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(root: &Path, rel: &str, data: &[u8]) {
        let p = rel_to_path(root, rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, data).unwrap();
    }

    const U: &str = "0009000000000001/00000000-0000-0000-0000-00007952987a";

    fn host_saves(root: &Path) -> PathBuf {
        let s = saves_dir(root);
        write(&s, &format!("{}/SARC0015~f3ad35e1a05a7da0/v44/0", U), &vec![7u8; 320_032]);
        write(&s, &format!("{}/SARC0015~f3ad35e1a05a7da0/v44/manifest", U), b"m44");
        write(&s, &format!("{}/Player~333dc56ddffd8ea0/v204/0", U), b"player");
        write(&s, &format!("{}/SettingsProfileSettings~0b4e25fca06268d0/v2/0", U), b"HOST-SETTINGS");
        s
    }

    #[test]
    fn rejects_unsafe_paths() {
        for p in [
            "../x",
            "a/../b",
            "C:/Windows/x",
            "/abs",
            "a//b",
            "a/b\\c",
            "a/CON",
            "a/nul.txt",
            "a/LPT1",
            "a/b.",
            "",
        ] {
            assert!(!valid_rel_path(p), "{} should be rejected", p);
        }
        assert!(valid_rel_path(&format!("{}/SARC0015~f3ad35e1a05a7da0/v44/manifest", U)));
    }

    #[test]
    fn pack_skips_settings_and_roundtrips() {
        let root = temp_dir("pack");
        let s = host_saves(&root);
        let blob = pack_saves(&s).unwrap();
        let files = unpack(&blob).unwrap();
        assert_eq!(files.len(), 3);
        assert!(files.iter().all(|(p, _)| !p.contains("SettingsProfileSettings")));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unpack_rejects_tampered_package() {
        let mut blob = Vec::new();
        blob.extend_from_slice(BLOB_MAGIC);
        blob.extend_from_slice(&1u32.to_le_bytes());
        let evil = "../../evil.exe";
        blob.extend_from_slice(&(evil.len() as u16).to_le_bytes());
        blob.extend_from_slice(evil.as_bytes());
        blob.extend_from_slice(&1u32.to_le_bytes());
        blob.push(0);
        assert!(unpack(&blob).is_err());
        assert!(unpack(&blob[..blob.len() - 1]).is_err());
    }

    #[test]
    fn install_replaces_story_keeps_own_settings_and_backs_up() {
        let host = temp_dir("host");
        let hs = host_saves(&host);
        let blob = pack_saves(&hs).unwrap();

        let join = temp_dir("join");
        let js = saves_dir(&join);
        write(&js, &format!("{}/SARC0002~f3a9b2e1a0576930/v1/0", U), b"joiner-old-story");
        write(&js, &format!("{}/SettingsProfileSettings~0b4e25fca06268d0/v2/0", U), b"MY-SETTINGS");
        let backups = join.join("backups");

        let rep = install_host_saves(&blob, &join, &backups, 2).unwrap();
        assert_eq!(rep.files, 3);
        // Host story is in, joiner's old story slot is gone, joiner's own settings stayed.
        assert_eq!(
            fs::read(rel_to_path(&js, &format!("{}/SARC0015~f3ad35e1a05a7da0/v44/manifest", U))).unwrap(),
            b"m44"
        );
        assert!(!rel_to_path(&js, &format!("{}/SARC0002~f3a9b2e1a0576930", U)).exists());
        assert_eq!(
            fs::read(rel_to_path(&js, &format!("{}/SettingsProfileSettings~0b4e25fca06268d0/v2/0", U))).unwrap(),
            b"MY-SETTINGS"
        );
        // Old saves were backed up.
        let b = rep.backup.unwrap();
        assert!(rel_to_path(&b, &format!("{}/SARC0002~f3a9b2e1a0576930/v1/0", U)).exists());

        // Backups are pruned to the newest 2.
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(2));
            install_host_saves(&blob, &join, &backups, 2).unwrap();
        }
        assert_eq!(fs::read_dir(&backups).unwrap().count(), 2);
        let _ = fs::remove_dir_all(host);
        let _ = fs::remove_dir_all(join);
    }

    #[test]
    fn server_checks_token_and_serves_chunks() {
        let root = temp_dir("srv");
        let s = host_saves(&root);
        let mut srv = SaveServer::new(s.clone());
        let now = Instant::now();
        let req = |tok: &str| Packet::SaveRequest {
            protocol: PROTOCOL_VERSION,
            game_hash: "b99f876b74d4a77f".into(),
            token: tok.into(),
        };
        match srv.handle(&req("wrong"), "secret", "b99f876b74d4a77f", now).0 {
            Some(Packet::SaveInfo { accepted, .. }) => assert!(!accepted),
            other => panic!("{:?}", other),
        }
        let (id, total) = match srv.handle(&req("secret"), "secret", "b99f876b74d4a77f", now).0 {
            Some(Packet::SaveInfo {
                accepted: true,
                snapshot_id,
                total_len,
                ..
            }) => (snapshot_id, total_len),
            other => panic!("{:?}", other),
        };
        // Misaligned or unknown requests get no answer.
        assert!(srv
            .handle(&Packet::SaveChunkRequest { snapshot_id: id, offset: 5 }, "secret", "", now)
            .0
            .is_none());
        assert!(srv
            .handle(&Packet::SaveChunkRequest { snapshot_id: id ^ 2, offset: 0 }, "secret", "", now)
            .0
            .is_none());
        let last = ((total as usize - 1) / MAX_SAVE_CHUNK * MAX_SAVE_CHUNK) as u32;
        match srv
            .handle(&Packet::SaveChunkRequest { snapshot_id: id, offset: last }, "secret", "", now)
            .0
        {
            Some(Packet::SaveChunk { data, .. }) => {
                assert_eq!(data.len(), total as usize - last as usize)
            }
            other => panic!("{:?}", other),
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn end_to_end_over_udp_with_packet_loss() {
        let root = temp_dir("e2e");
        let s = host_saves(&root);
        let expected = pack_saves(&s).unwrap();

        let server_sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server_addr = server_sock.local_addr().unwrap();
        server_sock
            .set_read_timeout(Some(Duration::from_millis(20)))
            .unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop2 = stop.clone();
        let th = std::thread::spawn(move || {
            let mut srv = SaveServer::new(s);
            let mut buf = [0u8; 2048];
            let mut n_seen = 0u64;
            while !stop2.load(std::sync::atomic::Ordering::Relaxed) {
                if let Ok((n, src)) = server_sock.recv_from(&mut buf) {
                    n_seen += 1;
                    // Drop every 7th request to exercise retries.
                    if n_seen % 7 == 0 {
                        continue;
                    }
                    if let Ok(pkt) = Packet::decode(&buf[..n]) {
                        if let (Some(reply), _) = srv.handle(&pkt, "tok", "", Instant::now()) {
                            let _ = server_sock.send_to(&reply.encode(), src);
                        }
                    }
                }
            }
        });

        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let mut events = 0;
        let got = fetch_host_save(
            &client,
            server_addr,
            "tok",
            "",
            Duration::from_secs(10),
            &mut |_| events += 1,
        )
        .unwrap();
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        th.join().unwrap();
        assert_eq!(got, expected);
        assert!(events >= 2);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn fetch_gives_up_when_host_is_silent() {
        let silent = UdpSocket::bind("127.0.0.1:0").unwrap();
        let client = UdpSocket::bind("127.0.0.1:0").unwrap();
        let r = fetch_host_save(
            &client,
            silent.local_addr().unwrap(),
            "tok",
            "",
            Duration::from_millis(300),
            &mut |_| {},
        );
        assert_eq!(r, Err(FetchError::HostUnreachable));
    }
}
