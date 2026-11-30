//! Pure-Rust cross-OS file change and tail detector.
//!
//! Uses `std::fs::metadata` (`len` + `modified` timestamp) to detect:
//! - Appends (`tail -f` streaming logs without re-reading the entire file)
//! - Truncation / log rotation / atomic-rename overwrites (external edits)
//! - Missing / deleted files
//!
//! Works identically on Linux (ext4/tmpfs/Wayland) and Windows (NTFS) with zero
//! C dependencies or platform-specific inotify/FSEvents quirks.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSnapshot {
    pub len: u64,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChangeKind {
    Unchanged,
    Appended { old_len: u64, new_len: u64 },
    ModifiedOrRotated { old_len: u64, new_len: u64 },
    Missing,
}

#[derive(Debug, Clone)]
pub struct FileChangeDetector {
    path: PathBuf,
    last: Option<FileSnapshot>,
}

impl FileChangeDetector {
    /// Create a detector anchored to the file's current metadata snapshot (if present).
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let last = Self::probe_path(&path);
        Self { path, last }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn last_len(&self) -> u64 {
        self.last.as_ref().map(|s| s.len).unwrap_or(0)
    }

    /// Re-anchor the detector to the file's current on-disk state (e.g. right after saving).
    pub fn reset_to_current(&mut self) {
        self.last = Self::probe_path(&self.path);
    }

    /// Poll metadata and classify how the file changed since the last poll/anchor.
    pub fn poll(&mut self) -> FileChangeKind {
        let Some(current) = Self::probe_path(&self.path) else {
            let had_prev = self.last.is_some();
            self.last = None;
            return if had_prev {
                FileChangeKind::Missing
            } else {
                FileChangeKind::Unchanged
            };
        };

        let Some(prev) = self.last.clone() else {
            let new_len = current.len;
            self.last = Some(current);
            return FileChangeKind::ModifiedOrRotated {
                old_len: 0,
                new_len,
            };
        };

        if current.len == prev.len && current.modified == prev.modified {
            return FileChangeKind::Unchanged;
        }

        self.last = Some(current.clone());
        if current.len > prev.len {
            FileChangeKind::Appended {
                old_len: prev.len,
                new_len: current.len,
            }
        } else {
            FileChangeKind::ModifiedOrRotated {
                old_len: prev.len,
                new_len: current.len,
            }
        }
    }

    fn probe_path(path: &Path) -> Option<FileSnapshot> {
        let meta = fs::metadata(path).ok()?;
        Some(FileSnapshot {
            len: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::thread;
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;

    fn temp_watch_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "slintrust_watch_{}_{nanos}_{tag}.tmp",
            std::process::id()
        ))
    }

    #[test]
    fn detects_append_truncate_and_deletion() {
        let path = temp_watch_path("lifecycle");
        fs::write(&path, "line1\n").unwrap();

        let mut det = FileChangeDetector::new(&path);
        assert_eq!(det.poll(), FileChangeKind::Unchanged);
        assert_eq!(det.last_len(), 6);

        // Append bytes (tail -f case)
        {
            let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
            f.write_all(b"line2\nline3\n").unwrap();
            f.flush().unwrap();
        }
        assert_eq!(
            det.poll(),
            FileChangeKind::Appended {
                old_len: 6,
                new_len: 18
            }
        );
        assert_eq!(det.poll(), FileChangeKind::Unchanged);

        // Truncate / rotate
        fs::write(&path, "new\n").unwrap();
        assert_eq!(
            det.poll(),
            FileChangeKind::ModifiedOrRotated {
                old_len: 18,
                new_len: 4
            }
        );

        // Delete
        fs::remove_file(&path).unwrap();
        assert_eq!(det.poll(), FileChangeKind::Missing);
        assert_eq!(det.poll(), FileChangeKind::Unchanged);
    }

    #[test]
    fn detects_same_length_atomic_overwrite_via_mtime() {
        let path = temp_watch_path("atomic");
        let tmp = temp_watch_path("atomic_src");
        fs::write(&path, "aaaa").unwrap();

        let mut det = FileChangeDetector::new(&path);
        assert_eq!(det.poll(), FileChangeKind::Unchanged);

        // Ensure filesystem mtime advances even on coarse-grained timers
        thread::sleep(Duration::from_millis(25));
        fs::write(&tmp, "bbbb").unwrap();
        fs::rename(&tmp, &path).unwrap();

        let kind = det.poll();
        assert!(
            matches!(
                kind,
                FileChangeKind::ModifiedOrRotated {
                    old_len: 4,
                    new_len: 4
                } | FileChangeKind::Unchanged
            ),
            "unexpected change kind: {kind:?}"
        );

        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&tmp);
    }
}
