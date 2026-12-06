use crate::natives::{
    id, seh_call_u64_fn1, seh_call_void_fn2, seh_is_readable, seh_read_gs_qword, seh_read_mem,
    Entity, NativeTable, Vec3,
};
use std::ffi::c_void;

// Verified GTA VI Xbox Series 1.0.2.1 (TimeDateStamp = 1794606036) async spawn constants
const K_PIN_RVA: usize = 0x0381_A110;
const K_UNPIN_RVA: usize = 0x0205_D410;
const K_PED_TASK_TYPE: u64 = 0x50C4_00F3_3D4A_0D55;
const K_VEHICLE_TASK_TYPE: u64 = 0xB160_382E_3F59_FF92;
const MAX_WAIT_FRAMES: u32 = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpawnKind {
    Ped,
    Vehicle,
}

#[derive(Debug, Clone)]
pub enum SpawnOutcome {
    Pending,
    Ready(Entity, u64),
    Failed(String),
}

enum JobPhase {
    LoadingModel {
        kind: SpawnKind,
        model_key: u64,
        fallback_key: u64,
        used_fallback: bool,
        pos: Vec3,
        heading: f32,
        frames: u32,
    },
    PollingTask {
        model_key: u64,
        holder: [u64; 4],
        frames: u32,
    },
}

/// Non-blocking, frame-driven RAGE 9 async ped/vehicle spawner.
/// Runs 100% on the elected game script thread (zero Windows Fibers, SEH-protected).
pub struct AsyncSpawnJob {
    phase: Option<JobPhase>,
}

impl AsyncSpawnJob {
    pub fn new() -> Self {
        Self { phase: None }
    }

    pub fn is_busy(&self) -> bool {
        self.phase.is_some()
    }

    pub fn cancel(&mut self, base: usize, natives: &NativeTable) {
        if let Some(phase) = self.phase.take() {
            match phase {
                JobPhase::LoadingModel { model_key, .. } => {
                    natives.set_model_as_no_longer_needed(model_key);
                }
                JobPhase::PollingTask {
                    model_key,
                    mut holder,
                    ..
                } => {
                    unsafe {
                        let _ = seh_call_void_fn2(
                            (base + K_UNPIN_RVA) as *mut c_void,
                            holder.as_mut_ptr() as *mut c_void,
                            std::ptr::null_mut(),
                        );
                    }
                    natives.set_model_as_no_longer_needed(model_key);
                }
            }
        }
    }

    pub fn start(
        &mut self,
        natives: &NativeTable,
        kind: SpawnKind,
        model_key: u64,
        fallback_key: u64,
        pos: Vec3,
        heading: f32,
    ) {
        let initial_key = if model_key != 0 {
            model_key
        } else {
            fallback_key
        };
        let used_fallback = initial_key == fallback_key;
        natives.request_model(initial_key);
        self.phase = Some(JobPhase::LoadingModel {
            kind,
            model_key: initial_key,
            fallback_key,
            used_fallback,
            pos,
            heading,
            frames: 0,
        });
    }

