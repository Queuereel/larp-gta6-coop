use crate::DEFAULT_PORT;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Join,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Error = 0,
    Warn = 1,
    Info = 2,
    Debug = 3,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoopConfig {
    pub role: Role,
    pub host: String,
    pub listen_port: u16,
    pub token: String,
    pub upnp: bool,
    pub auto_connect: bool,
    pub show_hud_badge: bool,
    /// Shows the live network panel (ping, jitter, delay, P2 distance) under the HUD badge.
    pub debug_overlay: bool,
    /// Joiners download the host's story save before the game starts (launcher side).
    pub sync_host_save: bool,
    pub player_name: String,
    pub log_level: LogLevel,
    /// PvP: your hits on the other player's puppet hurt them in their game (and theirs hurt you).
    pub pvp: bool,
    /// How the other player is shown: `false` = a freshly spawned ped of their model (always
    /// drawn), `true` = the game's own story Jason/Lucia (the game may keep that one hidden).
    pub partner_story: bool,
    /// Traffic sync: the host sends its cars and pedestrians around both players and the
    /// joiner shows copies of them instead of its own traffic.
    pub traffic_sync: bool,
    /// Hotkeys as Windows virtual-key codes (0 = off). Defaults avoid larp's own F5-F10 keys.
    pub key_menu: u8,
    pub key_debug: u8,
    pub key_cash: u8,
    pub key_car: u8,
    pub key_log: u8,
}

/// Default hotkeys. larp itself uses F5 (on-foot), F6 (cursor), F7 (first person),
/// F8 (camera), F9 (perf panel) and F10 (settings), so the mod stays off those.
pub const DEFAULT_KEY_MENU: u8 = 0x73; // F4
pub const DEFAULT_KEY_DEBUG: u8 = 0x24; // Home
pub const DEFAULT_KEY_CASH: u8 = 0x21; // Page Up
pub const DEFAULT_KEY_CAR: u8 = 0x22; // Page Down
pub const DEFAULT_KEY_LOG: u8 = 0x23; // End

/// Parses a key name (`F4`, `HOME`, `PAGEUP`, `INSERT`, `NUM5`, `K`, `none`, or a number)
/// into a virtual-key code. `Some(0)` = explicitly off, `None` = not understood.
pub fn parse_key_name(raw: &str) -> Option<u8> {
    let v = raw.trim().to_ascii_uppercase().replace([' ', '_', '-'], "");
    let code = match v.as_str() {
        "" | "NONE" | "OFF" | "0" => 0,
        "INSERT" | "INS" => 0x2D,
        "DELETE" | "DEL" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" | "PGUP" => 0x21,
        "PAGEDOWN" | "PGDN" => 0x22,
        "PAUSE" => 0x13,
        "SCROLLLOCK" => 0x91,
        _ => {
            if let Some(n) = v.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
                if (1..=12).contains(&n) {
                    0x6F + n
                } else {
                    return None;
                }
            } else if let Some(n) = v
                .strip_prefix("NUMPAD")
                .or_else(|| v.strip_prefix("NUM"))
                .and_then(|n| n.parse::<u8>().ok())
            {
                if n <= 9 {
                    0x60 + n
                } else {
                    return None;
                }
            } else if v.len() == 1 && v.as_bytes()[0].is_ascii_alphanumeric() {
                v.as_bytes()[0]
            } else if let Some(hex) = v.strip_prefix("0X") {
                u8::from_str_radix(hex, 16).ok()?
            } else {
                v.parse::<u8>().ok()?
            }
        }
    };
    Some(code)
}

/// Display name for a virtual-key code (inverse of [`parse_key_name`]).
pub fn key_name(code: u8) -> String {
    match code {
        0 => "none".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x13 => "Pause".to_string(),
        0x91 => "ScrollLock".to_string(),
        0x70..=0x7B => format!("F{}", code - 0x6F),
        0x60..=0x69 => format!("Num{}", code - 0x60),
        b'0'..=b'9' | b'A'..=b'Z' => (code as char).to_string(),
        other => format!("0x{:02X}", other),
    }
}

