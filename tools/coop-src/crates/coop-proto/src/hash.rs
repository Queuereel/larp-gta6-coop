/// 64-bit GTA VI (RAGE 9) model key hash: low 64 bits (`h1`) of `MurmurHash3_x64_128(seed = 0)`
/// computed over the ASCII-lowercased model name.
pub fn model_key(name: &str) -> u64 {
    let lower = name.to_ascii_lowercase();
    let data = lower.as_bytes();
    let len = data.len();
    let nblocks = len / 16;

    let mut h1: u64 = 0;
    let mut h2: u64 = 0;
    const C1: u64 = 0x87c3_7b91_1142_53d5;
    const C2: u64 = 0x4cf5_ad43_2745_937f;

    for i in 0..nblocks {
        let base = i * 16;
        let mut k1 = u64::from_le_bytes(data[base..base + 8].try_into().unwrap());
        let mut k2 = u64::from_le_bytes(data[base + 8..base + 16].try_into().unwrap());

        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
        h1 = h1
            .rotate_left(27)
            .wrapping_add(h2)
            .wrapping_mul(5)
            .wrapping_add(0x52dc_e729);

        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
        h2 = h2
            .rotate_left(31)
            .wrapping_add(h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5ab5);
    }

    let tail = &data[nblocks * 16..];
    let mut k1: u64 = 0;
    let mut k2: u64 = 0;

    let rem = len & 15;
    if rem >= 15 {
        k2 ^= (tail[14] as u64) << 48;
    }
    if rem >= 14 {
        k2 ^= (tail[13] as u64) << 40;
    }
    if rem >= 13 {
        k2 ^= (tail[12] as u64) << 32;
    }
    if rem >= 12 {
        k2 ^= (tail[11] as u64) << 24;
    }
    if rem >= 11 {
        k2 ^= (tail[10] as u64) << 16;
    }
    if rem >= 10 {
        k2 ^= (tail[9] as u64) << 8;
    }
    if rem >= 9 {
        k2 ^= tail[8] as u64;
        k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        h2 ^= k2;
    }

    if rem >= 8 {
        k1 ^= (tail[7] as u64) << 56;
    }
    if rem >= 7 {
        k1 ^= (tail[6] as u64) << 48;
    }
    if rem >= 6 {
        k1 ^= (tail[5] as u64) << 40;
    }
    if rem >= 5 {
        k1 ^= (tail[4] as u64) << 32;
    }
    if rem >= 4 {
        k1 ^= (tail[3] as u64) << 24;
    }
    if rem >= 3 {
        k1 ^= (tail[2] as u64) << 16;
    }
    if rem >= 2 {
        k1 ^= (tail[1] as u64) << 8;
    }
    if rem >= 1 {
        k1 ^= tail[0] as u64;
        k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        h1 ^= k1;
    }

    h1 ^= len as u64;
    h2 ^= len as u64;
    h1 = h1.wrapping_add(h2);
    h2 = h2.wrapping_add(h1);
    h1 = fmix64(h1);
    h2 = fmix64(h2);
    h1.wrapping_add(h2)
}

#[inline]
fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^= k >> 33;
    k
}

/// 32-bit RAGE Jenkins One-At-A-Time hash (ASCII-lowercased).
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

/// Verified GTA VI Xbox Series 1.0.2.1 persistent protagonist hashes (`PERSCHAR`).
pub const CHAR_JASON: u32 = 0x072B_3FF4;
pub const CHAR_LUCIA: u32 = 0xD058_819F;

pub const DEFAULT_P2_PED_MODEL: &str = "s_m_x_aa_privatesecurityhighend_00";
pub const DEFAULT_P2_VEHICLE_MODEL: &str = "comet7";
pub const PROTAGONIST_PED_MODEL: &str = "player_story000_00";

/// Verified working GTA VI v1.0.2.1 NPC ped models for menu switching & outfit variants.
pub const NPC_PED_PRESETS: &[(&str, &str)] = &[
    ("Private Security (M)", "s_m_x_aa_privatesecurityhighend_00"),
    ("Private Security (F)", "s_f_x_aa_privatesecurityhighend_00"),
    ("Armored SWAT", "s_m_x_aa_armoredswat_00"),
    ("Light SWAT", "s_m_x_aa_lightarmoredswat_00"),
    ("Penthouse Security", "g_m_m_penthouse_security_00"),
    ("Club Bouncer", "s_m_m_aa_bouncerhigh_00"),
    ("Guardia", "g_m_m_guardia_00"),
    ("Corporate Formal", "a_m_m_aa_corporate_formal_mixed_high_00"),
    ("Vice Tourist", "a_m_m_aa_touristhigh_mixed_mixed_high_00"),
    ("Activewear Casual", "a_m_o_aa_activewear_casual_mixed_mid_00"),
];

/// Verified working GTA VI v1.0.2.1 personal vehicle models.
pub const VEHICLE_PRESETS: &[(&str, &str)] = &[
    ("Comet S2 (Sports)", "comet7"),
    ("Cheetah Classic (Super)", "cheetah2"),
    ("Buffalo STX (Sports)", "buffalo6"),
    ("Dominator GT (Muscle)", "dominator9"),
    ("Banshee (Sports)", "banshee"),
    ("Itali RSX (Super)", "italirsx"),
    ("Elegy (Sports)", "elegy"),
    ("Sultan (Sports)", "sultan"),
    ("Vigero ZX (Muscle)", "vigero3"),
    ("Emerus (Super)", "emerus"),
];

/// Verified GTA VI v1.0.2.1 weapon storage loadouts (`_GIVE_WEAPON_COLLECTION_TO_PED`).
pub const WEAPON_LOADOUTS: &[(&str, &str)] = &[
    ("Basic Weapons", "LOADOUT_CHEAT_BASIC_WEAPONS"),
    ("Gunslinger", "LOADOUT_CHEAT_GUNSLINGER_WEAPONS"),
    ("Heavy Weapons", "LOADOUT_CHEAT_HEAVY_WEAPONS"),
    ("Stealth Loadout", "LOADOUT_CHEAT_STEALTH_WEAPONS"),
];

pub fn char_display_name(char_hash: u32) -> &'static str {
    match char_hash {
        CHAR_JASON => "Jason",
        CHAR_LUCIA => "Lucia",
        _ => "Custom / NPC",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_verified_gta6_v1021_protagonist_model_key() {
        assert_eq!(model_key("player_story000_00"), 0x6B13_B6B4_3F95_9856);
        assert_eq!(model_key("PLAYER_STORY000_00"), 0x6B13_B6B4_3F95_9856);
    }

    #[test]
    fn matches_verified_gta6_v1021_joaat_hashes() {
        assert_eq!(joaat("currency_cash"), 0x7C40_7083);
        assert_eq!(joaat("CURRENCY_CASH"), 0x7C40_7083);
    }
}
