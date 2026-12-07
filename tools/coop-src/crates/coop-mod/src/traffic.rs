//! Traffic sync, light: the host's cars (with their drivers) and pedestrians near the
//! players show up in the joiner's game.
//!
//! - Host: probes points around both players with `GET_CLOSEST_VEHICLE` / `GET_CLOSEST_PED`,
//!   keeps the entities it finds, and about ten times a second sends the ones nearest the
//!   joiner (up to `MAX_TRAFFIC_ENTRIES`) as a `TrafficBatch`.
//! - Joiner: while batches come, its own game makes no new traffic or pedestrians; it spawns
//!   copies of the host's (and a driver in each car) and moves them along the host's path.
//!   Getting into a copy makes the car the joiner's: a `TrafficClaim` tells the host to drop
//!   its own copy, and the usual vehicle sync takes over.
//!
//! A pedestrian the joiner kills is reported back (`TrafficKill`); the host kills its own
//! and the next batch carries `TRAFFIC_DEAD`. Not synced: police, a wrecked car, and
//! anything the host's probes do not find.

use crate::natives::{Entity, NativeTable, Vec3};
use crate::spawner::{AsyncSpawnJob, SpawnContext, SpawnKind, SpawnOutcome};
use coop_proto::jitter::lerp_angle_rad;
use coop_proto::packet::{TrafficEntry, MAX_TRAFFIC_ENTRIES, TRAFFIC_DEAD, TRAFFIC_PED};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// Probe steps run every this many frames, `PROBES_PER_STEP` points each.
const SCAN_EVERY_FRAMES: u64 = 2;
const PROBES_PER_STEP: usize = 3;
/// A batch every this many frames (about 10 a second at 60 fps).
const SEND_EVERY_FRAMES: u64 = 6;
const VEH_PROBE_RADIUS: f32 = 24.0;
const PED_PROBE_RADIUS: f32 = 18.0;
/// `GET_CLOSEST_VEHICLE` flags: any vehicle, driven or parked (as upstream uses it).
const CLOSEST_VEHICLE_FLAGS: i32 = 70;
/// Host: stop tracking what no probe found for this long, or what is this far from both players.
const FORGET_AFTER_FRAMES: u64 = 240;
const KEEP_RANGE_M: f32 = 160.0;
const MAX_TRACKED: usize = 72;
/// Per batch: cars first, pedestrians fill the rest.
const MAX_VEHICLES_SENT: usize = 14;

/// Joiner: copies within this range of us; a car or pedestrian not in a batch for this long goes.
const MIRROR_RANGE_M: f32 = 150.0;
const ENTRY_STALE_MS: u128 = 2_000;
/// Joiner: without a batch for this long, our own traffic comes back and the copies go.
const BATCHES_STOPPED_MS: u128 = 3_000;
const MAX_MIRRORS: usize = MAX_TRAFFIC_ENTRIES;
/// The game only fills the streets around its own player, so the host's traffic can stand in
/// for the joiner's only while the players are this close (start / stop, with some slack).
const COVER_START_M: f32 = 200.0;
const COVER_STOP_M: f32 = 260.0;
/// A spawn that failed is not retried for this long.
const RETRY_FAILED_MS: u128 = 10_000;
const SNAP_VEHICLE_M: f32 = 9.0;
const SNAP_PED_M: f32 = 5.0;