impl Default for CoopConfig {
    fn default() -> Self {
        Self {
            role: Role::Host,
            host: format!("127.0.0.1:{}", DEFAULT_PORT),
            listen_port: DEFAULT_PORT,
            token: "coop-dev-1234".to_string(),
            upnp: true,
            auto_connect: true,
            show_hud_badge: true,
            debug_overlay: false,
            sync_host_save: true,
            player_name: "Host".to_string(),
            log_level: LogLevel::Info,
            pvp: true,
            partner_story: false,
            traffic_sync: true,
            key_menu: DEFAULT_KEY_MENU,
            key_debug: DEFAULT_KEY_DEBUG,
            key_cash: DEFAULT_KEY_CASH,
            key_car: DEFAULT_KEY_CAR,
            key_log: DEFAULT_KEY_LOG,
        }
    }
}

/// Cleans a player display name for safe use across INI files, HUD overlays, packets, and save filenames.
pub fn sanitize_player_name(raw: &str) -> String {
    let mut cleaned = String::new();
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        if ch.is_control() || matches!(ch, ';' | '#' | '=' | '|' | '"' | '\\' | '/') {
            continue;
        }
        if ch.is_whitespace() {
            if !prev_space && !cleaned.is_empty() {
                cleaned.push(' ');
                prev_space = true;
            }
            continue;
        }
        cleaned.push(ch);
        prev_space = false;
        if cleaned.chars().count() >= 24 {
            break;
        }
    }
    let trimmed = cleaned.trim().to_string();
    if trimmed.is_empty() {
        "Player".to_string()
    } else {
        trimmed
    }
}

