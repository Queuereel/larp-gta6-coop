//! Host-Priority P2P World Synchronization Engine (`world_sync.rs`).
//!
//! Owns the four world-level fundamentals:
//! 1. **Multi-Vehicle Registry (`NetVehicleRegistry`)**: Up to 14 active synced vehicles with
//!    Host-assigned `net_id`s, Driver Lease delegation (`owner_is_joiner` + `lease_epoch`),
//!    exit persistence (`GET_PLAYERS_LAST_VEHICLE`), shared-ride seating, 3D Euler rotation,
//!    engine/siren/lights/health sync, and tight 0.35 m parked reconciliation.
//! 2. **Host-Authoritative Wanted Stars**: Syncs 0..6 stars via verified RAGE 9 ped-wanted
//!    natives (`GET_PED_WANTED_LEVEL` / `SET_PED_WANTED_LEVEL`) + Joiner `CrimeReport` escalation.
//! 3. **Host-Authoritative Weather & Clock**: Syncs live weather transitions (`w1`, `w2`, `blend`)
//!    and time-of-day from Host to Joiner.
//! 4. **Budgeted AOI World Peds, Cops & Street Traffic**: Host scans a staggered spatial ring
//!    around both players (`GET_CLOSEST_VEHICLE` / `GET_CLOSEST_PED`) and streams 15 Hz batches;
//!    Joiner suppresses local ambient population every frame and mirrors Host's street world.

use crate::natives::{Entity, NativeTable, Vec3};
use crate::spawner::{AsyncSpawnJob, SpawnContext, SpawnKind, SpawnOutcome};
use coop_proto::config::Role;
use coop_proto::hash::{joaat, model_key, DEFAULT_P2_PED_MODEL, DEFAULT_P2_VEHICLE_MODEL};
use coop_proto::jitter::{lerp_angle_rad, VehicleJitterBuffer};
use coop_proto::packet::{
    NetPedState, Packet, VehicleState, WorldEvent, WorldState, PED_FLAG_COMBAT, PED_FLAG_COP,
    PED_FLAG_DEAD, PED_FLAG_IN_VEHICLE, PED_FLAG_SPRINTING, SEAT_NONE, VEH_FLAG_BRAKING,
    VEH_FLAG_DEAD, VEH_FLAG_ENGINE_ON, VEH_FLAG_LIGHTS_ON, VEH_FLAG_PERSONAL, VEH_FLAG_SIREN_ON,
};
use coop_proto::sync::{
    self as rules, accepts_vehicle_authority, resolve_host_wanted_from_crime,
    resolve_vehicle_lease, VEH_ID_FIRST, VEH_ID_RECEIVER_OWNED, VEH_ID_TEMP_MASK,
};
use std::f32::consts::{PI, TAU};

const MAX_SYNCED_VEHICLES: usize = 14;
const MAX_SYNCED_PEDS: usize = 16;
const VEH_DESPAWN_DIST_M: f32 = 185.0;
const PED_DESPAWN_DIST_M: f32 = 125.0;
const AOI_SCAN_RADIUS_M: f32 = 95.0;
const CLOCK_TOLERANCE_SECS: i32 = 20;

/// 12-point spatial ring offsets `(dx, dy)` around each player for safe script-native AOI discovery.
const AOI_RING_OFFSETS: &[(f32, f32)] = &[
    (0.0, 0.0),
    (22.0, 0.0),
    (-22.0, 0.0),
    (0.0, 22.0),
    (0.0, -22.0),
    (16.0, 16.0),
    (-16.0, 16.0),
    (16.0, -16.0),
    (-16.0, -16.0),
    (48.0, 0.0),
    (-48.0, 0.0),
    (0.0, 48.0),
    (0.0, -48.0),
];

struct VehSpawnerSlot {
    target_net_id: u32,
    requested_model: u64,
    job: AsyncSpawnJob,
}

impl VehSpawnerSlot {
    fn new() -> Self {
        Self {
            target_net_id: 0,
            requested_model: 0,
            job: AsyncSpawnJob::new(),
        }
    }
}

struct PedSpawnerSlot {
    target_net_id: u32,
    requested_model: u64,
    job: AsyncSpawnJob,
}

impl PedSpawnerSlot {
    fn new() -> Self {
        Self {
            target_net_id: 0,
            requested_model: 0,
            job: AsyncSpawnJob::new(),
        }
    }
}

pub struct SyncedVehicle {
    pub net_id: u32,
    pub claimed_temp_id: u32,
    pub entity: Entity,
    pub model_key: u64,
    pub owner_is_joiner: bool,
    pub lease_epoch: u16,
    pub is_personal_local: bool,
    pub is_personal_remote: bool,
    pub is_player_touched: bool,
    pub state: VehicleState,
    pub playout: VehicleJitterBuffer,
    pub blip: i32,
    pub spawn_cooldown: u32,
    pub last_seen_frame: u64,
    pub last_claim_sent_frame: u64,
    pub last_reported_health: u16,
}

pub struct SyncedPed {
    pub net_id: u32,
    pub entity: Entity,
    pub model_key: u64,
    pub state: NetPedState,
    pub spawn_cooldown: u32,
    pub last_seen_frame: u64,
    pub last_task_frame: u64,
    pub last_task_target: Option<[f32; 3]>,
    pub last_moving: bool,
    pub last_blend: f32,
    pub last_weapon: u32,
    pub last_reported_health: u16,
}

#[derive(Debug, Clone, Default)]
pub struct InboundWorldQueue {
    pub claim_requests: Vec<(u32, u64, [f32; 3], [f32; 3], f32, i8, bool)>,
    pub claim_acks: Vec<(u32, u32, bool, u16)>,
    pub lease_updates: Vec<(u32, bool, i8, bool, u16)>,
    pub vehicle_states: Vec<(u64, VehicleState)>,
    pub vehicle_batches: Vec<(u64, u32, Vec<VehicleState>)>,
    pub ped_batches: Vec<(u64, u32, Vec<NetPedState>)>,
    pub world_states: Vec<WorldState>,
    pub world_events: Vec<WorldEvent>,
}

