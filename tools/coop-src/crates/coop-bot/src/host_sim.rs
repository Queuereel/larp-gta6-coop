//! `--host-sim`: a stand-in HOST for testing the joiner side with one game.
//!
//! It accepts the joiner's Hello, answers pings, and once a second sends the host's world
//! (clock and weather) the way a real host does. A puppet "host" walks a slow circle three
//! metres from wherever the joiner stands, so the joiner's Player 2 code has someone to show.
//!
//!   coop-bot --host-sim [--port 27960] [--token T] [--hour 22 --minute 0] [--weather 0xPREV:0xNEXT]
//!                       [--world-extra] [--no-puppet]
//!
//! `--hour` pins the clock (it still runs forward a game minute per two real seconds, like
//! the game). `--weather PREV:NEXT` sends the host blending from PREV into NEXT over 2 minutes
//! (hashes as the game's weather getters return them; one hash = PREV and NEXT the same).

use coop_proto::packet::{
    Packet, PeerSaveRestore, PlayerState, WorldState, FLAG_ON_FOOT, FLAG_SIMULATED,
};
use coop_proto::{is_transient_udp_error, DEFAULT_PORT, EXPECTED_GAME_HASH_PREFIX, PROTOCOL_VERSION};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

fn opt(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

fn parse_u32(s: &str) -> Option<u32> {
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(h) => u32::from_str_radix(h, 16).ok(),
        None => s.parse().ok(),
    }
}

