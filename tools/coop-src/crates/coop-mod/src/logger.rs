use coop_proto::config::LogLevel;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct Logger {
    file: Option<File>,
    level: LogLevel,
    start_ms: u128,
}

impl Logger {
    pub fn open(path: &Path, level: LogLevel) -> Self {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)
            .ok();
        let start_ms = now_unix_ms();
        let mut logger = Self {
            file,
            level,
            start_ms,
        };
        logger.info(&format!(
            "=== larp coop_mod.dll v2 In-World Co-op initialized (log: {}) ===",
            path.display()
        ));
        logger
    }

    pub fn set_level(&mut self, level: LogLevel) {
        self.level = level;
    }

    pub fn error(&mut self, msg: &str) {
        self.write(LogLevel::Error, "ERROR", msg);
    }

    pub fn warn(&mut self, msg: &str) {
        self.write(LogLevel::Warn, "WARN ", msg);
    }

    pub fn info(&mut self, msg: &str) {
        self.write(LogLevel::Info, "INFO ", msg);
    }

    pub fn debug(&mut self, msg: &str) {
        self.write(LogLevel::Debug, "DEBUG", msg);
    }

    fn write(&mut self, lvl: LogLevel, tag: &str, msg: &str) {
        if lvl > self.level {
            return;
        }
        let elapsed_ms = now_unix_ms().saturating_sub(self.start_ms);
        let secs = elapsed_ms / 1000;
        let ms = elapsed_ms % 1000;
        let line = format!("[{:>6}.{:03}s] [{}] {}\r\n", secs, ms, tag, msg);
        if let Some(f) = self.file.as_mut() {
            let _ = f.write_all(line.as_bytes());
            let _ = f.flush();
        }
        if lvl <= LogLevel::Warn {
            crate::win32::debug_output(&format!("[coop_mod] {}", msg));
        }
    }
}

fn now_unix_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}
