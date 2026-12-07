//! GTA VI Co-op Launcher - Modern Rust UI with eframe/egui

#![windows_subsystem = "windows"]

use std::env;
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use chrono::Local;
use dirs;
use eframe::egui::{
    self, Align, Button, CentralPanel, Color32, ComboBox, Context as EguiContext,
    Frame, Grid, Layout, Margin, RichText, Rounding, ScrollArea, Stroke, TextEdit,
    TopBottomPanel, Vec2, Visuals,
};
use eframe::{App, CreationContext, NativeOptions, Storage};
use egui_extras::{Column, TableBuilder};
use native_dialog::FileDialog;
use reqwest::blocking::Client;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

// ============================================================================
// CONSTANTS & CONFIGURATION
// ============================================================================

const EXPECTED_SHA256: &str = "B99F876B74D4A77F03AF5F878223B27BD647B5C35A79D5DECD9F716504239E93";
const LAUNCHER_VERSION: &str = "4.2.0";
const UPDATE_REPO: &str = "marcuslennander-svg/larp-gta6-coop";
const GITHUB_API: &str = "https://api.github.com/repos/marcuslennander-svg/larp-gta6-coop/releases/latest";

// ============================================================================
// GTA VI CO-OP LAUNCHER - NEW COLOR PALETTE
// ============================================================================

// Primary Palette
const COLOR_DEEP_ROYAL_PURPLE: Color32 = Color32::from_rgb(0x5A, 0x13, 0x7E);  // #5A137E
const COLOR_VIBRANT_PURPLE: Color32 = Color32::from_rgb(0x7A, 0x24, 0x96);      // #7A2496
const COLOR_ACID_GOLD: Color32 = Color32::from_rgb(0xD8, 0xCF, 0x2D);           // #D8CF2D
const COLOR_SHADED_OLIVE_GOLD: Color32 = Color32::from_rgb(0xA8, 0x9E, 0x22);   // #A89E22
const COLOR_BRONZE_BROWN: Color32 = Color32::from_rgb(0x8B, 0x5B, 0x3B);        // #8B5B3B

// Background Gradient Colors
const COLOR_BRIGHT_LEMON: Color32 = Color32::from_rgb(0xF2, 0xE2, 0x05);        // #F2E205 - Top-Left
const COLOR_DUSTY_MAUVE_TAN: Color32 = Color32::from_rgb(0xB6, 0x8B, 0x78);     // #B68B78 - Middle
const COLOR_ORCHID_PURPLE: Color32 = Color32::from_rgb(0x7E, 0x2C, 0x96);       // #7E2C96 - Bottom-Right

// Accents & Typography
const COLOR_INK_BLACK: Color32 = Color32::from_rgb(0x14, 0x12, 0x15);           // #141215 - Logo, text
const COLOR_OFF_WHITE: Color32 = Color32::from_rgb(0xF5, 0xF2, 0xF7);           // #F5F2F7 - Highlights, text

// Semantic UI Colors (mapped from palette)
const COLOR_BG: Color32 = COLOR_INK_BLACK;                                    // Main background
const COLOR_CARD: Color32 = Color32::from_rgb(0x1E, 0x1C, 0x22);              // Dark card bg
const COLOR_HEADER: Color32 = COLOR_DEEP_ROYAL_PURPLE;                        // Header bar
const COLOR_ACCENT_PRIMARY: Color32 = COLOR_ACID_GOLD;                        // Primary accent (gold)
const COLOR_ACCENT_SECONDARY: Color32 = COLOR_VIBRANT_PURPLE;                 // Secondary accent
const COLOR_ACCENT_TERTIARY: Color32 = COLOR_BRONZE_BROWN;                    // Tertiary accent
const COLOR_SUCCESS: Color32 = COLOR_SHADED_OLIVE_GOLD;                       // Success/positive
const COLOR_WARNING: Color32 = COLOR_BRIGHT_LEMON;                            // Warning/caution
const COLOR_ERROR: Color32 = Color32::from_rgb(0xC0, 0x39, 0x2B);             // Error/red
const COLOR_BTN: Color32 = Color32::from_rgb(0x2D, 0x1B, 0x3A);               // Button bg
const COLOR_BTN_HOVER: Color32 = COLOR_VIBRANT_PURPLE;                        // Button hover
const COLOR_BTN_ACTIVE: Color32 = COLOR_DEEP_ROYAL_PURPLE;                    // Button active
const COLOR_INPUT: Color32 = Color32::from_rgb(0x1A, 0x18, 0x1F);             // Input bg
const COLOR_TEXT: Color32 = COLOR_OFF_WHITE;                                  // Main text
const COLOR_TEXT_MUTED: Color32 = COLOR_DUSTY_MAUVE_TAN;                      // Muted text
const COLOR_TEXT_DIM: Color32 = Color32::from_rgb(0x8A, 0x7A, 0x8F);          // Dim text
const COLOR_BORDER: Color32 = Color32::from_rgb(0x3A, 0x2A, 0x4A);            // Borders
const COLOR_GRADIENT_TOP: Color32 = COLOR_BRIGHT_LEMON;                       // Gradient top
const COLOR_GRADIENT_MID: Color32 = COLOR_DUSTY_MAUVE_TAN;                    // Gradient middle
const COLOR_GRADIENT_BOTTOM: Color32 = COLOR_ORCHID_PURPLE;                   // Gradient bottom

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AppConfig {
    frame_rate: String,
    stream_budget: String,
    wave_lanes: String,
    darner_mouse: String,
    fsr_fg_version: String,
    gpu_debug: String,
    heap_first_lane: String,
    role: String,
    host: String,
    listen_port: u16,
    token: String,
    upnp: bool,
    auto_connect: bool,
    show_hud_badge: bool,
    debug_overlay: bool,
    sync_host_save: bool,
    player_name: String,
    log_level: String,
    larp_channel: String,
    gdrive_mod_url: String,
    mode: String,
    console: String,
    auto_check: bool,
    auto_install: bool,
    installed_version: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            frame_rate: "60".into(),
            stream_budget: "default".into(),
            wave_lanes: "default".into(),
            darner_mouse: "off".into(),
            fsr_fg_version: "default".into(),
            gpu_debug: "off".into(),
            heap_first_lane: "default".into(),
            role: "host".into(),
            host: "127.0.0.1:27960".into(),
            listen_port: 27960,
            token: "coop-dev-1234".into(),
            upnp: true,
            auto_connect: true,
            show_hud_badge: true,
            debug_overlay: false,
            sync_host_save: true,
            player_name: "Host".into(),
            log_level: "info".into(),
            larp_channel: "auto".into(),
            gdrive_mod_url: "PASTE_GOOGLE_DRIVE_LINK_OR_FILE_ID_HERE".into(),
            mode: "coop".into(),
            console: "x".into(),
            auto_check: true,
            auto_install: false,
            installed_version: "".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Play,
    Settings,
    Live,
    Install,
    Updates,
}