impl CoopConfig {
    pub fn load_file(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path)
            .map_err(|e| format!("failed to read {}: {}", path.display(), e))?;
        Ok(Self::parse(&text))
    }

    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        for raw_line in text.lines() {
            let line = strip_comment(raw_line).trim();
            if line.is_empty() || (line.starts_with('[') && line.ends_with(']')) {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                continue;
            };
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            match key.as_str() {
                "role" => match val.to_ascii_lowercase().as_str() {
                    "host" => cfg.role = Role::Host,
                    "join" | "client" => cfg.role = Role::Join,
                    _ => {}
                },
                "host" => {
                    if !val.is_empty() {
                        cfg.host = val.to_string();
                    }
                }
                "listen_port" => {
                    if let Ok(p) = val.parse::<u16>() {
                        if p > 0 {
                            cfg.listen_port = p;
                        }
                    }
                }
                "token" => {
                    if !val.is_empty() {
                        cfg.token = val.to_string();
                    }
                }
                "upnp" => {
                    cfg.upnp = matches!(
                        val.to_ascii_lowercase().as_str(),
                        "on" | "true" | "1" | "yes"
                    );
                }
                "auto_connect" => {
                    cfg.auto_connect = matches!(
                        val.to_ascii_lowercase().as_str(),
                        "on" | "true" | "1" | "yes"
                    );
                }
                "show_hud_badge" | "hud_badge" => {
                    cfg.show_hud_badge = matches!(
                        val.to_ascii_lowercase().as_str(),
                        "on" | "true" | "1" | "yes"
                    );
                }
                "debug_overlay" | "debug_panel" | "net_debug" => {
                    cfg.debug_overlay = is_on(val);
                }
                "sync_host_save" => {
                    cfg.sync_host_save = !matches!(
                        val.to_ascii_lowercase().as_str(),
                        "off" | "false" | "0" | "no"
                    );
                }
                "player_name" => {
                    if !val.is_empty() {
                        cfg.player_name = sanitize_player_name(val);
                    }
                }
                "log_level" => match val.to_ascii_lowercase().as_str() {
                    "error" => cfg.log_level = LogLevel::Error,
                    "warn" | "warning" => cfg.log_level = LogLevel::Warn,
                    "info" => cfg.log_level = LogLevel::Info,
                    "debug" | "trace" => cfg.log_level = LogLevel::Debug,
                    _ => {}
                },
                "pvp" | "friendly_fire" => cfg.pvp = is_on(val),
                "traffic_sync" | "world_sync" => cfg.traffic_sync = is_on(val),
                "partner_body" | "p2_body" => match val.to_ascii_lowercase().as_str() {
                    "story" | "character" | "perschar" => cfg.partner_story = true,
                    "spawned" | "spawn" | "ped" | "npc" | "model" => cfg.partner_story = false,
                    _ => {}
                },
                "menu_key" | "key_menu" => {
                    if let Some(k) = parse_key_name(val) {
                        cfg.key_menu = k;
                    }
                }
                "debug_key" | "key_debug" => {
                    if let Some(k) = parse_key_name(val) {
                        cfg.key_debug = k;
                    }
                }
                "cash_key" | "key_cash" => {
                    if let Some(k) = parse_key_name(val) {
                        cfg.key_cash = k;
                    }
                }
                "car_key" | "key_car" => {
                    if let Some(k) = parse_key_name(val) {
                        cfg.key_car = k;
                    }
                }
                "log_key" | "key_log" => {
                    if let Some(k) = parse_key_name(val) {
                        cfg.key_log = k;
                    }
                }
                _ => {}
            }
        }
        // The menu must stay reachable: "none" for it falls back to the default.
        if cfg.key_menu == 0 {
            cfg.key_menu = DEFAULT_KEY_MENU;
        }
        cfg
    }

    pub fn to_ini_string(&self) -> String {
        let role = match self.role {
            Role::Host => "host",
            Role::Join => "join",
        };
        let upnp = if self.upnp { "on" } else { "off" };
        let auto = if self.auto_connect { "on" } else { "off" };
        let hud = if self.show_hud_badge { "on" } else { "off" };
        let dbg = if self.debug_overlay { "on" } else { "off" };
        let sync = if self.sync_host_save { "on" } else { "off" };
        let level = match self.log_level {
            LogLevel::Error => "error",
            LogLevel::Warn => "warn",
            LogLevel::Info => "info",
            LogLevel::Debug => "debug",
        };
        let pvp = if self.pvp { "on" } else { "off" };
        let body = if self.partner_story { "story" } else { "spawned" };
        let traffic = if self.traffic_sync { "on" } else { "off" };
        format!(
            "; larp 2-Player Free-Roam Co-op configuration\r\n\
             ; Press {menu} in-game to open the Co-op Menu (Connect / Disconnect / Characters / Clothes / Cars / Cash).\r\n\
             \r\n\
             [coop]\r\n\
             role = {role}\r\n\
             host = {}\r\n\
             listen_port = {}\r\n\
             token = {}\r\n\
             upnp = {upnp}\r\n\
             auto_connect = {auto}\r\n\
             show_hud_badge = {hud}\r\n\
             debug_overlay = {dbg}\r\n\
             sync_host_save = {sync}\r\n\
             player_name = {}\r\n\
             log_level = {level}\r\n\
             \r\n\
             ; pvp = on: hitting or shooting the other player hurts them in their game.\r\n\
             pvp = {pvp}\r\n\
             ; partner_body = spawned (a new ped of their model, always visible) or story\r\n\
             ; (the game's own Jason/Lucia; the game may keep that one hidden).\r\n\
             partner_body = {body}\r\n\
             ; traffic_sync = on: the joiner sees the host's cars and pedestrians instead of\r\n\
             ; its own (the host's setting decides whether they are sent).\r\n\
             traffic_sync = {traffic}\r\n\
             \r\n\
             ; Hotkeys (F1-F12, Insert, Delete, Home, End, PageUp, PageDown, Num0-Num9, A-Z, none).\r\n\
             ; larp itself uses F5-F10, so leave those alone.\r\n\
             menu_key = {menu}\r\n\
             debug_key = {debug}\r\n\
             cash_key = {cash}\r\n\
             car_key = {car}\r\n\
             log_key = {logk}\r\n",
            self.host,
            self.listen_port,
            self.token,
            sanitize_player_name(&self.player_name),
            menu = key_name(self.key_menu),
            debug = key_name(self.key_debug),
            cash = key_name(self.key_cash),
            car = key_name(self.key_car),
            logk = key_name(self.key_log),
        )
    }
}

