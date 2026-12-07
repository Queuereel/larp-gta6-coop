//! Small, game-independent rules shared by both players' mods: who plays which story
//! character, how far apart the two world clocks are, how vehicles are identified, and
//! when a change from the other player has been stable long enough to act on.

use crate::hash::{CHAR_JASON, CHAR_LUCIA};

/// `VehicleState::net_id` bit: the id belongs to a vehicle the *receiver* owns
/// (the sender is sitting in the receiver's car, which it only sees as a copy).
pub const VEH_ID_RECEIVER_OWNED: u32 = 0x8000_0000;
/// The id every vehicle had before vehicles were told apart (older mod versions).
pub const VEH_ID_LEGACY: u32 = 1;
/// First id a player hands out for its own vehicles (never the legacy id).
pub const VEH_ID_FIRST: u32 = 2;
/// Temporary client-side claim IDs allocated by a Joiner while waiting for `VehicleClaimAck`.
pub const VEH_ID_TEMP_MASK: u32 = 0x4000_0000;

/// Host-priority resolution when a Joiner asks to drive (or release) a synced vehicle.
/// Returns `(new_owner_is_joiner, new_lease_epoch)`.
pub fn resolve_vehicle_lease(
    host_is_driving_this_car: bool,
    cur_owner_is_joiner: bool,
    cur_epoch: u16,
    joiner_requests_driver: bool,
    joiner_seat: i8,
) -> (bool, u16) {
    let want_joiner = joiner_requests_driver && joiner_seat == -1 && !host_is_driving_this_car;
    if want_joiner != cur_owner_is_joiner {
        (want_joiner, cur_epoch.wrapping_add(1))
    } else {
        (cur_owner_is_joiner, cur_epoch)
    }
}

/// Returns true if an incoming `VehicleState` snapshot has authority over a synced car on the
/// receiving peer. Host-priority rule:
/// - If `local_is_host`: only accept physics from Joiner when `owner_is_joiner` is true AND
///   `pkt_epoch == authoritative_epoch` AND Host is not currently driving it!
/// - If `!local_is_host` (Joiner): accept Host physics whenever `pkt_epoch > local_epoch`, or
///   when `!local_owns_lease`!
pub fn accepts_vehicle_authority(
    local_is_host: bool,
    host_is_driving_locally: bool,
    authoritative_owner_is_joiner: bool,
    authoritative_epoch: u16,
    pkt_owner_is_joiner: bool,
    pkt_epoch: u16,
) -> bool {
    if local_is_host {
        !host_is_driving_locally
            && authoritative_owner_is_joiner
            && pkt_owner_is_joiner
            && pkt_epoch == authoritative_epoch
    } else {
        let diff = pkt_epoch.wrapping_sub(authoritative_epoch) as i16;
        if diff < 0 {
            false
        } else {
            diff > 0 || !authoritative_owner_is_joiner || !pkt_owner_is_joiner
        }
    }
}

/// Host-authoritative wanted star resolution when Joiner reports a crime escalation.
/// Returns `Some((new_stars, next_seq))` when canonical stars changed.
pub fn resolve_host_wanted_from_crime(
    host_stars: u8,
    max_stars: u8,
    reported_stars: u8,
    cur_seq: u32,
) -> Option<(u8, u32)> {
    let cap = max_stars.min(6);
    let target = reported_stars.min(cap);
    if target > host_stars {
        Some((target, cur_seq.wrapping_add(1)))
    } else {
        None
    }
}

/// Seconds in one in-game day.
const DAY_SECS: i32 = 24 * 60 * 60;

/// True for the two story protagonists (Jason, Lucia).
pub fn is_story_char(char_hash: u32) -> bool {
    char_hash == CHAR_JASON || char_hash == CHAR_LUCIA
}

/// The other protagonist, or 0 when `char_hash` is not a protagonist.
pub fn other_story_char(char_hash: u32) -> u32 {
    match char_hash {
        CHAR_JASON => CHAR_LUCIA,
        CHAR_LUCIA => CHAR_JASON,
        _ => 0,
    }
}

/// Both players share one story save, so each world has exactly one Jason and one Lucia.
/// The host keeps whichever one it plays; the joiner must not play the same one.
pub fn joiner_conflicts_with_host(host_char: u32, joiner_char: u32) -> bool {
    is_story_char(host_char) && host_char == joiner_char
}

/// Signed difference `local - host` in game seconds, taking the shortest way around midnight.
/// Positive means the local clock is ahead.
pub fn clock_diff_secs(local: (u8, u8, u8), host: (u8, u8, u8)) -> i32 {
    let to_secs = |(h, m, s): (u8, u8, u8)| {
        (h as i32 % 24) * 3600 + (m as i32 % 60) * 60 + (s as i32 % 60)
    };
    let raw = to_secs(local) - to_secs(host);
    (raw + DAY_SECS + DAY_SECS / 2).rem_euclid(DAY_SECS) - DAY_SECS / 2
}

