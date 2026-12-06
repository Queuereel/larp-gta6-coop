use crate::natives::{id, Entity, NativeContext, NativeTable, Vec3};
use crate::overlay::{self, MenuCommand, WardrobeMenuItem};
use crate::profile::{self, LocalCoopProfile};
use crate::spawner::{AsyncSpawnJob, SpawnContext, SpawnKind, SpawnOutcome};
use crate::wardrobe::{self, WardrobeEntry};
use coop_proto::config::Role;
use coop_proto::hash::{
    char_display_name, joaat, model_key, CHAR_JASON, CHAR_LUCIA, DEFAULT_P2_PED_MODEL,
    DEFAULT_P2_VEHICLE_MODEL, NPC_PED_PRESETS, VEHICLE_PRESETS, WEAPON_LOADOUTS,
};
use coop_proto::jitter::lerp_angle_rad;
use coop_proto::packet::{
    OutfitSync, PeerSaveRestore, PlayerState, ProfileSync, VehicleState, FLAG_IN_VEHICLE,
    FLAG_ON_FOOT, FLAG_SPRINTING,
};
use std::f32::consts::{PI, TAU};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

const K_ELECT_FRAMES: i64 = 60;
const K_LOST_FRAMES: i64 = 90;

static TICKING: AtomicBool = AtomicBool::new(false);
static ORIG_PLAYER_PED_ID: AtomicUsize = AtomicUsize::new(0);
static ENGINE: Mutex<Option<EngineRuntime>> = Mutex::new(None);
pub static SHARED: Mutex<SharedBridge> = Mutex::new(SharedBridge::new_const());

pub struct SharedBridge {
    // Game -> Net
    pub hook_installed: bool,
    pub natives_bound: usize,
    pub elected_thread: i64,
    pub frames_run: u64,
    pub has_live_player: bool,
    pub local_pos: [f32; 3],
    pub local_vel: [f32; 3],
    pub local_heading: f32,
    pub local_speed: f32,
    pub local_model_key: u64,
    pub local_char_hash: u32,
    pub local_weapon_hash: u32,
    pub local_in_vehicle: bool,
    pub local_vehicle: Option<VehicleState>,
    pub local_clock: (u8, u8, u8),
    pub local_profile: ProfileSync,
    pub local_outfit: Option<OutfitSync>,
    pub local_outfit_dirty: bool,
    /// Every frame the game captured since the network thread last sent (oldest first).
    pub local_frames: Vec<LocalFrame>,
    pub p2_ped_spawned: bool,
    pub p2_veh_spawned: bool,
    pub log_events: Vec<String>,
    pub outbound_transfers: Vec<(u32, i64, String)>,

    // Net -> Game
    pub role: Role,
    pub local_player_name: String,
    pub peer_connected: bool,
    pub peer_name: String,
    pub remote_player: Option<PlayerState>,
    pub remote_vehicle: Option<VehicleState>,
    pub remote_profile: Option<ProfileSync>,
    pub remote_outfit: Option<OutfitSync>,
    pub pending_peer_restore: Option<PeerSaveRestore>,
    pub host_clock: Option<(u8, u8, u8)>,
    pub inbound_transfers: Vec<(u32, i64, String)>,
    pub engine_cmds: Vec<MenuCommand>,
}

impl SharedBridge {
    pub const fn new_const() -> Self {
        Self {
            hook_installed: false,
            natives_bound: 0,
            elected_thread: -1,
            frames_run: 0,
            has_live_player: false,
            local_pos: [0.0, 0.0, 0.0],
            local_vel: [0.0, 0.0, 0.0],
            local_heading: 0.0,
            local_speed: 0.0,
            local_model_key: 0,
            local_char_hash: 0,
            local_weapon_hash: 0,
            local_in_vehicle: false,
            local_vehicle: None,
            local_clock: (12, 0, 0),
            local_profile: ProfileSync {
                wallet_cash: 0,
                bank_cash: 0,
                stash_cash: 0,
                personal_vehicle_key: 0,
                personal_vehicle_name: String::new(),
                weapon_loadout_idx: 0,
                storage_items_count: 0,
                storage_summary: String::new(),
            },
            local_outfit: None,
            local_outfit_dirty: false,
            local_frames: Vec::new(),
            p2_ped_spawned: false,
            p2_veh_spawned: false,
            log_events: Vec::new(),
            outbound_transfers: Vec::new(),

            role: Role::Host,
            local_player_name: String::new(),
            peer_connected: false,
            peer_name: String::new(),
            remote_player: None,
            remote_vehicle: None,
            remote_profile: None,
            remote_outfit: None,
            pending_peer_restore: None,
            host_clock: None,
            inbound_transfers: Vec::new(),
            engine_cmds: Vec::new(),
        }
    }

    pub fn push_event(&mut self, msg: String) {
        if self.log_events.len() < 128 {
            self.log_events.push(msg);
        }
    }
}

/// One captured game frame of the local player, stamped with the time the game read it.
#[derive(Debug, Clone)]
pub struct LocalFrame {
    pub capture_ms: u64,
    pub player: PlayerState,
    pub vehicle: Option<VehicleState>,
}

struct SeenThread {
    id: i64,
    frames: i64,
    last: i64,
}

enum LocalCharJob {
    /// Switching local player to persistent Jason (`0x072B3FF4`) or Lucia (`0xD058819F`).
    SwitchStory {
        char_hash: u32,
        pc: Entity,
        saved_pos: [f32; 3],
        saved_heading: f32,
        frames: u32,
    },
    /// Spawning an NPC model to take control of.
    SwitchNpc {
        label: String,
    },
    /// Rebuilding local story character after toggling wardrobe clothes so changes render live.
    RebuildClothes {
        char_hash: u32,
        pc: Entity,
        saved_pos: [f32; 3],
        saved_heading: f32,
        temp_ped: Entity,
        stage: u8, // 0=spawning temp, 1=waiting despawn, 2=waiting respawn
        frames: u32,
    },
}

enum P2PerscharJob {
    Spawning {
        char_hash: u32,
        pc: Entity,
        frames: u32,
    },
    RebuildingClothes {
        char_hash: u32,
        pc: Entity,
        stage: u8, // 0=waiting despawn, 1=waiting respawn
        frames: u32,
    },
}

struct EngineRuntime {
    base: usize,
    role: Role,
    player_name: String,
    data_dir: PathBuf,
    natives: NativeTable,
    spawn_ctx: SpawnContext,
    profile: LocalCoopProfile,

    // Script thread election
    last_frame: i64,
    elect_start: i64,
    chosen_thread: i64,
    chosen_seen: i64,
    seen_threads: Vec<SeenThread>,
    elected_logged: bool,
    frames_run: u64,

    // Local Player 1 state
    prev_local_pos: Option<[f32; 3]>,
    prev_local_time: Option<Instant>,
    prev_local_veh_heading: Option<f32>,
    smooth_local_vel: [f32; 3],
    local_char_hash: u32,
    saved_story_ped: Entity,
    borrowed_npc_ped: Entity,
    local_npc_spawner: AsyncSpawnJob,
    local_char_job: Option<LocalCharJob>,
    local_wardrobe_inv: i32,
    local_wardrobe: Vec<WardrobeEntry>,
    last_local_outfit: Option<OutfitSync>,

    my_personal_veh: Entity,
    my_personal_veh_blip: i32,
    my_veh_spawner: AsyncSpawnJob,
    next_transfer_id: u32,
    last_clock_sync_frame: u64,

    // Remote Player 2 state
    p2_ped: Entity,
    p2_ped_model_key: u64,
    p2_is_perschar: bool,
    p2_perschar_hash: u32,
    p2_perschar_job: Option<P2PerscharJob>,
    p2_last_applied_outfit: Option<OutfitSync>,
    p2_ped_blip: i32,
    p2_ped_spawner: AsyncSpawnJob,
    p2_ped_spawn_cooldown: u32,
    p2_last_task_frame: u64,
    p2_last_task_target: Option<[f32; 3]>,
    p2_last_moving: bool,
    p2_last_blend: f32,
    p2_same_char_notified: bool,
    p2_last_weapon: u32,

    p2_veh: Entity,
    p2_veh_model_key: u64,
    p2_veh_blip: i32,
    p2_veh_spawner: AsyncSpawnJob,
    p2_veh_spawn_cooldown: u32,
}

