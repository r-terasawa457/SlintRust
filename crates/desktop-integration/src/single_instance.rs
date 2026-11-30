//! Single-instance lock and argument forwarding IPC using only Rust `std`.
//!
//! - **Unix (Linux/macOS)**: Unix domain socket in `$XDG_RUNTIME_DIR` (or temp dir fallback).
//! - **Windows**: Local loopback TCP (`127.0.0.1:0`) with a per-launch random auth token
//!   stored in an endpoint file under `%LOCALAPPDATA%` (or temp dir fallback).
//!
//! Stale sockets/endpoints left behind after a crash are automatically detected on
//! connection failure and cleaned up so the new instance reliably becomes Primary.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Payload forwarded from a secondary launch to the running primary instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivationMessage {
    pub args: Vec<String>,
    pub timestamp_epoch_ms: u64,
}

impl ActivationMessage {
    pub fn new(args: Vec<String>) -> Self {
        let timestamp_epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Self {
            args,
            timestamp_epoch_ms,
        }
    }
}

/// Outcome of attempting to acquire the single-instance lock.
pub enum InstanceAcquireResult {
    /// This process is the primary instance. Keep the guard alive until shutdown.
    Primary(SingleInstanceGuard),
    /// Another instance is already running. `forwarded` indicates whether launch args
    /// were successfully delivered to the primary instance.
    Secondary { forwarded: bool },
}

/// Guard owning the primary IPC listener. Dropping it stops the listener thread
/// and removes the runtime socket/endpoint file.
pub struct SingleInstanceGuard {
    endpoint_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    rx: mpsc::Receiver<ActivationMessage>,
    worker: Option<JoinHandle<()>>,
    #[cfg(windows)]
    listen_port: u16,
}

impl SingleInstanceGuard {
    /// Acquire the single-instance lock in the default OS runtime directory.
    pub fn acquire(app_id: &str, launch_args: Vec<String>) -> Result<InstanceAcquireResult, String> {
        let dir = default_runtime_dir(app_id);
        Self::acquire_in_dir(app_id, &dir, launch_args)
    }

    /// Acquire the single-instance lock inside an explicit directory (ideal for tests).
    pub fn acquire_in_dir(
        app_id: &str,
        dir: &Path,
        launch_args: Vec<String>,
    ) -> Result<InstanceAcquireResult, String> {
        fs::create_dir_all(dir)
            .map_err(|e| format!("failed to create IPC directory {}: {e}", dir.display()))?;
        let safe_id = sanitize_app_id(app_id);
        acquire_platform(&safe_id, dir, launch_args)
    }

    /// Non-blocking drain of all activation messages received from secondary launches.
    pub fn drain_activations(&self) -> Vec<ActivationMessage> {
        let mut out = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            out.push(msg);
        }
        out
    }

    /// Endpoint path on disk (socket file on Unix, endpoint descriptor on Windows).
    pub fn endpoint_path(&self) -> &Path {
        &self.endpoint_path
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        #[cfg(unix)]
        {
            let _ = std::os::unix::net::UnixStream::connect(&self.endpoint_path);
        }
        #[cfg(windows)]
        {
            let _ = std::net::TcpStream::connect(("127.0.0.1", self.listen_port));
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
        let _ = fs::remove_file(&self.endpoint_path);
    }
}

fn sanitize_app_id(app_id: &str) -> String {
    let cleaned: String = app_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "slintrust-app".to_string()
    } else {
        cleaned
    }
}

fn default_runtime_dir(app_id: &str) -> PathBuf {
    #[cfg(unix)]
    {
        if let Ok(xdg) = std::env::var("XDG_RUNTIME_DIR")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("slintrust-ipc");
        }
        std::env::temp_dir().join(format!("slintrust-ipc-{}", sanitize_app_id(app_id)))
    }

    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join("SlintRust").join("ipc");
        }
        std::env::temp_dir().join(format!("slintrust-ipc-{}", sanitize_app_id(app_id)))
    }
}