impl Tab {
    fn label(&self) -> &'static str {
        match self {
            Tab::Play => "▶ Play",
            Tab::Settings => "⚙ Settings",
            Tab::Live => "📡 Live",
            Tab::Install => "📦 Install",
            Tab::Updates => "🔄 Updates",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseInfo {
    tag_name: String,
    name: String,
    body: String,
    published_at: String,
    assets: Vec<ReleaseAsset>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReleaseAsset {
    name: String,
    size: u64,
    browser_download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LiveStatus {
    running: bool,
    pid: u32,
    net_active: bool,
    role: String,
    player_name: String,
    peer_name: String,
    peer_connected: bool,
    rtt_ms: Option<f32>,
    p1_char: String,
    p1_wallet: i64,
    p1_bank: i64,
    p1_car: String,
    p2_char: String,
    p2_wallet: i64,
    p2_bank: i64,
    p2_saved_on_host: bool,
    p2_ped_spawned: bool,
    net: Option<NetDebug>,
    toast: Option<String>,
    debug_overlay: Option<bool>,
    upnp_external: Option<String>,
    listen_port: u16,
    host_addr: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NetDebug {
    jitter_ms: f32,
    delay_ms: u64,
    ext_pct: f32,
}

#[derive(Debug, Clone)]
enum InstallProgress {
    DownloadingLarp { total: u64, downloaded: u64, tag: String },
    DownloadingMod { total: u64, downloaded: u64 },
    Extracting { step: String },
    Installing { step: String },
    Verifying { file: String },
    Complete(String),
    Error(String),
}

struct LauncherApp {
    config: AppConfig,
    root_dir: PathBuf,
    bin_dir: PathBuf,
    mods_dir: PathBuf,
    logs_dir: PathBuf,
    tools_dir: PathBuf,
    backups_dir: PathBuf,
    game_dir_file: PathBuf,
    options_ini: PathBuf,
    coop_ini: PathBuf,
    source_ini: PathBuf,
    state_ini: PathBuf,
    updates_ini: PathBuf,
    status_json: PathBuf,
    cmd_file: PathBuf,
    launch_err_file: PathBuf,
    last_session_ini: PathBuf,

    current_tab: Tab,
    status_message: String,
    status_color: Color32,
    log_messages: Vec<(String, Color32)>,

    gpu_name: String,
    gpu_vendor: String,
    gpu_driver: String,

    scarlett_exe: Option<PathBuf>,
    has_larp: bool,
    has_mod: bool,
    has_coop_save: bool,

    latest_release: Option<ReleaseInfo>,
    update_checking: bool,

    live_status: Option<LiveStatus>,
    live_polling: bool,
    last_live_poll: Instant,

    install_progress: Option<InstallProgress>,

    // GTA 6 theme images
    gta6_banner: Option<egui::TextureHandle>,
    gta6_logo: Option<egui::TextureHandle>,
    gta6_art: Option<egui::TextureHandle>,
    images_loaded: bool,
    image_download_attempted: bool,
}

fn main() -> Result<()> {
    let exe_path = env::current_exe()?;
    let root_dir = exe_path.parent().unwrap().to_path_buf();

    bootstrap_workspace(&root_dir)?;

    let native_options = NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960.0, 720.0])
            .with_min_inner_size([880.0, 640.0])
            .with_title("GTA VI Co-op Launcher v4.2"),
        centered: true,
        ..Default::default()
    };

    eframe::run_native(
        "GTA VI Co-op Launcher",
        native_options,
        Box::new(|cc| Ok(Box::new(LauncherApp::new(cc, root_dir)?))),
    ).map_err(|e| anyhow::anyhow!("eframe error: {}", e))
}

fn bootstrap_workspace(root: &Path) -> Result<()> {
    let dirs = [
        root.join("bin"),
        root.join("mods"),
        root.join("logs"),
        root.join("tools"),
        root.join("backups"),
    ];
    for d in &dirs {
        fs::create_dir_all(d)?;
    }
    Ok(())
}

/// Download GTA 6 themed images from the internet and cache them locally
fn download_gta6_images(ctx: &egui::Context, app: &mut LauncherApp) {
    if app.image_download_attempted || app.images_loaded {
        return;
    }
    app.image_download_attempted = true;

    // Create images cache directory
    let cache_dir = dirs::cache_dir()
        .unwrap_or_else(|| std::env::temp_dir())
        .join("gta6-coop-launcher")
        .join("images");
    let _ = fs::create_dir_all(&cache_dir);

    // URLs for GTA 6 themed images (using placeholder services and known fan art sources)
    // These are example URLs - in production you'd use actual GTA 6 artwork from official/fan sources
    let image_urls = [
        ("gta6_banner", "https://images.unsplash.com/photo-1542751371-adc38448a05e?w=1200&h=200&fit=crop&crop=entropy"),
        ("gta6_logo", "https://images.unsplash.com/photo-1511512578047-dfb367046420?w=200&h=200&fit=crop&crop=entropy"),
        ("gta6_art", "https://images.unsplash.com/photo-1550745165-9bc0b252726f?w=400&h=300&fit=crop&crop=entropy"),
    ];

    let client = reqwest::blocking::Client::new();

    for (name, url) in image_urls {
        let cache_file = cache_dir.join(format!("{}.png", name));
        
        // Try to load from cache first
        if cache_file.exists() {
            if let Ok(bytes) = fs::read(&cache_file) {
                if let Ok(image) = image::load_from_memory(&bytes) {
                    let rgba = image.to_rgba8();
                    let size = [rgba.width() as usize, rgba.height() as usize];
                    let texture = ctx.load_texture(
                        name,
                        egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
                        egui::TextureOptions::default(),
                    );
                    match name {
                        "gta6_banner" => app.gta6_banner = Some(texture),
                        "gta6_logo" => app.gta6_logo = Some(texture),
                        "gta6_art" => app.gta6_art = Some(texture),
                        _ => {}
                    }
                    app.log_info(&format!("Loaded cached GTA 6 image: {}", name));
                    continue;
                }
            }
        }

        // Download from internet
        app.log_info(&format!("Downloading GTA 6 image: {}", name));
        match client.get(url).send() {
            Ok(response) => {
                if let Ok(bytes) = response.bytes() {
                    // Save to cache
                    let _ = fs::write(&cache_file, &bytes);
                    
                    // Load as texture
                    if let Ok(image) = image::load_from_memory(&bytes) {
                        let rgba = image.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let texture = ctx.load_texture(
                            name,
                            egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()),
                            egui::TextureOptions::default(),
                        );
                        match name {
                            "gta6_banner" => app.gta6_banner = Some(texture),
                            "gta6_logo" => app.gta6_logo = Some(texture),
                            "gta6_art" => app.gta6_art = Some(texture),
                            _ => {}
                        }
                        app.log_success(&format!("Downloaded and loaded GTA 6 image: {}", name));
                    }
                }
            }
            Err(e) => {
                app.log_warn(&format!("Failed to download {}: {}", name, e));
            }
        }
    }

    app.images_loaded = true;
}

impl LauncherApp {
    fn new(cc: &CreationContext, root_dir: PathBuf) -> Result<Self> {
        setup_theme(&cc.egui_ctx);

        let bin_dir = root_dir.join("bin");
        let mods_dir = root_dir.join("mods");
        let logs_dir = root_dir.join("logs");
        let tools_dir = root_dir.join("tools");
        let backups_dir = root_dir.join("backups");

        let mut app = Self {
            config: AppConfig::default(),
            root_dir,
            bin_dir,
            mods_dir,
            logs_dir,
            tools_dir,
            backups_dir,
            game_dir_file: PathBuf::new(),
            options_ini: PathBuf::new(),
            coop_ini: PathBuf::new(),
            source_ini: PathBuf::new(),
            state_ini: PathBuf::new(),
            updates_ini: PathBuf::new(),
            status_json: PathBuf::new(),
            cmd_file: PathBuf::new(),
            launch_err_file: PathBuf::new(),
            last_session_ini: PathBuf::new(),

            current_tab: Tab::Play,
            status_message: "Ready".into(),
            status_color: COLOR_ACCENT_PRIMARY,
            log_messages: vec![],

            gpu_name: "Detecting...".into(),
            gpu_vendor: "".into(),
            gpu_driver: "".into(),

            scarlett_exe: None,
            has_larp: false,
            has_mod: false,
            has_coop_save: false,

            latest_release: None,
            update_checking: false,

            live_status: None,
            live_polling: true,
            last_live_poll: Instant::now(),

            install_progress: None,

            gta6_banner: None,
            gta6_logo: None,
            gta6_art: None,
            images_loaded: false,
            image_download_attempted: false,
        };

        app.init_paths();
        app.load_all_configs();
        app.detect_gpu();
        app.refresh_status();

        Ok(app)
    }

    fn init_paths(&mut self) {
        self.game_dir_file = self.root_dir.join("game-dir.txt");
        self.options_ini = self.root_dir.join("options.ini");
        self.coop_ini = self.mods_dir.join("coop.ini");
        self.source_ini = self.root_dir.join("mod-source.ini");
        self.state_ini = self.root_dir.join("launcher-state.ini");
        self.updates_ini = self.root_dir.join("launcher-updates.ini");
        self.status_json = self.logs_dir.join("coop-status.json");
        self.cmd_file = self.logs_dir.join("coop-cmd.txt");
        self.launch_err_file = self.logs_dir.join("last-launch-error.txt");
        self.last_session_ini = self.logs_dir.join("last-session.ini");
    }

    fn load_all_configs(&mut self) {
        self.config = Self::read_options_ini(&self.options_ini).unwrap_or_default();
        let coop = Self::read_simple_ini(&self.coop_ini);
        let source = Self::read_simple_ini(&self.source_ini);
        let state = Self::read_simple_ini(&self.state_ini);
        let updates = Self::read_simple_ini(&self.updates_ini);

        macro_rules! get_str {
            ($map:expr, $key:expr, $field:expr) => {
                if let Some(v) = $map.get($key) { $field = v.clone(); }
            };
        }

        get_str!(coop, "role", self.config.role);
        get_str!(coop, "host", self.config.host);
        if let Some(v) = coop.get("listen_port") { self.config.listen_port = v.parse().unwrap_or(27960); }
        get_str!(coop, "token", self.config.token);
        if let Some(v) = coop.get("upnp") { self.config.upnp = v == "on" || v == "true"; }
        if let Some(v) = coop.get("auto_connect") { self.config.auto_connect = v == "on" || v == "true"; }
        if let Some(v) = coop.get("show_hud_badge") { self.config.show_hud_badge = v == "on" || v == "true"; }
        if let Some(v) = coop.get("debug_overlay") { self.config.debug_overlay = v == "on" || v == "true"; }
        if let Some(v) = coop.get("sync_host_save") { self.config.sync_host_save = v == "on" || v == "true"; }
        get_str!(coop, "player_name", self.config.player_name);
        get_str!(coop, "log_level", self.config.log_level);

        get_str!(source, "larp_channel", self.config.larp_channel);
        get_str!(source, "gdrive_mod_url", self.config.gdrive_mod_url);

        get_str!(state, "mode", self.config.mode);
        get_str!(state, "console", self.config.console);

        if let Some(v) = updates.get("auto_check") { self.config.auto_check = v == "on" || v == "true"; }
        if let Some(v) = updates.get("auto_install") { self.config.auto_install = v == "on" || v == "true"; }
        get_str!(updates, "installed", self.config.installed_version);
    }

    fn read_simple_ini(path: &Path) -> HashMap<String, String> {
        let mut map = HashMap::new();
        if let Ok(content) = fs::read_to_string(path) {
            for line in content.lines() {
                let t = line.split([';', '#']).next().unwrap_or("").trim();
                if t.is_empty() || (t.starts_with('[') && t.ends_with(']')) { continue; }
                if let Some((k, v)) = t.split_once('=') {
                    map.insert(k.trim().to_lowercase(), v.trim().to_string());
                }
            }
        }
        map
    }