/// For a received `net_id`: `Some(id)` when it names one of the receiver's own vehicles.
pub fn receiver_owned_vehicle_id(net_id: u32) -> Option<u32> {
    if net_id & VEH_ID_RECEIVER_OWNED != 0 {
        Some(net_id & !VEH_ID_RECEIVER_OWNED)
    } else {
        None
    }
}

/// Remembers a value and the frame it last changed, so callers only act on changes that
/// have held for a while (the other player scrolling through models, or a switch in progress).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Debounce<T: Copy + PartialEq> {
    value: Option<T>,
    since_frame: u64,
}

impl<T: Copy + PartialEq> Default for Debounce<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy + PartialEq> Debounce<T> {
    pub const fn new() -> Self {
        Self {
            value: None,
            since_frame: 0,
        }
    }

    /// Feeds the current value; returns true once it has been unchanged for `hold_frames`.
    pub fn update(&mut self, value: T, frame: u64, hold_frames: u64) -> bool {
        if self.value != Some(value) {
            self.value = Some(value);
            self.since_frame = frame;
        }
        frame.saturating_sub(self.since_frame) >= hold_frames
    }

    pub fn reset(&mut self) {
        self.value = None;
        self.since_frame = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protagonist_rules() {
        assert!(is_story_char(CHAR_JASON) && is_story_char(CHAR_LUCIA));
        assert!(!is_story_char(0) && !is_story_char(0x1234));
        assert_eq!(other_story_char(CHAR_JASON), CHAR_LUCIA);
        assert_eq!(other_story_char(CHAR_LUCIA), CHAR_JASON);
        assert_eq!(other_story_char(0), 0);
        assert!(joiner_conflicts_with_host(CHAR_JASON, CHAR_JASON));
        assert!(!joiner_conflicts_with_host(CHAR_JASON, CHAR_LUCIA));
        // Two NPC players never conflict, even with equal (zero) hashes.
        assert!(!joiner_conflicts_with_host(0, 0));
    }

    #[test]
    fn clock_diff_wraps_midnight() {
        assert_eq!(clock_diff_secs((12, 0, 30), (12, 0, 0)), 30);
        assert_eq!(clock_diff_secs((12, 0, 0), (12, 1, 0)), -60);
        assert_eq!(clock_diff_secs((0, 0, 10), (23, 59, 50)), 20);
        assert_eq!(clock_diff_secs((23, 59, 50), (0, 0, 10)), -20);
        assert_eq!(clock_diff_secs((6, 0, 0), (18, 0, 0)).abs(), 12 * 3600);
        // Out-of-range input from a bad read never panics.
        let _ = clock_diff_secs((255, 255, 255), (0, 0, 0));
    }

    #[test]
    fn vehicle_ids() {
        assert_eq!(receiver_owned_vehicle_id(VEH_ID_LEGACY), None);
        assert_eq!(receiver_owned_vehicle_id(7), None);
        assert_eq!(receiver_owned_vehicle_id(VEH_ID_RECEIVER_OWNED | 7), Some(7));
        assert_ne!(VEH_ID_FIRST, VEH_ID_LEGACY);
    }

    #[test]
    fn debounce_waits_for_a_stable_value() {
        let mut d = Debounce::new();
        assert!(!d.update(1u32, 100, 25));
        assert!(!d.update(1u32, 120, 25));
        assert!(d.update(1u32, 125, 25));
        // A change restarts the wait.
        assert!(!d.update(2u32, 126, 25));
        assert!(!d.update(2u32, 150, 25));
        assert!(d.update(2u32, 151, 25));
        // Zero hold acts at once.
        let mut z = Debounce::new();
        assert!(z.update(5u8, 3, 0));
    }

    #[test]
    fn host_priority_vehicle_lease_and_wanted_resolution() {
        assert_eq!(resolve_vehicle_lease(false, false, 0, true, -1), (true, 1));
        assert_eq!(resolve_vehicle_lease(true, true, 1, true, -1), (false, 2));
        assert_eq!(resolve_vehicle_lease(false, true, 5, false, 0), (false, 6));

        assert!(!accepts_vehicle_authority(true, false, false, 2, true, 1));
        assert!(accepts_vehicle_authority(true, false, true, 3, true, 3));
        assert!(accepts_vehicle_authority(false, false, true, 3, false, 4));
        // Stale pre-lease packet from Host must NOT revoke Joiner's active lease
        assert!(!accepts_vehicle_authority(false, false, true, 2, false, 1));
        // Host passenger packet at same epoch must NOT override Joiner's driving physics
        assert!(!accepts_vehicle_authority(false, false, true, 2, true, 2));

        assert_eq!(resolve_host_wanted_from_crime(0, 5, 3, 10), Some((3, 11)));
        assert_eq!(resolve_host_wanted_from_crime(4, 5, 2, 11), None);
        assert_eq!(resolve_host_wanted_from_crime(2, 5, 6, 11), Some((5, 12)));
    }
}