/// Probe offsets around a player: the spot itself and three rings.
const PROBE_PATTERN: [[f32; 2]; 25] = {
    let mut out = [[0.0f32; 2]; 25];
    // Rings of 6, 8 and 10 points at 22, 45 and 70 m; the angles are fixed fractions of a turn.
    const RING: [(usize, f32); 3] = [(6, 22.0), (8, 45.0), (10, 70.0)];
    // cos/sin of k/n turns for n = 6, 8, 10 (const fn has no trig).
    const C6: [[f32; 2]; 6] = [
        [1.0, 0.0], [0.5, 0.866], [-0.5, 0.866], [-1.0, 0.0], [-0.5, -0.866], [0.5, -0.866],
    ];
    const C8: [[f32; 2]; 8] = [
        [1.0, 0.0], [0.707, 0.707], [0.0, 1.0], [-0.707, 0.707],
        [-1.0, 0.0], [-0.707, -0.707], [0.0, -1.0], [0.707, -0.707],
    ];
    const C10: [[f32; 2]; 10] = [
        [1.0, 0.0], [0.809, 0.588], [0.309, 0.951], [-0.309, 0.951], [-0.809, 0.588],
        [-1.0, 0.0], [-0.809, -0.588], [-0.309, -0.951], [0.309, -0.951], [0.809, -0.588],
    ];
    let mut i = 1;
    let mut ring = 0;
    while ring < 3 {
        let (n, r) = RING[ring];
        let mut k = 0;
        while k < n {
            let c = match n {
                6 => C6[k],
                8 => C8[k],
                _ => C10[k],
            };
            out[i] = [c[0] * r, c[1] * r];
            i += 1;
            k += 1;
        }
        ring += 1;
    }
    out
};

struct Tracked {
    ent: Entity,
    id: u16,
    ped: bool,
    model: u64,
    last_seen: u64,
    last_pos: [f32; 3],
    last_pos_at: Instant,
    vel: [f32; 3],
}

struct Mirror {
    ped: bool,
    ent: Entity,
    driver: Entity,
    driver_model: u64,
    driver_failed: bool,
    dead_applied: bool,
    locally_dead: bool,
    next_walk_frame: u64,
}

#[derive(Clone, Copy)]
enum Spawning {
    /// A copy of entry `id`; `bool` = a pedestrian.
    Body(u16, bool),
    Driver(u16),
}

/// What the engine needs to know about the players this frame.
pub struct Players<'a> {
    pub me: Entity,
    pub my_pos: [f32; 3],
    /// Where the other player is (host: the joiner, whose view the batch is for).
    pub peer_pos: Option<[f32; 3]>,
    /// Entities that must never count as traffic: our ped, the puppet, its car, story peds...
    pub exclude: &'a [Entity],
}

#[derive(Default)]
pub struct TrafficStats {
    pub tracked: usize,
    pub mirrors: usize,
}

pub struct TrafficRuntime {
    // Host
    tracked: Vec<Tracked>,
    next_id: u16,
    probe_idx: usize,
    claimed_by_peer: HashSet<u16>,
    // Joiner
    latest: HashMap<u16, (TrafficEntry, Instant)>,
    last_batch_at: Option<Instant>,
    mirrors: HashMap<u16, Mirror>,
    spawner: AsyncSpawnJob,
    spawning: Option<Spawning>,
    failed: HashMap<u64, Instant>,
    claimed: HashSet<u16>,
    /// The players are close enough for the host's traffic to stand in for ours.
    covering: bool,
    pub outbound_claims: Vec<u16>,
    /// Pedestrian copies we killed, for the host to kill its own.
    pub outbound_kills: Vec<u16>,
    pub events: Vec<String>,
    announced: bool,
}

impl TrafficRuntime {
    pub fn new() -> Self {
        Self {
            tracked: Vec::new(),
            next_id: 1,
            probe_idx: 0,
            claimed_by_peer: HashSet::new(),
            latest: HashMap::new(),
            last_batch_at: None,
            mirrors: HashMap::new(),
            spawner: AsyncSpawnJob::new(),
            spawning: None,
            failed: HashMap::new(),
            claimed: HashSet::new(),
            covering: false,
            outbound_claims: Vec::new(),
            outbound_kills: Vec::new(),
            events: Vec::new(),
            announced: false,
        }
    }

    pub fn stats(&self) -> TrafficStats {
        TrafficStats {
            tracked: self.tracked.len(),
            mirrors: self.mirrors.len(),
        }
    }

    /// Off, or the session ended: forget the host side, remove every copy.
    pub fn reset(&mut self, natives: &NativeTable, base: usize) {
        self.tracked.clear();
        self.claimed_by_peer.clear();
        self.latest.clear();
        self.last_batch_at = None;
        self.clear_mirrors(natives, base);
        self.claimed.clear();
        self.failed.clear();
        self.announced = false;
        self.covering = false;
    }

