//! Lightweight structured diagnostic logger with size-capped rotation and
//! crash-report panic hook for production desktop apps.

use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;

/// Ring-buffered structured event log that can flush to a rotated log file.
pub struct DiagnosticLogger {
    log_path: PathBuf,
    max_file_bytes: u64,
    max_memory_entries: usize,
    entries: VecDeque<String>,
}

impl DiagnosticLogger {
    pub fn new(log_path: PathBuf, max_file_bytes: u64, max_memory_entries: usize) -> Self {
        Self {
            log_path,
            max_file_bytes: max_file_bytes.max(1024),
            max_memory_entries: max_memory_entries.max(16),
            entries: VecDeque::new(),
        }
    }

    pub fn default_log_dir(app_name: &str) -> PathBuf {
        if let Some(dirs) = ProjectDirs::from("dev", "SlintRust", app_name) {
            return dirs.data_local_dir().join("logs");
        }
        std::env::temp_dir().join(format!("slintrust-{app_name}-logs"))
    }

    pub fn log_path(&self) -> &Path {
        &self.log_path
    }

    pub fn record(&mut self, level: &str, category: &str, message: &str) -> String {
        let ts = epoch_millis();
        let line = format!("[{ts}] [{level}] [{category}] {message}");
        self.entries.push_front(line.clone());
        while self.entries.len() > self.max_memory_entries {
            self.entries.pop_back();
        }
        line
    }

    pub fn recent_entries(&self) -> Vec<String> {
        self.entries.iter().cloned().collect()
    }

    /// Append all buffered entries (or a summary snapshot) to disk, rotating to `.1`
    /// when the current log file exceeds `max_file_bytes`.
    pub fn export_snapshot(&self) -> Result<PathBuf, String> {
        if let Some(parent) = self.log_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create log dir {}: {e}", parent.display()))?;
        }

        if let Ok(meta) = fs::metadata(&self.log_path)
            && meta.len() >= self.max_file_bytes
        {
            let rotated = self.log_path.with_extension("log.1");
            let _ = fs::remove_file(&rotated);
            let _ = fs::rename(&self.log_path, &rotated);
        }

        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log_path)
            .map_err(|e| format!("failed to open {}: {e}", self.log_path.display()))?;

        writeln!(file, "--- Diagnostic Snapshot ({}) ---", epoch_millis())
            .map_err(|e| format!("write error: {e}"))?;
        for entry in self.entries.iter().rev() {
            writeln!(file, "{entry}").map_err(|e| format!("write error: {e}"))?;
        }
        file.flush().map_err(|e| format!("flush error: {e}"))?;
        Ok(self.log_path.clone())
    }
}

/// Install a non-destructive panic hook that writes a crash diagnostic file
/// before delegating to the previous panic hook.
pub fn install_panic_diagnostic_hook(log_dir: PathBuf, app_name: &'static str) {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = fs::create_dir_all(&log_dir);
        let crash_path = log_dir.join(format!("crash-{}-{}.log", app_name, epoch_millis()));
        let report = format!(
            "app={app_name}\nos={}\narch={}\npanic={info}\n",
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        let _ = fs::write(&crash_path, report);
        prev(info);
    }));
}

fn epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_logger_buffers_and_rotates_on_size_cap() {
        let dir = std::env::temp_dir().join(format!(
            "slintrust_diag_{}_{}",
            std::process::id(),
            epoch_millis()
        ));
        let log_path = dir.join("app.log");
        let mut logger = DiagnosticLogger::new(log_path.clone(), 1024, 32);

        for i in 0..30 {
            logger.record("INFO", "test", &format!("event payload number {i:02} with extra padding text"));
        }
        assert_eq!(logger.recent_entries().len(), 30);

        logger.export_snapshot().expect("first export");
        assert!(log_path.exists());
        // Second export should trigger rotation since first export > 1024 bytes.
        logger.export_snapshot().expect("second export with rotation");
        assert!(log_path.with_extension("log.1").exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