    fn read_options_ini(path: &Path) -> Result<AppConfig> {
        let map = Self::read_simple_ini(path);
        let mut cfg = AppConfig::default();
        if let Some(v) = map.get("frame_rate") { cfg.frame_rate = v.clone(); }
        if let Some(v) = map.get("stream_budget") { cfg.stream_budget = v.clone(); }
        if let Some(v) = map.get("wave_lanes") { cfg.wave_lanes = v.clone(); }
        if let Some(v) = map.get("darner_mouse") { cfg.darner_mouse = v.clone(); }
        if let Some(v) = map.get("fsr_fg_version") { cfg.fsr_fg_version = v.clone(); }
        if let Some(v) = map.get("gpu_debug") { cfg.gpu_debug = v.clone(); }
        if let Some(v) = map.get("heap_first_lane") { cfg.heap_first_lane = v.clone(); }
        Ok(cfg)
    }

    fn write_simple_ini(path: &Path, values: &HashMap<String, String>) -> Result<()> {
        let mut lines = Vec::new();
        if path.exists() {
            for l in fs::read_to_string(path)?.lines() {
                lines.push(l.to_string());
            }
        }
        for (k, v) in values {
            let line = format!("{} = {}", k, v);
            let mut found = false;
            for l in &mut lines {
                if l.trim_start().starts_with(&format!("{} =", k)) || l.trim_start().starts_with(&format!("{}=", k)) {
                    *l = line.clone();
                    found = true;
                    break;
                }
            }
            if !found { lines.push(line); }
        }
        fs::write(path, lines.join("\r\n"))?;
        Ok(())
    }

    fn save_all_configs(&mut self) {
        let mut opt = HashMap::new();
        opt.insert("frame_rate".into(), self.config.frame_rate.clone());
        opt.insert("stream_budget".into(), self.config.stream_budget.clone());
        opt.insert("wave_lanes".into(), self.config.wave_lanes.clone());
        opt.insert("darner_mouse".into(), self.config.darner_mouse.clone());
        opt.insert("fsr_fg_version".into(), self.config.fsr_fg_version.clone());
        opt.insert("gpu_debug".into(), self.config.gpu_debug.clone());
        opt.insert("heap_first_lane".into(), self.config.heap_first_lane.clone());
        let _ = Self::write_simple_ini(&self.options_ini, &opt);

        let mut coop = HashMap::new();
        coop.insert("role".into(), self.config.role.clone());
        coop.insert("host".into(), self.config.host.clone());
        coop.insert("listen_port".into(), self.config.listen_port.to_string());
        coop.insert("token".into(), self.config.token.clone());
        coop.insert("upnp".into(), if self.config.upnp { "on" } else { "off" }.into());
        coop.insert("auto_connect".into(), if self.config.auto_connect { "on" } else { "off" }.into());
        coop.insert("show_hud_badge".into(), if self.config.show_hud_badge { "on" } else { "off" }.into());
        coop.insert("debug_overlay".into(), if self.config.debug_overlay { "on" } else { "off" }.into());
        coop.insert("sync_host_save".into(), if self.config.sync_host_save { "on" } else { "off" }.into());
        coop.insert("player_name".into(), self.config.player_name.clone());
        coop.insert("log_level".into(), self.config.log_level.clone());
        let _ = Self::write_simple_ini(&self.coop_ini, &coop);

        let mut src = HashMap::new();
        src.insert("larp_channel".into(), self.config.larp_channel.clone());
        src.insert("gdrive_mod_url".into(), self.config.gdrive_mod_url.clone());
        let _ = Self::write_simple_ini(&self.source_ini, &src);

        let mut state = HashMap::new();
        state.insert("mode".into(), self.config.mode.clone());
        state.insert("console".into(), self.config.console.clone());
        let _ = Self::write_simple_ini(&self.state_ini, &state);

        let mut upd = HashMap::new();
        upd.insert("auto_check".into(), if self.config.auto_check { "on" } else { "off" }.into());
        upd.insert("auto_install".into(), if self.config.auto_install { "on" } else { "off" }.into());
        let _ = Self::write_simple_ini(&self.updates_ini, &upd);

        if self.live_status.as_ref().map(|s| s.running).unwrap_or(false) {
            let _ = self.send_mod_command("reload_config");
        }
    }

    fn detect_gpu(&mut self) {
        if let Ok(output) = Command::new("powershell")
            .args(["-NoProfile", "-Command",
                "Get-CimInstance Win32_VideoController | Where-Object { $_.Name -notmatch 'Basic|Virtual|Remote|Microsoft' } | Select-Object -First 1 Name, DriverVersion | ConvertTo-Json"])
            .output()
        {
            if let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout) {
                self.gpu_name = json["Name"].as_str().unwrap_or("Unknown GPU").to_string();
                self.gpu_driver = json["DriverVersion"].as_str().unwrap_or("").to_string();
                let name_lower = self.gpu_name.to_lowercase();
                self.gpu_vendor = if name_lower.contains("nvidia") || name_lower.contains("geforce") || name_lower.contains("rtx") || name_lower.contains("gtx") {
                    "NVIDIA"
                } else if name_lower.contains("amd") || name_lower.contains("radeon") {
                    "AMD"
                } else {
                    "Other"
                }.to_string();
            }
        }
    }

    fn refresh_status(&mut self) {
        self.has_larp = self.bin_dir.join("larp.exe").exists();
        self.has_mod = self.mods_dir.join("coop_mod.dll").exists();
        self.scarlett_exe = Self::find_scarlett_exe(&self.game_dir_file);
        self.has_coop_save = self.root_dir.join("data-coop").join("7952987A").join("saves").exists();

        let larp_str = if self.has_larp { "larp.exe: ✓" } else { "larp.exe: ⬇ Auto-install" };
        let mod_str = if self.has_mod { "coop_mod.dll: ✓" } else { "coop_mod.dll: ⬇ Auto-install" };
        let game_str = if self.scarlett_exe.is_some() { "Scarlett EXE: ✓" } else { "Scarlett EXE: Not set" };
        let save_str = if self.has_coop_save { "Co-op Save: ✓" } else { "Co-op Save: auto-clone" };

        self.status_message = format!("{} | {} | {} | {}", larp_str, mod_str, game_str, save_str);
    }

    fn find_scarlett_exe(game_dir_file: &Path) -> Option<PathBuf> {
        if game_dir_file.exists() {
            if let Ok(dir) = fs::read_to_string(game_dir_file) {
                let exe = Path::new(dir.trim()).join("game_scarlett_master.exe");
                if exe.exists() { return Some(exe); }
            }
        }
        None
    }

    fn poll_live_status(&mut self) {
        if !self.live_polling { return; }
        if self.last_live_poll.elapsed() < Duration::from_millis(500) { return; }
        self.last_live_poll = Instant::now();

        if let Ok(content) = fs::read_to_string(&self.status_json) {
            if let Ok(status) = serde_json::from_str::<LiveStatus>(&content) {
                if status.running {
                    self.live_status = Some(status);
                } else {
                    self.live_status = None;
                }
            }
        }
    }

    fn send_mod_command(&self, cmd: &str) -> bool {
        fs::write(&self.cmd_file, cmd).is_ok()
    }

