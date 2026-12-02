pub mod document;
pub mod file_watch;
pub mod lru_cache;
pub mod settings;
pub mod state;
pub mod tasks;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use tokio::sync::mpsc;

    use crate::document::{analyze_text, load_text_file, save_text_file};
    use crate::settings::{AppSettings, ThemeMode, load_settings, save_settings_atomic};
    use crate::state::{AppEvent, AppState};
    use crate::tasks::AsyncTaskManager;

    fn unique_temp_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("slintrust_test_{}_{nanos}_{name}", std::process::id()))
    }

    #[test]
    fn settings_atomic_save_and_reload_roundtrip() {
        let path = unique_temp_path("settings.toml");
        let mut settings = AppSettings {
            theme: ThemeMode::Dark,
            auto_save_on_change: false,
            max_recent_files: 3,
            recent_files: Vec::new(),
            last_notes: "日本語メモテスト".to_string(),
            window_width: 1200.0,
            window_height: 800.0,
            ..AppSettings::default()
        };
        settings.record_recent_file("/tmp/a.txt");
        settings.record_recent_file("/tmp/b.txt");
        settings.record_recent_file("/tmp/c.txt");
        settings.record_recent_file("/tmp/d.txt");
        settings.record_recent_file("/tmp/b.txt"); // move to front

        save_settings_atomic(&path, &settings).expect("atomic save should succeed");
        let (loaded, warn) = load_settings(&path);
        assert!(warn.is_none());
        assert_eq!(loaded.theme, ThemeMode::Dark);
        assert!(!loaded.auto_save_on_change);
        assert_eq!(loaded.max_recent_files, 3);
        assert_eq!(
            loaded.recent_files,
            vec!["/tmp/b.txt", "/tmp/d.txt", "/tmp/c.txt"]
        );
        assert_eq!(loaded.last_notes, "日本語メモテスト");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn broken_toml_falls_back_to_default_with_warning() {
        let path = unique_temp_path("broken.toml");
        std::fs::write(&path, "theme = [invalid toml").unwrap();

        let (loaded, warn) = load_settings(&path);
        assert_eq!(loaded, AppSettings::default());
        assert!(warn.is_some());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn analyzes_utf8_japanese_document_stats() {
        let stats = analyze_text("こんにちは Slint\nRust 実践パターン");
        assert_eq!(stats.lines, 2);
        assert_eq!(stats.words, 4);
        assert_eq!(stats.chars, 23);
        assert!(stats.bytes > stats.chars);
        assert_eq!(analyze_text("").lines, 0);
    }

    #[tokio::test]
    async fn async_file_save_and_load_roundtrip() {
        let path = unique_temp_path("doc.txt");
        let body = "非同期 I/O テスト\nLine 2".to_string();

        let saved_stats = save_text_file(path.clone(), body.clone())
            .await
            .expect("save should succeed");
        assert_eq!(saved_stats.lines, 2);

        let loaded = load_text_file(path.clone())
            .await
            .expect("load should succeed");
        assert_eq!(loaded.content, body);
        assert_eq!(loaded.stats, saved_stats);

        let _ = tokio::fs::remove_file(&path).await;
    }

    #[tokio::test]
    async fn cancellable_job_completes_all_steps() {
        let mut manager = AsyncTaskManager::new();
        let (tx, mut rx) = mpsc::unbounded_channel();

        manager.start_cancellable_job(&tokio::runtime::Handle::current(), 4, 10, move |ev| {
            let _ = tx.send(ev);
        });

        let mut progress_count = 0;
        let mut finished = false;
        while let Some(ev) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("should not time out")
        {
            match ev {
                AppEvent::JobProgress { .. } => progress_count += 1,
                AppEvent::JobFinished { .. } => {
                    finished = true;
                    break;
                }
                _ => {}
            }
        }

        assert_eq!(progress_count, 4);
        assert!(finished);
    }

    #[tokio::test]
    async fn cancellable_job_aborts_immediately_during_sleep() {
        let mut manager = AsyncTaskManager::new();
        let (tx, mut rx) = mpsc::unbounded_channel();

        // Each step sleeps 2,000ms; cancel must interrupt immediately (< 200ms)
        manager.start_cancellable_job(&tokio::runtime::Handle::current(), 10, 2_000, move |ev| {
            let _ = tx.send(ev);
        });

        tokio::time::sleep(Duration::from_millis(25)).await;
        let cancel_start = Instant::now();
        assert!(manager.cancel_current());

        let event = tokio::time::timeout(Duration::from_millis(300), rx.recv())
            .await
            .expect("cancel must not wait for 2000ms sleep")
            .expect("channel should yield cancelled event");

        assert!(matches!(event, AppEvent::JobCancelled));
        assert!(cancel_start.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn app_state_tracks_logs_and_events() {
        let mut state = AppState::new(AppSettings::default(), PathBuf::from("test.toml"));
        state.apply_event(AppEvent::JobProgress {
            step: 2,
            total: 5,
            progress: 0.4,
            label: "テスト".to_string(),
        });
        assert!(state.job_status.is_running());
        state.apply_event(AppEvent::JobCancelled);
        assert!(!state.job_status.is_running());
        assert!(state.logs.len() >= 2);
        let _guard = Arc::new(Mutex::new(state));
    }

    #[test]
    fn window_size_sanitizes_and_keeps_backward_compatibility() {
        let path = unique_temp_path("legacy_settings.toml");
        // Legacy TOML without window_width / window_height
        std::fs::write(&path, "theme = \"light\"\nmax_recent_files = 4\n").unwrap();

        let (mut loaded, warn) = load_settings(&path);
        assert!(warn.is_none());
        assert_eq!(loaded.theme, ThemeMode::Light);
        assert_eq!(loaded.window_width, 1060.0);
        assert_eq!(loaded.window_height, 700.0);

        loaded.set_window_size(500.0, 9999.0);
        assert_eq!(loaded.window_width, 820.0);
        assert_eq!(loaded.window_height, 2160.0);

        loaded.set_window_size(f32::NAN, 600.0);
        assert_eq!(loaded.window_width, 820.0);

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fractional_scale_window_size_roundtrip_does_not_drift() {
        for sf in [1.0_f32, 1.25, 1.3333, 1.5, 1.75, 2.0] {
            let mut settings = AppSettings::default();
            let initial_w = settings.window_width;
            let initial_h = settings.window_height;

            for _ in 0..10 {
                let phys_w = (settings.window_width * sf).round();
                let phys_h = (settings.window_height * sf).round();
                settings.set_window_size(phys_w / sf, phys_h / sf);
            }

            assert_eq!(
                settings.window_width, initial_w,
                "width drifted at scale factor {sf}"
            );
            assert_eq!(
                settings.window_height, initial_h,
                "height drifted at scale factor {sf}"
            );
        }
    }

    #[tokio::test]
    async fn directory_scan_runs_on_blocking_pool_and_summarizes() {
        let dir = unique_temp_path("scan_dir");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.rs"), "fn main() {}\n").unwrap();
        std::fs::write(dir.join("sub/b.md"), "# Hello\n").unwrap();

        let mut manager = AsyncTaskManager::new();
        let (tx, mut rx) = mpsc::unbounded_channel();
        manager.start_directory_scan_job(&tokio::runtime::Handle::current(), dir.clone(), move |ev| {
            let _ = tx.send(ev);
        });

        let mut finished_summary = None;
        while let Some(ev) = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("scan should finish quickly")
        {
            if let AppEvent::JobFinished { summary } = ev {
                finished_summary = Some(summary);
                break;
            }
        }

        let summary = finished_summary.expect("expected JobFinished");
        assert!(summary.contains("2件"), "unexpected summary: {summary}");
        assert!(summary.contains(".rs:1") && summary.contains(".md:1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pane_widths_roundtrip_clamp_and_legacy_toml_compat() {
        let path = unique_temp_path("pane_widths.toml");
        let mut settings = AppSettings::default();
        assert_eq!(settings.pane_width_or("left", 240.0, 160.0, 440.0), 240.0);

        settings.set_pane_width("left", 999.0, 160.0, 440.0);
        settings.set_pane_width("right", 285.4, 200.0, 500.0);
        settings.set_pane_width("ignored", f32::NAN, 100.0, 400.0);
        assert_eq!(settings.pane_width_or("left", 240.0, 160.0, 440.0), 440.0);
        assert_eq!(settings.pane_width_or("right", 260.0, 200.0, 500.0), 285.0);
        assert!(!settings.pane_widths.contains_key("ignored"));

        save_settings_atomic(&path, &settings).expect("save should succeed");
        let (loaded, warn) = load_settings(&path);
        assert!(warn.is_none());
        assert_eq!(loaded.pane_width_or("left", 240.0, 160.0, 440.0), 440.0);
        assert_eq!(loaded.pane_width_or("right", 260.0, 200.0, 500.0), 285.0);
        assert!(!crate::settings::default_monospace_font_family().is_empty());

        let _ = std::fs::remove_file(&path);
    }
}
