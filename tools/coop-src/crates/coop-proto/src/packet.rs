use crate::PROTOCOL_VERSION;

const MAGIC: &[u8; 4] = b"LRPC";
const MAX_STRING_BYTES: usize = 160;
const MAX_WORN_ITEMS: usize = 48;

pub const FLAG_ON_FOOT: u32 = 1 << 0;
pub const FLAG_IN_VEHICLE: u32 = 1 << 1;
pub const FLAG_AIMING: u32 = 1 << 2;
pub const FLAG_FIRING: u32 = 1 << 3;
pub const FLAG_SPRINTING: u32 = 1 << 4;
pub const FLAG_CROUCHING: u32 = 1 << 5;
/// The player is dead (wasted). Older mods never set it and ignore it.
pub const FLAG_DEAD: u32 = 1 << 6;
pub const FLAG_SIMULATED: u32 = 1 << 31;

#[derive(Debug, Clone, PartialEq)]
pub struct PlayerState {
    pub seq: u32,
    pub tick_ms: u32,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
    pub speed: f32,
    pub flags: u32,
    pub weapon_hash: u32,
    pub model_key: u64,
    pub char_hash: u32, // 0x072B3FF4 Jason, 0xD058819F Lucia, or 0 for NPC/custom
}

impl Default for PlayerState {
    fn default() -> Self {
        Self {
            seq: 0,
            tick_ms: 0,
            pos: [0.0, 0.0, 0.0],
            vel: [0.0, 0.0, 0.0],
            heading: 0.0,
            speed: 0.0,
            flags: FLAG_ON_FOOT | FLAG_SIMULATED,
            weapon_hash: 0,
            model_key: 0,
            char_hash: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct VehicleState {
    pub seq: u32,
    pub tick_ms: u32,
    pub net_id: u32,
    pub model_key: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
    pub speed: f32,
    pub steer: f32,
    pub seat_index: i8,
    pub occupied: bool,
}

impl Default for VehicleState {
    fn default() -> Self {
        Self {
            seq: 0,
            tick_ms: 0,
            net_id: 1,
            model_key: 0,
            pos: [0.0, 0.0, 0.0],
            vel: [0.0, 0.0, 0.0],
            heading: 0.0,
            speed: 0.0,
            steer: 0.0,
            seat_index: -1,
            occupied: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldState {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub weather_hash: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileSync {
    pub wallet_cash: i64,
    pub bank_cash: i64,
    pub stash_cash: i64,
    pub personal_vehicle_key: u64,
    pub personal_vehicle_name: String,
    pub weapon_loadout_idx: u8,
    pub storage_items_count: u32,
    pub storage_summary: String,
}

/// Live clothing & character appearance sync (GTA VI inventory wardrobe item IDs).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OutfitSync {
    pub char_hash: u32,
    pub model_key: u64,
    pub outfit_hash: u32,
    pub worn_items: Vec<u32>,
}

/// Host-authoritative saved data for Player 2, restored immediately when P2 reconnects to the same Host!
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PeerSaveRestore {
    pub wallet_cash: i64,
    pub bank_cash: i64,
    pub stash_cash: i64,
    pub char_hash: u32,
    pub model_key: u64,
    pub outfit_hash: u32,
    pub worn_items: Vec<u32>,
    pub personal_vehicle_key: u64,
    pub personal_vehicle_name: String,
    pub weapon_loadout_idx: u8,
    pub storage_summary: String,
    pub has_last_pos: bool,
    pub last_pos: [f32; 3],
    pub last_heading: f32,
    /// Weapon in hand when last seen (0 = unknown). Sent after the original fields, so
    /// older mods simply ignore it.
    pub weapon_hash: u32,
    /// Model of the last vehicle the player was in (0 = none / unknown). Same compatibility.
    pub last_vehicle_key: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Packet {
    Hello {
        protocol: u8,
        game_hash: String,
        token: String,
        player_name: String,
    },
    Welcome {
        accepted: bool,
        game_hash: String,
        peer_name: String,
        reason: String,
    },
    Ping {
        seq: u32,
        sent_us: u64,
    },
    Pong {
        seq: u32,
        sent_us: u64,
    },
    PlayerState(PlayerState),
    VehicleState(VehicleState),
    WorldState(WorldState),
    Disconnect {
        reason: String,
    },
    ProfileSync(ProfileSync),
    CashTransfer {
        transfer_id: u32,
        amount: i64,
        memo: String,
    },
    CashTransferAck {
        transfer_id: u32,
        accepted: bool,
    },
    OutfitSync(OutfitSync),
    PeerSaveRestore(PeerSaveRestore),
    NameUpdate {
        player_name: String,
    },
    /// Joiner's launcher asks the Host's running game for its current story save.
    SaveRequest {
        protocol: u8,
        game_hash: String,
        token: String,
    },
    /// Host's answer: the save snapshot to download (or why not).
    SaveInfo {
        accepted: bool,
        snapshot_id: u64,
        total_len: u32,
        blob_hash: u64,
        reason: String,
    },
    /// Ask for one chunk of a snapshot, starting at `offset`.
    SaveChunkRequest {
        snapshot_id: u64,
        offset: u32,
    },
    /// One chunk of save data (at most `MAX_SAVE_CHUNK` bytes).
    SaveChunk {
        snapshot_id: u64,
        offset: u32,
        data: Vec<u8>,
    },
    /// PvP: the sender hit the receiver's puppet. `frac` is the health lost as a share of the
    /// puppet's max health (so different models compare), `fatal` = the puppet died.
    /// Sent twice; the receiver drops repeats by `hit_id`. Older mods ignore the kind.
    PvpHit {
        hit_id: u32,
        frac: f32,
        fatal: bool,
    },
    /// Traffic sync (host -> joiner): the ambient cars and pedestrians around both players in
    /// the host's world, newest state. Older mods ignore the kind.
    TrafficBatch {
        seq: u32,
        entries: Vec<TrafficEntry>,
    },
    /// Traffic sync (joiner -> host): the joiner took this car (got in); the host stops
    /// sending it and removes its own copy, so the car is not there twice.
    TrafficClaim {
        id: u16,
    },
    /// Traffic sync (joiner -> host): the joiner killed this pedestrian copy. The host
    /// kills its own one, so the next batch carries `TRAFFIC_DEAD`. Older mods ignore the kind.
    TrafficKill {
        id: u16,
    },
}

/// One ambient vehicle or pedestrian in the host's world.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrafficEntry {
    /// The host's id for it, stable while the host keeps seeing it.
    pub id: u16,
    /// `TRAFFIC_PED`, `TRAFFIC_DEAD`.
    pub flags: u8,
    pub model_key: u64,
    /// The driver's model for a vehicle (0 = nobody at the wheel).
    pub driver_model: u64,
    pub pos: [f32; 3],
    pub vel: [f32; 3],
    pub heading: f32,
}

pub const TRAFFIC_PED: u8 = 1 << 0;
pub const TRAFFIC_DEAD: u8 = 1 << 1;
/// Entries in one batch: keeps the datagram under a 1400-byte path MTU (47 bytes each).
pub const MAX_TRAFFIC_ENTRIES: usize = 24;

/// Save chunk payload size: keeps every datagram well under a 1400-byte path MTU.
pub const MAX_SAVE_CHUNK: usize = 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    TooShort,
    BadMagic,
    UnsupportedVersion(u8),
    UnknownKind(u8),
    StringTooLong(usize),
    TooManyItems(usize),
    InvalidUtf8,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooShort => write!(f, "packet truncated"),
            Self::BadMagic => write!(f, "invalid packet magic"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported protocol version {}", v),
            Self::UnknownKind(k) => write!(f, "unknown packet kind {}", k),
            Self::StringTooLong(n) => write!(f, "string exceeds {} bytes ({})", MAX_STRING_BYTES, n),
            Self::TooManyItems(n) => write!(f, "too many outfit items ({})", n),
            Self::InvalidUtf8 => write!(f, "invalid UTF-8 in packet string"),
        }
    }
}

impl Packet {
    pub fn encode(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(256);
        buf.extend_from_slice(MAGIC);
        buf.push(PROTOCOL_VERSION);
        match self {
            Packet::Hello {
                protocol,
                game_hash,
                token,
                player_name,
            } => {
                buf.push(1);
                buf.push(*protocol);
                write_str(&mut buf, game_hash);
                write_str(&mut buf, token);
                write_str(&mut buf, player_name);
            }
            Packet::Welcome {
                accepted,
                game_hash,
                peer_name,
                reason,
            } => {
                buf.push(2);
                buf.push(u8::from(*accepted));
                write_str(&mut buf, game_hash);
                write_str(&mut buf, peer_name);
                write_str(&mut buf, reason);
            }
            Packet::Ping { seq, sent_us } => {
                buf.push(3);
                buf.extend_from_slice(&seq.to_le_bytes());
                buf.extend_from_slice(&sent_us.to_le_bytes());
            }
            Packet::Pong { seq, sent_us } => {
                buf.push(4);
                buf.extend_from_slice(&seq.to_le_bytes());
                buf.extend_from_slice(&sent_us.to_le_bytes());
            }
            Packet::PlayerState(s) => {
                buf.push(5);
                buf.extend_from_slice(&s.seq.to_le_bytes());
                buf.extend_from_slice(&s.tick_ms.to_le_bytes());
                write_f32_array(&mut buf, &s.pos);
                write_f32_array(&mut buf, &s.vel);
                buf.extend_from_slice(&s.heading.to_le_bytes());
                buf.extend_from_slice(&s.speed.to_le_bytes());
                buf.extend_from_slice(&s.flags.to_le_bytes());
                buf.extend_from_slice(&s.weapon_hash.to_le_bytes());
                buf.extend_from_slice(&s.model_key.to_le_bytes());
                buf.extend_from_slice(&s.char_hash.to_le_bytes());
            }
            Packet::VehicleState(v) => {
                buf.push(6);
                buf.extend_from_slice(&v.seq.to_le_bytes());
                buf.extend_from_slice(&v.tick_ms.to_le_bytes());
                buf.extend_from_slice(&v.net_id.to_le_bytes());
                buf.extend_from_slice(&v.model_key.to_le_bytes());
                write_f32_array(&mut buf, &v.pos);
                write_f32_array(&mut buf, &v.vel);
                buf.extend_from_slice(&v.heading.to_le_bytes());
                buf.extend_from_slice(&v.speed.to_le_bytes());
                buf.extend_from_slice(&v.steer.to_le_bytes());
                buf.push(v.seat_index as u8);
                buf.push(u8::from(v.occupied));
            }
            Packet::WorldState(w) => {
                buf.push(7);
                buf.push(w.hour);
                buf.push(w.minute);
                buf.push(w.second);
                buf.extend_from_slice(&w.weather_hash.to_le_bytes());
            }
            Packet::Disconnect { reason } => {
                buf.push(8);
                write_str(&mut buf, reason);
            }
            Packet::ProfileSync(p) => {
                buf.push(9);
                buf.extend_from_slice(&p.wallet_cash.to_le_bytes());
                buf.extend_from_slice(&p.bank_cash.to_le_bytes());
                buf.extend_from_slice(&p.stash_cash.to_le_bytes());
                buf.extend_from_slice(&p.personal_vehicle_key.to_le_bytes());
                write_str(&mut buf, &p.personal_vehicle_name);
                buf.push(p.weapon_loadout_idx);
                buf.extend_from_slice(&p.storage_items_count.to_le_bytes());
                write_str(&mut buf, &p.storage_summary);
            }
            Packet::CashTransfer {
                transfer_id,
                amount,
                memo,
            } => {
                buf.push(10);
                buf.extend_from_slice(&transfer_id.to_le_bytes());
                buf.extend_from_slice(&amount.to_le_bytes());
                write_str(&mut buf, memo);
            }
            Packet::CashTransferAck {
                transfer_id,
                accepted,
            } => {
                buf.push(11);
                buf.extend_from_slice(&transfer_id.to_le_bytes());
                buf.push(u8::from(*accepted));
            }
            Packet::OutfitSync(o) => {
                buf.push(12);
                buf.extend_from_slice(&o.char_hash.to_le_bytes());
                buf.extend_from_slice(&o.model_key.to_le_bytes());
                buf.extend_from_slice(&o.outfit_hash.to_le_bytes());
                write_u32_vec(&mut buf, &o.worn_items);
            }
            Packet::PeerSaveRestore(r) => {
                buf.push(13);
                buf.extend_from_slice(&r.wallet_cash.to_le_bytes());
                buf.extend_from_slice(&r.bank_cash.to_le_bytes());
                buf.extend_from_slice(&r.stash_cash.to_le_bytes());
                buf.extend_from_slice(&r.char_hash.to_le_bytes());
                buf.extend_from_slice(&r.model_key.to_le_bytes());
                buf.extend_from_slice(&r.outfit_hash.to_le_bytes());
                write_u32_vec(&mut buf, &r.worn_items);
                buf.extend_from_slice(&r.personal_vehicle_key.to_le_bytes());
                write_str(&mut buf, &r.personal_vehicle_name);
                buf.push(r.weapon_loadout_idx);
                write_str(&mut buf, &r.storage_summary);
                buf.push(u8::from(r.has_last_pos));
                write_f32_array(&mut buf, &r.last_pos);
                buf.extend_from_slice(&r.last_heading.to_le_bytes());
                // Optional tail (added later): older decoders stop reading before it.
                buf.extend_from_slice(&r.weapon_hash.to_le_bytes());
                buf.extend_from_slice(&r.last_vehicle_key.to_le_bytes());
            }
            Packet::NameUpdate { player_name } => {
                buf.push(14);
                write_str(&mut buf, player_name);
            }
            Packet::SaveRequest {
                protocol,
                game_hash,
                token,
            } => {
                buf.push(15);
                buf.push(*protocol);
                write_str(&mut buf, game_hash);
                write_str(&mut buf, token);
            }
            Packet::SaveInfo {
                accepted,
                snapshot_id,
                total_len,
                blob_hash,
                reason,
            } => {
                buf.push(16);
                buf.push(u8::from(*accepted));
                buf.extend_from_slice(&snapshot_id.to_le_bytes());
                buf.extend_from_slice(&total_len.to_le_bytes());
                buf.extend_from_slice(&blob_hash.to_le_bytes());
                write_str(&mut buf, reason);
            }
            Packet::SaveChunkRequest {
                snapshot_id,
                offset,
            } => {
                buf.push(17);
                buf.extend_from_slice(&snapshot_id.to_le_bytes());
                buf.extend_from_slice(&offset.to_le_bytes());
            }
            Packet::SaveChunk {
                snapshot_id,
                offset,
                data,
            } => {
                buf.push(18);
                buf.extend_from_slice(&snapshot_id.to_le_bytes());
                buf.extend_from_slice(&offset.to_le_bytes());
                let n = data.len().min(MAX_SAVE_CHUNK);
                buf.extend_from_slice(&(n as u16).to_le_bytes());
                buf.extend_from_slice(&data[..n]);
            }
            Packet::PvpHit {
                hit_id,
                frac,
                fatal,
            } => {
                buf.push(30);
                buf.extend_from_slice(&hit_id.to_le_bytes());
                buf.extend_from_slice(&frac.to_le_bytes());
                buf.push(u8::from(*fatal));
            }
            Packet::TrafficBatch { seq, entries } => {
                buf.push(31);
                buf.extend_from_slice(&seq.to_le_bytes());
                let n = entries.len().min(MAX_TRAFFIC_ENTRIES);
                buf.push(n as u8);
                for e in &entries[..n] {
                    buf.extend_from_slice(&e.id.to_le_bytes());
                    buf.push(e.flags);
                    buf.extend_from_slice(&e.model_key.to_le_bytes());
                    buf.extend_from_slice(&e.driver_model.to_le_bytes());
                    write_f32_array(&mut buf, &e.pos);
                    write_f32_array(&mut buf, &e.vel);
                    buf.extend_from_slice(&e.heading.to_le_bytes());
                }
            }
            Packet::TrafficClaim { id } => {
                buf.push(32);
                buf.extend_from_slice(&id.to_le_bytes());
            }
            Packet::TrafficKill { id } => {
                buf.push(33);
                buf.extend_from_slice(&id.to_le_bytes());
            }
        }
        buf
    }

    pub fn decode(data: &[u8]) -> Result<Self, DecodeError> {
        if data.len() < 6 {
            return Err(DecodeError::TooShort);
        }
        if &data[0..4] != MAGIC {
            return Err(DecodeError::BadMagic);
        }
        let ver = data[4];
        if ver != PROTOCOL_VERSION {
            return Err(DecodeError::UnsupportedVersion(ver));
        }
        let kind = data[5];
        let mut r = Reader::new(&data[6..]);
        match kind {
            1 => Ok(Packet::Hello {
                protocol: r.read_u8()?,
                game_hash: r.read_str()?,
                token: r.read_str()?,
                player_name: r.read_str()?,
            }),
            2 => Ok(Packet::Welcome {
                accepted: r.read_u8()? != 0,
                game_hash: r.read_str()?,
                peer_name: r.read_str()?,
                reason: r.read_str()?,
            }),
            3 => Ok(Packet::Ping {
                seq: r.read_u32()?,
                sent_us: r.read_u64()?,
            }),
            4 => Ok(Packet::Pong {
                seq: r.read_u32()?,
                sent_us: r.read_u64()?,
            }),
            5 => Ok(Packet::PlayerState(PlayerState {
                seq: r.read_u32()?,
                tick_ms: r.read_u32()?,
                pos: r.read_f32x3()?,
                vel: r.read_f32x3()?,
                heading: r.read_f32()?,
                speed: r.read_f32()?,
                flags: r.read_u32()?,
                weapon_hash: r.read_u32()?,
                model_key: r.read_u64()?,
                char_hash: r.read_u32()?,
            })),
            6 => Ok(Packet::VehicleState(VehicleState {
                seq: r.read_u32()?,
                tick_ms: r.read_u32()?,
                net_id: r.read_u32()?,
                model_key: r.read_u64()?,
                pos: r.read_f32x3()?,
                vel: r.read_f32x3()?,
                heading: r.read_f32()?,
                speed: r.read_f32()?,
                steer: r.read_f32()?,
                seat_index: r.read_u8()? as i8,
                occupied: r.read_u8()? != 0,
            })),
            7 => Ok(Packet::WorldState(WorldState {
                hour: r.read_u8()?,
                minute: r.read_u8()?,
                second: r.read_u8()?,
                weather_hash: r.read_u32()?,
            })),
            8 => Ok(Packet::Disconnect {
                reason: r.read_str()?,
            }),
            9 => Ok(Packet::ProfileSync(ProfileSync {
                wallet_cash: r.read_i64()?,
                bank_cash: r.read_i64()?,
                stash_cash: r.read_i64()?,
                personal_vehicle_key: r.read_u64()?,
                personal_vehicle_name: r.read_str()?,
                weapon_loadout_idx: r.read_u8()?,
                storage_items_count: r.read_u32()?,
                storage_summary: r.read_str()?,
            })),
            10 => Ok(Packet::CashTransfer {
                transfer_id: r.read_u32()?,
                amount: r.read_i64()?,
                memo: r.read_str()?,
            }),
            11 => Ok(Packet::CashTransferAck {
                transfer_id: r.read_u32()?,
                accepted: r.read_u8()? != 0,
            }),
            12 => Ok(Packet::OutfitSync(OutfitSync {
                char_hash: r.read_u32()?,
                model_key: r.read_u64()?,
                outfit_hash: r.read_u32()?,
                worn_items: r.read_u32_vec()?,
            })),
            13 => {
                let mut restore = PeerSaveRestore {
                    wallet_cash: r.read_i64()?,
                    bank_cash: r.read_i64()?,
                    stash_cash: r.read_i64()?,
                    char_hash: r.read_u32()?,
                    model_key: r.read_u64()?,
                    outfit_hash: r.read_u32()?,
                    worn_items: r.read_u32_vec()?,
                    personal_vehicle_key: r.read_u64()?,
                    personal_vehicle_name: r.read_str()?,
                    weapon_loadout_idx: r.read_u8()?,
                    storage_summary: r.read_str()?,
                    has_last_pos: r.read_u8()? != 0,
                    last_pos: r.read_f32x3()?,
                    last_heading: r.read_f32()?,
                    weapon_hash: 0,
                    last_vehicle_key: 0,
                };
                // Optional tail: missing when the host runs an older mod.
                if r.remaining() >= 12 {
                    restore.weapon_hash = r.read_u32()?;
                    restore.last_vehicle_key = r.read_u64()?;
                }
                Ok(Packet::PeerSaveRestore(restore))
            }
            14 => Ok(Packet::NameUpdate {
                player_name: r.read_str()?,
            }),
            15 => Ok(Packet::SaveRequest {
                protocol: r.read_u8()?,
                game_hash: r.read_str()?,
                token: r.read_str()?,
            }),
            16 => Ok(Packet::SaveInfo {
                accepted: r.read_u8()? != 0,
                snapshot_id: r.read_u64()?,
                total_len: r.read_u32()?,
                blob_hash: r.read_u64()?,
                reason: r.read_str()?,
            }),
            17 => Ok(Packet::SaveChunkRequest {
                snapshot_id: r.read_u64()?,
                offset: r.read_u32()?,
            }),
            18 => {
                let snapshot_id = r.read_u64()?;
                let offset = r.read_u32()?;
                let n = r.read_u16()? as usize;
                if n > MAX_SAVE_CHUNK {
                    return Err(DecodeError::TooManyItems(n));
                }
                Ok(Packet::SaveChunk {
                    snapshot_id,
                    offset,
                    data: r.take(n)?.to_vec(),
                })
            }
            30 => {
                let hit_id = r.read_u32()?;
                let frac = r.read_f32()?;
                let fatal = r.read_u8()? != 0;
                Ok(Packet::PvpHit {
                    hit_id,
                    // Never trust a remote number blindly: a NaN or huge share would kill.
                    frac: if frac.is_finite() { frac.clamp(0.0, 1.0) } else { 0.0 },
                    fatal,
                })
            }
            31 => {
                let seq = r.read_u32()?;
                let n = r.read_u8()? as usize;
                if n > MAX_TRAFFIC_ENTRIES {
                    return Err(DecodeError::TooManyItems(n));
                }
                let mut entries = Vec::with_capacity(n);
                for _ in 0..n {
                    let e = TrafficEntry {
                        id: r.read_u16()?,
                        flags: r.read_u8()?,
                        model_key: r.read_u64()?,
                        driver_model: r.read_u64()?,
                        pos: r.read_f32x3()?,
                        vel: r.read_f32x3()?,
                        heading: r.read_f32()?,
                    };
                    // A NaN or infinite number would throw the copy across the map: skip it.
                    let finite = e.pos.iter().chain(e.vel.iter()).all(|v| v.is_finite())
                        && e.heading.is_finite();
                    if finite && e.model_key != 0 {
                        entries.push(e);
                    }
                }
                Ok(Packet::TrafficBatch { seq, entries })
            }
            32 => Ok(Packet::TrafficClaim { id: r.read_u16()? }),
            33 => Ok(Packet::TrafficKill { id: r.read_u16()? }),
            other => Err(DecodeError::UnknownKind(other)),
        }
    }
}

fn write_str(buf: &mut Vec<u8>, s: &str) {
    let mut end = s.len().min(MAX_STRING_BYTES);
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let bytes = &s.as_bytes()[..end];
    buf.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    buf.extend_from_slice(bytes);
}

fn write_f32_array(buf: &mut Vec<u8>, vals: &[f32]) {
    for &v in vals {
        buf.extend_from_slice(&v.to_le_bytes());
    }
}

fn write_u32_vec(buf: &mut Vec<u8>, items: &[u32]) {
    let n = items.len().min(MAX_WORN_ITEMS);
    buf.push(n as u8);
    for &item in &items[..n] {
        buf.extend_from_slice(&item.to_le_bytes());
    }
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.buf.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if self.pos + n > self.buf.len() {
            return Err(DecodeError::TooShort);
        }
        let slice = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16, DecodeError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, DecodeError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_u64(&mut self) -> Result<u64, DecodeError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn read_i64(&mut self) -> Result<i64, DecodeError> {
        Ok(self.read_u64()? as i64)
    }

    fn read_f32(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_bits(self.read_u32()?))
    }

    fn read_f32x3(&mut self) -> Result<[f32; 3], DecodeError> {
        Ok([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    fn read_str(&mut self) -> Result<String, DecodeError> {
        let len = self.read_u16()? as usize;
        if len > MAX_STRING_BYTES {
            return Err(DecodeError::StringTooLong(len));
        }
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes)
            .map(|s| s.to_string())
            .map_err(|_| DecodeError::InvalidUtf8)
    }

    fn read_u32_vec(&mut self) -> Result<Vec<u32>, DecodeError> {
        let count = self.read_u8()? as usize;
        if count > MAX_WORN_ITEMS {
            return Err(DecodeError::TooManyItems(count));
        }
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_u32()?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::{model_key, CHAR_JASON, CHAR_LUCIA};

    #[test]
    fn roundtrip_v3_outfit_and_peer_save_restore() {
        let cases = vec![
            Packet::OutfitSync(OutfitSync {
                char_hash: CHAR_LUCIA,
                model_key: model_key("player_story000_00"),
                outfit_hash: 0,
                worn_items: vec![0x1A6C_4856, 0x3FC7_A60F, 0xCD71_CB0D],
            }),
            Packet::PeerSaveRestore(PeerSaveRestore {
                wallet_cash: 7500,
                bank_cash: 45_000,
                stash_cash: 2500,
                char_hash: CHAR_JASON,
                model_key: model_key("player_story000_00"),
                outfit_hash: 0,
                worn_items: vec![0x1A6C_4856, 0x3FC7_A60F],
                personal_vehicle_key: model_key("comet7"),
                personal_vehicle_name: "comet7".to_string(),
                weapon_loadout_idx: 2,
                storage_summary: "Heavy Weapons, Personal Stash".to_string(),
                has_last_pos: true,
                last_pos: [-2134.5, -5544.0, 5.3],
                last_heading: 1.25,
                weapon_hash: 0x1B06_D571,
                last_vehicle_key: model_key("comet7"),
            }),
            Packet::NameUpdate {
                player_name: "ViceBoss".to_string(),
            },
            Packet::SaveRequest {
                protocol: 3,
                game_hash: "b99f876b74d4a77f".to_string(),
                token: "coop-dev-1234".to_string(),
            },
            Packet::SaveInfo {
                accepted: true,
                snapshot_id: 0xDEAD_BEEF_0123_4567,
                total_len: 1_300_000,
                blob_hash: 42,
                reason: "ok".to_string(),
            },
            Packet::SaveChunkRequest {
                snapshot_id: 7,
                offset: 4096,
            },
        ];

        for pkt in cases {
            let bytes = pkt.encode();
            assert!(bytes.len() < 1024);
            let decoded = Packet::decode(&bytes).expect("decode failed");
            assert_eq!(pkt, decoded);
        }

        let chunk = Packet::SaveChunk {
            snapshot_id: 7,
            offset: 2048,
            data: (0..MAX_SAVE_CHUNK).map(|i| i as u8).collect(),
        };
        let bytes = chunk.encode();
        assert!(bytes.len() <= 1100, "chunk datagram {} bytes", bytes.len());
        assert_eq!(Packet::decode(&bytes).unwrap(), chunk);
    }

    #[test]
    fn peer_save_restore_tail_is_optional_both_ways() {
        let full = PeerSaveRestore {
            wallet_cash: 10,
            bank_cash: 20,
            char_hash: CHAR_LUCIA,
            personal_vehicle_name: "comet7".to_string(),
            has_last_pos: true,
            last_pos: [1.0, 2.0, 3.0],
            weapon_hash: 0xAABB_CCDD,
            last_vehicle_key: 0x1122_3344_5566_7788,
            ..Default::default()
        };
        let bytes = Packet::PeerSaveRestore(full.clone()).encode();

        // An older host sends the packet without the 12-byte tail: still decodes, tail = 0.
        let old = &bytes[..bytes.len() - 12];
        match Packet::decode(old).expect("old-format restore must decode") {
            Packet::PeerSaveRestore(r) => {
                assert_eq!(r.weapon_hash, 0);
                assert_eq!(r.last_vehicle_key, 0);
                assert_eq!(r.wallet_cash, 10);
                assert_eq!(r.last_pos, [1.0, 2.0, 3.0]);
            }
            other => panic!("wrong packet {:?}", other),
        }

        // The new format round-trips, and the original fields sit at the same offsets,
        // so an older decoder reading only those gets the same values.
        assert_eq!(Packet::decode(&bytes).unwrap(), Packet::PeerSaveRestore(full));
    }

    #[test]
    fn rejects_oversized_save_chunk() {
        let mut bytes = Packet::SaveChunk {
            snapshot_id: 1,
            offset: 0,
            data: vec![0; 4],
        }
        .encode();
        // Claim a payload far bigger than allowed.
        let len_at = 6 + 8 + 4;
        bytes[len_at..len_at + 2].copy_from_slice(&5000u16.to_le_bytes());
        assert!(Packet::decode(&bytes).is_err());
    }

    #[test]
    fn pvp_hit_roundtrips_and_clamps_bad_shares() {
        let hit = Packet::PvpHit {
            hit_id: 77,
            frac: 0.25,
            fatal: false,
        };
        assert_eq!(Packet::decode(&hit.encode()).unwrap(), hit);

        let fatal = Packet::PvpHit {
            hit_id: 78,
            frac: 1.0,
            fatal: true,
        };
        assert_eq!(Packet::decode(&fatal.encode()).unwrap(), fatal);

        for bad in [f32::NAN, f32::INFINITY, 7.5, -3.0] {
            let bytes = Packet::PvpHit {
                hit_id: 1,
                frac: bad,
                fatal: false,
            }
            .encode();
            match Packet::decode(&bytes).unwrap() {
                Packet::PvpHit { frac, .. } => assert!((0.0..=1.0).contains(&frac), "{}", frac),
                other => panic!("wrong packet {:?}", other),
            }
        }
    }

    #[test]
    fn dead_flag_rides_in_player_state_flags() {
        let ps = PlayerState {
            flags: FLAG_ON_FOOT | FLAG_DEAD,
            ..Default::default()
        };
        match Packet::decode(&Packet::PlayerState(ps.clone()).encode()).unwrap() {
            Packet::PlayerState(got) => assert_eq!(got.flags & FLAG_DEAD, FLAG_DEAD),
            other => panic!("wrong packet {:?}", other),
        }
    }

    fn traffic_entry(id: u16) -> TrafficEntry {
        TrafficEntry {
            id,
            flags: if id % 2 == 0 { TRAFFIC_PED } else { 0 },
            model_key: 0x1000 + u64::from(id),
            driver_model: if id % 2 == 0 { 0 } else { 0x2000 },
            pos: [100.0 + f32::from(id), -50.0, 12.5],
            vel: [3.0, -1.0, 0.0],
            heading: 1.25,
        }
    }

    #[test]
    fn a_full_traffic_batch_roundtrips_and_fits_one_datagram() {
        let batch = Packet::TrafficBatch {
            seq: 9,
            entries: (0..MAX_TRAFFIC_ENTRIES as u16).map(traffic_entry).collect(),
        };
        let bytes = batch.encode();
        assert!(bytes.len() <= 1400, "{} bytes", bytes.len());
        assert_eq!(Packet::decode(&bytes).unwrap(), batch);

        let claim = Packet::TrafficClaim { id: 513 };
        assert_eq!(Packet::decode(&claim.encode()).unwrap(), claim);
        let kill = Packet::TrafficKill { id: 514 };
        assert_eq!(Packet::decode(&kill.encode()).unwrap(), kill);
    }

    #[test]
    fn traffic_batch_drops_broken_entries_and_caps_its_size() {
        let mut bad = traffic_entry(1);
        bad.pos[0] = f32::NAN;
        let mut no_model = traffic_entry(2);
        no_model.model_key = 0;
        let batch = Packet::TrafficBatch {
            seq: 1,
            entries: vec![bad, traffic_entry(3), no_model],
        };
        match Packet::decode(&batch.encode()).unwrap() {
            Packet::TrafficBatch { entries, .. } => assert_eq!(entries, vec![traffic_entry(3)]),
            other => panic!("wrong packet {:?}", other),
        }

        // Extra entries are not sent, and a forged count is refused.
        let big = Packet::TrafficBatch {
            seq: 2,
            entries: (0..40).map(traffic_entry).collect(),
        };
        match Packet::decode(&big.encode()).unwrap() {
            Packet::TrafficBatch { entries, .. } => assert_eq!(entries.len(), MAX_TRAFFIC_ENTRIES),
            other => panic!("wrong packet {:?}", other),
        }
        let mut forged = Packet::TrafficBatch { seq: 3, entries: vec![] }.encode();
        let last = forged.len() - 1;
        forged[last] = 200;
        assert_eq!(Packet::decode(&forged), Err(DecodeError::TooManyItems(200)));
    }
}