pub fn install_engine_hook(
    base: usize,
    size: usize,
    role: Role,
    player_name: String,
    data_dir: PathBuf,
) -> Result<usize, String> {
    let mut natives = NativeTable::scan_image(base, size);
    let count = natives.len();
    if count < 1000 {
        return Err(format!(
            "native scan only found {} handlers (expected ~6820 on build 1.0.2.1)",
            count
        ));
    }

    let ped_addr = natives
        .get(id::PLAYER_PED_ID)
        .ok_or_else(|| "PLAYER_PED_ID native not found".to_string())?;
    if natives.get(id::GET_FRAME_COUNT).is_none() || natives.get(id::GET_ID_OF_THIS_THREAD).is_none()
    {
        return Err("GET_FRAME_COUNT or GET_ID_OF_THIS_THREAD native not found".to_string());
    }

    unsafe {
        let st_init = minhook_sys::MH_Initialize();
        if st_init != minhook_sys::MH_OK && st_init != minhook_sys::MH_ERROR_ALREADY_INITIALIZED {
            return Err(format!("MH_Initialize failed (status={})", st_init));
        }

        let mut orig: *mut c_void = std::ptr::null_mut();
        let st_create = minhook_sys::MH_CreateHook(
            ped_addr as *mut c_void as _,
            hk_player_ped_id as *const () as usize as *mut c_void as _,
            (&mut orig as *mut *mut c_void).cast(),
        );
        if st_create != minhook_sys::MH_OK {
            return Err(format!(
                "MH_CreateHook(PLAYER_PED_ID) failed (status={})",
                st_create
            ));
        }

        ORIG_PLAYER_PED_ID.store(orig as usize, Ordering::Release);
        natives.override_handler(id::PLAYER_PED_ID, orig as usize);

        let local_profile = LocalCoopProfile::load_or_create(&data_dir, &player_name);
        let init_profile_sync = local_profile.to_sync();
        let init_player_name = player_name.clone();

        let runtime = EngineRuntime {
            base,
            role,
            player_name,
            data_dir,
            natives,
            spawn_ctx: SpawnContext::new(base, size),
            profile: local_profile,
            last_frame: -1,
            elect_start: -1,
            chosen_thread: -1,
            chosen_seen: -1,
            seen_threads: Vec::with_capacity(16),
            elected_logged: false,
            frames_run: 0,
            prev_local_pos: None,
            prev_local_time: None,
            prev_local_veh_heading: None,
            smooth_local_vel: [0.0, 0.0, 0.0],
            local_char_hash: 0,
            saved_story_ped: Entity::NONE,
            borrowed_npc_ped: Entity::NONE,
            local_npc_spawner: AsyncSpawnJob::new(),
            local_char_job: None,
            local_wardrobe_inv: 0,
            local_wardrobe: Vec::new(),
            last_local_outfit: None,
            my_personal_veh: Entity::NONE,
            my_personal_veh_blip: 0,
            my_veh_spawner: AsyncSpawnJob::new(),
            next_transfer_id: 1,
            last_clock_sync_frame: 0,
            p2_ped: Entity::NONE,
            p2_ped_model_key: 0,
            p2_is_perschar: false,
            p2_perschar_hash: 0,
            p2_perschar_job: None,
            p2_last_applied_outfit: None,
            p2_ped_blip: 0,
            p2_ped_spawner: AsyncSpawnJob::new(),
            p2_ped_spawn_cooldown: 0,
            p2_last_task_frame: 0,
            p2_last_task_target: None,
            p2_last_moving: false,
            p2_last_blend: 0.0,
            p2_same_char_notified: false,
            p2_last_weapon: 0,
            p2_veh: Entity::NONE,
            p2_veh_model_key: 0,
            p2_veh_blip: 0,
            p2_veh_spawner: AsyncSpawnJob::new(),
            p2_veh_spawn_cooldown: 0,
        };

        if let Ok(mut guard) = ENGINE.lock() {
            *guard = Some(runtime);
        }
        if let Ok(mut sh) = SHARED.lock() {
            sh.hook_installed = true;
            sh.natives_bound = count;
            sh.role = role;
            sh.local_player_name = init_player_name;
            sh.local_profile = init_profile_sync;
        }

        let st_en = minhook_sys::MH_EnableHook(ped_addr as *mut c_void as _);
        if st_en != minhook_sys::MH_OK {
            return Err(format!(
                "MH_EnableHook(PLAYER_PED_ID) failed (status={})",
                st_en
            ));
        }
    }

    Ok(count)
}

unsafe extern "C" fn hk_player_ped_id(ctx: *mut NativeContext) {
    let orig_addr = ORIG_PLAYER_PED_ID.load(Ordering::Acquire);
    if !ctx.is_null()
        && (*ctx).argc >= 0
        && TICKING
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
    {
        let _ = std::panic::catch_unwind(|| {
            if let Ok(mut guard) = ENGINE.try_lock() {
                if let Some(rt) = guard.as_mut() {
                    rt.on_hook_entry();
                }
            }
        });
        TICKING.store(false, Ordering::Release);
    }

    if orig_addr != 0 {
        let orig_fn: unsafe extern "C" fn(*mut NativeContext) = std::mem::transmute(orig_addr);
        orig_fn(ctx);
    }
}

impl EngineRuntime {
    fn on_hook_entry(&mut self) {
        let frame = self.natives.get_frame_count();
        if frame <= 0 || frame == self.last_frame {
            return;
        }
        let thread = self.natives.get_id_of_this_thread();
        if thread <= 0 || !self.elect_thread(frame, thread) {
            return;
        }
        self.last_frame = frame;
        self.frames_run += 1;
        self.on_elected_frame();
    }

    fn elect_thread(&mut self, frame: i64, thread: i64) -> bool {
        if self.chosen_thread >= 0 {
            if thread == self.chosen_thread {
                self.chosen_seen = frame;
                return true;
            }
            if frame - self.chosen_seen < K_LOST_FRAMES {
                return false;
            }
            self.chosen_thread = -1;
            self.elect_start = -1;
            self.elected_logged = false;
        }

        if self.elect_start < 0 {
            self.elect_start = frame;
            self.seen_threads.clear();
        }
        if let Some(s) = self.seen_threads.iter_mut().find(|x| x.id == thread) {
            if s.last != frame {
                s.frames += 1;
                s.last = frame;
            }
        } else {
            self.seen_threads.push(SeenThread {
                id: thread,
                frames: 1,
                last: frame,
            });
        }

        if frame - self.elect_start < K_ELECT_FRAMES || self.seen_threads.is_empty() {
            return false;
        }

        if let Some(best) = self.seen_threads.iter().max_by(|a, b| {
            a.frames.cmp(&b.frames).then_with(|| b.id.cmp(&a.id))
        }) {
            self.chosen_thread = best.id;
            self.chosen_seen = frame;
        }
        self.chosen_thread == thread
    }