    /// Advances the active spawn job by one game frame.
    pub fn tick(
        &mut self,
        ctx: &mut SpawnContext,
        natives: &NativeTable,
    ) -> SpawnOutcome {
        let Some(phase) = self.phase.take() else {
            return SpawnOutcome::Pending;
        };

        match phase {
            JobPhase::LoadingModel {
                kind,
                model_key,
                fallback_key,
                used_fallback,
                pos,
                heading,
                frames,
            } => {
                if natives.has_model_loaded(model_key) {
                    match kick_async_create(ctx, natives, kind, model_key, pos, heading) {
                        Ok(holder) => {
                            self.phase = Some(JobPhase::PollingTask {
                                model_key,
                                holder,
                                frames: 0,
                            });
                            SpawnOutcome::Pending
                        }
                        Err(e) => {
                            natives.set_model_as_no_longer_needed(model_key);
                            SpawnOutcome::Failed(e)
                        }
                    }
                } else if frames >= MAX_WAIT_FRAMES {
                    natives.set_model_as_no_longer_needed(model_key);
                    if !used_fallback && fallback_key != 0 && fallback_key != model_key {
                        natives.request_model(fallback_key);
                        self.phase = Some(JobPhase::LoadingModel {
                            kind,
                            model_key: fallback_key,
                            fallback_key,
                            used_fallback: true,
                            pos,
                            heading,
                            frames: 0,
                        });
                        SpawnOutcome::Pending
                    } else {
                        SpawnOutcome::Failed(format!(
                            "model 0x{:016X} timed out streaming after {} frames",
                            model_key, frames
                        ))
                    }
                } else {
                    if frames % 30 == 0 {
                        natives.request_model(model_key);
                    }
                    self.phase = Some(JobPhase::LoadingModel {
                        kind,
                        model_key,
                        fallback_key,
                        used_fallback,
                        pos,
                        heading,
                        frames: frames + 1,
                    });
                    SpawnOutcome::Pending
                }
            }
            JobPhase::PollingTask {
                model_key,
                mut holder,
                frames,
            } => {
                let strong_handle = holder[0] as u32;
                if let Some(at) = ctx.resolve_strong(strong_handle) {
                    let mut q = [0u64; 8];
                    if rd_slice(at, &mut q) && ((q[2] >> 16) & 0xFF) == 5 {
                        unsafe {
                            let _ = seh_call_void_fn2(
                                (ctx.base + K_UNPIN_RVA) as *mut c_void,
                                holder.as_mut_ptr() as *mut c_void,
                                std::ptr::null_mut(),
                            );
                        }
                        natives.set_model_as_no_longer_needed(model_key);
                        if q[4] != 0 {
                            return SpawnOutcome::Failed(format!(
                                "game refused async spawn for model 0x{:016X} (error obj 0x{:X})",
                                model_key, q[4]
                            ));
                        }
                        let ent = Entity { a: q[5], b: q[6] };
                        if ent.is_valid() {
                            // Async-created GTA VI entities start invisible!
                            natives.set_entity_visible(ent, true);
                            return SpawnOutcome::Ready(ent, model_key);
                        }
                        return SpawnOutcome::Failed("async spawn returned invalid Entity".to_string());
                    }
                }

                if frames >= MAX_WAIT_FRAMES {
                    unsafe {
                        let _ = seh_call_void_fn2(
                            (ctx.base + K_UNPIN_RVA) as *mut c_void,
                            holder.as_mut_ptr() as *mut c_void,
                            std::ptr::null_mut(),
                        );
                    }
                    natives.set_model_as_no_longer_needed(model_key);
                    SpawnOutcome::Failed(format!(
                        "async spawn task timed out after {} frames (model 0x{:016X})",
                        frames, model_key
                    ))
                } else {
                    self.phase = Some(JobPhase::PollingTask {
                        model_key,
                        holder,
                        frames: frames + 1,
                    });
                    SpawnOutcome::Pending
                }
            }
        }
    }
}

/// Cached TLS slot & program type token resolver for GTA VI 1.0.2.1 async spawning.
pub struct SpawnContext {
    pub base: usize,
    pub size: usize,
    tls_slot: Option<i32>,
    cached_ped_token: Option<(u64, u32)>,
    cached_veh_token: Option<(u64, u32)>,
    scratch_recs: Vec<u8>,
}

impl SpawnContext {
    pub fn new(base: usize, size: usize) -> Self {
        Self {
            base,
            size,
            tls_slot: None,
            cached_ped_token: None,
            cached_veh_token: None,
            scratch_recs: vec![0u8; 136 * 256],
        }
    }

    fn in_game(&self, p: u64) -> bool {
        let b = self.base as u64;
        p >= b && p < b.saturating_add(self.size as u64)
    }

