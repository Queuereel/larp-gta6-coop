use crate::packet::{PlayerState, VehicleState};
use std::f32::consts::{PI, TAU};

const MAX_BUFFERED_SAMPLES: usize = 64;
const MAX_EXTRAPOLATION_MS: f32 = 120.0;

#[derive(Debug, Clone)]
struct Sample<T> {
    recv_ms: u64,
    state: T,
}

/// Adaptive low-latency playout jitter buffer with linear position/velocity interpolation
/// and shortest-arc heading (radians) interpolation.
#[derive(Debug, Clone)]
pub struct JitterBuffer {
    min_delay_ms: u64,
    max_delay_ms: u64,
    samples: Vec<Sample<PlayerState>>,
    latest_seq: Option<u32>,
    last_arrival_ms: Option<u64>,
    last_sender_tick_ms: Option<u32>,
    pub jitter_ms: f32,
    pub total_received: u64,
    pub dropped_stale: u64,
}

impl JitterBuffer {
    pub fn new(target_delay_ms: u64) -> Self {
        let min_d = target_delay_ms.clamp(20, 120);
        let max_d = min_d.max(90);
        Self {
            min_delay_ms: min_d,
            max_delay_ms: max_d,
            samples: Vec::with_capacity(MAX_BUFFERED_SAMPLES),
            latest_seq: None,
            last_arrival_ms: None,
            last_sender_tick_ms: None,
            jitter_ms: 0.0,
            total_received: 0,
            dropped_stale: 0,
        }
    }

    pub fn adaptive() -> Self {
        Self {
            min_delay_ms: 26,
            max_delay_ms: 95,
            samples: Vec::with_capacity(MAX_BUFFERED_SAMPLES),
            latest_seq: None,
            last_arrival_ms: None,
            last_sender_tick_ms: None,
            jitter_ms: 0.0,
            total_received: 0,
            dropped_stale: 0,
        }
    }

    pub fn effective_delay_ms(&self) -> u64 {
        let dyn_ms = (self.jitter_ms * 2.5 + 20.0).round() as u64;
        dyn_ms.clamp(self.min_delay_ms, self.max_delay_ms)
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.latest_seq = None;
        self.last_arrival_ms = None;
        self.last_sender_tick_ms = None;
        self.jitter_ms = 0.0;
    }

    pub fn push(&mut self, recv_ms: u64, state: PlayerState) {
        self.total_received += 1;

        if let Some(latest) = self.latest_seq {
            let delta = state.seq.wrapping_sub(latest) as i32;
            if delta <= -48 {
                self.dropped_stale += 1;
                return;
            }
            if delta > 0 {
                self.latest_seq = Some(state.seq);
            }
        } else {
            self.latest_seq = Some(state.seq);
        }

        if let (Some(prev_arr), Some(prev_tick)) = (self.last_arrival_ms, self.last_sender_tick_ms) {
            let arrival_diff = recv_ms.saturating_sub(prev_arr) as f32;
            let sender_diff = state.tick_ms.wrapping_sub(prev_tick) as i32 as f32;
            let d = (arrival_diff - sender_diff).abs().min(250.0);
            self.jitter_ms += (d - self.jitter_ms) / 16.0;
        }
        self.last_arrival_ms = Some(recv_ms);
        self.last_sender_tick_ms = Some(state.tick_ms);

        if let Some(existing) = self.samples.iter().position(|s| s.state.seq == state.seq) {
            self.samples[existing] = Sample { recv_ms, state };
            return;
        }
        let insert_idx = self
            .samples
            .iter()
            .position(|s| (state.seq.wrapping_sub(s.state.seq) as i32) < 0)
            .unwrap_or(self.samples.len());
        self.samples.insert(insert_idx, Sample { recv_ms, state });

        while self.samples.len() > MAX_BUFFERED_SAMPLES {
            self.samples.remove(0);
        }
    }

