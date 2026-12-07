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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorldState {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub weather_hash: u32,
    /// Calendar date (optional tail; year 0 = not sent). Month as the game counts it.
    pub day: u8,
    pub month: u8,
    pub year: u16,
    /// Season (joaat "winter"/"spring"/"summer"/"autumn") and its sub-variant hash, as the
    /// game's season getters return them. Optional tail after the date; 0 = not sent.
    pub season: u32,
    pub season_sub: u32,
    /// Weather: `weather_hash` is the host's previous (current) weather type, this is the one
    /// it is blending into, and `weather_blend` how far (0..=10000 = 0..1). Optional tail after
    /// the season; next 0 = not sent. Hashes are the game's own weather-table entries.
    pub weather_next: u32,
    pub weather_blend: u16,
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
    /// Current and full health of the sender's character (0 = unknown). Optional tail.
    pub health: u16,
    pub max_health: u16,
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
    /// Health when last seen (0 = unknown). Optional tail after last_vehicle_key.
    pub health: u16,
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
}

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
                // Optional tail: the host's calendar date (year 0 = not sent).
                buf.push(w.day);
                buf.push(w.month);
                buf.extend_from_slice(&w.year.to_le_bytes());
                // Optional tail: the host's season (0 = not sent).
                buf.extend_from_slice(&w.season.to_le_bytes());
                buf.extend_from_slice(&w.season_sub.to_le_bytes());
                // Optional tail: the weather the host is blending into (0 = not sent).
                buf.extend_from_slice(&w.weather_next.to_le_bytes());
                buf.extend_from_slice(&w.weather_blend.to_le_bytes());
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
                // Optional tail (older mods stop reading before it).
                buf.extend_from_slice(&p.health.to_le_bytes());
                buf.extend_from_slice(&p.max_health.to_le_bytes());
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
                buf.extend_from_slice(&r.health.to_le_bytes());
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
            7 => {
                let mut w = WorldState {
                    hour: r.read_u8()?,
                    minute: r.read_u8()?,
                    second: r.read_u8()?,
                    weather_hash: r.read_u32()?,
                    ..WorldState::default()
                };
                if r.remaining() >= 4 {
                    w.day = r.read_u8()?;
                    w.month = r.read_u8()?;
                    w.year = r.read_u16()?;
                }
                if r.remaining() >= 8 {
                    w.season = r.read_u32()?;
                    w.season_sub = r.read_u32()?;
                }
                if r.remaining() >= 6 {
                    w.weather_next = r.read_u32()?;
                    w.weather_blend = r.read_u16()?;
                }
                Ok(Packet::WorldState(w))
            }
            8 => Ok(Packet::Disconnect {
                reason: r.read_str()?,
            }),
            9 => {
                let mut p = ProfileSync {
                    wallet_cash: r.read_i64()?,
                    bank_cash: r.read_i64()?,
                    stash_cash: r.read_i64()?,
                    personal_vehicle_key: r.read_u64()?,
                    personal_vehicle_name: r.read_str()?,
                    weapon_loadout_idx: r.read_u8()?,
                    storage_items_count: r.read_u32()?,
                    storage_summary: r.read_str()?,
                    ..ProfileSync::default()
                };
                // Optional tail: missing from older mods.
                if r.remaining() >= 4 {
                    p.health = r.read_u16()?;
                    p.max_health = r.read_u16()?;
                }
                Ok(Packet::ProfileSync(p))
            }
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
                    health: 0,
                };
                // Optional tail: missing when the host runs an older mod.
                if r.remaining() >= 12 {
                    restore.weapon_hash = r.read_u32()?;
                    restore.last_vehicle_key = r.read_u64()?;
                    if r.remaining() >= 2 {
                        restore.health = r.read_u16()?;
                    }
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
                health: 150,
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
            health: 140,
            ..Default::default()
        };
        let bytes = Packet::PeerSaveRestore(full.clone()).encode();

        // An older host sends the packet without the 12-byte tail (and without the 2-byte
        // health after it): still decodes, tail = 0.
        let old = &bytes[..bytes.len() - 14];
        match Packet::decode(old).expect("old-format restore must decode") {
            Packet::PeerSaveRestore(r) => {
                assert_eq!(r.weapon_hash, 0);
                assert_eq!(r.last_vehicle_key, 0);
                assert_eq!(r.wallet_cash, 10);
                assert_eq!(r.last_pos, [1.0, 2.0, 3.0]);
            }
            other => panic!("wrong packet {:?}", other),
        }

        // A host from the previous version: weapon/vehicle tail but no health.
        match Packet::decode(&bytes[..bytes.len() - 2]).expect("v4.1 restore must decode") {
            Packet::PeerSaveRestore(r) => {
                assert_eq!(r.weapon_hash, 0xAABB_CCDD);
                assert_eq!(r.health, 0);
            }
            other => panic!("wrong packet {:?}", other),
        }

        // The new format round-trips, and the original fields sit at the same offsets,
        // so an older decoder reading only those gets the same values.
        assert_eq!(Packet::decode(&bytes).unwrap(), Packet::PeerSaveRestore(full));
    }

    #[test]
    fn world_state_and_profile_tails_are_optional() {
        let w = WorldState {
            hour: 21, minute: 5, second: 9, weather_hash: 0, day: 15, month: 5, year: 2026,
            season: 0x3EAC282A, season_sub: 0xD74C17E3,
            weather_next: 0x065B91AE, weather_blend: 5000,
        };
        let bytes = Packet::WorldState(w.clone()).encode();
        assert_eq!(Packet::decode(&bytes).unwrap(), Packet::WorldState(w));
        // A host from before the weather tail: season decodes, weather_next 0 = "not sent".
        match Packet::decode(&bytes[..bytes.len() - 6]).unwrap() {
            Packet::WorldState(o) => {
                assert_eq!(o.season, 0x3EAC282A);
                assert_eq!((o.weather_next, o.weather_blend), (0, 0));
            }
            other => panic!("wrong packet {:?}", other),
        }
        let bytes = &bytes[..bytes.len() - 6];
        // A host from before the season tail: date decodes, season 0 = "not sent".
        match Packet::decode(&bytes[..bytes.len() - 8]).unwrap() {
            Packet::WorldState(o) => {
                assert_eq!((o.day, o.month, o.year), (15, 5, 2026));
                assert_eq!((o.season, o.season_sub), (0, 0));
            }
            other => panic!("wrong packet {:?}", other),
        }
        // An older host: no date. Clock still decodes, year 0 = "no date sent".
        match Packet::decode(&bytes[..bytes.len() - 12]).unwrap() {
            Packet::WorldState(o) => {
                assert_eq!((o.hour, o.minute, o.second), (21, 5, 9));
                assert_eq!(o.year, 0);
            }
            other => panic!("wrong packet {:?}", other),
        }

        let p = ProfileSync { wallet_cash: 5, storage_summary: "x".into(), health: 120, max_health: 170, ..Default::default() };
        let bytes = Packet::ProfileSync(p.clone()).encode();
        assert_eq!(Packet::decode(&bytes).unwrap(), Packet::ProfileSync(p));
        match Packet::decode(&bytes[..bytes.len() - 4]).unwrap() {
            Packet::ProfileSync(o) => {
                assert_eq!(o.wallet_cash, 5);
                assert_eq!((o.health, o.max_health), (0, 0));
            }
            other => panic!("wrong packet {:?}", other),
        }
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
}