#[cfg(unix)]
fn acquire_platform(
    safe_id: &str,
    dir: &Path,
    launch_args: Vec<String>,
) -> Result<InstanceAcquireResult, String> {
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::time::Duration;

    let sock_path = dir.join(format!("{safe_id}.sock"));

    if sock_path.exists() {
        if let Ok(mut stream) = UnixStream::connect(&sock_path) {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let payload = ActivationMessage::new(launch_args);
            let forwarded = serde_json::to_string(&payload)
                .ok()
                .and_then(|line| writeln!(stream, "{line}").ok())
                .is_some();
            return Ok(InstanceAcquireResult::Secondary { forwarded });
        }
        // Existing socket is stale (previous process terminated abnormally).
        let _ = fs::remove_file(&sock_path);
    }

    let listener = UnixListener::bind(&sock_path)
        .map_err(|e| format!("failed to bind Unix socket {}: {e}", sock_path.display()))?;

    let (tx, rx) = mpsc::channel();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();

    let worker = thread::Builder::new()
        .name(format!("single-instance-{safe_id}"))
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_clone.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = incoming {
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok()
                        && let Ok(msg) = serde_json::from_str::<ActivationMessage>(line.trim())
                    {
                        let _ = tx.send(msg);
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn single-instance thread: {e}"))?;

    Ok(InstanceAcquireResult::Primary(SingleInstanceGuard {
        endpoint_path: sock_path,
        stop_flag,
        rx,
        worker: Some(worker),
    }))
}

#[cfg(windows)]
fn acquire_platform(
    safe_id: &str,
    dir: &Path,
    launch_args: Vec<String>,
) -> Result<InstanceAcquireResult, String> {
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    let endpoint_path = dir.join(format!("{safe_id}.endpoint"));

    if endpoint_path.exists() {
        if let Ok(raw) = fs::read_to_string(&endpoint_path) {
            let mut lines = raw.lines();
            if let (Some(port_str), Some(token)) = (lines.next(), lines.next())
                && let Ok(port) = port_str.trim().parse::<u16>()
                && let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port))
            {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                let payload = ActivationMessage::new(launch_args);
                let forwarded = serde_json::to_string(&payload)
                    .ok()
                    .and_then(|json| writeln!(stream, "{}\t{}", token.trim(), json).ok())
                    .is_some();
                return Ok(InstanceAcquireResult::Secondary { forwarded });
            }
        }
        // Stale endpoint descriptor; remove and reclaim Primary.
        let _ = fs::remove_file(&endpoint_path);
    }

    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("failed to bind loopback IPC listener: {e}"))?;
    let listen_port = listener
        .local_addr()
        .map_err(|e| format!("failed to inspect local IPC port: {e}"))?
        .port();

    let token_seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        ^ (std::process::id() as u128)
        ^ ((listen_port as u128) << 32);
    let token = format!("{token_seed:032x}");

    fs::write(&endpoint_path, format!("{listen_port}\n{token}\n"))
        .map_err(|e| format!("failed to write endpoint {}: {e}", endpoint_path.display()))?;

    let (tx, rx) = mpsc::channel();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();

    let worker = thread::Builder::new()
        .name(format!("single-instance-{safe_id}"))
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_clone.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(stream) = incoming {
                    let mut reader = BufReader::new(stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_ok()
                        && let Some((recv_token, json)) = line.trim().split_once('\t')
                        && recv_token == token
                        && let Ok(msg) = serde_json::from_str::<ActivationMessage>(json)
                    {
                        let _ = tx.send(msg);
                    }
                }
            }
        })
        .map_err(|e| format!("failed to spawn single-instance thread: {e}"))?;

    Ok(InstanceAcquireResult::Primary(SingleInstanceGuard {
        endpoint_path,
        stop_flag,
        rx,
        worker: Some(worker),
        listen_port,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn unique_ipc_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("slintrust_ipc_{}_{nanos}_{tag}", std::process::id()))
    }

    #[test]
    fn primary_receives_secondary_args_and_reacquires_after_drop() {
        let dir = unique_ipc_dir("roundtrip");
        let app_id = "dev.slintrust.test-app";

        let primary = match SingleInstanceGuard::acquire_in_dir(app_id, &dir, vec![])
            .expect("first acquire")
        {
            InstanceAcquireResult::Primary(g) => g,
            InstanceAcquireResult::Secondary { .. } => panic!("first instance must be Primary"),
        };

        let second = SingleInstanceGuard::acquire_in_dir(
            app_id,
            &dir,
            vec!["--open".to_string(), "notes.md".to_string()],
        )
        .expect("second acquire");
        match second {
            InstanceAcquireResult::Secondary { forwarded } => {
                assert!(forwarded, "secondary args must forward to primary");
            }
            InstanceAcquireResult::Primary(_) => panic!("second instance must be Secondary"),
        }

        // Wait briefly for the background listener thread to enqueue the message.
        let mut received = Vec::new();
        for _ in 0..40 {
            received = primary.drain_activations();
            if !received.is_empty() {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        assert_eq!(received.len(), 1);
        assert_eq!(
            received[0].args,
            vec!["--open".to_string(), "notes.md".to_string()]
        );

        drop(primary);

        // Third acquire after Primary drops must become Primary again.
        let third = SingleInstanceGuard::acquire_in_dir(app_id, &dir, vec![])
            .expect("third acquire after drop");
        assert!(matches!(third, InstanceAcquireResult::Primary(_)));
        drop(third);
        let _ = fs::remove_dir_all(&dir);
    }
}