impl InboundWorldQueue {
    pub const fn new() -> Self {
        Self {
            claim_requests: Vec::new(),
            claim_acks: Vec::new(),
            lease_updates: Vec::new(),
            vehicle_states: Vec::new(),
            vehicle_batches: Vec::new(),
            ped_batches: Vec::new(),
            world_states: Vec::new(),
            world_events: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WorldSyncStats {
    pub synced_vehicles: u16,
    pub synced_peds: u16,
    pub wanted_stars: u8,
    pub weather_hash: u32,
}

pub struct WorldSyncRuntime {
    vehicles: Vec<SyncedVehicle>,
    peds: Vec<SyncedPed>,
    veh_spawners: [VehSpawnerSlot; 2],
    ped_spawners: [PedSpawnerSlot; 2],

    next_host_veh_id: u32,
    next_host_ped_id: u32,
    next_join_temp_id: u32,
    batch_seq: u32,
    ring_cursor: usize,

    // Active local driving tracking (for smooth steer & lease release on exit)
    prev_driven_veh_id: Option<u32>,
    prev_driven_heading: Option<f32>,

    // Wanted & Weather state
    pub host_wanted_stars: u8,
    pub host_max_wanted: u8,
    pub host_wanted_seq: u32,
    pub last_applied_wanted_seq: u32,
    pub last_crime_report_frame: u64,
    pub last_weather: (u32, u32, f32),
    pub world_state_dirty: bool,
    pub clock_synced_once: bool,
}

impl WorldSyncRuntime {
    pub fn new() -> Self {
        Self {
            vehicles: Vec::with_capacity(MAX_SYNCED_VEHICLES),
            peds: Vec::with_capacity(MAX_SYNCED_PEDS),
            veh_spawners: [VehSpawnerSlot::new(), VehSpawnerSlot::new()],
            ped_spawners: [PedSpawnerSlot::new(), PedSpawnerSlot::new()],
            next_host_veh_id: VEH_ID_FIRST,
            next_host_ped_id: 1,
            next_join_temp_id: 1,
            batch_seq: 0,
            ring_cursor: 0,
            prev_driven_veh_id: None,
            prev_driven_heading: None,
            host_wanted_stars: 0,
            host_max_wanted: 5,
            host_wanted_seq: 1,
            last_applied_wanted_seq: 0,
            last_crime_report_frame: 0,
            last_weather: (0, 0, 0.0),
            world_state_dirty: false,
            clock_synced_once: false,
        }
    }

    fn alloc_host_veh_id(&mut self) -> u32 {
        let id = self.next_host_veh_id;
        let next = self.next_host_veh_id.wrapping_add(1) & !(VEH_ID_RECEIVER_OWNED | VEH_ID_TEMP_MASK);
        self.next_host_veh_id = if next < VEH_ID_FIRST { VEH_ID_FIRST } else { next };
        id
    }

    fn alloc_host_ped_id(&mut self) -> u32 {
        let id = self.next_host_ped_id;
        let next = self.next_host_ped_id.wrapping_add(1);
        self.next_host_ped_id = if next == 0 { 1 } else { next };
        id
    }

    fn alloc_join_temp_id(&mut self) -> u32 {
        let low = self.next_join_temp_id & 0x0FFF_FFFF;
        self.next_join_temp_id = (self.next_join_temp_id.wrapping_add(1) & 0x0FFF_FFFF).max(1);
        VEH_ID_TEMP_MASK | low
    }

    pub fn stats(&self) -> WorldSyncStats {
        let live_vehs = self.vehicles.iter().filter(|v| v.entity.is_valid()).count() as u16;
        let live_peds = self.peds.iter().filter(|p| p.entity.is_valid()).count() as u16;
        WorldSyncStats {
            synced_vehicles: live_vehs,
            synced_peds: live_peds,
            wanted_stars: self.host_wanted_stars,
            weather_hash: self.last_weather.0,
        }
    }

    /// Resolves the live local `Entity` for a synced vehicle `net_id` (used by `sync_player2`
    /// so Player 2 sits directly inside any shared or replicated vehicle without duplicate copies).
    pub fn vehicle_entity_by_id(&self, natives: &NativeTable, net_id: u32) -> Option<Entity> {
        if net_id == 0 {
            return None;
        }
        let clean_id = net_id & !VEH_ID_RECEIVER_OWNED;
        self.vehicles
            .iter()
            .find(|v| {
                v.net_id == clean_id
                    || v.net_id == net_id
                    || ((net_id & VEH_ID_TEMP_MASK) != 0 && v.claimed_temp_id == net_id)
            })
            .map(|v| v.entity)
            .filter(|e| e.is_valid() && natives.does_entity_exist(*e))
    }

    pub fn is_tracked_vehicle(&self, e: Entity) -> bool {
        e.is_valid() && self.vehicles.iter().any(|v| v.entity == e)
    }

    pub fn is_tracked_ped(&self, e: Entity) -> bool {
        e.is_valid() && self.peds.iter().any(|p| p.entity == e)
    }

    /// Resets playback buffers on manual Resync without deleting in-world cars.
    pub fn reset_playout_buffers(&mut self) {
        for v in &mut self.vehicles {
            v.playout.clear();
        }
    }

    /// Cleans up remote-only mirrored entities on disconnect, leaving any car the local player sits in.
    pub fn on_disconnect(&mut self, base: usize, natives: &NativeTable, local_me: Entity) {
        for slot in &mut self.veh_spawners {
            slot.job.cancel(base, natives);
            slot.target_net_id = 0;
        }
        for slot in &mut self.ped_spawners {
            slot.job.cancel(base, natives);
            slot.target_net_id = 0;
        }
        for p in self.peds.drain(..) {
            if p.entity.is_valid() && p.entity != local_me && natives.does_entity_exist(p.entity) {
                natives.delete_ped(p.entity);
            }
        }
        let local_veh = if local_me.is_valid() && natives.is_ped_in_any_vehicle(local_me) {
            natives.get_vehicle_ped_is_using(local_me)
        } else {
            Entity::NONE
        };
        for mut v in self.vehicles.drain(..) {
            if v.blip != 0 {
                natives.remove_blip(&mut v.blip);
            }
            if !v.is_personal_local
                && v.entity.is_valid()
                && v.entity != local_veh
                && natives.does_entity_exist(v.entity)
            {
                natives.delete_vehicle(v.entity);
            }
        }
        self.prev_driven_veh_id = None;
        self.prev_driven_heading = None;
        self.last_applied_wanted_seq = 0;
        self.clock_synced_once = false;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        role: Role,
        peer_connected: bool,
        frames_run: u64,
        capture_ms: u64,
        dt: f32,
        local_me: Entity,
        local_pos: [f32; 3],
        local_vel: [f32; 3],
        local_clock: (u8, u8, u8),
        p2_ped: Entity,
        remote_pos: Option<[f32; 3]>,
        saved_story_ped: Entity,
        borrowed_npc_ped: Entity,
        my_personal_veh: Entity,
        natives: &NativeTable,
        spawn_ctx: &mut SpawnContext,
        inbound: InboundWorldQueue,
        outbound_packets: &mut Vec<Packet>,
        events: &mut Vec<String>,
    ) -> (Option<VehicleState>, WorldState) {
        // 0. Joiner suppresses independent single-player ambient traffic, peds, and rogue local cops every frame!
        if role == Role::Join && peer_connected {
            natives.suppress_ambient_population_this_frame(true);
        }

        // 1. Prune destroyed/missing entity handles from registry (keep Host slots alive while waiting to spawn)
        for v in &mut self.vehicles {
            if v.entity.is_valid() && !natives.does_entity_exist(v.entity) {
                if v.blip != 0 {
                    natives.remove_blip(&mut v.blip);
                }
                v.entity = Entity::NONE;
            }
            if v.spawn_cooldown > 0 {
                v.spawn_cooldown -= 1;
            }
        }
        for p in &mut self.peds {
            if p.entity.is_valid() && !natives.does_entity_exist(p.entity) {
                p.entity = Entity::NONE;
            }
            if p.spawn_cooldown > 0 {
                p.spawn_cooldown -= 1;
            }
        }

        // 2. Process inbound claim/lease/event/batch messages
        self.process_inbound(
            role,
            frames_run,
            local_me,
            natives,
            inbound,
            outbound_packets,
            events,
        );

        // 3. Wanted Stars + Weather + Clock sync
        let world_snapshot = self.sync_wanted_weather_clock(
            role,
            peer_connected,
            frames_run,
            local_me,
            local_pos,
            local_clock,
            natives,
            outbound_packets,
            events,
        );

        // 4. Register & capture local player's active, personal, and last-driven vehicles!
        let active_local_veh_state = self.capture_local_vehicles(
            role,
            peer_connected,
            frames_run,
            capture_ms,
            dt,
            local_me,
            local_pos,
            local_vel,
            my_personal_veh,
            natives,
            outbound_packets,
            events,
        );

        // 5. Host AOI Spatial Ring Scanner (discovers nearby street traffic, police cars, peds & cops)
        //    OR Joiner stray-ambient sweeper (removes stray un-replicated local cars/peds near players).
        if peer_connected && local_me.is_valid() {
            if role == Role::Host {
                self.host_scan_aoi(
                    frames_run,
                    local_me,
                    local_pos,
                    p2_ped,
                    remote_pos,
                    saved_story_ped,
                    borrowed_npc_ped,
                    natives,
                );
            } else if frames_run % 6 == 0 {
                self.joiner_cull_stray_ambient(
                    local_me,
                    local_pos,
                    p2_ped,
                    saved_story_ped,
                    borrowed_npc_ped,
                    my_personal_veh,
                    natives,
                );
            }
        }

        // 6. Advance async vehicle & ped spawn queues (max 2 concurrent per kind = zero stutter!)
        self.tick_spawners(role, frames_run, natives, spawn_ctx, events);

        // 7. Apply physics/locomotion to remotely-owned vehicles & mirrored world peds
        if peer_connected {
            self.apply_remote_vehicles(role, frames_run, local_me, p2_ped, natives, outbound_packets);
            if role == Role::Join {
                self.apply_mirrored_peds(frames_run, local_me, natives, outbound_packets);
            }
        }

        // 8. Evict out-of-range ambient vehicles & peds, and emit 15 Hz Host -> Joiner batches!
        self.evict_distant_entities(role, frames_run, local_me, local_pos, remote_pos, natives);
        if role == Role::Host && peer_connected && frames_run % 4 == 0 {
            self.emit_host_batches(
                frames_run,
                capture_ms,
                local_me,
                p2_ped,
                saved_story_ped,
                borrowed_npc_ped,
                natives,
                outbound_packets,
            );
        }

        (active_local_veh_state, world_snapshot)
    }

    fn process_inbound(
        &mut self,
        role: Role,
        frames_run: u64,
        local_me: Entity,
        natives: &NativeTable,
        inbound: InboundWorldQueue,
        outbound_packets: &mut Vec<Packet>,
        events: &mut Vec<String>,
    ) {
        let host_driving_ent = if role == Role::Host
            && local_me.is_valid()
            && natives.is_ped_in_any_vehicle(local_me)
        {
            let v = natives.get_vehicle_ped_is_using(local_me);
            if v.is_valid() && natives.get_ped_in_vehicle_seat(v, -1) == local_me {
                v
            } else {
                Entity::NONE
            }
        } else {
            Entity::NONE
        };

        // A. Host handles VehicleClaimRequest from Joiner
        if role == Role::Host {
            for (temp_id, model_key, pos, rot, heading, seat, is_personal) in inbound.claim_requests
            {
                if model_key == 0 || !is_valid_pos(pos) {
                    continue;
                }
                // Check if Joiner already claimed this temp_id or matched a nearby unclaimed car of same model!
                let existing_idx = self
                    .vehicles
                    .iter()
                    .position(|v| v.claimed_temp_id == temp_id)
                    .or_else(|| {
                        self.vehicles.iter().position(|v| {
                            v.model_key == model_key
                                && v.claimed_temp_id == 0
                                && !v.is_personal_local
                                && v.entity != host_driving_ent
                                && dist3(v.state.pos, pos) < 6.0
                        })
                    });
                let (net_id, owner_is_joiner, epoch) = if let Some(idx) = existing_idx {
                    let v = &mut self.vehicles[idx];
                    v.claimed_temp_id = temp_id;
                    let host_drives = v.entity.is_valid() && v.entity == host_driving_ent;
                    let (own, ep) = resolve_vehicle_lease(
                        host_drives,
                        v.owner_is_joiner,
                        v.lease_epoch,
                        seat == -1,
                        seat,
                    );
                    v.owner_is_joiner = own;
                    v.lease_epoch = ep;
                    v.is_personal_remote |= is_personal;
                    v.is_player_touched = true;
                    v.last_seen_frame = frames_run;
                    (v.net_id, own, ep)
                } else {
                    self.make_room_for_vehicle(natives, host_driving_ent);
                    let id = self.alloc_host_veh_id();
                    let own = seat == -1;
                    let ep = 1u16;
                    let st = VehicleState {
                        seq: frames_run as u32,
                        tick_ms: 0,
                        net_id: id,
                        owner_is_joiner: own,
                        lease_epoch: ep,
                        model_key,
                        pos,
                        vel: [0.0, 0.0, 0.0],
                        rot,
                        heading,
                        speed: 0.0,
                        steer: 0.0,
                        seat_index: seat,
                        occupied: true,
                        veh_flags: VEH_FLAG_ENGINE_ON
                            | if is_personal { VEH_FLAG_PERSONAL } else { 0 },
                        health: 1000,
                    };
                    self.vehicles.push(SyncedVehicle {
                        net_id: id,
                        claimed_temp_id: temp_id,
                        entity: Entity::NONE,
                        model_key,
                        owner_is_joiner: own,
                        lease_epoch: ep,
                        is_personal_local: false,
                        is_personal_remote: is_personal,
                        is_player_touched: true,
                        state: st,
                        playout: VehicleJitterBuffer::adaptive(),
                        blip: 0,
                        spawn_cooldown: 0,
                        last_seen_frame: frames_run,
                        last_claim_sent_frame: 0,
                        last_reported_health: 1000,
                    });
                    events.push(format!(
                        "Assigned Host net_id={} to Joiner vehicle 0x{:016X} (lease={})",
                        id, model_key, own
                    ));
                    (id, own, ep)
                };
                outbound_packets.push(Packet::VehicleClaimAck {
                    client_temp_id: temp_id,
                    canonical_net_id: net_id,
                    owner_is_joiner,
                    lease_epoch: epoch,
                });
            }
        }

        // B. Joiner handles VehicleClaimAck from Host (upgrades temp_id -> canonical_net_id in place!)
        if role == Role::Join {
            for (temp_id, canonical_id, owner_is_joiner, epoch) in inbound.claim_acks {
                // If Host already sent a batch entry for canonical_id while our temp_id was pending, merge them!
                let dup_idx = self
                    .vehicles
                    .iter()
                    .position(|v| v.net_id == canonical_id && v.net_id != temp_id);
                if let Some(temp_pos) = self.vehicles.iter().position(|v| v.net_id == temp_id) {
                    if let Some(d_idx) = dup_idx {
                        let dup_ent = self.vehicles[d_idx].entity;
                        let my_ent = self.vehicles[temp_pos].entity;
                        if dup_ent.is_valid()
                            && dup_ent != my_ent
                            && natives.does_entity_exist(dup_ent)
                        {
                            natives.delete_vehicle(dup_ent);
                        }
                        let mut b = self.vehicles[d_idx].blip;
                        if b != 0 {
                            natives.remove_blip(&mut b);
                        }
                        self.vehicles.remove(d_idx);
                    }
                    if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == temp_id) {
                        v.net_id = canonical_id;
                        v.state.net_id = canonical_id;
                        v.owner_is_joiner = owner_is_joiner;
                        v.lease_epoch = epoch;
                        v.state.owner_is_joiner = owner_is_joiner;
                        v.state.lease_epoch = epoch;
                        if self.prev_driven_veh_id == Some(temp_id) {
                            self.prev_driven_veh_id = Some(canonical_id);
                        }
                        events.push(format!(
                            "Vehicle claim confirmed by Host: temp 0x{:08X} -> net_id={} (lease={}, epoch={})",
                            temp_id, canonical_id, owner_is_joiner, epoch
                        ));
                    }
                }
            }
        }

        // C. VehicleLeaseUpdate (Joiner -> Host request, or Host -> Joiner authoritative grant/revoke)
        for (net_id, req_driver, seat, pkt_owner_joiner, pkt_epoch) in inbound.lease_updates {
            if role == Role::Host {
                if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == net_id) {
                    let host_drives = v.entity.is_valid() && v.entity == host_driving_ent;
                    let (own, ep) = resolve_vehicle_lease(
                        host_drives,
                        v.owner_is_joiner,
                        v.lease_epoch,
                        req_driver,
                        seat,
                    );
                    v.owner_is_joiner = own;
                    v.lease_epoch = ep;
                    v.state.owner_is_joiner = own;
                    v.state.lease_epoch = ep;
                    v.is_player_touched = true;
                    v.last_seen_frame = frames_run;
                    outbound_packets.push(Packet::VehicleLeaseUpdate {
                        net_id,
                        request_driver: false,
                        seat_index: seat,
                        owner_is_joiner: own,
                        lease_epoch: ep,
                    });
                }
            } else if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == net_id) {
                if pkt_epoch.wrapping_sub(v.lease_epoch) as i16 >= 0 {
                    v.owner_is_joiner = pkt_owner_joiner;
                    v.lease_epoch = pkt_epoch;
                    v.state.owner_is_joiner = pkt_owner_joiner;
                    v.state.lease_epoch = pkt_epoch;
                    if !pkt_owner_joiner {
                        v.playout.clear();
                    }
                }
            }
        }

        // D. High-rate single VehicleState updates (60 Hz from active driver)
        for (recv_ms, mut vs) in inbound.vehicle_states {
            if let Some(orig_id) = rules::receiver_owned_vehicle_id(vs.net_id) {
                vs.net_id = orig_id;
            }
            if vs.net_id < VEH_ID_FIRST || vs.model_key == 0 || !is_valid_pos(vs.pos) {
                continue;
            }
            self.ingest_remote_vehicle_state(
                role,
                frames_run,
                recv_ms,
                vs,
                host_driving_ent,
                true,
                natives,
            );
        }

        // E. 15 Hz Host -> Joiner VehicleRegistryBatch
        if role == Role::Join {
            for (recv_ms, _seq, batch) in inbound.vehicle_batches {
                for vs in batch {
                    if vs.net_id >= VEH_ID_FIRST && vs.model_key != 0 && is_valid_pos(vs.pos) {
                        self.ingest_remote_vehicle_state(
                            role,
                            frames_run,
                            recv_ms,
                            vs,
                            Entity::NONE,
                            false,
                            natives,
                        );
                    }
                }
            }
            for (_recv_ms, _seq, peds) in inbound.ped_batches {
                self.ingest_host_ped_batch(frames_run, peds, natives);
            }
        }

        // F. Inbound WorldState (Joiner receives Host clock, weather, wanted stars)
        if role == Role::Join {
            for ws in inbound.world_states {
                self.host_wanted_stars = ws.wanted_stars.min(6);
                self.host_max_wanted = ws.max_wanted_stars.clamp(1, 6);
                self.host_wanted_seq = ws.wanted_seq;
                if ws.weather_hash != 0 {
                    self.last_weather = (ws.weather_hash, ws.weather_next_hash, ws.weather_blend);
                }
                let valid_clock = ws.hour < 24 && ws.minute < 60 && ws.second < 60;
                if valid_clock {
                    let cur_clock = natives.get_clock_hms();
                    let diff = rules::clock_diff_secs(cur_clock, (ws.hour, ws.minute, ws.second));
                    if diff.abs() > CLOCK_TOLERANCE_SECS {
                        natives.set_clock_time(ws.hour, ws.minute, ws.second);
                        if !self.clock_synced_once || diff.abs() > 600 {
                            events.push(format!(
                                "Synced world clock to Host {:02}:{:02}:{:02}",
                                ws.hour, ws.minute, ws.second
                            ));
                        }
                        self.clock_synced_once = true;
                    }
                }
            }
        }

        // G. Inbound WorldEvent (Host receives Joiner CrimeReport & EntityDamage)
        if role == Role::Host {
            for ev in inbound.world_events {
                match ev {
                    WorldEvent::CrimeReport { wanted_stars, .. } => {
                        if let Some((new_stars, next_seq)) = resolve_host_wanted_from_crime(
                            self.host_wanted_stars,
                            self.host_max_wanted,
                            wanted_stars,
                            self.host_wanted_seq,
                        ) {
                            self.host_wanted_stars = new_stars;
                            self.host_wanted_seq = next_seq;
                            if local_me.is_valid() {
                                natives.set_ped_wanted_level(local_me, new_stars);
                            }
                            self.world_state_dirty = true;
                            events.push(format!(
                                "Joiner crime escalated shared wanted level to {} star(s)!",
                                new_stars
                            ));
                        }
                    }
                    WorldEvent::EntityDamage {
                        is_vehicle,
                        net_id,
                        new_health,
                        fatal,
                    } => {
                        if is_vehicle {
                            if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == net_id) {
                                if v.entity.is_valid() && natives.does_entity_exist(v.entity) {
                                    let target_hp = if fatal { 0 } else { new_health as i32 };
                                    natives.set_entity_health(v.entity, target_hp);
                                }
                            }
                        } else if let Some(p) = self.peds.iter_mut().find(|p| p.net_id == net_id) {
                            if p.entity.is_valid() && natives.does_entity_exist(p.entity) {
                                let target_hp = if fatal { 0 } else { new_health as i32 };
                                natives.set_entity_health(p.entity, target_hp);
                            }
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn ingest_remote_vehicle_state(
        &mut self,
        role: Role,
        frames_run: u64,
        recv_ms: u64,
        vs: VehicleState,
        host_driving_ent: Entity,
        high_rate: bool,
        natives: &NativeTable,
    ) {
        let local_is_host = role == Role::Host;
        if let Some(v) = self.vehicles.iter_mut().find(|v| {
            v.net_id == vs.net_id
                || (local_is_host && (vs.net_id & VEH_ID_TEMP_MASK) != 0 && v.claimed_temp_id == vs.net_id)
        }) {
            let mut vs = vs;
            vs.net_id = v.net_id;
            let host_drives_local =
                local_is_host && v.entity.is_valid() && v.entity == host_driving_ent;
            // Implicitly grant lease on Host if Joiner started driving an unoccupied synced car!
            if local_is_host
                && !host_drives_local
                && !v.owner_is_joiner
                && vs.owner_is_joiner
                && vs.occupied
                && vs.seat_index == -1
            {
                v.owner_is_joiner = true;
                v.lease_epoch = vs.lease_epoch.max(v.lease_epoch.wrapping_add(1));
            }
            if accepts_vehicle_authority(
                local_is_host,
                host_drives_local,
                v.owner_is_joiner,
                v.lease_epoch,
                vs.owner_is_joiner,
                vs.lease_epoch,
            ) {
                if !local_is_host {
                    v.owner_is_joiner = vs.owner_is_joiner;
                    v.lease_epoch = vs.lease_epoch;
                }
                v.model_key = vs.model_key;
                v.is_personal_remote |= (vs.veh_flags & VEH_FLAG_PERSONAL) != 0;
                v.last_seen_frame = frames_run;
                v.state = vs.clone();
                if high_rate || vs.occupied {
                    v.playout.push(recv_ms, vs);
                }
            }
            return;
        }

        // Brand-new vehicle from Host (or legacy/unclaimed Joiner vehicle on Host)
        if !local_is_host || (vs.net_id & VEH_ID_TEMP_MASK) == 0 {
            self.make_room_for_vehicle(natives, host_driving_ent);
            let mut jb = VehicleJitterBuffer::adaptive();
            if high_rate || vs.occupied {
                jb.push(recv_ms, vs.clone());
            }
            self.vehicles.push(SyncedVehicle {
                net_id: vs.net_id,
                claimed_temp_id: 0,
                entity: Entity::NONE,
                model_key: vs.model_key,
                owner_is_joiner: vs.owner_is_joiner,
                lease_epoch: vs.lease_epoch,
                is_personal_local: false,
                is_personal_remote: (vs.veh_flags & VEH_FLAG_PERSONAL) != 0,
                is_player_touched: vs.occupied,
                state: vs,
                playout: jb,
                blip: 0,
                spawn_cooldown: 0,
                last_seen_frame: frames_run,
                last_claim_sent_frame: 0,
                last_reported_health: 1000,
            });
        }
    }

    fn ingest_host_ped_batch(
        &mut self,
        frames_run: u64,
        batch: Vec<NetPedState>,
        natives: &NativeTable,
    ) {
        for ps in batch {
            if ps.net_id == 0 || ps.model_key == 0 || !is_valid_pos(ps.pos) {
                continue;
            }
            if let Some(p) = self.peds.iter_mut().find(|p| p.net_id == ps.net_id) {
                p.model_key = ps.model_key;
                p.state = ps;
                p.last_seen_frame = frames_run;
                continue;
            }
            if self.peds.len() >= MAX_SYNCED_PEDS {
                if let Some((evict_idx, _)) = self
                    .peds
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, p)| p.last_seen_frame)
                {
                    let old = self.peds.remove(evict_idx);
                    if old.entity.is_valid() && natives.does_entity_exist(old.entity) {
                        natives.delete_ped(old.entity);
                    }
                }
            }
            self.peds.push(SyncedPed {
                net_id: ps.net_id,
                entity: Entity::NONE,
                model_key: ps.model_key,
                last_reported_health: ps.health,
                state: ps,
                spawn_cooldown: 0,
                last_seen_frame: frames_run,
                last_task_frame: 0,
                last_task_target: None,
                last_moving: false,
                last_blend: 0.0,
                last_weapon: 0,
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_wanted_weather_clock(
        &mut self,
        role: Role,
        peer_connected: bool,
        frames_run: u64,
        local_me: Entity,
        local_pos: [f32; 3],
        local_clock: (u8, u8, u8),
        natives: &NativeTable,
        outbound_packets: &mut Vec<Packet>,
        events: &mut Vec<String>,
    ) -> WorldState {
        if role == Role::Host {
            if local_me.is_valid() && frames_run % 6 == 0 {
                let cur_stars = natives.get_ped_wanted_level(local_me);
                let max_stars = natives.get_max_wanted_level().clamp(1, 6);
                if cur_stars != self.host_wanted_stars || max_stars != self.host_max_wanted {
                    self.host_wanted_stars = cur_stars;
                    self.host_max_wanted = max_stars;
                    self.host_wanted_seq = self.host_wanted_seq.wrapping_add(1);
                    self.world_state_dirty = true;
                    events.push(format!(
                        "Host wanted level -> {} star(s) (syncing to Joiner)",
                        cur_stars
                    ));
                }
                if frames_run % 30 == 0 {
                    let w = natives.get_weather_state();
                    if w.0 != 0
                        && (w.0 != self.last_weather.0
                            || w.1 != self.last_weather.1
                            || (w.2 - self.last_weather.2).abs() > 0.20)
                    {
                        self.last_weather = w;
                        self.world_state_dirty = true;
                    }
                }
            }
            let ws = WorldState {
                hour: local_clock.0,
                minute: local_clock.1,
                second: local_clock.2,
                weather_hash: self.last_weather.0,
                weather_next_hash: self.last_weather.1,
                weather_blend: self.last_weather.2,
                wanted_stars: self.host_wanted_stars,
                max_wanted_stars: self.host_max_wanted,
                wanted_seq: self.host_wanted_seq,
            };
            if peer_connected && self.world_state_dirty {
                self.world_state_dirty = false;
                outbound_packets.push(Packet::WorldState(ws.clone()));
            }
            ws
        } else {
            if peer_connected && local_me.is_valid() && frames_run % 10 == 0 {
                let local_stars = natives.get_ped_wanted_level(local_me);
                if self.host_wanted_seq != self.last_applied_wanted_seq {
                    self.last_applied_wanted_seq = self.host_wanted_seq;
                    natives.set_max_wanted_level(self.host_max_wanted);
                    if local_stars != self.host_wanted_stars {
                        natives.set_ped_wanted_level(local_me, self.host_wanted_stars);
                        events.push(format!(
                            "Synced wanted stars from Host -> {} star(s)",
                            self.host_wanted_stars
                        ));
                    }
                } else if local_stars > self.host_wanted_stars
                    && frames_run.saturating_sub(self.last_crime_report_frame) >= 30
                {
                    // Joiner committed a local crime! Report upward heat to Host for priority resolution.
                    self.last_crime_report_frame = frames_run;
                    outbound_packets.push(Packet::WorldEvent(WorldEvent::CrimeReport {
                        wanted_stars: local_stars,
                        pos: local_pos,
                    }));
                } else if local_stars != self.host_wanted_stars {
                    // Keep Joiner locked to Host's canonical wanted stars (prevents independent decay/desync)
                    natives.set_ped_wanted_level(local_me, self.host_wanted_stars);
                }

                if frames_run % 45 == 0 && self.last_weather.0 != 0 {
                    let cur_w = natives.get_weather_state();
                    if cur_w.0 != self.last_weather.0
                        || cur_w.1 != self.last_weather.1
                        || (cur_w.2 - self.last_weather.2).abs() > 0.25
                    {
                        natives.set_weather_state(
                            self.last_weather.0,
                            self.last_weather.1,
                            self.last_weather.2,
                        );
                    }
                }
            }
            WorldState {
                hour: local_clock.0,
                minute: local_clock.1,
                second: local_clock.2,
                weather_hash: self.last_weather.0,
                weather_next_hash: self.last_weather.1,
                weather_blend: self.last_weather.2,
                wanted_stars: self.host_wanted_stars,
                max_wanted_stars: self.host_max_wanted,
                wanted_seq: self.host_wanted_seq,
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn capture_local_vehicles(
        &mut self,
        role: Role,
        peer_connected: bool,
        frames_run: u64,
        capture_ms: u64,
        dt: f32,
        local_me: Entity,
        local_pos: [f32; 3],
        local_vel: [f32; 3],
        my_personal_veh: Entity,
        natives: &NativeTable,
        outbound_packets: &mut Vec<Packet>,
        _events: &mut Vec<String>,
    ) -> Option<VehicleState> {
        // Ensure local personal vehicle and `GET_PLAYERS_LAST_VEHICLE` stay registered even after exit!
        if my_personal_veh.is_valid() && natives.does_entity_exist(my_personal_veh) {
            self.ensure_local_vehicle_registered(
                role,
                frames_run,
                my_personal_veh,
                true,
                natives,
                outbound_packets,
            );
        }
        if role == Role::Host {
            let last_v = natives.get_players_last_vehicle();
            if last_v.is_valid() && natives.does_entity_exist(last_v) {
                if let Some(vp) = natives.get_entity_coords(last_v) {
                    if dist3(vp.to_arr(), local_pos) < 140.0 {
                        self.ensure_local_vehicle_registered(
                            role,
                            frames_run,
                            last_v,
                            last_v == my_personal_veh,
                            natives,
                            outbound_packets,
                        );
                    }
                }
            }
        }

        let in_veh = local_me.is_valid() && natives.is_ped_in_any_vehicle(local_me);
        if !in_veh {
            // If Joiner just stepped out of a car it held the driver lease on, release lease back to Host!
            if let Some(prev_id) = self.prev_driven_veh_id.take() {
                self.prev_driven_heading = None;
                if role == Role::Join && peer_connected && (prev_id & VEH_ID_TEMP_MASK) == 0 {
                    if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == prev_id) {
                        if v.owner_is_joiner {
                            v.owner_is_joiner = false;
                            outbound_packets.push(Packet::VehicleLeaseUpdate {
                                net_id: prev_id,
                                request_driver: false,
                                seat_index: SEAT_NONE,
                                owner_is_joiner: false,
                                lease_epoch: v.lease_epoch,
                            });
                        }
                    }
                }
            }
            return None;
        }

        let veh = natives.get_vehicle_ped_is_using(local_me);
        if !veh.is_valid() || !natives.does_entity_exist(veh) {
            return None;
        }

        let mut seat: i8 = -1;
        for s in -1..=6 {
            if natives.get_ped_in_vehicle_seat(veh, s) == local_me {
                seat = s as i8;
                break;
            }
        }

        let idx = self.ensure_local_vehicle_registered(
            role,
            frames_run,
            veh,
            veh == my_personal_veh,
            natives,
            outbound_packets,
        )?;

        let vpos = natives
            .get_entity_coords(veh)
            .map(|v| v.to_arr())
            .unwrap_or(local_pos);
        let vhead = natives.get_entity_heading(veh);
        let vrot = natives
            .get_entity_rotation(veh)
            .map(|r| r.to_arr())
            .unwrap_or([0.0, 0.0, vhead]);
        let vspeed = natives.get_entity_speed(veh);
        let vmodel = natives.get_entity_model(veh);
        let vhp = natives.get_entity_health(veh).clamp(0, u16::MAX as i32) as u16;
        let steer_est = self
            .prev_driven_heading
            .map(|ph| {
                let dh = (vhead - ph + PI).rem_euclid(TAU) - PI;
                ((dh / dt) * 0.45).clamp(-1.0, 1.0)
            })
            .unwrap_or(0.0);
        self.prev_driven_heading = Some(vhead);

        let mut vflags = VEH_FLAG_ENGINE_ON;
        if natives.is_vehicle_siren_on(veh) {
            vflags |= VEH_FLAG_SIREN_ON;
        }
        if natives.is_entity_dead(veh) {
            vflags |= VEH_FLAG_DEAD;
        }
        if veh == my_personal_veh {
            vflags |= VEH_FLAG_PERSONAL;
        }

        let v_entry = &mut self.vehicles[idx];
        v_entry.is_player_touched = true;
        v_entry.last_seen_frame = frames_run;

        if role == Role::Host {
            // Host priority: if Host sits in seat -1, Host immediately reclaims driver ownership!
            if seat == -1 && v_entry.owner_is_joiner {
                v_entry.owner_is_joiner = false;
                v_entry.lease_epoch = v_entry.lease_epoch.wrapping_add(1);
                if peer_connected {
                    outbound_packets.push(Packet::VehicleLeaseUpdate {
                        net_id: v_entry.net_id,
                        request_driver: false,
                        seat_index: -1,
                        owner_is_joiner: false,
                        lease_epoch: v_entry.lease_epoch,
                    });
                }
            }
        } else if peer_connected {
            if (v_entry.net_id & VEH_ID_TEMP_MASK) != 0 {
                // Retry claim periodically until Host answers with VehicleClaimAck
                if frames_run.saturating_sub(v_entry.last_claim_sent_frame) >= 45 {
                    v_entry.last_claim_sent_frame = frames_run;
                    outbound_packets.push(Packet::VehicleClaimRequest {
                        client_temp_id: v_entry.net_id,
                        model_key: vmodel,
                        pos: vpos,
                        rot: vrot,
                        heading: vhead,
                        seat_index: seat,
                        is_personal: veh == my_personal_veh,
                    });
                }
            } else if seat == -1 && !v_entry.owner_is_joiner && self.prev_driven_veh_id != Some(v_entry.net_id) {
                // Ask Host for Driver Lease on this existing synced vehicle!
                outbound_packets.push(Packet::VehicleLeaseUpdate {
                    net_id: v_entry.net_id,
                    request_driver: true,
                    seat_index: -1,
                    owner_is_joiner: true,
                    lease_epoch: v_entry.lease_epoch,
                });
            }
        }

        self.prev_driven_veh_id = Some(v_entry.net_id);

        let st = VehicleState {
            seq: frames_run as u32,
            tick_ms: capture_ms as u32,
            net_id: v_entry.net_id,
            owner_is_joiner: v_entry.owner_is_joiner,
            lease_epoch: v_entry.lease_epoch,
            model_key: vmodel,
            pos: vpos,
            vel: local_vel,
            rot: vrot,
            heading: vhead,
            speed: vspeed,
            steer: steer_est,
            seat_index: seat,
            occupied: true,
            veh_flags: vflags,
            health: vhp,
        };
        if role == Role::Host && !v_entry.owner_is_joiner
            || role == Role::Join && v_entry.owner_is_joiner
        {
            v_entry.state = st.clone();
        }
        Some(st)
    }

    fn ensure_local_vehicle_registered(
        &mut self,
        role: Role,
        frames_run: u64,
        veh: Entity,
        is_personal: bool,
        natives: &NativeTable,
        outbound_packets: &mut Vec<Packet>,
    ) -> Option<usize> {
        if let Some(idx) = self.vehicles.iter().position(|v| v.entity == veh) {
            self.vehicles[idx].is_personal_local |= is_personal;
            self.vehicles[idx].last_seen_frame = frames_run;
            return Some(idx);
        }
        let mkey = natives.get_entity_model(veh);
        if mkey == 0 {
            return None;
        }
        let pos = natives.get_entity_coords(veh)?.to_arr();
        let heading = natives.get_entity_heading(veh);
        let rot = natives
            .get_entity_rotation(veh)
            .map(|r| r.to_arr())
            .unwrap_or([0.0, 0.0, heading]);
        self.make_room_for_vehicle(natives, veh);

        let (net_id, owner_is_joiner, epoch) = if role == Role::Host {
            (self.alloc_host_veh_id(), false, 1u16)
        } else {
            let tid = self.alloc_join_temp_id();
            outbound_packets.push(Packet::VehicleClaimRequest {
                client_temp_id: tid,
                model_key: mkey,
                pos,
                rot,
                heading,
                seat_index: -1,
                is_personal,
            });
            (tid, true, 0u16)
        };

        natives.set_entity_as_mission_entity(veh);
        let st = VehicleState {
            seq: frames_run as u32,
            tick_ms: 0,
            net_id,
            owner_is_joiner,
            lease_epoch: epoch,
            model_key: mkey,
            pos,
            vel: [0.0, 0.0, 0.0],
            rot,
            heading,
            speed: natives.get_entity_speed(veh),
            steer: 0.0,
            seat_index: SEAT_NONE,
            occupied: false,
            veh_flags: VEH_FLAG_ENGINE_ON | if is_personal { VEH_FLAG_PERSONAL } else { 0 },
            health: natives.get_entity_health(veh).clamp(0, u16::MAX as i32) as u16,
        };
        self.vehicles.push(SyncedVehicle {
            net_id,
            claimed_temp_id: if (net_id & VEH_ID_TEMP_MASK) != 0 { net_id } else { 0 },
            entity: veh,
            model_key: mkey,
            owner_is_joiner,
            lease_epoch: epoch,
            is_personal_local: is_personal,
            is_personal_remote: false,
            is_player_touched: is_personal,
            state: st,
            playout: VehicleJitterBuffer::adaptive(),
            blip: 0,
            spawn_cooldown: 0,
            last_seen_frame: frames_run,
            last_claim_sent_frame: frames_run,
            last_reported_health: 1000,
        });
        Some(self.vehicles.len() - 1)
    }

    fn make_room_for_vehicle(&mut self, natives: &NativeTable, protect: Entity) {
        if self.vehicles.len() < MAX_SYNCED_VEHICLES {
            return;
        }
        // Evict oldest ambient (non-personal, non-occupied) vehicle first!
        let candidate = self
            .vehicles
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                !v.is_personal_local
                    && !v.is_personal_remote
                    && !v.state.occupied
                    && v.entity != protect
            })
            .min_by_key(|(_, v)| (v.is_player_touched, v.last_seen_frame))
            .map(|(i, _)| i);
        if let Some(idx) = candidate {
            let mut old = self.vehicles.remove(idx);
            if old.blip != 0 {
                natives.remove_blip(&mut old.blip);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn host_scan_aoi(
        &mut self,
        frames_run: u64,
        local_me: Entity,
        local_pos: [f32; 3],
        p2_ped: Entity,
        remote_pos: Option<[f32; 3]>,
        saved_story_ped: Entity,
        borrowed_npc_ped: Entity,
        natives: &NativeTable,
    ) {
        let anchors: [&[f32; 3]; 2] = [
            &local_pos,
            remote_pos
                .as_ref()
                .filter(|p| is_valid_pos(**p))
                .unwrap_or(&local_pos),
        ];

        // 3 staggered spatial probes per frame -> full ring swept 5x per second with near-zero CPU cost!
        for _ in 0..3 {
            let anchor = anchors[self.ring_cursor % 2];
            let (ox, oy) = AOI_RING_OFFSETS[(self.ring_cursor / 2) % AOI_RING_OFFSETS.len()];
            self.ring_cursor = self.ring_cursor.wrapping_add(1);
            let probe = Vec3 {
                x: anchor[0] + ox,
                y: anchor[1] + oy,
                z: anchor[2],
                _w: 0.0,
            };

            // 1. Discover nearby ambient/police vehicle
            if self.vehicles.len() < MAX_SYNCED_VEHICLES {
                let cv = natives.get_closest_vehicle(probe, 25.0, 70);
                if cv.is_valid()
                    && !self.is_tracked_vehicle(cv)
                    && natives.does_entity_exist(cv)
                    && !natives.is_entity_dead(cv)
                {
                    if let Some(vp) = natives.get_entity_coords(cv) {
                        let pos = vp.to_arr();
                        if min_dist_to_players(pos, local_pos, remote_pos) <= AOI_SCAN_RADIUS_M {
                            let mkey = natives.get_entity_model(cv);
                            if mkey != 0 {
                                let id = self.alloc_host_veh_id();
                                let h = natives.get_entity_heading(cv);
                                let rot = natives
                                    .get_entity_rotation(cv)
                                    .map(|r| r.to_arr())
                                    .unwrap_or([0.0, 0.0, h]);
                                let st = VehicleState {
                                    seq: frames_run as u32,
                                    tick_ms: 0,
                                    net_id: id,
                                    owner_is_joiner: false,
                                    lease_epoch: 1,
                                    model_key: mkey,
                                    pos,
                                    vel: [0.0, 0.0, 0.0],
                                    rot,
                                    heading: h,
                                    speed: natives.get_entity_speed(cv),
                                    steer: 0.0,
                                    seat_index: SEAT_NONE,
                                    occupied: natives.get_ped_in_vehicle_seat(cv, -1).is_valid(),
                                    veh_flags: VEH_FLAG_ENGINE_ON,
                                    health: natives.get_entity_health(cv).clamp(0, 65535) as u16,
                                };
                                self.vehicles.push(SyncedVehicle {
                                    net_id: id,
                                    claimed_temp_id: 0,
                                    entity: cv,
                                    model_key: mkey,
                                    owner_is_joiner: false,
                                    lease_epoch: 1,
                                    is_personal_local: false,
                                    is_personal_remote: false,
                                    is_player_touched: false,
                                    state: st,
                                    playout: VehicleJitterBuffer::adaptive(),
                                    blip: 0,
                                    spawn_cooldown: 0,
                                    last_seen_frame: frames_run,
                                    last_claim_sent_frame: 0,
                                    last_reported_health: 1000,
                                });
                            }
                        }
                    }
                }
            }

            // 2. Discover nearby pedestrian / police officer
            if self.peds.len() < MAX_SYNCED_PEDS {
                let cp = natives.get_closest_ped(probe, 22.0);
                self.try_register_host_ped(
                    frames_run,
                    cp,
                    local_me,
                    local_pos,
                    p2_ped,
                    remote_pos,
                    saved_story_ped,
                    borrowed_npc_ped,
                    natives,
                );
            }
        }

        // Also register drivers of synced ambient/police vehicles so Joiner sees drivers inside traffic cars!
        if frames_run % 12 == 0 {
            let veh_ents: Vec<Entity> = self
                .vehicles
                .iter()
                .filter(|v| v.entity.is_valid() && !v.owner_is_joiner)
                .map(|v| v.entity)
                .collect();
            for ve in veh_ents {
                if self.peds.len() >= MAX_SYNCED_PEDS {
                    break;
                }
                let drv = natives.get_ped_in_vehicle_seat(ve, -1);
                self.try_register_host_ped(
                    frames_run,
                    drv,
                    local_me,
                    local_pos,
                    p2_ped,
                    remote_pos,
                    saved_story_ped,
                    borrowed_npc_ped,
                    natives,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn try_register_host_ped(
        &mut self,
        frames_run: u64,
        ped: Entity,
        local_me: Entity,
        local_pos: [f32; 3],
        p2_ped: Entity,
        remote_pos: Option<[f32; 3]>,
        saved_story_ped: Entity,
        borrowed_npc_ped: Entity,
        natives: &NativeTable,
    ) {
        if !ped.is_valid()
            || ped == local_me
            || ped == p2_ped
            || ped == saved_story_ped
            || ped == borrowed_npc_ped
            || self.is_tracked_ped(ped)
            || !natives.does_entity_exist(ped)
            || natives.is_ped_dead_or_dying(ped)
        {
            return;
        }
        let Some(pp) = natives.get_entity_coords(ped) else {
            return;
        };
        let pos = pp.to_arr();
        if min_dist_to_players(pos, local_pos, remote_pos) > AOI_SCAN_RADIUS_M {
            return;
        }
        let mkey = natives.get_entity_model(ped);
        if mkey == 0 {
            return;
        }
        let id = self.alloc_host_ped_id();
        let st = NetPedState {
            net_id: id,
            model_key: mkey,
            pos,
            vel: [0.0, 0.0, 0.0],
            heading: natives.get_entity_heading(ped),
            speed: natives.get_entity_speed(ped),
            health: natives.get_entity_health(ped).clamp(0, 65535) as u16,
            weapon_hash: natives.get_current_ped_weapon(ped),
            ped_flags: 0,
            veh_net_id: 0,
            seat_index: SEAT_NONE,
        };
        self.peds.push(SyncedPed {
            net_id: id,
            entity: ped,
            model_key: mkey,
            last_reported_health: st.health,
            state: st,
            spawn_cooldown: 0,
            last_seen_frame: frames_run,
            last_task_frame: 0,
            last_task_target: None,
            last_moving: false,
            last_blend: 0.0,
            last_weapon: 0,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn joiner_cull_stray_ambient(
        &self,
        local_me: Entity,
        local_pos: [f32; 3],
        p2_ped: Entity,
        saved_story_ped: Entity,
        borrowed_npc_ped: Entity,
        my_personal_veh: Entity,
        natives: &NativeTable,
    ) {
        let probe = Vec3::from_arr(local_pos);
        let local_veh = if natives.is_ped_in_any_vehicle(local_me) {
            natives.get_vehicle_ped_is_using(local_me)
        } else {
            Entity::NONE
        };
        let sv = natives.get_closest_vehicle(probe, 38.0, 70);
        if sv.is_valid()
            && sv != local_veh
            && sv != my_personal_veh
            && !self.is_tracked_vehicle(sv)
            && natives.does_entity_exist(sv)
        {
            natives.delete_vehicle(sv);
        }
        let sp = natives.get_closest_ped(probe, 32.0);
        if sp.is_valid()
            && sp != local_me
            && sp != p2_ped
            && sp != saved_story_ped
            && sp != borrowed_npc_ped
            && !self.is_tracked_ped(sp)
            && crate::wardrobe::detect_story_char(natives, sp) == 0
            && natives.does_entity_exist(sp)
        {
            natives.delete_ped(sp);
        }
    }

    fn tick_spawners(
        &mut self,
        role: Role,
        _frames_run: u64,
        natives: &NativeTable,
        spawn_ctx: &mut SpawnContext,
        events: &mut Vec<String>,
    ) {
        // 1. Advance active vehicle spawners & start queued vehicle spawns
        for slot in &mut self.veh_spawners {
            if slot.job.is_busy() {
                match slot.job.tick(spawn_ctx, natives) {
                    SpawnOutcome::Pending => {}
                    SpawnOutcome::Ready(veh, _actual_key) => {
                        let tid = slot.target_net_id;
                        slot.target_net_id = 0;
                        if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == tid) {
                            natives.setup_vehicle(veh);
                            natives.set_entity_coords_no_offset(veh, Vec3::from_arr(v.state.pos));
                            natives.set_entity_rotation(veh, Vec3::from_arr(v.state.rot), true);
                            v.entity = veh;
                            v.last_reported_health =
                                natives.get_entity_health(veh).clamp(0, 65535) as u16;
                            if v.is_personal_remote || v.is_player_touched {
                                attach_veh_blip(natives, &mut v.blip, veh, Vec3::from_arr(v.state.pos));
                                events.push(format!(
                                    "Synced vehicle net_id={} visible in world! (model=0x{:016X})",
                                    v.net_id, slot.requested_model
                                ));
                            }
                        } else {
                            natives.delete_vehicle(veh);
                        }
                    }
                    SpawnOutcome::Failed(_) => {
                        let tid = slot.target_net_id;
                        slot.target_net_id = 0;
                        if let Some(v) = self.vehicles.iter_mut().find(|v| v.net_id == tid) {
                            v.spawn_cooldown = 150;
                        }
                    }
                }
            }
        }

        for slot_idx in 0..self.veh_spawners.len() {
            if self.veh_spawners[slot_idx].job.is_busy() {
                continue;
            }
            let busy_ids = [
                self.veh_spawners[0].target_net_id,
                self.veh_spawners[1].target_net_id,
            ];
            // Prioritize occupied / personal vehicles over ambient street traffic!
            let next_veh = self
                .vehicles
                .iter()
                .filter(|v| {
                    !v.entity.is_valid()
                        && v.spawn_cooldown == 0
                        && v.model_key != 0
                        && is_valid_pos(v.state.pos)
                        && !busy_ids.contains(&v.net_id)
                        && (role == Role::Join || v.owner_is_joiner)
                })
                .max_by_key(|v| (v.state.occupied, v.is_personal_remote, v.is_player_touched))
                .map(|v| (v.net_id, v.model_key, v.state.pos, v.state.heading));

            if let Some((nid, mkey, pos, heading)) = next_veh {
                self.veh_spawners[slot_idx].target_net_id = nid;
                self.veh_spawners[slot_idx].requested_model = mkey;
                self.veh_spawners[slot_idx].job.start(
                    natives,
                    SpawnKind::Vehicle,
                    mkey,
                    model_key(DEFAULT_P2_VEHICLE_MODEL),
                    Vec3::from_arr(pos),
                    heading,
                );
            }
        }

        // 2. Advance active ped spawners & start queued world ped spawns (Joiner mirrors Host peds!)
        if role == Role::Join {
            for slot in &mut self.ped_spawners {
                if slot.job.is_busy() {
                    match slot.job.tick(spawn_ctx, natives) {
                        SpawnOutcome::Pending => {}
                        SpawnOutcome::Ready(ped, _actual_key) => {
                            let tid = slot.target_net_id;
                            slot.target_net_id = 0;
                            if let Some(p) = self.peds.iter_mut().find(|p| p.net_id == tid) {
                                natives.set_entity_visible(ped, true);
                                natives.reset_entity_alpha(ped);
                                natives.set_entity_as_mission_entity(ped);
                                // World peds are NOT invincible so Joiner can fight/shoot cops & NPCs!
                                natives.set_entity_invincible(ped, false);
                                natives.set_entity_coords_no_offset(ped, Vec3::from_arr(p.state.pos));
                                natives.set_entity_heading(ped, p.state.heading);
                                p.entity = ped;
                                p.last_reported_health =
                                    natives.get_entity_health(ped).clamp(0, 65535) as u16;
                            } else {
                                natives.delete_ped(ped);
                            }
                        }
                        SpawnOutcome::Failed(_) => {
                            let tid = slot.target_net_id;
                            slot.target_net_id = 0;
                            if let Some(p) = self.peds.iter_mut().find(|p| p.net_id == tid) {
                                p.spawn_cooldown = 180;
                            }
                        }
                    }
                }
            }

            for slot_idx in 0..self.ped_spawners.len() {
                if self.ped_spawners[slot_idx].job.is_busy() {
                    continue;
                }
                let busy_ids = [
                    self.ped_spawners[0].target_net_id,
                    self.ped_spawners[1].target_net_id,
                ];
                let next_ped = self
                    .peds
                    .iter()
                    .filter(|p| {
                        !p.entity.is_valid()
                            && p.spawn_cooldown == 0
                            && (p.state.ped_flags & PED_FLAG_DEAD) == 0
                            && p.model_key != 0
                            && is_valid_pos(p.state.pos)
                            && !busy_ids.contains(&p.net_id)
                    })
                    .max_by_key(|p| {
                        (
                            (p.state.ped_flags & PED_FLAG_COP) != 0,
                            (p.state.ped_flags & PED_FLAG_COMBAT) != 0,
                        )
                    })
                    .map(|p| (p.net_id, p.model_key, p.state.pos, p.state.heading));

                if let Some((nid, mkey, pos, heading)) = next_ped {
                    self.ped_spawners[slot_idx].target_net_id = nid;
                    self.ped_spawners[slot_idx].requested_model = mkey;
                    self.ped_spawners[slot_idx].job.start(
                        natives,
                        SpawnKind::Ped,
                        mkey,
                        model_key(DEFAULT_P2_PED_MODEL),
                        Vec3::from_arr(pos),
                        heading,
                    );
                }
            }
        }
    }

    fn apply_remote_vehicles(
        &mut self,
        role: Role,
        _frames_run: u64,
        local_me: Entity,
        _p2_ped: Entity,
        natives: &NativeTable,
        outbound_packets: &mut Vec<Packet>,
    ) {
        let now_ms = crate::remote::now_ms();
        let local_is_host = role == Role::Host;

        for v in &mut self.vehicles {
            if !v.entity.is_valid() || !natives.does_entity_exist(v.entity) {
                continue;
            }

            // Is this vehicle remotely authoritative right now?
            let remote_authoritative = if local_is_host {
                v.owner_is_joiner
            } else {
                !v.owner_is_joiner
            };
            let local_driving_it =
                local_me.is_valid() && natives.get_ped_in_vehicle_seat(v.entity, -1) == local_me;

            if remote_authoritative && !local_driving_it {
                let target = v.playout.sample(now_ms).unwrap_or_else(|| v.state.clone());
                if is_valid_pos(target.pos) {
                    apply_vehicle_physics(natives, v.entity, &target);
                }
                // Joiner detects if Joiner's bullets/explosions damaged a Host-owned vehicle!
                if !local_is_host {
                    let cur_hp = natives.get_entity_health(v.entity).clamp(0, 65535) as u16;
                    let dead = natives.is_entity_dead(v.entity);
                    if dead && v.last_reported_health > 0 {
                        v.last_reported_health = 0;
                        outbound_packets.push(Packet::WorldEvent(WorldEvent::EntityDamage {
                            is_vehicle: true,
                            net_id: v.net_id,
                            new_health: 0,
                            fatal: true,
                        }));
                    } else if cur_hp + 60 < v.last_reported_health {
                        v.last_reported_health = cur_hp;
                        outbound_packets.push(Packet::WorldEvent(WorldEvent::EntityDamage {
                            is_vehicle: true,
                            net_id: v.net_id,
                            new_health: cur_hp,
                            fatal: false,
                        }));
                    }
                }
            }

            if v.blip != 0 && natives.does_blip_exist(v.blip) {
                if let Some(c) = natives.get_entity_coords(v.entity) {
                    natives.blip_set_coords(v.blip, c);
                }
            }
        }
    }

    fn apply_mirrored_peds(
        &mut self,
        frames_run: u64,
        _local_me: Entity,
        natives: &NativeTable,
        outbound_packets: &mut Vec<Packet>,
    ) {
        for p in &mut self.peds {
            if !p.entity.is_valid() || !natives.does_entity_exist(p.entity) {
                continue;
            }
            let ps = &p.state;

            // Check if Joiner killed/damaged this mirrored ped locally -> report to Host!
            let local_dead = natives.is_ped_dead_or_dying(p.entity);
            let cur_hp = natives.get_entity_health(p.entity).clamp(0, 65535) as u16;
            if local_dead && p.last_reported_health > 0 {
                p.last_reported_health = 0;
                outbound_packets.push(Packet::WorldEvent(WorldEvent::EntityDamage {
                    is_vehicle: false,
                    net_id: p.net_id,
                    new_health: 0,
                    fatal: true,
                }));
                continue;
            } else if cur_hp + 25 < p.last_reported_health {
                p.last_reported_health = cur_hp;
                outbound_packets.push(Packet::WorldEvent(WorldEvent::EntityDamage {
                    is_vehicle: false,
                    net_id: p.net_id,
                    new_health: cur_hp,
                    fatal: false,
                }));
            }

            if (ps.ped_flags & PED_FLAG_DEAD) != 0 {
                if !local_dead {
                    natives.set_entity_health(p.entity, 0);
                }
                continue;
            }

            // If Host ped is seated in a synced vehicle, seat the mirror ped right inside that car!
            if (ps.ped_flags & PED_FLAG_IN_VEHICLE) != 0 && ps.veh_net_id != 0 {
                if let Some(car) = self
                    .vehicles
                    .iter()
                    .find(|v| v.net_id == ps.veh_net_id)
                    .map(|v| v.entity)
                    .filter(|e| e.is_valid() && natives.does_entity_exist(*e))
                {
                    let seat = ps.seat_index as i32;
                    if natives.get_ped_in_vehicle_seat(car, seat) != p.entity {
                        natives.set_ped_into_vehicle(p.entity, car, seat);
                    }
                    p.last_moving = false;
                    p.last_task_target = None;
                    continue;
                }
            } else if natives.is_ped_in_any_vehicle(p.entity) {
                natives.task_leave_any_vehicle(p.entity);
                p.last_task_target = None;
                continue;
            }

            let cur = natives
                .get_entity_coords(p.entity)
                .map(|v| v.to_arr())
                .unwrap_or(ps.pos);
            let dx = ps.pos[0] - cur[0];
            let dy = ps.pos[1] - cur[1];
            let dz = ps.pos[2] - cur[2];
            let dist_xy = (dx * dx + dy * dy).sqrt();
            let dist_3d = (dx * dx + dy * dy + dz * dz).sqrt();

            if dist_3d > 9.0 || dz.abs() > 3.0 {
                natives.clear_ped_tasks_immediately(p.entity);
                natives.set_entity_coords_no_offset(p.entity, Vec3::from_arr(ps.pos));
                natives.set_entity_heading(p.entity, ps.heading);
                p.last_moving = false;
                p.last_task_target = None;
            } else if ps.speed > 0.25 || dist_xy > 0.45 {
                let blend = if (ps.ped_flags & PED_FLAG_SPRINTING) != 0 || ps.speed > 4.2 || dist_xy > 2.5 {
                    3.0
                } else if ps.speed > 2.0 {
                    2.0
                } else {
                    1.0
                };
                let (dir_x, dir_y) = if dist_xy > 0.08 {
                    (dx / dist_xy, dy / dist_xy)
                } else {
                    (-ps.heading.sin(), ps.heading.cos())
                };
                let lookahead = [ps.pos[0] + dir_x * 1.5, ps.pos[1] + dir_y * 1.5, ps.pos[2]];
                let shifted = p
                    .last_task_target
                    .map(|prev| dist3(prev, lookahead) > 0.6)
                    .unwrap_or(true);
                if !p.last_moving
                    || (blend - p.last_blend).abs() > 0.4
                    || (shifted && frames_run.saturating_sub(p.last_task_frame) >= 10)
                {
                    p.last_task_frame = frames_run;
                    p.last_task_target = Some(lookahead);
                    p.last_moving = true;
                    p.last_blend = blend;
                    natives.task_go_straight_to_coord(
                        p.entity,
                        Vec3::from_arr(lookahead),
                        blend,
                        ps.heading,
                    );
                }
            } else {
                if p.last_moving {
                    natives.clear_ped_tasks_immediately(p.entity);
                    p.last_moving = false;
                    p.last_task_target = None;
                }
                let cur_h = natives.get_entity_heading(p.entity);
                natives.set_entity_heading(p.entity, lerp_angle_rad(cur_h, ps.heading, 0.25));
            }

            if ps.weapon_hash != 0 && ps.weapon_hash != p.last_weapon {
                natives.set_current_ped_weapon(p.entity, ps.weapon_hash);
                p.last_weapon = ps.weapon_hash;
            }
        }
    }

    fn evict_distant_entities(
        &mut self,
        role: Role,
        frames_run: u64,
        local_me: Entity,
        local_pos: [f32; 3],
        remote_pos: Option<[f32; 3]>,
        natives: &NativeTable,
    ) {
        if frames_run % 30 != 0 {
            return;
        }
        let local_veh = if local_me.is_valid() && natives.is_ped_in_any_vehicle(local_me) {
            natives.get_vehicle_ped_is_using(local_me)
        } else {
            Entity::NONE
        };

        let mut i = 0;
        while i < self.vehicles.len() {
            let v = &self.vehicles[i];
            let stale_joiner =
                role == Role::Join && !v.owner_is_joiner && frames_run.saturating_sub(v.last_seen_frame) > 180;
            let pos = if v.entity.is_valid() {
                natives
                    .get_entity_coords(v.entity)
                    .map(|c| c.to_arr())
                    .unwrap_or(v.state.pos)
            } else {
                v.state.pos
            };
            let far = !v.is_personal_local
                && !v.is_personal_remote
                && v.entity != local_veh
                && min_dist_to_players(pos, local_pos, remote_pos) > VEH_DESPAWN_DIST_M;
            if stale_joiner || far {
                let mut removed = self.vehicles.remove(i);
                if removed.blip != 0 {
                    natives.remove_blip(&mut removed.blip);
                }
                if role == Role::Join
                    && removed.entity.is_valid()
                    && removed.entity != local_veh
                    && natives.does_entity_exist(removed.entity)
                {
                    natives.delete_vehicle(removed.entity);
                }
            } else {
                i += 1;
            }
        }

        let mut j = 0;
        while j < self.peds.len() {
            let p = &self.peds[j];
            let stale_joiner = role == Role::Join && frames_run.saturating_sub(p.last_seen_frame) > 120;
            let dead_long = role == Role::Host
                && (!p.entity.is_valid()
                    || (natives.is_ped_dead_or_dying(p.entity)
                        && frames_run.saturating_sub(p.last_seen_frame) > 90));
            let pos = if p.entity.is_valid() {
                natives
                    .get_entity_coords(p.entity)
                    .map(|c| c.to_arr())
                    .unwrap_or(p.state.pos)
            } else {
                p.state.pos
            };
            let far = min_dist_to_players(pos, local_pos, remote_pos) > PED_DESPAWN_DIST_M;
            if stale_joiner || dead_long || far {
                let removed = self.peds.remove(j);
                if role == Role::Join
                    && removed.entity.is_valid()
                    && natives.does_entity_exist(removed.entity)
                {
                    natives.delete_ped(removed.entity);
                }
            } else {
                j += 1;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_host_batches(
        &mut self,
        frames_run: u64,
        capture_ms: u64,
        local_me: Entity,
        p2_ped: Entity,
        saved_story_ped: Entity,
        borrowed_npc_ped: Entity,
        natives: &NativeTable,
        outbound_packets: &mut Vec<Packet>,
    ) {
        self.batch_seq = self.batch_seq.wrapping_add(1);
        let seq = self.batch_seq;
        let tick = capture_ms as u32;

        let host_active_veh = if local_me.is_valid() && natives.is_ped_in_any_vehicle(local_me) {
            natives.get_vehicle_ped_is_using(local_me)
        } else {
            Entity::NONE
        };

        // 1. Refresh & pack Host-authoritative vehicles (excluding the one Host already streams at 60 Hz!)
        let mut veh_batch = Vec::with_capacity(self.vehicles.len());
        for v in &mut self.vehicles {
            if v.entity.is_valid() && natives.does_entity_exist(v.entity) && !v.owner_is_joiner {
                if let Some(vp) = natives.get_entity_coords(v.entity) {
                    let h = natives.get_entity_heading(v.entity);
                    let rot = natives
                        .get_entity_rotation(v.entity)
                        .map(|r| r.to_arr())
                        .unwrap_or([0.0, 0.0, h]);
                    let drv = natives.get_ped_in_vehicle_seat(v.entity, -1);
                    let mut flags = VEH_FLAG_ENGINE_ON;
                    if natives.is_vehicle_siren_on(v.entity) {
                        flags |= VEH_FLAG_SIREN_ON;
                    }
                    if natives.is_entity_dead(v.entity) {
                        flags |= VEH_FLAG_DEAD;
                    }
                    if v.is_personal_local {
                        flags |= VEH_FLAG_PERSONAL;
                    }
                    v.state.seq = seq;
                    v.state.tick_ms = tick;
                    v.state.pos = vp.to_arr();
                    v.state.rot = rot;
                    v.state.heading = h;
                    v.state.speed = natives.get_entity_speed(v.entity);
                    v.state.occupied = drv.is_valid() && natives.does_entity_exist(drv);
                    v.state.seat_index = if drv == local_me { -1 } else { SEAT_NONE };
                    v.state.veh_flags = flags;
                    v.state.health = natives.get_entity_health(v.entity).clamp(0, 65535) as u16;
                    v.last_seen_frame = frames_run;
                }
            }
            if v.entity != host_active_veh && is_valid_pos(v.state.pos) {
                veh_batch.push(v.state.clone());
            }
        }
        if !veh_batch.is_empty() {
            outbound_packets.push(Packet::VehicleRegistryBatch {
                seq,
                tick_ms: tick,
                vehicles: veh_batch,
            });
        }

        // 2. Refresh & pack Host-authoritative world peds & cops
        let mut ped_batch = Vec::with_capacity(self.peds.len());
        for p in &mut self.peds {
            if !p.entity.is_valid()
                || p.entity == local_me
                || p.entity == p2_ped
                || p.entity == saved_story_ped
                || p.entity == borrowed_npc_ped
                || !natives.does_entity_exist(p.entity)
            {
                continue;
            }
            let Some(pp) = natives.get_entity_coords(p.entity) else {
                continue;
            };
            let pos = pp.to_arr();
            let dead = natives.is_ped_dead_or_dying(p.entity);
            let spd = natives.get_entity_speed(p.entity);
            let h = natives.get_entity_heading(p.entity);
            let wep = natives.get_current_ped_weapon(p.entity);
            let mut pflags = 0u8;
            if dead {
                pflags |= PED_FLAG_DEAD;
            } else {
                p.last_seen_frame = frames_run;
            }
            if spd > 4.2 {
                pflags |= PED_FLAG_SPRINTING;
            }
            if wep != 0 {
                pflags |= PED_FLAG_COMBAT;
            }
            let mut veh_net_id = 0u32;
            let mut seat_idx = SEAT_NONE;
            if natives.is_ped_in_any_vehicle(p.entity) {
                let pv = natives.get_vehicle_ped_is_using(p.entity);
                if let Some(sv) = self.vehicles.iter().find(|v| v.entity == pv) {
                    pflags |= PED_FLAG_IN_VEHICLE;
                    veh_net_id = sv.net_id;
                    seat_idx = -1;
                    for s in -1..=3 {
                        if natives.get_ped_in_vehicle_seat(pv, s) == p.entity {
                            seat_idx = s as i8;
                            break;
                        }
                    }
                }
            }
            p.state = NetPedState {
                net_id: p.net_id,
                model_key: p.model_key,
                pos,
                vel: [-h.sin() * spd, h.cos() * spd, 0.0],
                heading: h,
                speed: spd,
                health: natives.get_entity_health(p.entity).clamp(0, 65535) as u16,
                weapon_hash: wep,
                ped_flags: pflags,
                veh_net_id,
                seat_index: seat_idx,
            };
            ped_batch.push(p.state.clone());
        }
        if !ped_batch.is_empty() {
            outbound_packets.push(Packet::WorldPedsBatch {
                seq,
                tick_ms: tick,
                peds: ped_batch,
            });
        }
    }
}

fn apply_vehicle_physics(natives: &NativeTable, veh: Entity, rv: &VehicleState) {
    let cur = natives
        .get_entity_coords(veh)
        .map(|v| v.to_arr())
        .unwrap_or(rv.pos);
    let dist = dist3(cur, rv.pos);
    let siren_on = (rv.veh_flags & VEH_FLAG_SIREN_ON) != 0;
    let braking = (rv.veh_flags & VEH_FLAG_BRAKING) != 0;

    if rv.occupied {
        if dist > 10.0 {
            natives.set_entity_coords_no_offset(veh, Vec3::from_arr(rv.pos));
            natives.set_entity_rotation(veh, Vec3::from_arr(rv.rot), true);
            natives.set_entity_velocity(veh, Vec3::from_arr(rv.vel));
        } else if rv.speed < 0.25 && dist < 0.45 {
            natives.set_entity_velocity(veh, Vec3::from_arr([0.0, 0.0, 0.0]));
            let cur_h = natives.get_entity_heading(veh);
            natives.set_entity_heading(veh, lerp_angle_rad(cur_h, rv.heading, 0.35));
        } else {
            let corr = [
                (rv.pos[0] - cur[0]) * 3.8,
                (rv.pos[1] - cur[1]) * 3.8,
                (rv.pos[2] - cur[2]).clamp(-2.5, 2.5) * 2.0,
            ];
            let v_cmd = [rv.vel[0] + corr[0], rv.vel[1] + corr[1], rv.vel[2] + corr[2]];
            natives.set_entity_velocity(veh, Vec3::from_arr(v_cmd));
            if rv.rot[0].abs() > 0.03 || rv.rot[1].abs() > 0.03 {
                if let Some(cur_r) = natives.get_entity_rotation(veh) {
                    let blended = Vec3::from_arr([
                        lerp_angle_rad(cur_r.x, rv.rot[0], 0.35),
                        lerp_angle_rad(cur_r.y, rv.rot[1], 0.35),
                        lerp_angle_rad(cur_r.z, rv.rot[2], 0.42),
                    ]);
                    natives.set_entity_rotation(veh, blended, false);
                }
            } else {
                let cur_h = natives.get_entity_heading(veh);
                natives.set_entity_heading(veh, lerp_angle_rad(cur_h, rv.heading, 0.42));
            }
            natives.set_vehicle_steer_bias(veh, rv.steer);
        }
        natives.set_vehicle_siren(veh, siren_on);
        natives.set_vehicle_brake_lights(veh, braking);
    } else if dist > 0.35 {
        // Tight 0.35 m reconciliation for parked/exited vehicles (replaces the old 12 m deadzone!)
        if dist > 4.0 {
            natives.set_entity_coords_no_offset(veh, Vec3::from_arr(rv.pos));
            natives.set_entity_heading(veh, rv.heading);
            natives.set_entity_velocity(veh, Vec3::from_arr([0.0, 0.0, 0.0]));
        } else {
            let nudge = [
                (rv.pos[0] - cur[0]) * 2.2,
                (rv.pos[1] - cur[1]) * 2.2,
                (rv.pos[2] - cur[2]).clamp(-1.0, 1.0) * 1.2,
            ];
            natives.set_entity_velocity(veh, Vec3::from_arr(nudge));
            let cur_h = natives.get_entity_heading(veh);
            natives.set_entity_heading(veh, lerp_angle_rad(cur_h, rv.heading, 0.30));
        }
    }
}

fn attach_veh_blip(natives: &NativeTable, slot: &mut i32, veh: Entity, pos: Vec3) {
    if *slot != 0 {
        natives.remove_blip(slot);
    }
    let mut b = natives.blip_add_for_coords(joaat("blip_style_personal_vehicle"), pos);
    if b != 0 {
        natives.blip_set_sprite(b, joaat("blip_car"));
        b = natives.blip_attach_to_entity(b, veh);
        natives.blip_set_scale(b, 0.9);
        *slot = b;
    }
}

fn min_dist_to_players(pos: [f32; 3], p1: [f32; 3], p2: Option<[f32; 3]>) -> f32 {
    let d1 = dist3(pos, p1);
    match p2.filter(|p| is_valid_pos(*p)) {
        Some(rp) => d1.min(dist3(pos, rp)),
        None => d1,
    }
}

fn is_valid_pos(p: [f32; 3]) -> bool {
    p[0].is_finite()
        && p[1].is_finite()
        && p[2].is_finite()
        && (p[0].abs() > 0.01 || p[1].abs() > 0.01 || p[2].abs() > 0.01)
}

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}