    /// Whether the players are close enough to share traffic (with hysteresis).
    fn update_cover(&mut self, players: &Players) -> bool {
        let d = players
            .peer_pos
            .map_or(f32::INFINITY, |p| dist3(p, players.my_pos));
        self.covering = if self.covering { d <= COVER_STOP_M } else { d <= COVER_START_M };
        self.covering
    }

    // ---------------------------------------------------------------- host

    /// The joiner took car `id`: stop sending it and remove ours (and its driver), unless a
    /// player is in it.
    pub fn host_claim(&mut self, natives: &NativeTable, id: u16, players: &Players) {
        self.claimed_by_peer.insert(id);
        let Some(i) = self.tracked.iter().position(|t| t.id == id) else {
            return;
        };
        let t = self.tracked.swap_remove(i);
        if t.ped || !natives.does_entity_exist(t.ent) {
            return;
        }
        let driver = natives.get_ped_in_vehicle_seat(t.ent, -1);
        if driver.is_valid() && (driver == players.me || players.exclude.contains(&driver)) {
            return;
        }
        if driver.is_valid() && natives.does_entity_exist(driver) {
            natives.delete_ped(driver);
        }
        natives.delete_vehicle(t.ent);
        self.events.push(format!("Traffic: Player 2 took car #{} - removed our copy", id));
    }

    /// The joiner killed pedestrian `id`: drop our copy too, so the next batch says it is dead.
    pub fn host_kill(&mut self, natives: &NativeTable, id: u16) {
        let Some(t) = self.tracked.iter().find(|t| t.id == id && t.ped) else {
            return;
        };
        let ent = t.ent;
        if !natives.does_entity_exist(ent) || natives.is_entity_dead(ent) {
            return;
        }
        natives.set_entity_invincible(ent, false);
        natives.set_entity_health(ent, 0);
        self.events
            .push(format!("Traffic: Player 2 killed pedestrian #{} - ours is down too", id));
    }

    /// Probes and, when one is due, the batch to send.
    pub fn host_tick(
        &mut self,
        natives: &NativeTable,
        frame: u64,
        players: &Players,
    ) -> Option<Vec<TrafficEntry>> {
        let Some(peer_pos) = players.peer_pos else {
            return None;
        };
        if !self.update_cover(players) {
            // Far apart: nothing of ours exists around them; their game keeps its own traffic.
            // (What we track stays, so a late claim can still remove our copy.)
            return None;
        }
        if frame % SCAN_EVERY_FRAMES == 0 {
            let centers = [players.my_pos, peer_pos];
            for _ in 0..PROBES_PER_STEP {
                let n = PROBE_PATTERN.len();
                let idx = self.probe_idx;
                self.probe_idx = self.probe_idx.wrapping_add(1);
                let center = centers[(idx / n) % centers.len()];
                let off = PROBE_PATTERN[idx % n];
                let probe = Vec3::from_arr([center[0] + off[0], center[1] + off[1], center[2]]);
                let veh = natives.get_closest_vehicle(probe, VEH_PROBE_RADIUS, CLOSEST_VEHICLE_FLAGS);
                self.host_register(natives, frame, veh, false, players);
                let ped = natives.get_closest_ped(probe, PED_PROBE_RADIUS);
                self.host_register(natives, frame, ped, true, players);
            }
        }
        if frame % SEND_EVERY_FRAMES != 0 {
            return None;
        }

        // Refresh positions, drop what is gone or far, rank by distance to the joiner.
        let now = Instant::now();
        let mut ranked: Vec<(f32, usize)> = Vec::new();
        let mut i = 0;
        while i < self.tracked.len() {
            let t = &mut self.tracked[i];
            let pos = if natives.does_entity_exist(t.ent) {
                natives.get_entity_coords(t.ent).map(|v| v.to_arr())
            } else {
                None
            };
            let keep = pos.is_some_and(|p| {
                let near = dist3(p, players.my_pos).min(dist3(p, peer_pos)) <= KEEP_RANGE_M;
                near && frame.saturating_sub(t.last_seen) <= FORGET_AFTER_FRAMES
            }) && !self.claimed_by_peer.contains(&t.id);
            let Some(p) = pos.filter(|_| keep) else {
                self.tracked.swap_remove(i);
                continue;
            };
            let dt = now.duration_since(t.last_pos_at).as_secs_f32();
            if dt >= 0.02 {
                let mut v = [
                    (p[0] - t.last_pos[0]) / dt,
                    (p[1] - t.last_pos[1]) / dt,
                    (p[2] - t.last_pos[2]) / dt,
                ];
                // A teleport or a respawned handle is not a speed.
                if v.iter().any(|c| c.abs() > 80.0) {
                    v = [0.0; 3];
                }
                t.vel = v;
                t.last_pos = p;
                t.last_pos_at = now;
            }
            ranked.push((dist3(p, peer_pos), i));
            i += 1;
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));