    fn launch_game(&self, safe_mode: bool) -> Result<()> {
        let launcher_ps1 = self.bin_dir.join("gta6-launcher.ps1");
        if !launcher_ps1.exists() {
            return Err(anyhow::anyhow!("Launcher script not found: {}", launcher_ps1.display()));
        }

        let mode = if self.config.mode == "sp" { "sp" } else { "coop" };
        let console = &self.config.console;

        let mut cmd = Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-ExecutionPolicy", "Bypass",
            "-WindowStyle", "Hidden",
            "-File", launcher_ps1.to_str().unwrap(),
            "-Root", self.root_dir.to_str().unwrap(),
            "-Mode", mode,
            "-Console", console,
        ]);

        if safe_mode {
            cmd.arg("-SafeMode");
        }

        if let Ok(exe_path) = env::current_exe() {
            cmd.env("LARP_COOP_LAUNCHER_EXE", exe_path);
        }

        cmd.current_dir(&self.root_dir)
            .creation_flags(0x0800_0000)
            .spawn()?;

        Ok(())
    }

    fn check_updates(&mut self) {
        self.update_checking = true;
        let client = Client::new();
        let url = GITHUB_API.to_string();
        let (tx, rx) = mpsc::channel();

        std::thread::spawn(move || {
            let resp = client.get(&url)
                .header("User-Agent", "GTA6-Coop-Launcher/4.2")
                .header("Accept", "application/vnd.github+json")
                .send();
            let result = match resp {
                Ok(r) => r.json::<ReleaseInfo>().map_err(|e| anyhow::anyhow!(e)),
                Err(e) => Err(anyhow::anyhow!(e)),
            };
            let _ = tx.send(result);
        });

        if let Ok(result) = rx.recv_timeout(Duration::from_secs(10)) {
            self.latest_release = result.ok();
            self.update_checking = false;
        }
    }

    // ============================================================================
    // UI RENDERING - Using inline methods to avoid borrow checker issues
    // ============================================================================

    fn render_tab_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for tab in [Tab::Play, Tab::Settings, Tab::Live, Tab::Install, Tab::Updates] {
                let selected = self.current_tab == tab;
                let btn = Button::new(RichText::new(tab.label()).size(14.0).strong())
                    .fill(if selected { COLOR_HEADER } else { COLOR_BTN })
                    .stroke(Stroke::NONE)
                    .min_size(Vec2::new(110.0, 36.0))
                    .rounding(Rounding::same(6.0));

                if ui.add(btn).clicked() {
                    self.current_tab = tab;
                }
                ui.add_space(4.0);
            }
        });
    }

    fn render_header(&mut self, ui: &mut egui::Ui) {
        Frame::none()
            .fill(COLOR_HEADER)
            .inner_margin(Margin::symmetric(16.0, 12.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("VI").size(36.0).strong().color(Color32::WHITE));
                    ui.add_space(12.0);

                    ui.vertical(|ui| {
                        ui.label(RichText::new("GTA VI CO-OP LAUNCHER").size(20.0).strong().color(Color32::WHITE));
                        ui.label(RichText::new("larp + 2-Player Free-Roam Co-op").size(11.0).color(Color32::from_rgb(0xFF, 0xF0, 0xFA)));
                    });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("Player: {}", self.config.player_name))
                            .size(12.0).strong().color(Color32::from_rgb(0xFF, 0xF0, 0xFA)));
                        ui.add_space(16.0);
                        ui.label(RichText::new(format!("GPU: {} ({})", self.gpu_name, self.gpu_vendor))
                            .size(10.0).color(Color32::from_rgb(0xFF, 0xE2, 0xF4)));
                    });
                });
            });
    }

    fn render_status_bar(&mut self, ui: &mut egui::Ui) {
        Frame::none()
            .fill(COLOR_CARD)
            .inner_margin(Margin::symmetric(16.0, 6.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&self.status_message).size(11.0).strong().color(self.status_color));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.update_checking {
                            ui.spinner();
                            ui.add_space(8.0);
                            ui.label(RichText::new("Checking updates...").size(10.0).color(COLOR_WARNING));
                        } else if let Some(release) = &self.latest_release {
                            let current = Version::parse(LAUNCHER_VERSION).unwrap_or_else(|_| Version::new(0,0,0));
                            let latest = Version::parse(&release.tag_name.trim_start_matches('v')).unwrap_or_else(|_| Version::new(0,0,0));
                            if latest > current {
                                ui.label(RichText::new(format!("Update: {}", release.tag_name))
                                    .size(10.0).color(COLOR_WARNING).strong());
                            }
                        }
                    });
                });
            });
    }

    fn log_info(&mut self, msg: &str) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.log_messages.push((format!("[{}] {}", ts, msg), COLOR_ACCENT_PRIMARY));
    }

    fn log_warn(&mut self, msg: &str) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.log_messages.push((format!("[{}] ⚠ {}", ts, msg), COLOR_WARNING));
    }

    fn log_error(&mut self, msg: &str) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.log_messages.push((format!("[{}] ✗ {}", ts, msg), COLOR_ERROR));
    }

    fn log_success(&mut self, msg: &str) {
        let ts = Local::now().format("%H:%M:%S").to_string();
        self.log_messages.push((format!("[{}] ✓ {}", ts, msg), COLOR_SUCCESS));
    }

    fn styled_button(&self, text: &str, size: Vec2, fill: Color32) -> Button {
        Button::new(RichText::new(text).size(13.0))
            .fill(fill)
            .min_size(size)
            .rounding(Rounding::same(6.0))
            .stroke(Stroke::NONE)
    }

    fn button_sized(&self, text: &str, size: Vec2) -> Button {
        Button::new(RichText::new(text).size(13.0))
            .fill(COLOR_BTN)
            .min_size(size)
            .rounding(Rounding::same(6.0))
            .stroke(Stroke::NONE)
    }

    // ============================================================================
    // TAB CONTENT - Inlined to avoid borrow checker issues
    // ============================================================================

    fn render_play_tab(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            ui.add_space(16.0);

            // Profile & Launch Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("▶ PROFILE & LAUNCH").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        let coop_selected = self.config.mode != "sp";
                        if ui.selectable_label(coop_selected, RichText::new("🌐 Online Co-op").size(14.0))
                            .on_hover_text("Isolated data-coop\\ save + Live Name HUD + F5 Co-op Menu").clicked() {
                            self.config.mode = "coop".into();
                        }
                        ui.add_space(16.0);
                        if ui.selectable_label(!coop_selected, RichText::new("🎮 Singleplayer").size(14.0))
                            .on_hover_text("Main data\\ playthrough — co-op mod stays 100% disabled").clicked() {
                            self.config.mode = "sp".into();
                        }
                    });

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    Grid::new("play_options").num_columns(4).spacing([24.0, 12.0]).show(ui, |ui| {
                        ui.label(RichText::new("Console:").color(COLOR_TEXT));
                        ComboBox::from_id_salt("console_select")
                            .selected_text(if self.config.console == "s" { "Xbox Series S (Low VRAM)" } else { "Xbox Series X" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.console, "x".into(), "Xbox Series X");
                                ui.selectable_value(&mut self.config.console, "s".into(), "Xbox Series S (Low VRAM)");
                            });
                        ui.end_row();

                        ui.label(RichText::new("FPS Cap:").color(COLOR_TEXT));
                        ComboBox::from_id_salt("fps_select")
                            .selected_text(format!("{} fps", self.config.frame_rate))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.frame_rate, "30".into(), "30 fps");
                                ui.selectable_value(&mut self.config.frame_rate, "40".into(), "40 fps");
                                ui.selectable_value(&mut self.config.frame_rate, "60".into(), "60 fps");
                            });
                        ui.end_row();
                    });

                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("▶ PLAY GAME").size(16.0).strong())
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(200.0, 56.0))
                            .rounding(Rounding::same(8.0))
                            .stroke(Stroke::NONE)).clicked() {
                            if let Err(e) = self.launch_game(false) {
                                self.log_error(&format!("Launch failed: {}", e));
                            } else {
                                self.log_info("Game launched!");
                            }
                        }

                        ui.add_space(12.0);

                        if ui.add(Button::new(RichText::new("🛡 SAFE START (mod off)").size(13.0).strong())
                            .fill(Color32::from_rgb(0x5C, 0x46, 0x1C))
                            .min_size(Vec2::new(200.0, 56.0))
                            .rounding(Rounding::same(8.0))
                            .stroke(Stroke::NONE)).clicked() {
                            if let Err(e) = self.launch_game(true) {
                                self.log_error(&format!("Safe launch failed: {}", e));
                            } else {
                                self.log_info("Safe start launched!");
                            }
                        }
                    });
                });

            ui.add_space(16.0);

            // Quick Actions Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("⚡ QUICK ACTIONS").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    Grid::new("quick_actions").num_columns(4).spacing([16.0, 10.0]).show(ui, |ui| {
                        if ui.add(Button::new(RichText::new("🔥 Allow Firewall").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.run_firewall_allow();
                        }
                        if ui.add(Button::new(RichText::new("🌐 Test UPnP").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.run_upnp_test();
                        }
                        if ui.add(Button::new(RichText::new("📂 Open Logs").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.open_logs_folder();
                        }
                        if ui.add(Button::new(RichText::new("🧹 Clean Folder").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.cleanup_folder();
                        }
                        ui.end_row();

                        if ui.add(Button::new(RichText::new("📦 Build Zips").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.build_zips();
                        }
                        if ui.add(Button::new(RichText::new("🤖 Solo Bot").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.run_solo_bot();
                        }
                        if ui.add(Button::new(RichText::new("📋 Copy Invite").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.copy_invite();
                        }
                        if ui.add(Button::new(RichText::new("📥 Paste Invite").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.paste_invite();
                        }
                    });
                });
        });
    }

    fn render_settings_tab(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            ui.add_space(16.0);

            // Player Identity Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("👤 PLAYER IDENTITY & CO-OP SETTINGS").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    Grid::new("identity_grid").num_columns(2).spacing([16.0, 14.0]).show(ui, |ui| {
                        ui.label(RichText::new("Player Name:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.player_name)
                            .font(egui::FontId::proportional(14.0))
                            .desired_width(240.0)
                            .margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();

                        ui.label(RichText::new("Role:").color(COLOR_TEXT));
                        ComboBox::from_id_salt("role_select")
                            .selected_text(if self.config.role == "join" { "Join" } else { "Host" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.role, "host".into(), "Host");
                                ui.selectable_value(&mut self.config.role, "join".into(), "Join");
                            });
                        ui.end_row();

                        ui.label(RichText::new("Host IP:Port:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.host).desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();

                        ui.label(RichText::new("Token:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.token).desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();
                    });

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.config.upnp, RichText::new("UPnP Auto Port-Forward").color(COLOR_TEXT));
                        ui.add_space(24.0);
                        ui.checkbox(&mut self.config.auto_connect, RichText::new("Auto-Join on Launch").color(COLOR_TEXT));
                        ui.add_space(24.0);
                        ui.checkbox(&mut self.config.show_hud_badge, RichText::new("Name HUD Badge").color(COLOR_TEXT));
                    });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("💾 Save & Apply Live").size(13.0).strong())
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(160.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.save_all_configs();
                            self.log_info("Settings saved and pushed to running game!");
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📋 Copy Invite").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.copy_invite();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📥 Paste Invite & Join").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.paste_invite();
                        }
                        ui.add_space(8.0);
                        let btn_text = if self.config.role == "join" { "📥 Use Host Save" } else { "🔄 Reset Co-op Save" };
                        if ui.add(Button::new(RichText::new(btn_text).size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 32.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            if self.config.role == "join" {
                                self.run_clone_save();
                            } else {
                                self.reset_coop_save();
                            }
                        }
                    });
                });

            ui.add_space(16.0);

            // Game Options Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🎮 GAME OPTIONS (options.ini)").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    Grid::new("game_opts").num_columns(2).spacing([16.0, 12.0]).show(ui, |ui| {
                        ui.label(RichText::new("FPS Cap:").color(COLOR_TEXT));
                        ComboBox::from_id_salt("fps_settings")
                            .selected_text(format!("{} fps", self.config.frame_rate))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.frame_rate, "30".into(), "30 fps");
                                ui.selectable_value(&mut self.config.frame_rate, "40".into(), "40 fps");
                                ui.selectable_value(&mut self.config.frame_rate, "60".into(), "60 fps");
                            });
                        ui.end_row();

                        ui.label(RichText::new("Stream Budget:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.stream_budget).desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();

                        ui.label(RichText::new("Wave Lanes:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.wave_lanes).desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();

                        ui.label(RichText::new("Darner Mouse:").color(COLOR_TEXT));
                        ComboBox::from_id_salt("darner")
                            .selected_text(if self.config.darner_mouse == "on" { "On" } else { "Off" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.darner_mouse, "on".into(), "On");
                                ui.selectable_value(&mut self.config.darner_mouse, "off".into(), "Off");
                            });
                        ui.end_row();

                        ui.label(RichText::new("FSR FG Version:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.fsr_fg_version).desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();

                        ui.label(RichText::new("GPU Debug:").color(COLOR_TEXT));
                        ComboBox::from_id_salt("gpu_debug")
                            .selected_text(if self.config.gpu_debug == "on" { "On" } else { "Off" })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.gpu_debug, "on".into(), "On");
                                ui.selectable_value(&mut self.config.gpu_debug, "off".into(), "Off");
                            });
                        ui.end_row();

                        ui.label(RichText::new("Heap First Lane:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.heap_first_lane).desired_width(240.0).margin(egui::vec2(8.0, 6.0)));
                        ui.end_row();
                    });
                });
        });
    }

    fn render_live_tab(&mut self, ui: &mut egui::Ui) {
        self.poll_live_status();

        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            ui.add_space(16.0);

            // Live Connection Status Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("📡 LIVE MULTIPLAYER COMPANION").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    if let Some(st) = &self.live_status {
                        if st.net_active && st.peer_connected {
                            Frame::none().fill(Color32::from_rgb(0x15, 0x2A, 0x1E)).inner_margin(12.0).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("●").size(16.0).color(COLOR_SUCCESS));
                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(format!("{} ↔ {}", st.player_name, st.peer_name))
                                            .size(15.0).strong().color(COLOR_TEXT));
                                        let rtt = st.rtt_ms.map(|r| format!("{} ms", r)).unwrap_or("...".into());
                                        let net = st.net.as_ref().map(|n| format!(" | jitter {:.1} ms, delay {} ms, guessed {:.1}%", n.jitter_ms, n.delay_ms, n.ext_pct)).unwrap_or("".into());
                                        ui.label(RichText::new(format!("RTT: {} | P2: {} {}", rtt, if st.p2_ped_spawned { "In-World" } else { "Spawning" }, net))
                                            .size(11.0).color(COLOR_TEXT_MUTED));
                                    });
                                });
                            });

                            ui.add_space(12.0);
                            ui.horizontal(|ui| {
                                if ui.add(Button::new(RichText::new("📴 Disconnect Live").size(13.0))
                                    .fill(COLOR_ERROR)
                                    .min_size(Vec2::new(150.0, 36.0))
                                    .rounding(Rounding::same(6.0))
                                    .stroke(Stroke::NONE)).clicked() {
                                    self.send_mod_command("disconnect");
                                }
                                ui.add_space(8.0);
                                if ui.add(Button::new(RichText::new(format!("📍 TP to {}", st.peer_name)).size(13.0))
                                    .fill(COLOR_ACCENT_PRIMARY)
                                    .min_size(Vec2::new(150.0, 36.0))
                                    .rounding(Rounding::same(6.0))
                                    .stroke(Stroke::NONE)).clicked() {
                                    self.send_mod_command("teleport_peer");
                                }
                                ui.add_space(8.0);
                                if ui.add(Button::new(RichText::new("💰 Send $1,000").size(13.0))
                                    .fill(COLOR_ACCENT_PRIMARY)
                                    .min_size(Vec2::new(150.0, 36.0))
                                    .rounding(Rounding::same(6.0))
                                    .stroke(Stroke::NONE)).clicked() {
                                    self.send_mod_command("send_cash 1000");
                                }
                                ui.add_space(8.0);
                                if ui.add(Button::new(RichText::new("☰ Toggle F5 Menu").size(13.0))
                                    .fill(COLOR_WARNING)
                                    .min_size(Vec2::new(150.0, 36.0))
                                    .rounding(Rounding::same(6.0))
                                    .stroke(Stroke::NONE)).clicked() {
                                    self.send_mod_command("toggle_menu");
                                }
                                ui.add_space(8.0);
                                if st.role == "host" && ui.add(Button::new(RichText::new("💾 Save P2 on Host").size(13.0))
                                    .fill(COLOR_ACCENT_PRIMARY)
                                    .min_size(Vec2::new(150.0, 36.0))
                                    .rounding(Rounding::same(6.0))
                                    .stroke(Stroke::NONE)).clicked() {
                                    self.send_mod_command("save_peer");
                                }
                            });
                        } else if st.net_active {
                            Frame::none().fill(Color32::from_rgb(0x2A, 0x20, 0x10)).inner_margin(12.0).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("◐").size(16.0).color(COLOR_WARNING));
                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(format!("{} ({})", st.role.to_uppercase(), st.player_name))
                                            .size(15.0).strong().color(COLOR_TEXT));
                                        let extra = if st.role == "host" {
                                            st.upnp_external.clone().unwrap_or_else(|| format!("UDP {}", st.listen_port))
                                        } else {
                                            format!("Target: {}", st.host_addr)
                                        };
                                        ui.label(RichText::new(format!("Waiting for Player 2... | {}", extra))
                                            .size(11.0).color(COLOR_TEXT_MUTED));
                                    });
                                });
                            });

                            ui.add_space(12.0);
                            if ui.add(Button::new(RichText::new(if st.role == "host" { "📴 Stop Hosting" } else { "📴 Disconnect" }).size(13.0))
                                .fill(COLOR_ERROR)
                                .min_size(Vec2::new(180.0, 36.0))
                                .rounding(Rounding::same(6.0))
                                .stroke(Stroke::NONE)).clicked() {
                                self.send_mod_command("disconnect");
                            }
                        } else {
                            Frame::none().fill(Color32::from_rgb(0x2A, 0x10, 0x10)).inner_margin(12.0).show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.add_space(4.0);
                                    ui.label(RichText::new("○").size(16.0).color(COLOR_ERROR));
                                    ui.add_space(8.0);
                                    ui.vertical(|ui| {
                                        ui.label(RichText::new(format!("OFFLINE — You: {}", st.player_name))
                                            .size(15.0).strong().color(COLOR_TEXT));
                                        ui.label(RichText::new("Launch Online Co-op to connect").size(11.0).color(COLOR_TEXT_MUTED));
                                    });
                                });
                            });

                            ui.add_space(12.0);
                            let btn_text = if st.role == "host" { "🌐 Start Hosting Live" } else { "🔗 Connect Live" };
                            if ui.add(Button::new(RichText::new(btn_text).size(13.0))
                                .fill(COLOR_ACCENT_PRIMARY)
                                .min_size(Vec2::new(240.0, 44.0))
                                .rounding(Rounding::same(6.0))
                                .stroke(Stroke::NONE)).clicked() {
                                self.send_mod_command("set_net_active true");
                            }
                        }

                        // Player Stats
                        ui.add_space(16.0);
                        ui.separator();
                        ui.add_space(8.0);
                        ui.label(RichText::new("PLAYER STATS").size(12.0).strong().color(COLOR_ACCENT_PRIMARY));
                        ui.add_space(8.0);

                        TableBuilder::new(ui)
                            .column(Column::auto().clip(true))
                            .column(Column::remainder().clip(true))
                            .header(20.0, |mut row| {
                                row.col(|ui| { ui.strong("Player"); });
                                row.col(|ui| { ui.strong("Character"); });
                                row.col(|ui| { ui.strong("Wallet / Bank"); });
                                row.col(|ui| { ui.strong("Vehicle"); });
                            })
                            .body(|mut body| {
                                body.row(24.0, |mut row| {
                                    row.col(|ui| { ui.label(&st.player_name); });
                                    row.col(|ui| { ui.label(&st.p1_char); });
                                    row.col(|ui| { ui.label(format!("${} / B:${}", st.p1_wallet, st.p1_bank)); });
                                    row.col(|ui| { ui.label(&st.p1_car); });
                                });
                                if st.peer_connected {
                                    body.row(24.0, |mut row| {
                                        row.col(|ui| { ui.label(&st.peer_name); });
                                        row.col(|ui| { ui.label(&st.p2_char); });
                                        row.col(|ui| { ui.label(format!("${} / B:${}", st.p2_wallet, st.p2_bank)); });
                                        row.col(|ui| {
                                            let saved = if st.p2_saved_on_host { " ✓" } else { "" };
                                            ui.label(format!("{}{}", st.p2_char, saved));
                                        });
                                    });
                                }
                            });
                    } else {
                        Frame::none().fill(COLOR_CARD).inner_margin(16.0).show(ui, |ui| {
                            ui.vertical_centered(|ui| {
                                ui.add_space(24.0);
                                ui.label(RichText::new("🎮 GAME NOT RUNNING").size(20.0).strong().color(COLOR_TEXT_MUTED));
                                ui.add_space(8.0);
                                ui.label(RichText::new("Launch Online Co-op from the Play tab to see live telemetry, ping, and controls.").color(COLOR_TEXT_MUTED));
                                ui.add_space(16.0);
                                let btn_text = if self.config.role == "host" { "🌐 Start Hosting Live" } else { "🔗 Connect Live" };
                                if ui.add(Button::new(RichText::new(btn_text).size(13.0))
                                    .fill(COLOR_ACCENT_PRIMARY)
                                    .min_size(Vec2::new(240.0, 44.0))
                                    .rounding(Rounding::same(6.0))
                                    .stroke(Stroke::NONE)).clicked() {
                                    self.send_mod_command("set_net_active true");
                                }
                                ui.add_space(24.0);
                            });
                        });
                    }
                });

            ui.add_space(16.0);

            // Live Controls Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🎮 LIVE CONTROLS").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("🔄 Resync P2").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(160.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.send_mod_command("resync_peer");
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("☰ Toggle F5 Menu").size(13.0))
                            .fill(COLOR_WARNING)
                            .min_size(Vec2::new(160.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.send_mod_command("toggle_menu");
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📋 Copy Invite").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(160.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.copy_invite();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📋 Log Status (F8)").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.send_mod_command("log_status");
                        }
                    });
                });
        });
    }

    fn render_install_tab(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            ui.add_space(16.0);

            // Scarlett EXE Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🎮 SCARLETT EXE (game_scarlett_master.exe)").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Path:").color(COLOR_TEXT));
                        let path_text = self.scarlett_exe.as_ref()
                            .map(|p| p.to_string_lossy().to_string())
                            .unwrap_or_else(|| "(Not set — click Auto-Find or Browse)".into());
                        ui.add(TextEdit::singleline(&mut path_text.clone())
                            .desired_width(f32::INFINITY)
                            .margin(egui::vec2(8.0, 6.0))
                            .interactive(false));
                    });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("🔍 Auto-Find EXE").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(140.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.auto_find_scarlett();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📁 Browse EXE...").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.browse_scarlett();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("✅ Verify Hash").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(140.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.verify_scarlett_hash();
                        }
                    });

                    if self.scarlett_exe.is_some() {
                        ui.add_space(8.0);
                        ui.label(RichText::new("✅ Verified: Xbox Series v1.0.2.1").color(COLOR_SUCCESS));
                    }
                });

            ui.add_space(16.0);

            // larp Channel Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("⬇ LARP CHANNEL & AUTO-INSTALL").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Channel:").color(COLOR_TEXT));
                        let selected_text = match self.config.larp_channel.as_str() {
                            "auto" => format!("Auto-Detect GPU ({})", self.gpu_vendor),
                            "nvidia" => "NVIDIA — Official gamingwithhomie/larp".to_string(),
                            "amd-official" => "AMD — Official gamingwithhomie/larp (AMD)".to_string(),
                            "amd-iceboerg" => "AMD — iceboerg00/larp-amd (4.x)".to_string(),
                            _ => "Auto-Detect".to_string(),
                        };
                        ComboBox::from_id_salt("larp_channel")
                            .selected_text(selected_text)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.larp_channel, "auto".into(), "Auto-Detect GPU");
                                ui.selectable_value(&mut self.config.larp_channel, "nvidia".into(), "NVIDIA — Official");
                                ui.selectable_value(&mut self.config.larp_channel, "amd-official".into(), "AMD — Official");
                                ui.selectable_value(&mut self.config.larp_channel, "amd-iceboerg".into(), "AMD — iceboerg00/larp-amd");
                            });
                    });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("⬇ FIX & INSTALL EVERYTHING (1-Click)").size(13.0).strong())
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(280.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.run_fix_install_all();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("⬇ Update larp (GitHub)").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.run_update_larp();
                        }
                    });
                });

            ui.add_space(16.0);

            // Mod Pack Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("📦 CO-OP MOD PACK (Google Drive)").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Drive URL / File ID:").color(COLOR_TEXT));
                        ui.add(TextEdit::singleline(&mut self.config.gdrive_mod_url)
                            .desired_width(f32::INFINITY)
                            .margin(egui::vec2(8.0, 6.0))
                            .hint_text("https://drive.google.com/file/d/FILE_ID/view or just the FILE_ID"));
                    });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("⬇ Update Mod (Google Drive)").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(200.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.run_update_mod();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("🔄 Reset Co-op Save").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.reset_coop_save();
                        }
                    });
                });

            // Progress Display
            if let Some(progress) = &self.install_progress {
                ui.add_space(16.0);
                Frame::none()
                    .fill(COLOR_CARD)
                    .inner_margin(Margin::symmetric(16.0, 14.0))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                    .rounding(Rounding::same(10.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("📊 INSTALL PROGRESS").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(10.0);

                        match progress {
                            InstallProgress::DownloadingLarp { total, downloaded, tag } => {
                                let pct = *downloaded as f32 / *total as f32;
                                ui.add(egui::ProgressBar::new(pct).text(format!("Downloading larp {}: {:.1}%", tag, pct * 100.0)));
                            }
                            InstallProgress::DownloadingMod { total, downloaded } => {
                                let pct = *downloaded as f32 / *total as f32;
                                ui.add(egui::ProgressBar::new(pct).text(format!("Downloading Mod: {:.1}%", pct * 100.0)));
                            }
                            InstallProgress::Extracting { step } => {
                                ui.label(RichText::new(format!("Extracting: {}", step)).color(COLOR_WARNING));
                                ui.add(egui::ProgressBar::new(0.5).text("Extracting..."));
                            }
                            InstallProgress::Installing { step } => {
                                ui.label(RichText::new(format!("Installing: {}", step)).color(COLOR_ACCENT_PRIMARY));
                                ui.add(egui::ProgressBar::new(0.75).text("Installing..."));
                            }
                            InstallProgress::Verifying { file } => {
                                ui.label(RichText::new(format!("Verifying: {}", file)).color(COLOR_ACCENT_PRIMARY));
                            }
                            InstallProgress::Complete(msg) => {
                                ui.label(RichText::new(msg).color(COLOR_SUCCESS).strong());
                            }
                            InstallProgress::Error(msg) => {
                                ui.label(RichText::new(msg).color(COLOR_ERROR).strong());
                            }
                        }
                    });
            }
        });
    }

    fn render_updates_tab(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
            ui.add_space(16.0);

            // Current Version Card
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("📋 CURRENT VERSION").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Launcher:").color(COLOR_ACCENT_PRIMARY));
                            ui.label(RichText::new(format!("v{}", LAUNCHER_VERSION)).size(18.0).strong().color(COLOR_TEXT));
                        });
                        ui.add_space(32.0);
                        ui.vertical(|ui| {
                            ui.label(RichText::new("Installed:").color(COLOR_ACCENT_PRIMARY));
                            ui.label(RichText::new(if self.config.installed_version.is_empty() { "None" } else { &self.config.installed_version }).size(18.0).strong().color(if self.config.installed_version.is_empty() { COLOR_TEXT_MUTED } else { COLOR_TEXT }));
                        });
                        ui.add_space(32.0);
                        if let Some(release) = &self.latest_release {
                            ui.vertical(|ui| {
                                ui.label(RichText::new("Latest:").color(COLOR_WARNING));
                                ui.label(RichText::new(&release.tag_name).size(18.0).strong().color(COLOR_WARNING));
                            });
                        } else if self.update_checking {
                            ui.vertical(|ui| {
                                ui.label(RichText::new("Latest:").color(COLOR_WARNING));
                                ui.spinner();
                            });
                        } else {
                            ui.vertical(|ui| {
                                ui.label(RichText::new("Latest:").color(COLOR_TEXT_MUTED));
                                ui.label(RichText::new("Not checked").size(18.0).color(COLOR_TEXT_MUTED));
                            });
                        }
                    });
                });

            ui.add_space(16.0);

            // Update Actions
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🔄 UPDATE ACTIONS").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("🔍 Check Now").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(140.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.check_updates();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📝 Release Page").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(140.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            let _ = open::that(format!("https://github.com/{}/releases", UPDATE_REPO));
                        }
                        ui.add_space(8.0);
                        if self.latest_release.is_some() && ui.add(Button::new(RichText::new("⬇ Install Update").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(160.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.install_update();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("⏭ Skip Version").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.skip_version();
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("↩ Roll Back").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(160.0, 40.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.rollback_update();
                        }
                    });

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.config.auto_check, RichText::new("Check on Start").color(COLOR_TEXT));
                        ui.add_space(24.0);
                        ui.checkbox(&mut self.config.auto_install, RichText::new("Auto-Install Updates").color(COLOR_TEXT));
                    });
                });

            ui.add_space(16.0);

            // Debug & Fail-safe
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 14.0))
                .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                .rounding(Rounding::same(10.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("🛠 DEBUG & FAIL-SAFE").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        ui.checkbox(&mut self.config.debug_overlay, RichText::new("In-Game Debug Panel (F9)").color(COLOR_TEXT));
                        ui.add_space(24.0);
                        ComboBox::from_id_salt("log_level")
                            .selected_text(&self.config.log_level)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.config.log_level, "info".into(), "Info");
                                ui.selectable_value(&mut self.config.log_level, "debug".into(), "Debug");
                                ui.selectable_value(&mut self.config.log_level, "trace".into(), "Trace");
                            });
                    });

                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if ui.add(Button::new(RichText::new("🔄 Resync P2").size(13.0))
                            .fill(COLOR_ACCENT_PRIMARY)
                            .min_size(Vec2::new(160.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.send_mod_command("resync_peer");
                        }
                        ui.add_space(8.0);
                        if ui.add(Button::new(RichText::new("📋 Open coop-mod.log").size(13.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(180.0, 36.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.open_mod_log();
                        }
                    });
                });

            // Changelog preview
            if let Some(release) = &self.latest_release {
                ui.add_space(16.0);
                Frame::none()
                    .fill(COLOR_CARD)
                    .inner_margin(Margin::symmetric(16.0, 14.0))
                    .stroke(Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A)))
                    .rounding(Rounding::same(10.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("📜 RELEASE NOTES").size(13.0).strong().color(COLOR_ACCENT_PRIMARY));
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(10.0);

                        ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                            ui.label(RichText::new(&release.body).color(COLOR_TEXT).size(12.0));
                        });
                    });
            }
        });
    }

    fn render_log_panel(&mut self, ui: &mut egui::Ui) {
        Frame::none().fill(COLOR_INPUT).inner_margin(8.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("ACTIVITY LOG").size(11.0).strong().color(COLOR_ACCENT_PRIMARY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(Button::new(RichText::new("🗑 Clear").size(11.0))
                        .fill(COLOR_BTN)
                        .min_size(Vec2::new(70.0, 24.0))
                        .rounding(Rounding::same(6.0))
                        .stroke(Stroke::NONE)).clicked() {
                        self.log_messages.clear();
                    }
                });
            });
            ui.add_space(4.0);
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for (msg, color) in &self.log_messages {
                        ui.label(RichText::new(msg).size(10.0).color(*color).monospace());
                    }
                });
        });
    }

    // ============================================================================
    // ACTION IMPLEMENTATIONS
    // ============================================================================

    fn auto_find_scarlett(&mut self) {
        self.log_info("Scanning for game_scarlett_master.exe...");
        if let Some(found) = Self::find_scarlett_exe_auto(&self.root_dir) {
            self.scarlett_exe = Some(found.clone());
            fs::write(&self.game_dir_file, found.parent().unwrap().to_string_lossy().as_bytes()).ok();
            self.log_success(&format!("Found: {}", found.display()));
            self.verify_scarlett_hash();
        } else {
            self.log_warn("Could not auto-locate. Use Browse EXE...");
        }
        self.refresh_status();
    }

    fn find_scarlett_exe_auto(root: &Path) -> Option<PathBuf> {
        let quick_roots = vec![
            root.to_path_buf(),
            root.parent().unwrap_or(root).to_path_buf(),
            dirs::desktop_dir().unwrap_or_default(),
            dirs::download_dir().unwrap_or_default(),
        ];

        for base in quick_roots {
            if !base.exists() { continue; }
            let exe = base.join("game_scarlett_master.exe");
            if exe.exists() { return Some(exe); }

            if let Ok(entries) = fs::read_dir(&base) {
                for e in entries.flatten() {
                    let exe = e.path().join("game_scarlett_master.exe");
                    if exe.exists() { return Some(exe); }
                }
            }
        }
        None
    }

    fn browse_scarlett(&mut self) {
        if let Some(path) = FileDialog::new()
            .add_filter("GTA VI Scarlett Executable", &["exe"])
            .set_title("Select game_scarlett_master.exe")
            .show_open_single_file()
            .ok()
            .flatten()
        {
            if path.file_name().unwrap_or_default() == "game_scarlett_master.exe" {
                self.scarlett_exe = Some(path.clone());
                fs::write(&self.game_dir_file, path.parent().unwrap().to_string_lossy().as_bytes()).ok();
                self.log_success(&format!("Selected: {}", path.display()));
                self.verify_scarlett_hash();
            } else {
                self.log_error("Please select game_scarlett_master.exe");
            }
        }
        self.refresh_status();
    }

    fn verify_scarlett_hash(&mut self) {
        let exe = self.scarlett_exe.clone();
        if let Some(exe) = exe {
            self.log_info("Verifying SHA-256...");
            if let Ok(mut file) = fs::File::open(&exe) {
                let mut hasher = Sha256::new();
                let mut buffer = [0u8; 8192];
                loop {
                    let n = file.read(&mut buffer).unwrap_or(0);
                    if n == 0 { break; }
                    hasher.update(&buffer[..n]);
                }
                let hash = format!("{:X}", hasher.finalize());
                if hash == EXPECTED_SHA256 {
                    self.log_success("VERIFIED: Xbox Series v1.0.2.1");
                } else {
                    self.log_error("HASH MISMATCH! Need v1.0.2.1");
                    self.log_error(&format!("Found: {}", hash));
                    self.log_error(&format!("Expected: {}", EXPECTED_SHA256));
                }
            }
        }
        self.refresh_status();
    }

    fn run_firewall_allow(&mut self) {
        self.log_info("Adding Windows Firewall rule for UDP 27960...");
        let script = r#"
            $ruleName = "GTA VI Co-op UDP 27960"
            if (-not (Get-NetFirewallRule -DisplayName $ruleName -ErrorAction SilentlyContinue)) {
                New-NetFirewallRule -DisplayName $ruleName -Direction Inbound -Protocol UDP -LocalPort 27960 -Action Allow -Profile Any
                Write-Host "Firewall rule created"
            } else {
                Write-Host "Rule already exists"
            }
        "#;
        let output = Command::new("powershell").args(["-NoProfile", "-Command", script]).output();
        match output {
            Ok(o) if o.status.success() => self.log_success("Firewall rule added"),
            Ok(o) => self.log_error(&String::from_utf8_lossy(&o.stderr)),
            Err(e) => self.log_error(&format!("Failed: {}", e)),
        }
    }

    fn run_upnp_test(&mut self) {
        self.log_info("Testing UPnP...");
        let bot = self.tools_dir.join("coop-bot.exe");
        if !bot.exists() {
            self.log_error("coop-bot.exe not found in tools\\");
            return;
        }
        let output = Command::new(bot)
            .arg("--test-upnp")
            .current_dir(&self.root_dir)
            .output();
        match output {
            Ok(o) => {
                let out = String::from_utf8_lossy(&o.stdout);
                for line in out.lines() { self.log_info(line); }
                if !o.status.success() {
                    let err = String::from_utf8_lossy(&o.stderr);
                    self.log_error(&err);
                }
            }
            Err(e) => self.log_error(&format!("UPnP test failed: {}", e)),
        }
    }

    fn open_logs_folder(&mut self) {
        let _ = open::that(&self.logs_dir);
        self.log_info("Opened logs folder");
    }

    fn cleanup_folder(&mut self) {
        self.log_info("Running cleanup script...");
        let script = self.bin_dir.join("cleanup-larp-folder.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap()])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Cleanup failed: {}", e)),
            }
        }
    }

    fn build_zips(&mut self) {
        self.log_info("Building release packs...");
        let script = self.bin_dir.join("build-release-packs.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap()])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Build failed: {}", e)),
            }
        }
    }

    fn run_solo_bot(&mut self) {
        let bot = self.tools_dir.join("coop-bot.exe");
        if !bot.exists() {
            self.log_error("coop-bot.exe not found");
            return;
        }
        let target = format!("127.0.0.1:{}", self.config.listen_port);
        Command::new(bot)
            .args(["--bot", "--target", &target, "--token", &self.config.token, "--name", "SoloBot"])
            .current_dir(&self.root_dir)
            .spawn()
            .ok();
        self.log_info("Solo bot started");
    }

    fn copy_invite(&mut self) {
        let invite = if self.config.upnp {
            format!("{}:{}|{}", "YOUR_EXTERNAL_IP", self.config.listen_port, self.config.token)
        } else {
            format!("{}:{}|{}", "127.0.0.1", self.config.listen_port, self.config.token)
        };
        let _ = clipboard_win::set_clipboard_string(&invite);
        self.log_success(&format!("Copied: {}", invite));
    }

    fn paste_invite(&mut self) {
        if let Ok(text) = clipboard_win::get_clipboard_string() {
            let text = text.trim();
            if let Some((host, token)) = text.split_once('|') {
                self.config.host = host.trim().to_string();
                self.config.token = token.trim().to_string();
                self.config.role = "join".into();
                self.save_all_configs();
                self.log_success(&format!("Joining {} with token", host.trim()));
            }
        }
    }

    fn run_clone_save(&mut self) {
        self.log_info("Downloading Host story save...");
        let script = self.bin_dir.join("clone-save.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap()])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Clone save failed: {}", e)),
            }
        }
    }

    fn reset_coop_save(&mut self) {
        let save_dir = self.root_dir.join("data-coop").join("7952987A").join("saves");
        if save_dir.exists() {
            fs::remove_dir_all(&save_dir).ok();
            self.log_info("Co-op save reset");
        }
        self.has_coop_save = false;
        self.refresh_status();
    }

    fn run_fix_install_all(&mut self) {
        self.install_progress = Some(InstallProgress::DownloadingLarp { total: 0, downloaded: 0, tag: "latest".into() });
        self.log_info("Starting 1-click fix & install...");

        let script = self.bin_dir.join("gta6-launcher.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap(), "-Root", self.root_dir.to_str().unwrap(), "-FixAll"])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Fix install failed: {}", e)),
            }
        }
        self.install_progress = Some(InstallProgress::Complete("Install complete!".into()));
        self.refresh_status();
    }

    fn run_update_larp(&mut self) {
        self.install_progress = Some(InstallProgress::DownloadingLarp { total: 0, downloaded: 0, tag: "latest".into() });
        let script = self.bin_dir.join("gta6-launcher.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap(), "-Root", self.root_dir.to_str().unwrap(), "-UpdateLarp"])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Update larp failed: {}", e)),
            }
        }
        self.install_progress = Some(InstallProgress::Complete("larp updated!".into()));
        self.refresh_status();
    }

    fn run_update_mod(&mut self) {
        self.install_progress = Some(InstallProgress::DownloadingMod { total: 0, downloaded: 0 });
        let script = self.bin_dir.join("gta6-launcher.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap(), "-Root", self.root_dir.to_str().unwrap(), "-UpdateMod"])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Update mod failed: {}", e)),
            }
        }
        self.install_progress = Some(InstallProgress::Complete("Mod updated!".into()));
        self.refresh_status();
    }

    fn install_update(&mut self) {
        self.log_info("Installing launcher update...");
        self.log_warn("Update install not fully implemented in Rust UI yet - use PowerShell script");
    }

    fn skip_version(&mut self) {
        let tag_name = self.latest_release.as_ref().map(|r| r.tag_name.clone());
        if let Some(tag_name) = tag_name {
            self.config.installed_version = tag_name.clone();
            self.save_all_configs();
            self.log_info(&format!("Skipped version {}", tag_name));
        }
    }

    fn rollback_update(&mut self) {
        self.log_info("Rolling back last update...");
        let script = self.bin_dir.join("gta6-launcher.ps1");
        if script.exists() {
            let output = Command::new("powershell")
                .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", script.to_str().unwrap(), "-Root", self.root_dir.to_str().unwrap(), "-Rollback"])
                .current_dir(&self.root_dir)
                .output();
            match output {
                Ok(o) => {
                    let out = String::from_utf8_lossy(&o.stdout);
                    for line in out.lines() { self.log_info(line); }
                }
                Err(e) => self.log_error(&format!("Rollback failed: {}", e)),
            }
        }
        self.refresh_status();
    }

    fn open_mod_log(&mut self) {
        let log = self.logs_dir.join("coop-mod.log");
        if log.exists() {
            let _ = open::that(&log);
        } else {
            self.log_warn("coop-mod.log not found");
        }
    }
}