    fn on_elected_frame(&mut self) {
        let (
            cur_role,
            cur_player_name,
            peer_connected,
            peer_name,
            remote_player,
            remote_vehicle,
            remote_outfit,
            pending_restore,
            host_clock,
            inbound_transfers,
            cmds,
        ) = match SHARED.try_lock() {
            Ok(mut sh) => {
                if !self.elected_logged {
                    self.elected_logged = true;
                    sh.elected_thread = self.chosen_thread;
                    sh.push_event(format!(
                        "ELECTED PRIMARY SCRIPT THREAD id={} — live in-world co-op v3 ACTIVE! Press F5 for Menu.",
                        self.chosen_thread
                    ));
                    overlay::set_toast("Co-op Ready! Press F5 to open Co-op Menu");
                }
                let txs = std::mem::take(&mut sh.inbound_transfers);
                let cmds = std::mem::take(&mut sh.engine_cmds);
                let restore = sh.pending_peer_restore.take();
                (
                    sh.role,
                    sh.local_player_name.clone(),
                    sh.peer_connected,
                    sh.peer_name.clone(),
                    sh.remote_player.clone(),
                    sh.remote_vehicle.clone(),
                    sh.remote_outfit.clone(),
                    restore,
                    sh.host_clock,
                    txs,
                    cmds,
                )
            }
            Err(_) => return,
        };
        // Blend Player 2 for this exact game frame instead of using the copy the network
        // thread made up to one tick ago. Falls back to that copy if the buffer is busy.
        let (remote_player, remote_vehicle) = match crate::remote::sample_for_game_frame() {
            Some((p, v)) => (p.or(remote_player), v.or(remote_vehicle)),
            None => (remote_player, remote_vehicle),
        };
        self.role = cur_role;
        if !cur_player_name.is_empty() && cur_player_name != self.player_name {
            self.player_name = cur_player_name;
            self.profile.switch_player_name(&self.data_dir, &self.player_name);
        }

        let mut events: Vec<String> = Vec::new();
        let mut outbound_transfers: Vec<(u32, i64, String)> = Vec::new();
        let mut outfit_dirty = false;

        // 1. Read local Player 1
        let me = self.natives.player_ped_id();
        let capture_ms = crate::remote::now_ms();
        let mut has_live_player = false;
        let mut local_pos = [0.0f32; 3];
        let mut local_vel = [0.0f32; 3];
        let mut local_heading = 0.0f32;
        let mut local_speed = 0.0f32;
        let mut local_model_key = 0u64;
        let mut local_weapon_hash = 0u32;
        let mut local_in_veh = false;
        let mut local_veh_state: Option<VehicleState> = None;

        if me.is_valid() && self.natives.does_entity_exist(me) {
            if let Some(pos_v) = self.natives.get_entity_coords(me) {
                has_live_player = true;
                local_pos = pos_v.to_arr();
                local_heading = self.natives.get_entity_heading(me);
                local_speed = self.natives.get_entity_speed(me);
                local_model_key = self.natives.get_entity_model(me);
                local_weapon_hash = self.natives.get_current_ped_weapon(me);

                if self.frames_run % 60 == 1 || self.local_char_hash == 0 {
                    self.local_char_hash = wardrobe::detect_story_char(&self.natives, me);
                }

                // Keep parked original story ped tucked underground while borrowing an NPC model
                if self.saved_story_ped.is_valid()
                    && self.saved_story_ped != me
                    && self.frames_run % 60 == 0
                    && self.natives.does_entity_exist(self.saved_story_ped)
                {
                    let hidden = Vec3::from_arr([local_pos[0], local_pos[1], local_pos[2] - 25.0]);
                    self.natives
                        .set_entity_coords_no_offset(self.saved_story_ped, hidden);
                }

                let now_inst = Instant::now();
                let dt = self
                    .prev_local_time
                    .map(|t| now_inst.duration_since(t).as_secs_f32().clamp(0.004, 0.12))
                    .unwrap_or(1.0 / 60.0);
                self.prev_local_time = Some(now_inst);

                if let Some(prev) = self.prev_local_pos {
                    let dx = local_pos[0] - prev[0];
                    let dy = local_pos[1] - prev[1];
                    let dz = local_pos[2] - prev[2];
                    if dx * dx + dy * dy + dz * dz < 64.0 {
                        let raw_v = [dx / dt, dy / dt, dz / dt];
                        for i in 0..3 {
                            self.smooth_local_vel[i] =
                                self.smooth_local_vel[i] * 0.45 + raw_v[i] * 0.55;
                        }
                        local_vel = self.smooth_local_vel;
                    } else {
                        self.smooth_local_vel = [0.0, 0.0, 0.0];
                    }
                }
                self.prev_local_pos = Some(local_pos);

                local_in_veh = self.natives.is_ped_in_any_vehicle(me);
                if local_in_veh {
                    let veh = self.natives.get_vehicle_ped_is_using(me);
                    if veh.is_valid() && self.natives.does_entity_exist(veh) {
                        let vpos = self
                            .natives
                            .get_entity_coords(veh)
                            .map(|v| v.to_arr())
                            .unwrap_or(local_pos);
                        let vhead = self.natives.get_entity_heading(veh);
                        let vspeed = self.natives.get_entity_speed(veh);
                        let vmodel = self.natives.get_entity_model(veh);
                        let steer_est = self
                            .prev_local_veh_heading
                            .map(|ph| {
                                let dh = (vhead - ph + PI).rem_euclid(TAU) - PI;
                                ((dh / dt) * 0.45).clamp(-1.0, 1.0)
                            })
                            .unwrap_or(0.0);
                        self.prev_local_veh_heading = Some(vhead);
                        let mut seat: i8 = -1;
                        for s in -1..=6 {
                            if self.natives.get_ped_in_vehicle_seat(veh, s) == me {
                                seat = s as i8;
                                break;
                            }
                        }
                        local_veh_state = Some(VehicleState {
                            seq: self.frames_run as u32,
                            tick_ms: 0,
                            net_id: 1,
                            model_key: vmodel,
                            pos: vpos,
                            vel: local_vel,
                            heading: vhead,
                            speed: vspeed,
                            steer: steer_est,
                            seat_index: seat,
                            occupied: true,
                        });
                    }
                } else {
                    self.prev_local_veh_heading = None;
                    if self.my_personal_veh.is_valid()
                        && self.natives.does_entity_exist(self.my_personal_veh)
                    {
                        if let Some(vpos) = self.natives.get_entity_coords(self.my_personal_veh) {
                            local_veh_state = Some(VehicleState {
                                seq: self.frames_run as u32,
                                tick_ms: 0,
                                net_id: 1,
                                model_key: self.natives.get_entity_model(self.my_personal_veh),
                                pos: vpos.to_arr(),
                                vel: [0.0, 0.0, 0.0],
                                heading: self.natives.get_entity_heading(self.my_personal_veh),
                                speed: self.natives.get_entity_speed(self.my_personal_veh),
                                steer: 0.0,
                                seat_index: -1,
                                occupied: false,
                            });
                        }
                    }
                }
            }
        }

        // 2. Refresh live wallet balances & detect live clothing changes periodically
        let local_clock = self.natives.get_clock_hms();
        if self.frames_run % 60 == 1 {
            if let Some(bal) = profile::read_live_wallet(self.base) {
                self.profile.update_balances(&bal);
            }
        }
        if has_live_player
            && self.local_char_job.is_none()
            && (self.last_local_outfit.is_none() || self.frames_run % 60 == 20)
        {
            let captured =
                wardrobe::capture_outfit(&self.natives, me, self.local_char_hash, local_model_key);
            if self.last_local_outfit.as_ref() != Some(&captured) {
                events.push(format!(
                    "Captured outfit ({} | preset=0x{:08X} | {} worn items)",
                    char_display_name(captured.char_hash),
                    captured.outfit_hash,
                    captured.worn_items.len()
                ));
                self.last_local_outfit = Some(captured);
                outfit_dirty = true;
            }
        }

        // 3. Apply Host-Authoritative PeerSaveRestore when Joiner reconnects to Host!
        if let Some(restore) = pending_restore {
            if has_live_player {
                if let Some(bal) = profile::set_exact_live_balances(
                    self.base,
                    restore.wallet_cash,
                    restore.bank_cash,
                    restore.stash_cash,
                ) {
                    self.profile.update_balances(&bal);
                }
                if restore.personal_vehicle_key != 0 {
                    let vname = if restore.personal_vehicle_name.is_empty() {
                        format!("0x{:016X}", restore.personal_vehicle_key)
                    } else {
                        restore.personal_vehicle_name.clone()
                    };
                    self.profile
                        .set_personal_vehicle(restore.personal_vehicle_key, vname);
                }
                self.profile.set_weapon_loadout(restore.weapon_loadout_idx);
                self.natives
                    .give_weapon_loadout_by_idx(me, restore.weapon_loadout_idx as usize);

                // Restore character if host saved Jason or Lucia and we're currently the other
                if (restore.char_hash == CHAR_JASON || restore.char_hash == CHAR_LUCIA)
                    && restore.char_hash != self.local_char_hash
                {
                    self.start_switch_story(restore.char_hash, local_pos, local_heading, &mut events);
                } else if !restore.worn_items.is_empty() && self.local_char_hash != 0 {
                    let os = OutfitSync {
                        char_hash: self.local_char_hash,
                        model_key: restore.model_key,
                        outfit_hash: restore.outfit_hash,
                        worn_items: restore.worn_items.clone(),
                    };
                    let (applied, _, _) = wardrobe::apply_outfit_to_inventory(
                        &self.natives,
                        me,
                        self.local_char_hash,
                        &os,
                    );
                    if applied {
                        self.start_local_clothes_rebuild(
                            self.local_char_hash,
                            local_pos,
                            local_heading,
                            &mut events,
                        );
                    }
                }

                let msg = format!(
                    "Host restored your save! Wallet=${} Bank=${} Car='{}'",
                    restore.wallet_cash, restore.bank_cash, self.profile.personal_vehicle_name
                );
                overlay::set_toast(msg.clone());
                events.push(msg);
            }
        }

        // 4. Process inbound cash transfers
        for (tid, amount, memo) in inbound_transfers {
            if amount > 0 {
                match profile::adjust_live_cash(self.base, amount) {
                    Ok(bal) => {
                        self.profile.update_balances(&bal);
                        let msg = format!(
                            "Received +${} ({})! Cash=${} Bank=${}",
                            amount, memo, bal.wallet_cash, bal.bank_cash
                        );
                        overlay::set_toast(msg.clone());
                        events.push(format!("{} (tx#{})", msg, tid));
                    }
                    Err(e) => {
                        events.push(format!("Cash receive #{} failed: {}", tid, e));
                    }
                }
            }
        }

        // 5. Execute F5 Menu & Hotkey engine commands
        for cmd in cmds {
            self.handle_engine_cmd(
                cmd,
                me,
                has_live_player,
                local_pos,
                local_heading,
                local_in_veh,
                local_model_key,
                peer_connected,
                &peer_name,
                remote_player.as_ref(),
                &mut events,
                &mut outbound_transfers,
                &mut outfit_dirty,
            );
        }

        // 6. Advance active local character-switch / clothes-rebuild / personal-vehicle jobs
        if self.tick_local_char_job(me, local_pos, local_heading, &mut events) {
            outfit_dirty = true;
        }
        match self.my_veh_spawner.tick(&mut self.spawn_ctx, &self.natives) {
            SpawnOutcome::Pending => {}
            SpawnOutcome::Ready(veh, key) => {
                self.natives.setup_vehicle(veh);
                self.my_personal_veh = veh;
                let vpos = self
                    .natives
                    .get_entity_coords(veh)
                    .unwrap_or_else(|| Vec3::from_arr(local_pos));
                attach_blip(
                    &self.natives,
                    &mut self.my_personal_veh_blip,
                    veh,
                    vpos,
                    "blip_style_companion",
                    "blip_car",
                    false,
                );
                let msg = format!("Personal vehicle '{}' ready!", self.profile.personal_vehicle_name);
                overlay::set_toast(msg.clone());
                events.push(format!("{} (0x{:016X})", msg, key));
            }
            SpawnOutcome::Failed(e) => {
                overlay::set_toast("Personal vehicle spawn failed");
                events.push(format!("Personal vehicle spawn failed: {}", e));
            }
        }

        // 7. World clock sync (Joiner follows Host)
        if self.role == Role::Join && peer_connected {
            if let Some((hh, hm, hs)) = host_clock {
                if self.frames_run.saturating_sub(self.last_clock_sync_frame) >= 300 {
                    let cur_mins = (local_clock.0 as i32) * 60 + (local_clock.1 as i32);
                    let host_mins = (hh as i32) * 60 + (hm as i32);
                    if (cur_mins - host_mins).abs() > 2 {
                        self.natives.set_clock_time(hh, hm, hs);
                        self.last_clock_sync_frame = self.frames_run;
                    }
                }
            }
        }

        // 8. Spawn & Sync Visible Player 2 Ped, Clothes, and Personal Vehicle
        if !peer_connected {
            self.despawn_player2(&mut events);
        } else if has_live_player {
            self.sync_player2(
                me,
                remote_player.as_ref(),
                remote_vehicle.as_ref(),
                remote_outfit.as_ref(),
                &mut events,
            );
        }

        // 9. Push updated state back to SharedBridge
        let p2_ped_alive = self.p2_ped.is_valid() && self.natives.does_entity_exist(self.p2_ped);
        let p2_veh_alive = self.p2_veh.is_valid() && self.natives.does_entity_exist(self.p2_veh);
        let prof_sync = self.profile.to_sync();

        if let Ok(mut sh) = SHARED.try_lock() {
            sh.frames_run = self.frames_run;
            sh.has_live_player = has_live_player;
            sh.local_pos = local_pos;
            sh.local_vel = local_vel;
            sh.local_heading = local_heading;
            sh.local_speed = local_speed;
            sh.local_model_key = local_model_key;
            sh.local_char_hash = self.local_char_hash;
            sh.local_weapon_hash = local_weapon_hash;
            sh.local_in_vehicle = local_in_veh;
            sh.local_vehicle = local_veh_state;
            sh.local_clock = local_clock;
            sh.local_profile = prof_sync;
            // Queue this frame so the network thread sends every fresh capture exactly once,
            // stamped with the time the game actually read it (not when it was sent).
            let player = build_local_player_packet(0, capture_ms as u32, &sh);
            let vehicle = sh.local_vehicle.clone().map(|mut v| {
                v.tick_ms = capture_ms as u32;
                v
            });
            if sh.local_frames.len() >= 16 {
                sh.local_frames.remove(0);
            }
            sh.local_frames.push(LocalFrame {
                capture_ms,
                player,
                vehicle,
            });
            if outfit_dirty {
                if let Some(ref o) = self.last_local_outfit {
                    sh.local_outfit = Some(o.clone());
                    sh.local_outfit_dirty = true;
                }
            }
            sh.p2_ped_spawned = p2_ped_alive;
            sh.p2_veh_spawned = p2_veh_alive;
            for ev in events {
                sh.push_event(ev);
            }
            for tx in outbound_transfers {
                sh.outbound_transfers.push(tx);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_engine_cmd(
        &mut self,
        cmd: MenuCommand,
        me: Entity,
        has_live_player: bool,
        local_pos: [f32; 3],
        local_heading: f32,
        local_in_veh: bool,
        local_model_key: u64,
        peer_connected: bool,
        peer_name: &str,
        remote_player: Option<&PlayerState>,
        events: &mut Vec<String>,
        outbound_transfers: &mut Vec<(u32, i64, String)>,
        outfit_dirty: &mut bool,
    ) {
        if !has_live_player {
            return;
        }
        match cmd {
            MenuCommand::SwitchToJason => {
                self.start_switch_story(CHAR_JASON, local_pos, local_heading, events);
            }
            MenuCommand::SwitchToLucia => {
                self.start_switch_story(CHAR_LUCIA, local_pos, local_heading, events);
            }
            MenuCommand::SwitchToNpc(idx) => {
                let (label, model_name) = NPC_PED_PRESETS
                    .get(idx)
                    .copied()
                    .unwrap_or(NPC_PED_PRESETS[0]);
                if !self.saved_story_ped.is_valid() {
                    self.saved_story_ped = me;
                }
                let key = model_key(model_name);
                self.local_npc_spawner.start(
                    &self.natives,
                    SpawnKind::Ped,
                    key,
                    model_key(DEFAULT_P2_PED_MODEL),
                    Vec3::from_arr(local_pos),
                    local_heading,
                );
                self.local_char_job = Some(LocalCharJob::SwitchNpc {
                    label: label.to_string(),
                });
                overlay::set_toast(format!("Switching to {}...", label));
            }
            MenuCommand::RestoreStoryChar => {
                if self.saved_story_ped.is_valid()
                    && self.natives.does_entity_exist(self.saved_story_ped)
                {
                    let orig = self.saved_story_ped;
                    self.natives.freeze_entity_position(orig, false);
                    self.natives.set_entity_collision(orig, true);
                    self.natives.set_entity_visible(orig, true);
                    self.natives
                        .set_entity_coords_no_offset(orig, Vec3::from_arr(local_pos));
                    self.natives.set_entity_heading(orig, local_heading);
                    self.natives.change_player_ped(orig);
                    if self.borrowed_npc_ped.is_valid()
                        && self.natives.does_entity_exist(self.borrowed_npc_ped)
                    {
                        self.natives.delete_ped(self.borrowed_npc_ped);
                    }
                    self.borrowed_npc_ped = Entity::NONE;
                    self.saved_story_ped = Entity::NONE;
                    self.local_char_hash = wardrobe::detect_story_char(&self.natives, orig);
                    overlay::set_toast(format!(
                        "Restored {}",
                        char_display_name(self.local_char_hash)
                    ));
                    *outfit_dirty = true;
                } else {
                    overlay::set_toast("Already using story character");
                }
            }
            MenuCommand::RefreshWardrobe => {
                let (inv, entries) = wardrobe::scan_wardrobe(&self.natives, me);
                self.local_wardrobe_inv = inv;
                let ui_list: Vec<WardrobeMenuItem> = entries
                    .iter()
                    .map(|e| WardrobeMenuItem {
                        item_id: e.item_id,
                        slot: e.slot,
                        worn: e.worn,
                    })
                    .collect();
                self.local_wardrobe = entries;
                overlay::update_snapshot(|s| s.wardrobe_items = ui_list);
                overlay::set_toast(format!(
                    "Loaded {} wardrobe items",
                    self.local_wardrobe.len()
                ));
            }
            MenuCommand::ToggleWardrobeItem(idx) => {
                if let Some(entry) = self.local_wardrobe.get_mut(idx) {
                    let new_worn = !entry.worn;
                    if wardrobe::equip_guid(
                        &self.natives,
                        self.local_wardrobe_inv,
                        entry.guid,
                        new_worn,
                    ) {
                        entry.worn = new_worn;
                        let item_id = entry.item_id;
                        if self.local_char_hash != 0 {
                            if self.natives.get_perschar_outfit(self.local_char_hash) != 0 {
                                self.natives.set_perschar_outfit(self.local_char_hash, 0);
                            }
                            self.start_local_clothes_rebuild(
                                self.local_char_hash,
                                local_pos,
                                local_heading,
                                events,
                            );
                        }
                        let ui_list: Vec<WardrobeMenuItem> = self
                            .local_wardrobe
                            .iter()
                            .map(|e| WardrobeMenuItem {
                                item_id: e.item_id,
                                slot: e.slot,
                                worn: e.worn,
                            })
                            .collect();
                        overlay::update_snapshot(|s| s.wardrobe_items = ui_list);
                        overlay::set_toast(format!(
                            "Clothing 0x{:08X} -> {} (applying & syncing)",
                            item_id,
                            if new_worn { "WORN" } else { "OFF" }
                        ));
                    }
                }
            }
            MenuCommand::ForceSyncClothes => {
                let captured =
                    wardrobe::capture_outfit(&self.natives, me, self.local_char_hash, local_model_key);
                let n = captured.worn_items.len();
                self.last_local_outfit = Some(captured);
                *outfit_dirty = true;
                let target_lbl = if peer_name.is_empty() { "Player 2" } else { peer_name };
                overlay::set_toast(format!("Synced {} clothing items to {}!", n, target_lbl));
            }
            MenuCommand::SaveCurrentVehicle => {
                if local_in_veh {
                    let veh = self.natives.get_vehicle_ped_is_using(me);
                    if veh.is_valid() {
                        let key = self.natives.get_entity_model(veh);
                        self.profile
                            .set_personal_vehicle(key, format!("car_0x{:08X}", key as u32));
                        self.my_personal_veh = veh;
                        self.natives.set_entity_as_mission_entity(veh);
                        attach_blip(
                            &self.natives,
                            &mut self.my_personal_veh_blip,
                            veh,
                            Vec3::from_arr(local_pos),
                            "blip_style_companion",
                            "blip_car",
                            false,
                        );
                        overlay::set_toast("Saved current car as Personal Vehicle!");
                        events.push(format!("Saved personal vehicle 0x{:016X}", key));
                    }
                } else {
                    overlay::set_toast("Get inside a car first to save it!");
                }
            }
            MenuCommand::SelectPersonalVehicle(idx) => {
                let (label, model_name) = VEHICLE_PRESETS
                    .get(idx)
                    .copied()
                    .unwrap_or(VEHICLE_PRESETS[0]);
                let key = model_key(model_name);
                self.profile.set_personal_vehicle(key, model_name.to_string());
                overlay::set_toast(format!("Summoning {}...", label));
                self.summon_personal_vehicle(me, local_pos, local_heading, events);
            }
            MenuCommand::SummonPersonalVehicle => {
                self.summon_personal_vehicle(me, local_pos, local_heading, events);
            }
            MenuCommand::EquipWeaponLoadout(idx) => {
                self.profile.set_weapon_loadout(idx as u8);
                self.natives.give_weapon_loadout_by_idx(me, idx);
                let label = WEAPON_LOADOUTS.get(idx).map(|w| w.0).unwrap_or("Basic");
                overlay::set_toast(format!("Equipped weapon storage: {}", label));
            }
            MenuCommand::TeleportToPeer => {
                if let Some(rp) = remote_player {
                    if peer_connected && is_valid_world_pos(rp.pos) {
                        let dst = Vec3::from_arr([rp.pos[0] + 2.5, rp.pos[1] + 2.5, rp.pos[2] + 0.5]);
                        if local_in_veh {
                            let v = self.natives.get_vehicle_ped_is_using(me);
                            if v.is_valid() {
                                self.natives.set_entity_coords_no_offset(v, dst);
                            }
                        } else {
                            self.natives.set_entity_coords_no_offset(me, dst);
                        }
                        overlay::set_toast(format!("Teleported to {}!", peer_name));
                    } else {
                        overlay::set_toast("Player 2 position not ready yet");
                    }
                } else {
                    overlay::set_toast("No Player 2 connected");
                }
            }
            MenuCommand::SendCash(amount) => {
                if !peer_connected {
                    overlay::set_toast("No Player 2 connected to send cash!");
                } else {
                    match profile::adjust_live_cash(self.base, -amount) {
                        Ok(bal) => {
                            self.profile.update_balances(&bal);
                            let tid = self.next_transfer_id;
                            self.next_transfer_id = self.next_transfer_id.wrapping_add(1);
                            outbound_transfers.push((
                                tid,
                                amount,
                                format!("From {}", self.player_name),
                            ));
                            let msg = format!("Sent ${} to {}!", amount, peer_name);
                            overlay::set_toast(msg.clone());
                            events.push(format!(
                                "{} (tx#{}) -> wallet=${}, bank=${}",
                                msg, tid, bal.wallet_cash, bal.bank_cash
                            ));
                        }
                        Err(e) => {
                            overlay::set_toast(format!("Cash send failed: {}", e));
                            events.push(format!("Cash send failed: {}", e));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn summon_personal_vehicle(
        &mut self,
        me: Entity,
        local_pos: [f32; 3],
        local_heading: f32,
        events: &mut Vec<String>,
    ) {
        if self.my_veh_spawner.is_busy() {
            return;
        }
        if self.my_personal_veh.is_valid() && self.natives.does_entity_exist(self.my_personal_veh) {
            self.natives.remove_blip(&mut self.my_personal_veh_blip);
            self.natives.delete_vehicle(self.my_personal_veh);
            self.my_personal_veh = Entity::NONE;
        }
        let forward = [
            local_pos[0] - local_heading.sin() * 5.0,
            local_pos[1] + local_heading.cos() * 5.0,
            local_pos[2] + 0.5,
        ];
        let key = self.profile.personal_vehicle_key;
        self.my_veh_spawner.start(
            &self.natives,
            SpawnKind::Vehicle,
            key,
            model_key(DEFAULT_P2_VEHICLE_MODEL),
            Vec3::from_arr(forward),
            local_heading,
        );
        self.natives
            .give_weapon_loadout_by_idx(me, self.profile.weapon_loadout_idx as usize);
        events.push(format!(
            "Summoning personal vehicle '{}' (0x{:016X})...",
            self.profile.personal_vehicle_name, key
        ));
    }

    fn start_switch_story(
        &mut self,
        char_hash: u32,
        saved_pos: [f32; 3],
        saved_heading: f32,
        events: &mut Vec<String>,
    ) {
        let pc = self.natives.create_persistent_character(char_hash);
        if !self.natives.is_persistent_character_valid(pc) {
            let msg = format!(
                "{} is not unlocked/available in this save yet!",
                char_display_name(char_hash)
            );
            overlay::set_toast(msg.clone());
            events.push(msg);
            return;
        }
        let existing = self.natives.get_perschar_ped_index(pc);
        if !self.natives.does_entity_exist(existing) {
            let _ = self.natives.force_spawn_perschar(pc);
        }
        overlay::set_toast(format!("Switching to {}...", char_display_name(char_hash)));
        self.local_char_job = Some(LocalCharJob::SwitchStory {
            char_hash,
            pc,
            saved_pos,
            saved_heading,
            frames: 0,
        });
    }

    fn start_local_clothes_rebuild(
        &mut self,
        char_hash: u32,
        saved_pos: [f32; 3],
        saved_heading: f32,
        events: &mut Vec<String>,
    ) {
        let pc = self.natives.create_persistent_character(char_hash);
        if !self.natives.is_persistent_character_valid(pc) {
            return;
        }
        if self.local_npc_spawner.is_busy() {
            return;
        }
        self.local_npc_spawner.start(
            &self.natives,
            SpawnKind::Ped,
            model_key(DEFAULT_P2_PED_MODEL),
            model_key(DEFAULT_P2_PED_MODEL),
            Vec3::from_arr([saved_pos[0], saved_pos[1], saved_pos[2] - 10.0]),
            saved_heading,
        );
        self.local_char_job = Some(LocalCharJob::RebuildClothes {
            char_hash,
            pc,
            saved_pos,
            saved_heading,
            temp_ped: Entity::NONE,
            stage: 0,
            frames: 0,
        });
        events.push(format!(
            "Rebuilding {} to apply new clothes...",
            char_display_name(char_hash)
        ));
    }

    /// Returns `true` when an outfit/character change completed and should be synced immediately.
    fn tick_local_char_job(
        &mut self,
        me: Entity,
        local_pos: [f32; 3],
        local_heading: f32,
        events: &mut Vec<String>,
    ) -> bool {
        let Some(job) = self.local_char_job.take() else {
            return false;
        };
        match job {
            LocalCharJob::SwitchStory {
                char_hash,
                pc,
                saved_pos,
                saved_heading,
                frames,
            } => {
                let target = self.natives.get_perschar_ped_index(pc);
                if self.natives.does_entity_exist(target) {
                    // If P2 was currently borrowing this protagonist, release P2's handle first
                    if self.p2_ped == target {
                        self.p2_ped = Entity::NONE;
                        self.p2_is_perschar = false;
                        self.p2_perschar_hash = 0;
                        self.natives.remove_blip(&mut self.p2_ped_blip);
                    }
                    self.natives.freeze_entity_position(target, false);
                    self.natives.set_entity_collision(target, true);
                    self.natives.set_entity_visible(target, true);
                    self.natives
                        .set_entity_coords_no_offset(target, Vec3::from_arr(saved_pos));
                    self.natives.set_entity_heading(target, saved_heading);
                    self.natives.change_player_ped(target);

                    if self.borrowed_npc_ped.is_valid()
                        && self.natives.does_entity_exist(self.borrowed_npc_ped)
                    {
                        self.natives.delete_ped(self.borrowed_npc_ped);
                    }
                    self.borrowed_npc_ped = Entity::NONE;
                    self.saved_story_ped = Entity::NONE;
                    self.local_char_hash = char_hash;

                    let (inv, entries) = wardrobe::scan_wardrobe(&self.natives, target);
                    self.local_wardrobe_inv = inv;
                    let ui_list: Vec<WardrobeMenuItem> = entries
                        .iter()
                        .map(|e| WardrobeMenuItem {
                            item_id: e.item_id,
                            slot: e.slot,
                            worn: e.worn,
                        })
                        .collect();
                    self.local_wardrobe = entries;
                    overlay::update_snapshot(|s| s.wardrobe_items = ui_list);

                    let mkey = self.natives.get_entity_model(target);
                    self.last_local_outfit =
                        Some(wardrobe::capture_outfit(&self.natives, target, char_hash, mkey));
                    let msg = format!("Switched to {}!", char_display_name(char_hash));
                    overlay::set_toast(msg.clone());
                    events.push(msg);
                    true
                } else if frames >= 180 {
                    overlay::set_toast("Character switch timed out");
                    false
                } else {
                    if frames % 45 == 0 {
                        let _ = self.natives.force_spawn_perschar(pc);
                    }
                    self.local_char_job = Some(LocalCharJob::SwitchStory {
                        char_hash,
                        pc,
                        saved_pos,
                        saved_heading,
                        frames: frames + 1,
                    });
                    false
                }
            }
            LocalCharJob::SwitchNpc { label } => {
                match self
                    .local_npc_spawner
                    .tick(&mut self.spawn_ctx, &self.natives)
                {
                    SpawnOutcome::Pending => {
                        self.local_char_job = Some(LocalCharJob::SwitchNpc { label });
                        false
                    }
                    SpawnOutcome::Ready(npc, key) => {
                        self.natives.set_entity_visible(npc, true);
                        self.natives.set_entity_as_mission_entity(npc);
                        self.natives
                            .set_entity_coords_no_offset(npc, Vec3::from_arr(local_pos));
                        self.natives.set_entity_heading(npc, local_heading);
                        self.natives.change_player_ped(npc);
                        self.natives.give_weapon_loadout_by_idx(
                            npc,
                            self.profile.weapon_loadout_idx as usize,
                        );

                        if self.borrowed_npc_ped.is_valid()
                            && self.borrowed_npc_ped != npc
                            && self.natives.does_entity_exist(self.borrowed_npc_ped)
                        {
                            self.natives.delete_ped(self.borrowed_npc_ped);
                        }
                        self.borrowed_npc_ped = npc;

                        if self.saved_story_ped.is_valid() && self.saved_story_ped != npc {
                            self.natives.set_entity_visible(self.saved_story_ped, false);
                            self.natives
                                .set_entity_collision(self.saved_story_ped, false);
                            self.natives
                                .freeze_entity_position(self.saved_story_ped, true);
                            self.natives
                                .set_entity_invincible(self.saved_story_ped, true);
                        }

                        self.local_char_hash = 0;
                        self.last_local_outfit = Some(OutfitSync {
                            char_hash: 0,
                            model_key: key,
                            outfit_hash: 0,
                            worn_items: Vec::new(),
                        });
                        overlay::set_toast(format!("Switched to {}!", label));
                        events.push(format!("Switched local player to NPC '{}' (0x{:016X})", label, key));
                        true
                    }
                    SpawnOutcome::Failed(e) => {
                        overlay::set_toast("NPC switch failed");
                        events.push(format!("NPC switch failed: {}", e));
                        false
                    }
                }
            }
            LocalCharJob::RebuildClothes {
                char_hash,
                pc,
                saved_pos,
                saved_heading,
                temp_ped,
                stage,
                frames,
            } => {
                match stage {
                    0 => match self
                        .local_npc_spawner
                        .tick(&mut self.spawn_ctx, &self.natives)
                    {
                        SpawnOutcome::Pending => {
                            self.local_char_job = Some(LocalCharJob::RebuildClothes {
                                char_hash,
                                pc,
                                saved_pos,
                                saved_heading,
                                temp_ped,
                                stage: 0,
                                frames: frames + 1,
                            });
                            false
                        }
                        SpawnOutcome::Ready(tmp, _) => {
                            self.natives.set_entity_visible(tmp, false);
                            self.natives.change_player_ped(tmp);
                            self.natives.force_despawn_perschar(pc);
                            self.local_char_job = Some(LocalCharJob::RebuildClothes {
                                char_hash,
                                pc,
                                saved_pos,
                                saved_heading,
                                temp_ped: tmp,
                                stage: 1,
                                frames: 0,
                            });
                            false
                        }
                        SpawnOutcome::Failed(e) => {
                            events.push(format!("Clothes rebuild stand-in failed: {}", e));
                            false
                        }
                    },
                    1 => {
                        let old = self.natives.get_perschar_ped_index(pc);
                        if !self.natives.does_entity_exist(old) || frames >= 45 {
                            let _ = self.natives.force_spawn_perschar(pc);
                            self.local_char_job = Some(LocalCharJob::RebuildClothes {
                                char_hash,
                                pc,
                                saved_pos,
                                saved_heading,
                                temp_ped,
                                stage: 2,
                                frames: 0,
                            });
                        } else {
                            self.local_char_job = Some(LocalCharJob::RebuildClothes {
                                char_hash,
                                pc,
                                saved_pos,
                                saved_heading,
                                temp_ped,
                                stage: 1,
                                frames: frames + 1,
                            });
                        }
                        false
                    }
                    _ => {
                        let new_ped = self.natives.get_perschar_ped_index(pc);
                        if self.natives.does_entity_exist(new_ped) {
                            self.natives.set_entity_visible(new_ped, true);
                            self.natives
                                .set_entity_coords_no_offset(new_ped, Vec3::from_arr(saved_pos));
                            self.natives.set_entity_heading(new_ped, saved_heading);
                            self.natives.change_player_ped(new_ped);
                            if temp_ped.is_valid() && self.natives.does_entity_exist(temp_ped) {
                                self.natives.delete_ped(temp_ped);
                            }
                            let mkey = self.natives.get_entity_model(new_ped);
                            self.last_local_outfit = Some(wardrobe::capture_outfit(
                                &self.natives,
                                new_ped,
                                char_hash,
                                mkey,
                            ));
                            overlay::set_toast("Clothes updated & synced!");
                            true
                        } else if frames >= 150 {
                            if temp_ped.is_valid() && temp_ped != me {
                                self.natives.delete_ped(temp_ped);
                            }
                            overlay::set_toast("Clothes rebuild timed out");
                            false
                        } else {
                            self.local_char_job = Some(LocalCharJob::RebuildClothes {
                                char_hash,
                                pc,
                                saved_pos,
                                saved_heading,
                                temp_ped,
                                stage: 2,
                                frames: frames + 1,
                            });
                            false
                        }
                    }
                }
            }
        }
    }

    fn sync_player2(
        &mut self,
        local_me: Entity,
        remote_player: Option<&PlayerState>,
        remote_vehicle: Option<&VehicleState>,
        remote_outfit: Option<&OutfitSync>,
        events: &mut Vec<String>,
    ) {
        // --- A. Player 2 Ped spawning (supports real Jason/Lucia PERSCHAR + custom NPC models!) ---
        let p2_alive = self.p2_ped.is_valid() && self.natives.does_entity_exist(self.p2_ped);
        if !p2_alive {
            self.p2_ped = Entity::NONE;
            self.p2_is_perschar = false;
            self.p2_perschar_hash = 0;
            self.natives.remove_blip(&mut self.p2_ped_blip);
        }

        // Check if P2 switched character (e.g., Jason <-> Lucia or NPC model swap)
        if let Some(rp) = remote_player {
            let same_story_char = (rp.char_hash == CHAR_JASON || rp.char_hash == CHAR_LUCIA)
                && rp.char_hash == self.local_char_hash;
            if same_story_char && !self.p2_same_char_notified {
                self.p2_same_char_notified = true;
                let other = if self.local_char_hash == CHAR_JASON {
                    "Lucia"
                } else {
                    "Jason"
                };
                overlay::set_toast(format!(
                    "Both on {}! Press F5 -> {} for full clothes sync",
                    char_display_name(self.local_char_hash),
                    other
                ));
            } else if !same_story_char {
                self.p2_same_char_notified = false;
            }
            let want_perschar = (rp.char_hash == CHAR_JASON || rp.char_hash == CHAR_LUCIA)
                && rp.char_hash != self.local_char_hash;
            if p2_alive {
                let char_changed = if want_perschar {
                    !self.p2_is_perschar || self.p2_perschar_hash != rp.char_hash
                } else {
                    self.p2_is_perschar
                        || (rp.model_key != 0 && self.p2_ped_model_key != 0 && self.p2_ped_model_key != rp.model_key)
                };
                if char_changed && self.p2_perschar_job.is_none() && !self.p2_ped_spawner.is_busy() {
                    self.natives.remove_blip(&mut self.p2_ped_blip);
                    if !self.p2_is_perschar {
                        self.natives.delete_ped(self.p2_ped);
                    }
                    self.p2_ped = Entity::NONE;
                    self.p2_is_perschar = false;
                    self.p2_perschar_hash = 0;
                    self.p2_ped_model_key = 0;
                    self.p2_last_applied_outfit = None;
                }
            }

            let alive_now = self.p2_ped.is_valid() && self.natives.does_entity_exist(self.p2_ped);
            if !alive_now && self.p2_perschar_job.is_none() && !self.p2_ped_spawner.is_busy() {
                if self.p2_ped_spawn_cooldown > 0 {
                    self.p2_ped_spawn_cooldown -= 1;
                } else if is_valid_world_pos(rp.pos) {
                    if want_perschar {
                        let pc = self.natives.create_persistent_character(rp.char_hash);
                        if self.natives.is_persistent_character_valid(pc) {
                            let existing = self.natives.get_perschar_ped_index(pc);
                            if !self.natives.does_entity_exist(existing) {
                                let _ = self.natives.force_spawn_perschar(pc);
                            }
                            self.p2_perschar_job = Some(P2PerscharJob::Spawning {
                                char_hash: rp.char_hash,
                                pc,
                                frames: 0,
                            });
                            events.push(format!(
                                "Claiming persistent {} for Player 2...",
                                char_display_name(rp.char_hash)
                            ));
                        } else {
                            // Story hasn't unlocked the other protagonist yet -> fall back to async ped model
                            let fallback = model_key(DEFAULT_P2_PED_MODEL);
                            self.p2_ped_spawner.start(
                                &self.natives,
                                SpawnKind::Ped,
                                rp.model_key,
                                fallback,
                                Vec3::from_arr(rp.pos),
                                rp.heading,
                            );
                        }
                    } else {
                        let fallback = model_key(DEFAULT_P2_PED_MODEL);
                        self.p2_ped_spawner.start(
                            &self.natives,
                            SpawnKind::Ped,
                            rp.model_key,
                            fallback,
                            Vec3::from_arr(rp.pos),
                            rp.heading,
                        );
                        events.push(format!(
                            "Spawning Player 2 ped (model=0x{:016X})...",
                            if rp.model_key != 0 { rp.model_key } else { fallback }
                        ));
                    }
                }
            }
        }

        // Advance P2 persistent character spawn / clothes rebuild job
        if let Some(pjob) = self.p2_perschar_job.take() {
            match pjob {
                P2PerscharJob::Spawning {
                    char_hash,
                    pc,
                    frames,
                } => {
                    let ped = self.natives.get_perschar_ped_index(pc);
                    if self.natives.does_entity_exist(ped) && ped != local_me {
                        self.natives.harden_puppet_ped(ped);
                        self.natives.give_basic_weapon_loadout(ped);
                        if let Some(rp) = remote_player {
                            if is_valid_world_pos(rp.pos) {
                                self.natives
                                    .set_entity_coords_no_offset(ped, Vec3::from_arr(rp.pos));
                                self.natives.set_entity_heading(ped, rp.heading);
                            }
                        }
                        self.p2_ped = ped;
                        self.p2_is_perschar = true;
                        self.p2_perschar_hash = char_hash;
                        self.p2_ped_model_key = self.natives.get_entity_model(ped);
                        self.p2_last_weapon = 0;
                        let pos = self
                            .natives
                            .get_entity_coords(ped)
                            .unwrap_or_default();
                        attach_blip(
                            &self.natives,
                            &mut self.p2_ped_blip,
                            ped,
                            pos,
                            "blip_style_friendly",
                            "blip_npc_large",
                            true,
                        );
                        events.push(format!(
                            "PLAYER 2 ({}) VISIBLE IN WORLD WITH CLOTHES SYNC!",
                            char_display_name(char_hash)
                        ));
                    } else if frames >= 150 {
                        self.p2_ped_spawn_cooldown = 120;
                    } else {
                        self.p2_perschar_job = Some(P2PerscharJob::Spawning {
                            char_hash,
                            pc,
                            frames: frames + 1,
                        });
                    }
                }
                P2PerscharJob::RebuildingClothes {
                    char_hash,
                    pc,
                    stage,
                    frames,
                } => {
                    if stage == 0 {
                        let old = self.natives.get_perschar_ped_index(pc);
                        if !self.natives.does_entity_exist(old) || frames >= 45 {
                            let _ = self.natives.force_spawn_perschar(pc);
                            self.p2_perschar_job = Some(P2PerscharJob::RebuildingClothes {
                                char_hash,
                                pc,
                                stage: 1,
                                frames: 0,
                            });
                        } else {
                            self.p2_perschar_job = Some(P2PerscharJob::RebuildingClothes {
                                char_hash,
                                pc,
                                stage: 0,
                                frames: frames + 1,
                            });
                        }
                    } else {
                        let new_ped = self.natives.get_perschar_ped_index(pc);
                        if self.natives.does_entity_exist(new_ped) && new_ped != local_me {
                            self.natives.harden_puppet_ped(new_ped);
                            self.natives.give_basic_weapon_loadout(new_ped);
                            if let Some(rp) = remote_player {
                                if is_valid_world_pos(rp.pos) {
                                    self.natives.set_entity_coords_no_offset(
                                        new_ped,
                                        Vec3::from_arr(rp.pos),
                                    );
                                    self.natives.set_entity_heading(new_ped, rp.heading);
                                }
                            }
                            self.p2_ped = new_ped;
                            self.p2_is_perschar = true;
                            self.p2_perschar_hash = char_hash;
                            let pos = self.natives.get_entity_coords(new_ped).unwrap_or_default();
                            attach_blip(
                                &self.natives,
                                &mut self.p2_ped_blip,
                                new_ped,
                                pos,
                                "blip_style_friendly",
                                "blip_npc_large",
                                true,
                            );
                            events.push(format!(
                                "Applied Player 2 synced clothes to {}!",
                                char_display_name(char_hash)
                            ));
                        } else if frames < 150 {
                            self.p2_perschar_job = Some(P2PerscharJob::RebuildingClothes {
                                char_hash,
                                pc,
                                stage: 1,
                                frames: frames + 1,
                            });
                        }
                    }
                }
            }
        }

        // Advance async non-perschar P2 ped spawner
        match self.p2_ped_spawner.tick(&mut self.spawn_ctx, &self.natives) {
            SpawnOutcome::Pending => {}
            SpawnOutcome::Ready(ped, actual_key) => {
                self.natives.harden_puppet_ped(ped);
                self.natives.give_basic_weapon_loadout(ped);
                self.p2_ped = ped;
                self.p2_ped_model_key = actual_key;
                self.p2_is_perschar = false;
                self.p2_perschar_hash = 0;
                self.p2_last_weapon = 0;
                let pos = self
                    .natives
                    .get_entity_coords(ped)
                    .or_else(|| remote_player.map(|r| Vec3::from_arr(r.pos)))
                    .unwrap_or_default();
                attach_blip(
                    &self.natives,
                    &mut self.p2_ped_blip,
                    ped,
                    pos,
                    "blip_style_friendly",
                    "blip_npc_large",
                    true,
                );
                events.push(format!(
                    "PLAYER 2 PED VISIBLE IN WORLD! (model=0x{:016X}, blip={})",
                    actual_key, self.p2_ped_blip
                ));
            }
            SpawnOutcome::Failed(e) => {
                self.p2_ped_spawn_cooldown = 120;
                events.push(format!("Player 2 ped spawn failed (will retry): {}", e));
            }
        }

        // Apply synced clothes when Player 2 is a persistent story character (Jason / Lucia)
        if self.p2_is_perschar
            && self.p2_perschar_hash != 0
            && self.p2_perschar_job.is_none()
            && self.p2_ped.is_valid()
            && self.natives.does_entity_exist(self.p2_ped)
        {
            if let Some(ro) = remote_outfit {
                if ro.char_hash == self.p2_perschar_hash
                    && self.p2_last_applied_outfit.as_ref() != Some(ro)
                {
                    let (changed, matched, total) = wardrobe::apply_outfit_to_inventory(
                        &self.natives,
                        self.p2_ped,
                        self.p2_perschar_hash,
                        ro,
                    );
                    self.p2_last_applied_outfit = Some(ro.clone());
                    events.push(format!(
                        "Wardrobe sync for {}: matched {}/{} worn items (preset=0x{:08X}, rebuild={})",
                        char_display_name(self.p2_perschar_hash),
                        matched,
                        total,
                        ro.outfit_hash,
                        changed
                    ));
                    if changed {
                        let pc = self.natives.create_persistent_character(self.p2_perschar_hash);
                        if self.natives.is_persistent_character_valid(pc) {
                            self.natives.force_despawn_perschar(pc);
                            self.p2_perschar_job = Some(P2PerscharJob::RebuildingClothes {
                                char_hash: self.p2_perschar_hash,
                                pc,
                                stage: 0,
                                frames: 0,
                            });
                        }
                    }
                }
            }
        }

        // --- B. Player 2 Personal Vehicle spawning ---
        let veh_alive = self.p2_veh.is_valid() && self.natives.does_entity_exist(self.p2_veh);
        if !veh_alive {
            self.p2_veh = Entity::NONE;
            self.p2_veh_model_key = 0;
            self.natives.remove_blip(&mut self.p2_veh_blip);
        }

        if let Some(rv) = remote_vehicle {
            if rv.model_key != 0 && is_valid_world_pos(rv.pos) {
                let model_changed = veh_alive && self.p2_veh_model_key != rv.model_key;
                if (!veh_alive || model_changed)
                    && !self.p2_veh_spawner.is_busy()
                    && self.p2_veh_spawn_cooldown == 0
                {
                    if model_changed {
                        self.natives.remove_blip(&mut self.p2_veh_blip);
                        self.natives.delete_vehicle(self.p2_veh);
                        self.p2_veh = Entity::NONE;
                    }
                    let fallback = model_key(DEFAULT_P2_VEHICLE_MODEL);
                    self.p2_veh_spawner.start(
                        &self.natives,
                        SpawnKind::Vehicle,
                        rv.model_key,
                        fallback,
                        Vec3::from_arr(rv.pos),
                        rv.heading,
                    );
                    events.push(format!(
                        "Spawning Player 2 vehicle (model=0x{:016X})...",
                        rv.model_key
                    ));
                }
            }
        }
        if self.p2_veh_spawn_cooldown > 0 {
            self.p2_veh_spawn_cooldown -= 1;
        }

        match self.p2_veh_spawner.tick(&mut self.spawn_ctx, &self.natives) {
            SpawnOutcome::Pending => {}
            SpawnOutcome::Ready(veh, actual_key) => {
                self.natives.setup_vehicle(veh);
                self.p2_veh = veh;
                self.p2_veh_model_key = actual_key;
                let vpos = self
                    .natives
                    .get_entity_coords(veh)
                    .or_else(|| remote_vehicle.map(|r| Vec3::from_arr(r.pos)))
                    .unwrap_or_default();
                attach_blip(
                    &self.natives,
                    &mut self.p2_veh_blip,
                    veh,
                    vpos,
                    "blip_style_personal_vehicle",
                    "blip_car",
                    false,
                );
                events.push(format!(
                    "PLAYER 2 VEHICLE VISIBLE IN WORLD! (model=0x{:016X}, blip={})",
                    actual_key, self.p2_veh_blip
                ));
            }
            SpawnOutcome::Failed(e) => {
                self.p2_veh_spawn_cooldown = 180;
                events.push(format!("Player 2 vehicle spawn failed (will retry): {}", e));
            }
        }

        // --- C. Smooth locomotion & physics-driven vehicle sync ---
        let p2_ok = self.p2_ped.is_valid() && self.natives.does_entity_exist(self.p2_ped);
        let veh_ok = self.p2_veh.is_valid() && self.natives.does_entity_exist(self.p2_veh);

        let p2_in_veh = remote_player
            .map(|r| (r.flags & FLAG_IN_VEHICLE) != 0)
            .unwrap_or(false)
            || remote_vehicle.map(|v| v.occupied).unwrap_or(false);

        if veh_ok {
            if let Some(rv) = remote_vehicle {
                if is_valid_world_pos(rv.pos) {
                    let local_driving_p2_car =
                        self.natives.get_ped_in_vehicle_seat(self.p2_veh, -1) == local_me;
                    if rv.occupied && !local_driving_p2_car {
                        let cur = self
                            .natives
                            .get_entity_coords(self.p2_veh)
                            .map(|v| v.to_arr())
                            .unwrap_or(rv.pos);
                        let dist = dist3(cur, rv.pos);
                        if dist > 10.0 {
                            self.natives
                                .set_entity_coords_no_offset(self.p2_veh, Vec3::from_arr(rv.pos));
                            self.natives.set_entity_heading(self.p2_veh, rv.heading);
                            self.natives
                                .set_entity_velocity(self.p2_veh, Vec3::from_arr(rv.vel));
                        } else if rv.speed < 0.25 && dist < 0.8 {
                            self.natives
                                .set_entity_velocity(self.p2_veh, Vec3::from_arr([0.0, 0.0, 0.0]));
                            let cur_h = self.natives.get_entity_heading(self.p2_veh);
                            self.natives
                                .set_entity_heading(self.p2_veh, lerp_angle_rad(cur_h, rv.heading, 0.35));
                        } else {
                            let corr = [
                                (rv.pos[0] - cur[0]) * 3.5,
                                (rv.pos[1] - cur[1]) * 3.5,
                                (rv.pos[2] - cur[2]).clamp(-2.5, 2.5) * 1.8,
                            ];
                            let v_cmd = [
                                rv.vel[0] + corr[0],
                                rv.vel[1] + corr[1],
                                rv.vel[2] + corr[2],
                            ];
                            self.natives
                                .set_entity_velocity(self.p2_veh, Vec3::from_arr(v_cmd));
                            let cur_h = self.natives.get_entity_heading(self.p2_veh);
                            self.natives
                                .set_entity_heading(self.p2_veh, lerp_angle_rad(cur_h, rv.heading, 0.42));
                            self.natives.set_vehicle_steer_bias(self.p2_veh, rv.steer);
                        }
                    } else if !rv.occupied && !local_driving_p2_car {
                        let cur = self
                            .natives
                            .get_entity_coords(self.p2_veh)
                            .map(|v| v.to_arr())
                            .unwrap_or(rv.pos);
                        if dist3(cur, rv.pos) > 12.0 {
                            self.natives
                                .set_entity_coords_no_offset(self.p2_veh, Vec3::from_arr(rv.pos));
                            self.natives.set_entity_heading(self.p2_veh, rv.heading);
                        }
                    }

                    if self.p2_veh_blip != 0 && self.natives.does_blip_exist(self.p2_veh_blip) {
                        if let Some(c) = self.natives.get_entity_coords(self.p2_veh) {
                            self.natives.blip_set_coords(self.p2_veh_blip, c);
                        }
                    }
                }
            }
        }

        if p2_ok {
            if let Some(rp) = remote_player {
                if p2_in_veh && veh_ok {
                    self.p2_last_task_target = None;
                    let seat = remote_vehicle.map(|v| v.seat_index as i32).unwrap_or(-1);
                    if self.natives.get_ped_in_vehicle_seat(self.p2_veh, seat) != self.p2_ped {
                        self.natives
                            .set_ped_into_vehicle(self.p2_ped, self.p2_veh, seat);
                    }
                } else if is_valid_world_pos(rp.pos) {
                    if self.natives.is_ped_in_any_vehicle(self.p2_ped) {
                        self.natives.task_leave_any_vehicle(self.p2_ped);
                        self.p2_last_task_target = None;
                    } else {
                        let cur = self
                            .natives
                            .get_entity_coords(self.p2_ped)
                            .map(|v| v.to_arr())
                            .unwrap_or(rp.pos);
                        let dx = rp.pos[0] - cur[0];
                        let dy = rp.pos[1] - cur[1];
                        let dz = rp.pos[2] - cur[2];
                        let dist_xy = (dx * dx + dy * dy).sqrt();
                        let dist_3d = (dx * dx + dy * dy + dz * dz).sqrt();
                        let vel_xy = (rp.vel[0] * rp.vel[0] + rp.vel[1] * rp.vel[1]).sqrt();
                        let eff_speed = rp.speed.max(vel_xy);

                        if dist_3d > 10.0 || dz.abs() > 3.0 {
                            self.natives.clear_ped_tasks_immediately(self.p2_ped);
                            self.natives
                                .set_entity_coords_no_offset(self.p2_ped, Vec3::from_arr(rp.pos));
                            self.natives.set_entity_heading(self.p2_ped, rp.heading);
                            self.p2_last_task_target = None;
                            self.p2_last_moving = false;
                        } else if eff_speed > 0.18 || dist_xy > 0.30 {
                            // Continuous RAGE 9 moveBlendRatio: 1.0 = walk, 2.0 = jog, 3.0 = sprint
                            let mut blend = if (rp.flags & FLAG_SPRINTING) != 0 || eff_speed > 4.4 {
                                3.0
                            } else if eff_speed > 2.2 {
                                1.6 + ((eff_speed - 2.2) / 2.2).clamp(0.0, 1.0) * 1.1
                            } else {
                                1.0 + (eff_speed / 2.2).clamp(0.0, 1.0) * 0.6
                            };
                            if dist_xy > 2.4 {
                                blend = 3.0;
                            } else if dist_xy > 1.2 {
                                blend = blend.max(2.1);
                            }

                            // Project a continuous forward carrot so RAGE locomotion never stutters between updates
                            let (dir_x, dir_y) = if vel_xy > 0.25 {
                                (rp.vel[0] / vel_xy, rp.vel[1] / vel_xy)
                            } else if dist_xy > 0.05 {
                                (dx / dist_xy, dy / dist_xy)
                            } else {
                                (-rp.heading.sin(), rp.heading.cos())
                            };
                            let lead = (eff_speed * 0.45 + 0.85).clamp(0.85, 3.0);
                            let lookahead = [
                                rp.pos[0] + dir_x * lead,
                                rp.pos[1] + dir_y * lead,
                                rp.pos[2],
                            ];

                            let target_shifted = self
                                .p2_last_task_target
                                .map(|prev| dist3(prev, lookahead) > 0.35)
                                .unwrap_or(true);
                            let blend_changed = (blend - self.p2_last_blend).abs() > 0.35;
                            let interval_elapsed =
                                self.frames_run.saturating_sub(self.p2_last_task_frame) >= 6;

                            if !self.p2_last_moving
                                || blend_changed
                                || (target_shifted && interval_elapsed)
                            {
                                self.p2_last_task_frame = self.frames_run;
                                self.p2_last_task_target = Some(lookahead);
                                self.p2_last_moving = true;
                                self.p2_last_blend = blend;
                                self.natives.task_go_straight_to_coord(
                                    self.p2_ped,
                                    Vec3::from_arr(lookahead),
                                    blend,
                                    rp.heading,
                                );
                            }

                            // Gentle velocity spring when lagging > 0.55m (keeps ped glued without killing leg anims!)
                            if dist_xy > 0.55 {
                                let vz = if rp.vel[2] > 1.8 && dz > 0.35 {
                                    rp.vel[2]
                                } else {
                                    0.0
                                };
                                let v_corr = [
                                    rp.vel[0] + dx * 2.2,
                                    rp.vel[1] + dy * 2.2,
                                    vz,
                                ];
                                self.natives
                                    .set_entity_velocity(self.p2_ped, Vec3::from_arr(v_corr));
                            } else if rp.vel[2] > 2.2 && dz > 0.4 {
                                self.natives.set_entity_velocity(
                                    self.p2_ped,
                                    Vec3::from_arr([rp.vel[0], rp.vel[1], rp.vel[2]]),
                                );
                            }
                        } else {
                            // Peer stopped -> cleanly transition to natural idle stance + smooth real-time turning!
                            if self.p2_last_moving {
                                self.natives.clear_ped_tasks_immediately(self.p2_ped);
                                self.p2_last_moving = false;
                                self.p2_last_task_target = None;
                            }
                            let cur_h = self.natives.get_entity_heading(self.p2_ped);
                            let next_h = lerp_angle_rad(cur_h, rp.heading, 0.32);
                            self.natives.set_entity_heading(self.p2_ped, next_h);
                        }
                    }

                    if rp.weapon_hash != 0 && rp.weapon_hash != self.p2_last_weapon {
                        self.natives
                            .set_current_ped_weapon(self.p2_ped, rp.weapon_hash);
                        self.p2_last_weapon = rp.weapon_hash;
                    }
                }

                if self.p2_ped_blip != 0 && self.natives.does_blip_exist(self.p2_ped_blip) {
                    if let Some(c) = self.natives.get_entity_coords(self.p2_ped) {
                        self.natives.blip_set_coords(self.p2_ped_blip, c);
                    }
                }
            }
        }
    }

    fn despawn_player2(&mut self, events: &mut Vec<String>) {
        self.p2_ped_spawner.cancel(self.base, &self.natives);
        self.p2_veh_spawner.cancel(self.base, &self.natives);
        self.p2_perschar_job = None;
        self.p2_last_applied_outfit = None;
        let mut removed = false;
        if self.p2_ped_blip != 0 {
            self.natives.remove_blip(&mut self.p2_ped_blip);
        }
        if self.p2_veh_blip != 0 {
            self.natives.remove_blip(&mut self.p2_veh_blip);
        }
        if self.p2_ped.is_valid() {
            // Never delete a persistent story protagonist; only delete async-spawned NPC peds
            if !self.p2_is_perschar && self.natives.does_entity_exist(self.p2_ped) {
                self.natives.delete_ped(self.p2_ped);
                removed = true;
            }
            self.p2_ped = Entity::NONE;
            self.p2_is_perschar = false;
            self.p2_perschar_hash = 0;
            self.p2_ped_model_key = 0;
        }
        if self.p2_veh.is_valid() {
            if self.natives.does_entity_exist(self.p2_veh) {
                self.natives.delete_vehicle(self.p2_veh);
                removed = true;
            }
            self.p2_veh = Entity::NONE;
            self.p2_veh_model_key = 0;
        }
        if removed {
            events.push("Peer disconnected — cleaned up Player 2 entities & blips.".to_string());
        }
    }
}

fn attach_blip(
    natives: &NativeTable,
    slot: &mut i32,
    entity: Entity,
    pos: Vec3,
    style_name: &str,
    icon_name: &str,
    pulse: bool,
) {
    if *slot != 0 {
        natives.remove_blip(slot);
    }
    let mut b = natives.blip_add_for_coords(joaat(style_name), pos);
    if b != 0 {
        natives.blip_set_sprite(b, joaat(icon_name));
        b = natives.blip_attach_to_entity(b, entity);
        natives.blip_set_scale(b, 1.0);
        if pulse {
            natives.blip_add_modifier(b, joaat("blip_modifier_pulse_forever"));
        }
        *slot = b;
    }
}

pub fn build_local_player_packet(seq: u32, tick_ms: u32, sh: &SharedBridge) -> PlayerState {
    if sh.has_live_player {
        let mut flags = if sh.local_in_vehicle {
            FLAG_IN_VEHICLE
        } else {
            FLAG_ON_FOOT
        };
        if !sh.local_in_vehicle && sh.local_speed > 4.8 {
            flags |= FLAG_SPRINTING;
        }
        PlayerState {
            seq,
            tick_ms,
            pos: sh.local_pos,
            vel: sh.local_vel,
            heading: sh.local_heading,
            speed: sh.local_speed,
            flags,
            weapon_hash: sh.local_weapon_hash,
            model_key: sh.local_model_key,
            char_hash: sh.local_char_hash,
        }
    } else {
        PlayerState {
            seq,
            tick_ms,
            ..PlayerState::default()
        }
    }
}

fn is_valid_world_pos(p: [f32; 3]) -> bool {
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