        let picked = pick_for_batch(ranked.iter().map(|&(_, i)| self.tracked[i].ped));
        let mut out = Vec::with_capacity(picked.len());
        for k in picked {
            let t = &self.tracked[ranked[k].1];
            // A player took the wheel (ours shows through the vehicle sync); skip.
            let mut driver_model = 0;
            if !t.ped {
                let d = natives.get_ped_in_vehicle_seat(t.ent, -1);
                if d.is_valid() {
                    if d == players.me || players.exclude.contains(&d) {
                        continue;
                    }
                    if natives.does_entity_exist(d) && !natives.is_entity_dead(d) {
                        driver_model = natives.get_entity_model(d);
                    }
                }
            } else if natives.is_ped_in_any_vehicle(t.ent) {
                // Riding: shown as the car's driver (or not at all as a passenger).
                continue;
            }
            let mut flags = 0;
            if t.ped {
                flags |= TRAFFIC_PED;
                if natives.is_entity_dead(t.ent) {
                    flags |= TRAFFIC_DEAD;
                }
            }
            out.push(TrafficEntry {
                id: t.id,
                flags,
                model_key: t.model,
                driver_model,
                pos: t.last_pos,
                vel: t.vel,
                heading: natives.get_entity_heading(t.ent),
            });
        }
        if !self.announced {
            self.announced = true;
            self.events.push(format!(
                "Traffic sync: sending our cars and pedestrians to Player 2 ({} found so far)",
                self.tracked.len()
            ));
        }
        Some(out)
    }

    /// The next id not in use and never claimed by the joiner (it ignores claimed ids).
    fn alloc_id(&mut self) -> Option<u16> {
        for _ in 0..u16::MAX {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1).max(1);
            if !self.claimed_by_peer.contains(&id) && !self.tracked.iter().any(|t| t.id == id) {
                return Some(id);
            }
        }
        None
    }

    fn host_register(&mut self, natives: &NativeTable, frame: u64, ent: Entity, ped: bool, players: &Players) {
        if !ent.is_valid() || ent == players.me || players.exclude.contains(&ent) {
            return;
        }
        if let Some(i) = self.tracked.iter().position(|t| t.ent == ent) {
            // The game reuses handles: a different model is a different car or person.
            if natives.get_entity_model(ent) == self.tracked[i].model {
                self.tracked[i].last_seen = frame;
                return;
            }
            self.tracked.swap_remove(i);
        }
        if self.tracked.len() >= MAX_TRACKED || !natives.does_entity_exist(ent) {
            return;
        }
        if ped && natives.is_ped_in_any_vehicle(ent) {
            return;
        }
        let model = natives.get_entity_model(ent);
        let Some(pos) = natives.get_entity_coords(ent).map(|v| v.to_arr()) else {
            return;
        };
        if model == 0 {
            return;
        }
        let Some(id) = self.alloc_id() else {
            return;
        };
        self.tracked.push(Tracked {
            ent,
            id,
            ped,
            model,
            last_seen: frame,
            last_pos: pos,
            last_pos_at: Instant::now(),
            vel: [0.0; 3],
        });
    }

    // -------------------------------------------------------------- joiner

    /// A batch from the host.
    pub fn joiner_batch(&mut self, entries: Vec<TrafficEntry>) {
        let now = Instant::now();
        self.last_batch_at = Some(now);
        for e in entries {
            if !self.claimed.contains(&e.id) {
                self.latest.insert(e.id, (e, now));
            }
        }
    }

    pub fn joiner_tick(
        &mut self,
        natives: &NativeTable,
        ctx: &mut SpawnContext,
        base: usize,
        frame: u64,
        players: &Players,
    ) {
        let now = Instant::now();
        let flowing = self
            .last_batch_at
            .is_some_and(|t| now.duration_since(t).as_millis() < BATCHES_STOPPED_MS);
        let near = self.update_cover(players);
        if !flowing || !near {
            if !self.mirrors.is_empty() || self.spawning.is_some() {
                self.events.push(if near {
                    "Traffic sync: no batches from the host - our own traffic is back".to_string()
                } else {
                    "Traffic sync: the host is far away - our own traffic is back".to_string()
                });
                self.clear_mirrors(natives, base);
            }
            self.latest.clear();
            self.announced = false;
            return;
        }
        if !self.announced {
            self.announced = true;
            self.events.push("Traffic sync: showing the host's cars and pedestrians".into());
        }
        natives.suppress_ambient_population_this_frame();

        // Forget what the host stopped sending or what is far from us.
        self.latest
            .retain(|_, (e, at)| now.duration_since(*at).as_millis() < ENTRY_STALE_MS && dist3(e.pos, players.my_pos) <= MIRROR_RANGE_M);
        let gone: Vec<u16> = self
            .mirrors
            .keys()
            .copied()
            .filter(|id| !self.latest.contains_key(id))
            .collect();
        for id in gone {
            if let Some(m) = self.mirrors.remove(&id) {
                delete_mirror(natives, &m, players.me);
            }
        }

        // Getting into a copy (entering counts, so it stops driving off): it is ours now.
        // Checked every frame, before the copies are moved.
        {
            let using = natives.get_vehicle_ped_is_using(players.me);
            if using.is_valid() {
                let took = self
                    .mirrors
                    .iter()
                    .find(|(_, m)| !m.ped && m.ent == using)
                    .map(|(&id, _)| id);
                if let Some(id) = took {
                    if let Some(m) = self.mirrors.remove(&id) {
                        if m.driver.is_valid() && m.driver != players.me && natives.does_entity_exist(m.driver) {
                            natives.delete_ped(m.driver);
                        }
                        natives.set_entity_invincible(m.ent, false);
                    }
                    self.latest.remove(&id);
                    self.claimed.insert(id);
                    self.outbound_claims.push(id);
                    self.events.push(format!("Traffic: took the host's car #{} - it is ours now", id));
                }
            }
        }

        self.tick_spawner(natives, ctx, players, now);

        // Move the copies. A pedestrian that died here is reported once, after the borrow ends.
        let mut killed = Vec::new();
        for (id, m) in self.mirrors.iter_mut() {
            let Some((e, at)) = self.latest.get(id) else {
                continue;
            };
            if !natives.does_entity_exist(m.ent) {
                continue;
            }
            if m.ped {
                if drive_ped(natives, m, e, *at, now, frame) {
                    killed.push(*id);
                }
            } else {
                drive_vehicle(natives, m.ent, e, *at, now);
            }
        }
        self.outbound_kills.extend(killed);
        // Copies that vanished under us (despawned by the game) are spawned again.
        self.mirrors.retain(|_, m| {
            let alive = natives.does_entity_exist(m.ent);
            if !alive && m.driver.is_valid() && natives.does_entity_exist(m.driver) {
                natives.delete_ped(m.driver);
            }
            alive
        });
    }

    fn tick_spawner(&mut self, natives: &NativeTable, ctx: &mut SpawnContext, players: &Players, now: Instant) {
        if let Some(what) = self.spawning {
            match self.spawner.tick(ctx, natives) {
                SpawnOutcome::Pending => return,
                SpawnOutcome::Failed(err) => {
                    self.spawning = None;
                    let model = match what {
                        Spawning::Body(id, _) => self.latest.get(&id).map(|(e, _)| e.model_key),
                        Spawning::Driver(id) => {
                            if let Some(m) = self.mirrors.get_mut(&id) {
                                m.driver_failed = true;
                            }
                            None
                        }
                    };
                    if let Some(model) = model {
                        self.failed.insert(model, now);
                        self.events.push(format!("Traffic: could not spawn model 0x{:016X}: {}", model, err));
                    }
                }
                SpawnOutcome::Ready(ent, _) => {
                    self.spawning = None;
                    self.on_spawned(natives, what, ent, players);
                }
            }
            return;
        }

        self.failed
            .retain(|_, at| now.duration_since(*at).as_millis() < RETRY_FAILED_MS);

        // A driver for a car copy first, then the nearest thing we do not show yet.
        let need_driver = self
            .mirrors
            .iter()
            .filter(|(_, m)| !m.ped && m.driver_model != 0 && !m.driver.is_valid() && !m.driver_failed)
            .filter_map(|(&id, m)| {
                natives
                    .get_entity_coords(m.ent)
                    .map(|p| (dist3(p.to_arr(), players.my_pos), id, m.driver_model, p))
            })
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, id, model, pos)) = need_driver {
            self.spawner.start(natives, SpawnKind::Ped, model, 0, pos, 0.0);
            self.spawning = Some(Spawning::Driver(id));
            return;
        }
        if self.mirrors.len() >= MAX_MIRRORS {
            return;
        }
        let next = self
            .latest
            .iter()
            .filter(|(id, (e, _))| {
                !self.mirrors.contains_key(id)
                    && !self.claimed.contains(id)
                    && !self.failed.contains_key(&e.model_key)
                    && e.flags & TRAFFIC_DEAD == 0
            })
            .map(|(&id, (e, _))| (dist3(e.pos, players.my_pos), id, *e))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, id, e)) = next {
            let kind = if e.flags & TRAFFIC_PED != 0 { SpawnKind::Ped } else { SpawnKind::Vehicle };
            self.spawner
                .start(natives, kind, e.model_key, 0, Vec3::from_arr(e.pos), e.heading);
            self.spawning = Some(Spawning::Body(id, kind == SpawnKind::Ped));
        }
    }

    fn on_spawned(&mut self, natives: &NativeTable, what: Spawning, ent: Entity, players: &Players) {
        match what {
            Spawning::Body(id, was_ped) => {
                let Some((e, _)) = self.latest.get(&id).copied() else {
                    // The host stopped sending it while it loaded.
                    delete_entity(natives, ent, was_ped);
                    return;
                };
                let ped = e.flags & TRAFFIC_PED != 0;
                if ped {
                    natives.harden_puppet_ped(ent);
                    natives.set_entity_invincible(ent, false);
                } else {
                    natives.setup_vehicle(ent);
                }
                natives.set_entity_coords_no_offset(ent, Vec3::from_arr(e.pos));
                natives.set_entity_heading(ent, e.heading);
                self.mirrors.insert(
                    id,
                    Mirror {
                        ped,
                        ent,
                        driver: Entity::NONE,
                        driver_model: if ped { 0 } else { e.driver_model },
                        driver_failed: false,
                        dead_applied: false,
                        locally_dead: false,
                        next_walk_frame: 0,
                    },
                );
            }
            Spawning::Driver(id) => {
                let Some(m) = self.mirrors.get_mut(&id) else {
                    delete_entity(natives, ent, true);
                    return;
                };
                if !natives.does_entity_exist(m.ent) || m.ent == natives.get_vehicle_ped_is_using(players.me) {
                    delete_entity(natives, ent, true);
                    m.driver_failed = true;
                    return;
                }
                natives.harden_puppet_ped(ent);
                natives.set_entity_invincible(ent, false);
                natives.set_ped_into_vehicle(ent, m.ent, -1);
                m.driver = ent;
            }
        }
    }

    fn clear_mirrors(&mut self, natives: &NativeTable, base: usize) {
        if self.spawning.take().is_some() {
            self.spawner.cancel(base, natives);
        }
        let me = natives.player_ped_id();
        for (_, m) in self.mirrors.drain() {
            delete_mirror(natives, &m, me);
        }
    }
}