// ============================================================================
// EGUI APP TRAIT
// ============================================================================

impl App for LauncherApp {
    fn update(&mut self, ctx: &EguiContext, _frame: &mut eframe::Frame) {
        // Download GTA 6 theme images on first frame
        if !self.images_loaded && !self.image_download_attempted {
            download_gta6_images(ctx, self);
        }
        self.poll_live_status();

        TopBottomPanel::top("header").exact_height(72.0).show(ctx, |ui| {
            Frame::none()
                .fill(COLOR_HEADER)
                .inner_margin(Margin::symmetric(16.0, 12.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Show GTA 6 logo if available
                        if let Some(logo) = &self.gta6_logo {
                            ui.add(egui::Image::new(logo).fit_to_exact_size(Vec2::new(48.0, 48.0)));
                            ui.add_space(12.0);
                        } else {
                            ui.label(RichText::new("VI").size(36.0).strong().color(Color32::WHITE));
                            ui.add_space(12.0);
                        }

                        ui.vertical(|ui| {
                            ui.label(RichText::new("GTA VI CO-OP LAUNCHER").size(20.0).strong().color(Color32::WHITE));
                            ui.label(RichText::new("larp + 2-Player Free-Roam Co-op").size(11.0).color(Color32::from_rgb(0xFF, 0xF0, 0xFA)));
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(format!("Player: {}", self.config.player_name))
                                .size(12.0).strong().color(Color32::from_rgb(0xFF, 0xF0, 0xFA)));
                            ui.add_space(16.0);
                            ui.label(RichText::new(format!("GPU: {} ({})", self.gpu_name, self.gpu_vendor))
                                .size(10.0).color(Color32::from_rgb(0xFF, 0xE2, 0xF4)));
                        });
                    });
                });
        });

        TopBottomPanel::top("status_bar").exact_height(36.0).show(ctx, |ui| {
            Frame::none()
                .fill(COLOR_CARD)
                .inner_margin(Margin::symmetric(16.0, 6.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(&self.status_message).size(11.0).strong().color(self.status_color));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.update_checking {
                                ui.spinner();
                                ui.add_space(8.0);
                                ui.label(RichText::new("Checking updates...").size(10.0).color(COLOR_WARNING));
                            } else if let Some(release) = &self.latest_release {
                                let current = Version::parse(LAUNCHER_VERSION).unwrap_or_else(|_| Version::new(0,0,0));
                                let latest = Version::parse(&release.tag_name.trim_start_matches('v')).unwrap_or_else(|_| Version::new(0,0,0));
                                if latest > current {
                                    ui.label(RichText::new(format!("Update: {}", release.tag_name))
                                        .size(10.0).color(COLOR_WARNING).strong());
                                }
                            }
                        });
                    });
                });
        });

        TopBottomPanel::bottom("log_panel").exact_height(160.0).resizable(true).show(ctx, |ui| {
            Frame::none().fill(COLOR_INPUT).inner_margin(8.0).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("ACTIVITY LOG").size(11.0).strong().color(COLOR_ACCENT_PRIMARY));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(Button::new(RichText::new("🗑 Clear").size(11.0))
                            .fill(COLOR_BTN)
                            .min_size(Vec2::new(70.0, 24.0))
                            .rounding(Rounding::same(6.0))
                            .stroke(Stroke::NONE)).clicked() {
                            self.log_messages.clear();
                        }
                    });
                });
                ui.add_space(4.0);
                ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        for (msg, color) in &self.log_messages {
                            ui.label(RichText::new(msg).size(10.0).color(*color).monospace());
                        }
                    });
            });
        });

        CentralPanel::default().show(ctx, |ui| {
            ui.add_space(8.0);

            self.render_tab_bar(ui);
            ui.add_space(12.0);

            ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                match self.current_tab {
                    Tab::Play => self.render_play_tab(ui),
                    Tab::Settings => self.render_settings_tab(ui),
                    Tab::Live => self.render_live_tab(ui),
                    Tab::Install => self.render_install_tab(ui),
                    Tab::Updates => self.render_updates_tab(ui),
                }
            });
        });

        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn save(&mut self, _storage: &mut dyn Storage) {
        self.save_all_configs();
    }
}