fn is_on(val: &str) -> bool {
    matches!(val.to_ascii_lowercase().as_str(), "on" | "true" | "1" | "yes")
}

fn strip_comment(line: &str) -> &str {
    let mut end = line.len();
    for (i, ch) in line.char_indices() {
        if ch == ';' || ch == '#' {
            end = i;
            break;
        }
    }
    &line[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_friend_kit_ini() {
        let sample = r#"
[coop]
role = join
host = 203.0.113.42:27960
listen_port = 27961
token = secret-99
upnp = off
auto_connect = off
player_name = Buddy
log_level = debug
"#;
        let cfg = CoopConfig::parse(sample);
        assert_eq!(cfg.role, Role::Join);
        assert_eq!(cfg.host, "203.0.113.42:27960");
        assert_eq!(cfg.listen_port, 27961);
        assert_eq!(cfg.token, "secret-99");
        assert!(!cfg.upnp);
        assert!(!cfg.auto_connect);
        assert_eq!(cfg.player_name, "Buddy");
        assert!(cfg.show_hud_badge);
        assert_eq!(cfg.log_level, LogLevel::Debug);
    }

    #[test]
    fn sanitizes_player_names_and_parses_hud_badge() {
        assert_eq!(sanitize_player_name("  Vice  City;Boss=1  "), "Vice CityBoss1");
        assert_eq!(sanitize_player_name(";;;"), "Player");
        let cfg = CoopConfig::parse("player_name = Alex\nshow_hud_badge = off\n");
        assert_eq!(cfg.player_name, "Alex");
        assert!(!cfg.show_hud_badge);
    }

    #[test]
    fn debug_and_host_save_keys_survive_a_rewrite() {
        let def = CoopConfig::parse("");
        assert!(!def.debug_overlay);
        assert!(def.sync_host_save);

        let cfg = CoopConfig::parse("debug_overlay = on\nsync_host_save = off\n");
        assert!(cfg.debug_overlay);
        assert!(!cfg.sync_host_save);
        let again = CoopConfig::parse(&cfg.to_ini_string());
        assert_eq!(again, cfg);
    }

    #[test]
    fn pvp_body_and_hotkeys_parse_and_survive_a_rewrite() {
        // An old coop.ini (no new keys) gets the new defaults.
        let old = CoopConfig::parse("role = join\nhost = 192.168.1.50:27960\n");
        assert!(old.pvp);
        assert!(!old.partner_story);
        assert!(old.traffic_sync);
        assert_eq!(old.key_menu, DEFAULT_KEY_MENU);
        assert_eq!(key_name(old.key_menu), "F4");

        let cfg = CoopConfig::parse(
            "pvp = off\npartner_body = story\nmenu_key = insert\ndebug_key = F11\n\
             cash_key = none\ncar_key = num7\nlog_key = K\ntraffic_sync = off\n",
        );
        assert!(!cfg.pvp);
        assert!(!cfg.traffic_sync);
        assert!(cfg.partner_story);
        assert_eq!(cfg.key_menu, 0x2D);
        assert_eq!(cfg.key_debug, 0x7A);
        assert_eq!(cfg.key_cash, 0);
        assert_eq!(cfg.key_car, 0x67);
        assert_eq!(cfg.key_log, b'K');
        assert_eq!(CoopConfig::parse(&cfg.to_ini_string()), cfg);

        // The menu key can't be switched off, and junk keeps the default.
        let safe = CoopConfig::parse("menu_key = none\ndebug_key = ???\n");
        assert_eq!(safe.key_menu, DEFAULT_KEY_MENU);
        assert_eq!(safe.key_debug, DEFAULT_KEY_DEBUG);
    }

    #[test]
    fn key_names_roundtrip() {
        for code in [0x73u8, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x60, 0x69, b'A', b'7', 0x70, 0x7B] {
            assert_eq!(parse_key_name(&key_name(code)), Some(code), "{}", key_name(code));
        }
        assert_eq!(parse_key_name("F13"), None);
    }
}