    fn block_at(&self, slot: i32) -> Option<u64> {
        let tls_arr = unsafe { seh_read_gs_qword(0x58) };
        let mut blk: u64 = 0;
        if rd_val(tls_arr.wrapping_add((slot as u64) * 8), &mut blk) && blk != 0 {
            Some(blk)
        } else {
            None
        }
    }

    fn program_via(&self, slot: i32) -> Option<u64> {
        let blk = self.block_at(slot)?;
        let mut ctx: u64 = 0;
        let mut vt: u64 = 0;
        let mut f4: u64 = 0;
        if !rd_val(blk + 0x1478, &mut ctx) || ctx == 0 {
            return None;
        }
        if !rd_val(ctx, &mut vt) || !self.in_game(vt) {
            return None;
        }
        if !rd_val(vt + 0x20, &mut f4) || !self.in_game(f4) {
            return None;
        }
        let mut prog: u64 = 0;
        let exc = unsafe { seh_call_u64_fn1(f4 as *mut c_void, ctx, &mut prog) };
        if exc != 0 || prog == 0 {
            return None;
        }
        let mut count: u32 = 0;
        let mut tab: u64 = 0;
        if !rd_val(prog + 0x144, &mut count) || count == 0 {
            return None;
        }
        if !rd_val(prog + 0x148, &mut tab) || unsafe { seh_is_readable(tab, 24) } == 0 {
            return None;
        }
        Some(prog)
    }

    pub fn script_program(&mut self) -> Option<u64> {
        if let Some(slot) = self.tls_slot {
            if let Some(p) = self.program_via(slot) {
                return Some(p);
            }
        }
        for k in 0..128 {
            if let Some(p) = self.program_via(k) {
                self.tls_slot = Some(k);
                return Some(p);
            }
        }
        None
    }

    pub fn token_for(&mut self, type_hash: u64) -> Option<u32> {
        let prog = self.script_program()?;
        if type_hash == K_PED_TASK_TYPE {
            if let Some((cp, tok)) = self.cached_ped_token {
                if cp == prog {
                    return Some(tok);
                }
            }
        } else if type_hash == K_VEHICLE_TASK_TYPE {
            if let Some((cp, tok)) = self.cached_veh_token {
                if cp == prog {
                    return Some(tok);
                }
            }
        }

        let mut tab: u64 = 0;
        let mut count: u32 = 0;
        if !rd_val(prog + 0x148, &mut tab) || !rd_val(prog + 0x144, &mut count) {
            return None;
        }

        #[repr(C)]
        #[derive(Default)]
        struct TypeRange {
            module: u64,
            _x: u64,
            base: u32,
            end: u32,
        }

        for i in 0..count.min(64) {
            let mut e = TypeRange::default();
            let mut recs: u64 = 0;
            if !rd_val(tab + (i as u64) * 24, &mut e) || !rd_val(e.module + 0x30, &mut recs) {
                continue;
            }
            let mut first = e.base;
            while first < e.end {
                let n = (e.end - first).min(256) as usize;
                let byte_len = n * 136;
                let addr = recs + ((first - e.base) as u64) * 136;
                let ok = unsafe {
                    seh_read_mem(addr, self.scratch_recs.as_mut_ptr() as *mut c_void, byte_len)
                } != 0;
                if !ok {
                    break;
                }
                for k in 0..n {
                    let off = k * 136 + 0x10;
                    let h = u64::from_le_bytes(
                        self.scratch_recs[off..off + 8].try_into().unwrap(),
                    );
                    if h == type_hash {
                        let tok = first + (k as u32);
                        if type_hash == K_PED_TASK_TYPE {
                            self.cached_ped_token = Some((prog, tok));
                        } else if type_hash == K_VEHICLE_TASK_TYPE {
                            self.cached_veh_token = Some((prog, tok));
                        }
                        return Some(tok);
                    }
                }
                first += n as u32;
            }
        }
        None
    }