    pub fn sample(&self, now_ms: u64) -> Option<PlayerState> {
        let len = self.samples.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(self.samples[0].state.clone());
        }

        let playout_ms = now_ms.saturating_sub(self.effective_delay_ms());

        if playout_ms <= self.samples[0].recv_ms {
            return Some(self.samples[0].state.clone());
        }

        for pair in self.samples.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            if playout_ms >= a.recv_ms && playout_ms <= b.recv_ms {
                let span = b.recv_ms.saturating_sub(a.recv_ms);
                let t = if span == 0 {
                    1.0
                } else {
                    (playout_ms - a.recv_ms) as f32 / span as f32
                };
                return Some(lerp_player_state(&a.state, &b.state, t.clamp(0.0, 1.0)));
            }
        }

        let newest = &self.samples[len - 1];
        let over_ms = (playout_ms.saturating_sub(newest.recv_ms) as f32).min(MAX_EXTRAPOLATION_MS);
        let dt = over_ms / 1000.0;
        let mut out = newest.state.clone();
        for i in 0..3 {
            out.pos[i] += out.vel[i] * dt;
        }
        Some(out)
    }

    pub fn buffered_count(&self) -> usize {
        self.samples.len()
    }
}

/// Smooth interpolation jitter buffer for remote vehicles (position, velocity, heading, steer).
#[derive(Debug, Clone)]
pub struct VehicleJitterBuffer {
    min_delay_ms: u64,
    max_delay_ms: u64,
    samples: Vec<Sample<VehicleState>>,
    latest_seq: Option<u32>,
}

impl VehicleJitterBuffer {
    pub fn adaptive() -> Self {
        Self {
            min_delay_ms: 28,
            max_delay_ms: 95,
            samples: Vec::with_capacity(MAX_BUFFERED_SAMPLES),
            latest_seq: None,
        }
    }

    pub fn clear(&mut self) {
        self.samples.clear();
        self.latest_seq = None;
    }

    pub fn push(&mut self, recv_ms: u64, state: VehicleState) {
        if let Some(latest) = self.latest_seq {
            let delta = state.seq.wrapping_sub(latest) as i32;
            if delta <= -48 {
                return;
            }
            if delta > 0 {
                self.latest_seq = Some(state.seq);
            }
        } else {
            self.latest_seq = Some(state.seq);
        }

        if let Some(existing) = self.samples.iter().position(|s| s.state.seq == state.seq) {
            self.samples[existing] = Sample { recv_ms, state };
            return;
        }
        let insert_idx = self
            .samples
            .iter()
            .position(|s| (state.seq.wrapping_sub(s.state.seq) as i32) < 0)
            .unwrap_or(self.samples.len());
        self.samples.insert(insert_idx, Sample { recv_ms, state });

        while self.samples.len() > MAX_BUFFERED_SAMPLES {
            self.samples.remove(0);
        }
    }

    pub fn sample(&self, now_ms: u64, peer_jitter_ms: f32) -> Option<VehicleState> {
        let len = self.samples.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(self.samples[0].state.clone());
        }

        let delay = ((peer_jitter_ms * 2.5 + 22.0).round() as u64)
            .clamp(self.min_delay_ms, self.max_delay_ms);
        let playout_ms = now_ms.saturating_sub(delay);

        if playout_ms <= self.samples[0].recv_ms {
            return Some(self.samples[0].state.clone());
        }

        for pair in self.samples.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            if playout_ms >= a.recv_ms && playout_ms <= b.recv_ms {
                let span = b.recv_ms.saturating_sub(a.recv_ms);
                let t = if span == 0 {
                    1.0
                } else {
                    (playout_ms - a.recv_ms) as f32 / span as f32
                };
                return Some(lerp_vehicle_state(&a.state, &b.state, t.clamp(0.0, 1.0)));
            }
        }

        let newest = &self.samples[len - 1];
        let over_ms = (playout_ms.saturating_sub(newest.recv_ms) as f32).min(MAX_EXTRAPOLATION_MS);
        let dt = over_ms / 1000.0;
        let mut out = newest.state.clone();
        if out.occupied {
            for i in 0..3 {
                out.pos[i] += out.vel[i] * dt;
            }
        }
        Some(out)
    }
}

fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_vec3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp_f32(a[0], b[0], t),
        lerp_f32(a[1], b[1], t),
        lerp_f32(a[2], b[2], t),
    ]
}

pub fn lerp_angle_rad(a: f32, b: f32, t: f32) -> f32 {
    let diff = (b - a + PI).rem_euclid(TAU) - PI;
    (a + diff * t).rem_euclid(TAU)
}

fn lerp_player_state(a: &PlayerState, b: &PlayerState, t: f32) -> PlayerState {
    PlayerState {
        seq: b.seq,
        tick_ms: b.tick_ms,
        pos: lerp_vec3(a.pos, b.pos, t),
        vel: lerp_vec3(a.vel, b.vel, t),
        heading: lerp_angle_rad(a.heading, b.heading, t),
        speed: lerp_f32(a.speed, b.speed, t),
        flags: b.flags,
        weapon_hash: b.weapon_hash,
        model_key: b.model_key,
        char_hash: b.char_hash,
    }
}

fn lerp_vehicle_state(a: &VehicleState, b: &VehicleState, t: f32) -> VehicleState {
    VehicleState {
        seq: b.seq,
        tick_ms: b.tick_ms,
        net_id: b.net_id,
        model_key: b.model_key,
        pos: lerp_vec3(a.pos, b.pos, t),
        vel: lerp_vec3(a.vel, b.vel, t),
        heading: lerp_angle_rad(a.heading, b.heading, t),
        speed: lerp_f32(a.speed, b.speed, t),
        steer: lerp_f32(a.steer, b.steer, t),
        seat_index: b.seat_index,
        occupied: b.occupied,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_state(seq: u32, tick_ms: u32, x: f32, heading: f32) -> PlayerState {
        PlayerState {
            seq,
            tick_ms,
            pos: [x, 0.0, 10.0],
            vel: [10.0, 0.0, 0.0],
            heading,
            ..PlayerState::default()
        }
    }

    #[test]
    fn interpolates_position_and_shortest_heading_wrap() {
        let mut jb = JitterBuffer::new(100);
        jb.push(1000, mk_state(1, 0, 0.0, 6.18)); // near 2*PI
        jb.push(1100, mk_state(2, 100, 10.0, 0.10));

        let s = jb.sample(1150).unwrap();
        assert!((s.pos[0] - 5.0).abs() < 1e-3);
        assert!(s.heading < 0.3 || s.heading > 6.0, "got heading={}", s.heading);
    }

    #[test]
    fn reorders_out_of_order_packets_and_drops_very_stale() {
        let mut jb = JitterBuffer::new(50);
        jb.push(1000, mk_state(100, 1000, 10.0, 0.0));
        jb.push(1020, mk_state(102, 1060, 20.0, 0.0));
        jb.push(1010, mk_state(101, 1030, 15.0, 0.0));
        jb.push(1030, mk_state(40, 500, 0.0, 0.0));

        assert_eq!(jb.dropped_stale, 1);
        assert_eq!(jb.buffered_count(), 3);
        let s = jb.sample(1060).unwrap();
        assert!((s.pos[0] - 15.0).abs() < 1e-3);
    }

    #[test]
    fn adaptive_buffer_stays_low_latency_on_low_jitter() {
        let mut jb = JitterBuffer::adaptive();
        for i in 0..10u32 {
            jb.push(1000 + (i as u64) * 16, mk_state(i, i * 16, i as f32, 0.0));
        }
        assert!(jb.effective_delay_ms() <= 35, "delay={}", jb.effective_delay_ms());
    }
}
