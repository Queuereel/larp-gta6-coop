pub mod config;
pub mod hash;
pub mod jitter;
pub mod packet;
pub mod savesync;
pub mod sync;
pub mod upnp;

/// First 16 hex chars of GTA VI Xbox Series v1.0.2.1 (`game_scarlett_master.exe`) SHA-256.
pub const EXPECTED_GAME_HASH_PREFIX: &str = "b99f876b74d4a77f";

/// Wire protocol version 4 (Host-priority P2P: NetVehicle leases, Wanted stars, Weather, WorldPeds & Traffic batches).
pub const PROTOCOL_VERSION: u8 = 4;

/// Default UDP port for P2P co-op.
pub const DEFAULT_PORT: u16 = 27960;

/// Returns true for transient non-blocking UDP errors on Windows/Unix, including
/// Windows WSAECONNRESET (10054) triggered by ICMP Port Unreachable on unconnected sockets.
pub fn is_transient_udp_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::WouldBlock
            | std::io::ErrorKind::TimedOut
            | std::io::ErrorKind::Interrupted
            | std::io::ErrorKind::ConnectionReset
    ) || matches!(err.raw_os_error(), Some(10054) | Some(10035))
}