/// Which ranked entries go into a batch: cars first (up to `MAX_VEHICLES_SENT`), then
/// pedestrians, `MAX_TRAFFIC_ENTRIES` in all, nearest first. Takes "is a pedestrian" per
/// ranked entry, returns the ranked indexes chosen.
fn pick_for_batch(is_ped: impl Iterator<Item = bool>) -> Vec<usize> {
    let all: Vec<bool> = is_ped.collect();
    let mut cars: Vec<usize> = all.iter().enumerate().filter(|(_, p)| !**p).map(|(i, _)| i).collect();
    cars.truncate(MAX_VEHICLES_SENT);
    let room = MAX_TRAFFIC_ENTRIES - cars.len();
    let peds = all.iter().enumerate().filter(|(_, p)| **p).map(|(i, _)| i).take(room);
    let mut out: Vec<usize> = cars.into_iter().chain(peds).collect();
    out.sort_unstable();
    out
}

fn delete_mirror(natives: &NativeTable, m: &Mirror, me: Entity) {
    if m.driver.is_valid() && m.driver != me && natives.does_entity_exist(m.driver) {
        natives.delete_ped(m.driver);
    }
    if m.ent == me || !natives.does_entity_exist(m.ent) {
        return;
    }
    if m.ped {
        natives.delete_ped(m.ent);
    } else {
        // Never delete a car we sit in.
        if natives.is_ped_in_any_vehicle(me) && natives.get_vehicle_ped_is_using(me) == m.ent {
            return;
        }
        natives.delete_vehicle(m.ent);
    }
}

