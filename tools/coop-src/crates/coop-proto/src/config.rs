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
                _ => {}
            }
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
        format!(
            "; larp 2-Player Free-Roam Co-op configuration\r\n\
             ; Press F5 in-game to open the Co-op Menu (Connect / Disconnect / Characters / Clothes / Cars / Cash).\r\n\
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
             log_level = {level}\r\n",
            self.host, self.listen_port, self.token, sanitize_player_name(&self.player_name)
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
}