    pub fn resolve_strong(&mut self, handle: u32) -> Option<u64> {
        if self.tls_slot.is_none() {
            self.script_program()?;
        }
        let blk = self.block_at(self.tls_slot?)?;
        let mut ctx_ptr: u64 = 0;
        let mut slots: u64 = 0;
        let mut stride: u32 = 0;
        if !rd_val(blk + 0x1470, &mut ctx_ptr) || ctx_ptr == 0 {
            return None;
        }
        if !rd_val(ctx_ptr + 0x1610, &mut slots) || !rd_val(ctx_ptr + 0x161C, &mut stride) {
            return None;
        }
        let idx = ((handle >> 4) & 0x00FF_FFFF) as u64;
        let mut val: u64 = 0;
        if !rd_val(slots + idx * (stride as u64), &mut val) {
            return None;
        }
        let ptr = val & 0x00FF_FFFF_FFFF_FFFF;
        if ptr != 0 { Some(ptr) } else { None }
    }
}

fn kick_async_create(
    ctx: &mut SpawnContext,
    natives: &NativeTable,
    kind: SpawnKind,
    model_key: u64,
    pos: Vec3,
    heading: f32,
) -> Result<[u64; 4], String> {
    let pos_cells = pos.cells();
    let h_cell = heading.to_bits() as u64;

    let task: u64 = match kind {
        SpawnKind::Ped => {
            let token = ctx
                .token_for(K_PED_TASK_TYPE)
                .ok_or_else(|| "could not resolve ped task token in current script program".to_string())?;
            let cells: [u64; 14] = [
                model_key,
                pos_cells[0],
                pos_cells[1],
                h_cell,
                1,
                0,
                1,
                0,
                0,
                (-15_793_149i32 as u32) as u64,
                1,
                0,
                0,
                token as u64,
            ];
            natives
                .call(id::VI_CREATE_PED_ASYNC, &cells)
                .ok_or_else(|| "VI_CREATE_PED_ASYNC call faulted".to_string())?[0]
        }
        SpawnKind::Vehicle => {
            let token = ctx
                .token_for(K_VEHICLE_TASK_TYPE)
                .ok_or_else(|| "could not resolve vehicle task token in current script program".to_string())?;
            let cells: [u64; 14] = [
                model_key,
                0,
                0,
                0xFFFF_FFFF_0000_0000,
                pos_cells[0],
                pos_cells[1],
                h_cell,
                0x10100,
                0,
                0,
                0xBF80_0000_0000_0000,
                0,
                0,
                token as u64,
            ];
            natives
                .call(id::VI_CREATE_VEHICLE_ASYNC, &cells)
                .ok_or_else(|| "VI_CREATE_VEHICLE_ASYNC call faulted".to_string())?[0]
        }
    };

    if task == 0 || unsafe { seh_is_readable(task, 0x40) } == 0 {
        return Err(format!("async create returned invalid task pointer 0x{:X}", task));
    }

    let mut holder = [0u64; 4];
    let exc = unsafe {
        seh_call_void_fn2(
            (ctx.base + K_PIN_RVA) as *mut c_void,
            holder.as_mut_ptr() as *mut c_void,
            task as *mut c_void,
        )
    };
    if exc != 0 || (holder[0] as u32) == 0 {
        return Err(format!("failed to pin async task (exc=0x{:X})", exc));
    }
    Ok(holder)
}

fn rd_val<T>(addr: u64, out: &mut T) -> bool {
    unsafe {
        seh_read_mem(
            addr,
            out as *mut T as *mut c_void,
            std::mem::size_of::<T>(),
        ) != 0
    }
}

fn rd_slice<T>(addr: u64, out: &mut [T]) -> bool {
    unsafe {
        seh_read_mem(
            addr,
            out.as_mut_ptr() as *mut c_void,
            std::mem::size_of_val(out),
        ) != 0
    }
}