fn delete_entity(natives: &NativeTable, ent: Entity, ped: bool) {
    if !natives.does_entity_exist(ent) {
        return;
    }
    if ped {
        natives.delete_ped(ent);
    } else {
        natives.delete_vehicle(ent);
    }
}

/// Where the host's entity should be now: its last position carried on by its speed.
fn predicted(e: &TrafficEntry, at: Instant, now: Instant) -> [f32; 3] {
    let age = now.duration_since(at).as_secs_f32().min(0.6);
    [
        e.pos[0] + e.vel[0] * age,
        e.pos[1] + e.vel[1] * age,
        e.pos[2] + e.vel[2] * age,
    ]
}

fn drive_vehicle(natives: &NativeTable, veh: Entity, e: &TrafficEntry, at: Instant, now: Instant) {
    let target = predicted(e, at, now);
    let Some(cur) = natives.get_entity_coords(veh).map(|v| v.to_arr()) else {
        return;
    };
    let dist = dist3(cur, target);
    let speed = (e.vel[0] * e.vel[0] + e.vel[1] * e.vel[1]).sqrt();
    if dist > SNAP_VEHICLE_M {
        natives.set_entity_coords_no_offset(veh, Vec3::from_arr(target));
        natives.set_entity_heading(veh, e.heading);
        natives.set_entity_velocity(veh, Vec3::from_arr(e.vel));
    } else if speed < 0.3 && dist < 0.8 {
        natives.set_entity_velocity(veh, Vec3::from_arr([0.0, 0.0, 0.0]));
    } else {
        let corr = [
            (target[0] - cur[0]) * 3.0,
            (target[1] - cur[1]) * 3.0,
            (target[2] - cur[2]).clamp(-2.5, 2.5) * 1.5,
        ];
        let v = [e.vel[0] + corr[0], e.vel[1] + corr[1], e.vel[2] + corr[2]];
        natives.set_entity_velocity(veh, Vec3::from_arr(v));
        let cur_h = natives.get_entity_heading(veh);
        natives.set_entity_heading(veh, lerp_angle_rad(cur_h, e.heading, 0.35));
    }
}

