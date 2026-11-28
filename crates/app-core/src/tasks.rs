use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::state::AppEvent;

const MAX_SCAN_FILES: usize = 5_000;
const SKIP_DIRS: [&str; 4] = [".git", "target", "node_modules", ".idea"];

#[derive(Default)]
pub struct AsyncTaskManager {
    active_cancel: Option<watch::Sender<bool>>,
    active_job_id: u64,
}

impl AsyncTaskManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_running(&self) -> bool {
        self.active_cancel
            .as_ref()
            .is_some_and(|tx| !tx.is_closed() && !*tx.borrow())
    }

    /// Cancels any currently running job immediately via watch channel.
    pub fn cancel_current(&mut self) -> bool {
        if let Some(tx) = self.active_cancel.take() {
            let _ = tx.send(true);
            return true;
        }
        false
    }

    /// Starts a new cancellable Tokio job. Any previously running job is cancelled first.
    pub fn start_cancellable_job<F>(
        &mut self,
        handle: &Handle,
        total_steps: u32,
        step_delay_ms: u64,
        on_event: F,
    ) -> u64
    where
        F: Fn(AppEvent) + Send + Sync + 'static,
    {
        self.cancel_current();

        self.active_job_id += 1;
        let job_id = self.active_job_id;
        let (cancel_tx, mut cancel_rx) = watch::channel(false);
        self.active_cancel = Some(cancel_tx);

        let steps = total_steps.max(1);
        let delay = Duration::from_millis(step_delay_ms.max(1));
        let callback = Arc::new(on_event);

        handle.spawn(async move {
            for step in 1..=steps {
                tokio::select! {
                    biased;
                    changed = cancel_rx.changed() => {
                        if changed.is_err() || *cancel_rx.borrow() {
                            callback(AppEvent::JobCancelled);
                            return;
                        }
                    }
                    _ = tokio::time::sleep(delay) => {
                        if *cancel_rx.borrow() {
                            callback(AppEvent::JobCancelled);
                            return;
                        }
                        let progress = step as f32 / steps as f32;
                        callback(AppEvent::JobProgress {
                            step,
                            total: steps,
                            progress,
                            label: format!("Job #{job_id} 非同期ステップ {step}/{steps}"),
                        });
                    }
                }
            }
            callback(AppEvent::JobFinished {
                summary: format!("Job #{job_id} ({steps} ステップ正常完了)"),
            });
        });

        job_id
    }

    /// Runs a CPU/FS-bound recursive directory scan on Tokio's blocking pool (`spawn_blocking`)
    /// so async worker threads are never starved, while still supporting immediate cancellation.
    pub fn start_directory_scan_job<F>(
        &mut self,
        handle: &Handle,
        root_dir: PathBuf,
        on_event: F,
    ) -> u64
    where
        F: Fn(AppEvent) + Send + Sync + 'static,
    {
        self.cancel_current();

        self.active_job_id += 1;
        let job_id = self.active_job_id;
        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.active_cancel = Some(cancel_tx);

        let callback = Arc::new(on_event);

        handle.spawn_blocking(move || {
            let mut stack = vec![root_dir.clone()];
            let mut files_scanned: usize = 0;
            let mut total_bytes: u64 = 0;
            let mut ext_counts: HashMap<String, usize> = HashMap::new();
            let mut truncated = false;

            while let Some(dir) = stack.pop() {
                if *cancel_rx.borrow() {
                    callback(AppEvent::JobCancelled);
                    return;
                }

                let Ok(entries) = std::fs::read_dir(&dir) else {
                    continue;
                };

                for entry in entries.flatten() {
                    if *cancel_rx.borrow() {
                        callback(AppEvent::JobCancelled);
                        return;
                    }

                    let path = entry.path();
                    if path.is_dir() {
                        if should_skip_dir(&path) {
                            continue;
                        }
                        stack.push(path);
                        continue;
                    }

                    if files_scanned >= MAX_SCAN_FILES {
                        truncated = true;
                        break;
                    }

                    files_scanned += 1;
                    if let Ok(meta) = entry.metadata() {
                        total_bytes += meta.len();
                    }
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| format!(".{}", e.to_lowercase()))
                        .unwrap_or_else(|| "(拡張子なし)".to_string());
                    *ext_counts.entry(ext).or_insert(0) += 1;

                    if files_scanned.is_multiple_of(25) || files_scanned == 1 {
                        let progress = (files_scanned as f32 / (files_scanned as f32 + 100.0)).min(0.95);
                        callback(AppEvent::JobProgress {
                            step: files_scanned as u32,
                            total: MAX_SCAN_FILES as u32,
                            progress,
                            label: format!(
                                "spawn_blocking 解析中: {files_scanned} ファイル ({:.1} KiB)",
                                total_bytes as f64 / 1024.0
                            ),
                        });
                    }
                }

                if truncated {
                    break;
                }
            }

            let mut top_exts: Vec<(String, usize)> = ext_counts.into_iter().collect();
            top_exts.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let top_str = top_exts
                .into_iter()
                .take(3)
                .map(|(ext, cnt)| format!("{ext}:{cnt}"))
                .collect::<Vec<_>>()
                .join(", ");

            let size_label = if total_bytes >= 1024 * 1024 {
                format!("{:.2} MiB", total_bytes as f64 / (1024.0 * 1024.0))
            } else {
                format!("{:.1} KiB", total_bytes as f64 / 1024.0)
            };
            let trunc_note = if truncated { " (上限5000件)" } else { "" };

            callback(AppEvent::JobFinished {
                summary: format!(
                    "Job #{job_id} フォルダ解析完了: {files_scanned}件{trunc_note} / {size_label} [上位: {top_str}]"
                ),
            });
        });

        job_id
    }
}

fn should_skip_dir(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| SKIP_DIRS.contains(&name))
}