pub fn run(args: &[String]) -> i32 {
    let port: u16 = opt(args, "--port").and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_PORT);
    let token = opt(args, "--token").unwrap_or_else(|| "coop-dev-1234".to_string());
    let start_hour: u32 = opt(args, "--hour").and_then(|s| s.parse().ok()).unwrap_or(22).min(23);
    let start_min: u32 = opt(args, "--minute").and_then(|s| s.parse().ok()).unwrap_or(0).min(59);
    let weather: (u32, u32) = opt(args, "--weather")
        .and_then(|s| match s.split_once(':') {
            Some((a, b)) => Some((parse_u32(a)?, parse_u32(b)?)),
            None => parse_u32(&s).map(|h| (h, h)),
        })
        .unwrap_or((0, 0));
    let weather_cycle = args.iter().any(|a| a == "--weather-cycle");
    // --weather-step S: seconds per transition in --weather-cycle (default 90).
    let weather_step: f32 = opt(args, "--weather-step")
        .and_then(|s| s.parse().ok())
        .filter(|s: &f32| *s >= 5.0)
        .unwrap_or(90.0);
    let puppet = !args.iter().any(|a| a == "--no-puppet");
    // --date D/M/Y sends a calendar date (month as the game counts it); none by default.
    let date: (u8, u8, u16) = opt(args, "--date")
        .and_then(|s| {
            let p: Vec<&str> = s.split('/').collect();
            Some((p.first()?.parse().ok()?, p.get(1)?.parse().ok()?, p.get(2)?.parse().ok()?))
        })
        .unwrap_or((0, 0, 0));
    // --restore-health N: when the joiner joins, send it a host save holding only N as its
    // saved health. [PROFILE] lines print the health the joiner reports back.
    let restore_health: u16 = opt(args, "--restore-health").and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut restore_sent = false;
    // --season 0xSEASON:0xSUB sends the host's season the way the game's getters return it.
    let season: (u32, u32) = opt(args, "--season")
        .and_then(|s| {
            let (a, b) = s.split_once(':')?;
            Some((parse_u32(a)?, parse_u32(b)?))
        })
        .unwrap_or((0, 0));

    let sock = match UdpSocket::bind(format!("0.0.0.0:{}", port)) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Failed to bind UDP 0.0.0.0:{}: {}", port, e);
            return 1;
        }
    };
    let _ = sock.set_nonblocking(true);
    println!(
        "=== coop-bot host-sim on UDP {} (protocol v{}) clock {:02}:{:02} weather=0x{:08X} ===",
        port, PROTOCOL_VERSION, start_hour, start_min, weather.0
    );

    let started = Instant::now();
    let mut peer: Option<SocketAddr> = None;
    let mut joiner_pos: Option<[f32; 3]> = None;
    let mut last_rx = started;
    let mut last_world = started;
    let mut last_state = started;
    let mut last_print = started;
    let mut seq: u32 = 0;
    let mut rx: u64 = 0;
    let mut buf = [0u8; 4096];
    loop {
        let now = Instant::now();
        loop {
            match sock.recv_from(&mut buf) {
                Ok((n, src)) => {
                    let Ok(pkt) = Packet::decode(&buf[..n]) else { continue };
                    if peer == Some(src) {
                        last_rx = now;
                        rx += 1;
                    }
                    match pkt {
                        Packet::Hello { protocol, token: ptok, player_name, .. } => {
                            let accepted = protocol == PROTOCOL_VERSION && ptok == token;
                            let welcome = Packet::Welcome {
                                accepted,
                                game_hash: EXPECTED_GAME_HASH_PREFIX.to_string(),
                                peer_name: "HostSim".to_string(),
                                reason: if accepted { "ok" } else { "rejected" }.to_string(),
                            };
                            let _ = sock.send_to(&welcome.encode(), src);
                            if accepted && peer != Some(src) {
                                println!("[JOINED] '{}' from {}", player_name, src);
                                peer = Some(src);
                                last_rx = now;
                                if restore_health > 0 && !restore_sent {
                                    // Like a real host, right after the welcome. Only health is
                                    // set: the joiner skips zero cash and no car, loadout 0 is
                                    // the basic one.
                                    restore_sent = true;
                                    let save = PeerSaveRestore {
                                        health: restore_health,
                                        ..PeerSaveRestore::default()
                                    };
                                    let _ = sock.send_to(&Packet::PeerSaveRestore(save).encode(), src);
                                    println!("[RESTORE] sent saved health {}", restore_health);
                                }
                            }
                        }
                        Packet::Ping { seq, sent_us } => {
                            let _ = sock.send_to(&Packet::Pong { seq, sent_us }.encode(), src);
                        }
                        Packet::PlayerState(st) => {
                            if (st.flags & FLAG_SIMULATED) == 0
                                && (st.pos[0].abs() > 0.1 || st.pos[1].abs() > 0.1)
                            {
                                joiner_pos = Some(st.pos);
                            }
                        }
                        Packet::ProfileSync(p) if peer == Some(src) => {
                            println!(
                                "[PROFILE] wallet=${} bank=${} health={}/{}",
                                p.wallet_cash, p.bank_cash, p.health, p.max_health
                            );
                        }
                        Packet::Disconnect { reason } => {
                            if peer == Some(src) {
                                println!("[LEFT] {} ({})", src, reason);
                                peer = None;
                                joiner_pos = None;
                            }
                        }
                        _ => {}
                    }
                }
                Err(e) if is_transient_udp_error(&e) => break,
                Err(_) => break,
            }
        }
        if let Some(addr) = peer {
            if now.duration_since(last_rx) > Duration::from_secs(10) {
                println!("[TIMEOUT] joiner {} went quiet", addr);
                peer = None;
                joiner_pos = None;
            }
        }
        if let Some(addr) = peer {
            // Game clock: one game minute per two real seconds.
            let game_secs = (start_hour * 3600 + start_min * 60) as u64
                + started.elapsed().as_millis() as u64 * 30 / 1000;
            let gs = game_secs % 86_400;
            if now.duration_since(last_world) >= Duration::from_secs(1) {
                last_world = now;
                // --weather-cycle: like a real host's game, blend through the base weather
                // types (their variant hashes), one 90-second transition after another.
                let (wprev, wnext, wblend) = if weather_cycle {
                    const CYCLE: [u32; 14] = [
                        0x631A746F, 0x57F53C65, 0xCF3A0F21, 0x600EB461, 0x9033FF87, 0x744768B7,
                        0x5EBC0DF0, 0xA3B49346, 0x1A537E25, 0x2F55E2BE, 0x45FE30AC, 0xFA4D667F,
                        0x03653F47, 0x796AD3D7,
                    ];
                    let t = started.elapsed().as_secs_f32() / weather_step;
                    let k = t as usize;
                    (CYCLE[k % 14], CYCLE[(k + 1) % 14], t.fract())
                } else {
                    (weather.0, weather.1, (started.elapsed().as_secs_f32() / 120.0).min(1.0))
                };
                let ws = WorldState {
                    hour: (gs / 3600) as u8,
                    minute: (gs / 60 % 60) as u8,
                    second: (gs % 60) as u8,
                    weather_hash: wprev,
                    day: date.0,
                    month: date.1,
                    year: date.2,
                    season: season.0,
                    season_sub: season.1,
                    weather_next: wnext,
                    weather_blend: (wblend * 10000.0) as u16,
                };
                let _ = sock.send_to(&Packet::WorldState(ws).encode(), addr);
            }
            if puppet && now.duration_since(last_state) >= Duration::from_millis(33) {
                last_state = now;
                if let Some(j) = joiner_pos {
                    seq = seq.wrapping_add(1);
                    let t = started.elapsed().as_secs_f32() * 0.25;
                    let pos = [j[0] + 3.0 * t.cos(), j[1] + 3.0 * t.sin(), j[2]];
                    let vel = [-0.75 * t.sin(), 0.75 * t.cos(), 0.0];
                    let st = PlayerState {
                        seq,
                        tick_ms: started.elapsed().as_millis() as u32,
                        pos,
                        vel,
                        heading: vel[1].atan2(vel[0]).to_degrees() - 90.0,
                        speed: 0.75,
                        flags: FLAG_ON_FOOT,
                        ..PlayerState::default()
                    };
                    let _ = sock.send_to(&Packet::PlayerState(st).encode(), addr);
                }
            }
            if now.duration_since(last_print) >= Duration::from_secs(5) {
                last_print = now;
                println!(
                    "[LIVE] joiner={} rx={} clock {:02}:{:02} weather=0x{:08X} joiner_pos={:?}",
                    addr,
                    rx,
                    gs / 3600,
                    gs / 60 % 60,
                    weather.0,
                    joiner_pos.map(|p| [p[0] as i32, p[1] as i32, p[2] as i32])
                );
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