/// `true` the frame our copy just died, so the caller can tell the host once.
fn drive_ped(natives: &NativeTable, m: &mut Mirror, e: &TrafficEntry, at: Instant, now: Instant, frame: u64) -> bool {
    if m.locally_dead {
        return false;
    }
    if e.flags & TRAFFIC_DEAD != 0 {
        if !m.dead_applied {
            m.dead_applied = true;
            natives.set_entity_invincible(m.ent, false);
            natives.set_entity_health(m.ent, 0);
        }
        return false;
    }
    if frame % 15 == 0 && natives.is_entity_dead(m.ent) {
        m.locally_dead = true;
        return true;
    }
    let target = predicted(e, at, now);
    let Some(cur) = natives.get_entity_coords(m.ent).map(|v| v.to_arr()) else {
        return false;
    };
    let dist = dist3(cur, target);
    if dist > SNAP_PED_M {
        natives.set_entity_coords_no_offset(m.ent, Vec3::from_arr(target));
        natives.set_entity_heading(m.ent, e.heading);
        m.next_walk_frame = 0;
        return false;
    }
    if frame < m.next_walk_frame {
        return false;
    }
    let speed = (e.vel[0] * e.vel[0] + e.vel[1] * e.vel[1]).sqrt();
    if speed > 0.6 || dist > 1.2 {
        let ahead = [target[0] + e.vel[0] * 0.8, target[1] + e.vel[1] * 0.8, target[2]];
        let blend = if speed < 2.2 {
            1.0
        } else if speed < 4.8 {
            2.0
        } else {
            3.0
        };
        natives.task_go_straight_to_coord(m.ent, Vec3::from_arr(ahead), blend, e.heading);
        m.next_walk_frame = frame + 10;
    } else {
        m.next_walk_frame = frame + 20;
    }
    false
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_pattern_is_the_spot_and_three_rings() {
        assert_eq!(PROBE_PATTERN[0], [0.0, 0.0]);
        let radii: Vec<f32> = PROBE_PATTERN[1..]
            .iter()
            .map(|p| (p[0] * p[0] + p[1] * p[1]).sqrt())
            .collect();
        assert!(radii[..6].iter().all(|r| (r - 22.0).abs() < 0.1), "{:?}", radii);
        assert!(radii[6..14].iter().all(|r| (r - 45.0).abs() < 0.1), "{:?}", radii);
        assert!(radii[14..].iter().all(|r| (r - 70.0).abs() < 0.1), "{:?}", radii);
    }

    #[test]
    fn a_batch_keeps_room_for_pedestrians_and_the_nearest_of_each() {
        // 30 cars ranked before 30 pedestrians: 14 cars, then 10 pedestrians.
        let ranked = std::iter::repeat(false).take(30).chain(std::iter::repeat(true).take(30));
        let picked = pick_for_batch(ranked);
        assert_eq!(picked.len(), MAX_TRAFFIC_ENTRIES);
        assert_eq!(picked.iter().filter(|&&i| i < 30).count(), MAX_VEHICLES_SENT);
        assert_eq!(picked[..MAX_VEHICLES_SENT], (0..MAX_VEHICLES_SENT).collect::<Vec<_>>()[..]);
        assert_eq!(picked[MAX_VEHICLES_SENT], 30);

        // Few cars: pedestrians fill the batch.
        let ranked = [true, false, true, true, false].into_iter();
        assert_eq!(pick_for_batch(ranked), vec![0, 1, 2, 3, 4]);
    }

    #[test]
    fn prediction_carries_on_but_not_forever() {
        let e = TrafficEntry {
            id: 1,
            flags: 0,
            model_key: 1,
            driver_model: 0,
            pos: [0.0, 0.0, 0.0],
            vel: [10.0, 0.0, 0.0],
            heading: 0.0,
        };
        let at = Instant::now();
        let p = predicted(&e, at, at + std::time::Duration::from_millis(100));
        assert!((p[0] - 1.0).abs() < 0.01);
        let far = predicted(&e, at, at + std::time::Duration::from_secs(5));
        assert!((far[0] - 6.0).abs() < 0.01, "capped at 0.6 s: {:?}", far);
    }
}