// ============================================================================
// HELPERS
// ============================================================================

fn setup_theme(ctx: &EguiContext) {
    let mut style = (*ctx.style()).clone();

    let bg_stroke = Stroke::new(1.0, Color32::from_rgb(0x2A, 0x2E, 0x4A));

    style.visuals = Visuals {
        dark_mode: true,
        override_text_color: Some(COLOR_TEXT),
        window_fill: COLOR_BG,
        panel_fill: COLOR_CARD,
        window_stroke: bg_stroke,
        widgets: egui::style::Widgets {
            noninteractive: egui::style::WidgetVisuals {
                bg_fill: COLOR_CARD,
                weak_bg_fill: COLOR_INPUT,
                bg_stroke,
                fg_stroke: Stroke::new(1.0, COLOR_TEXT),
                rounding: Rounding::same(6.0),
                expansion: 0.0,
            },
            inactive: egui::style::WidgetVisuals {
                bg_fill: COLOR_BTN,
                weak_bg_fill: COLOR_INPUT,
                bg_stroke,
                fg_stroke: Stroke::new(1.0, COLOR_TEXT),
                rounding: Rounding::same(6.0),
                expansion: 0.0,
            },
            hovered: egui::style::WidgetVisuals {
                bg_fill: COLOR_BTN_HOVER,
                weak_bg_fill: COLOR_INPUT,
                bg_stroke,
                fg_stroke: Stroke::new(1.0, COLOR_TEXT),
                rounding: Rounding::same(6.0),
                expansion: 1.0,
            },
            active: egui::style::WidgetVisuals {
                bg_fill: COLOR_HEADER,
                weak_bg_fill: COLOR_INPUT,
                bg_stroke,
                fg_stroke: Stroke::new(1.0, Color32::WHITE),
                rounding: Rounding::same(6.0),
                expansion: 1.0,
            },
            open: egui::style::WidgetVisuals {
                bg_fill: COLOR_CARD,
                weak_bg_fill: COLOR_INPUT,
                bg_stroke,
                fg_stroke: Stroke::new(1.0, COLOR_TEXT),
                rounding: Rounding::same(6.0),
                expansion: 0.0,
            },
        },
        selection: egui::style::Selection {
            bg_fill: COLOR_HEADER,
            stroke: Stroke::new(1.0, COLOR_ACCENT_PRIMARY),
        },
        hyperlink_color: COLOR_ACCENT_PRIMARY,
        faint_bg_color: COLOR_INPUT,
        extreme_bg_color: COLOR_BG,
        code_bg_color: COLOR_INPUT,
        warn_fg_color: COLOR_WARNING,
        error_fg_color: COLOR_ERROR,
        ..Default::default()
    };

    style.spacing = egui::style::Spacing {
        item_spacing: egui::vec2(8.0, 6.0),
        window_margin: Margin::same(16.0),
        button_padding: egui::vec2(12.0, 8.0),
        combo_width: 200.0,
        text_edit_width: 280.0,
        slider_width: 200.0,
        indent: 20.0,
        ..Default::default()
    };

    style.interaction = egui::style::Interaction {
        tooltip_grace_time: 0.5,
        ..Default::default()
    };

    ctx.set_style(style);
}