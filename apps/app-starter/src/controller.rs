//! Application controller wiring `app-core`, `ui-kit`, and `desktop-integration`
//! into `StarterWindow` and `AppTray`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use app_core::settings::{AppSettings, ThemeMode, load_settings, save_settings_atomic};
use app_core::state::AppEvent;
use app_core::tasks::AsyncTaskManager;
use desktop_integration::clipboard::ClipboardBackend;
use desktop_integration::diagnostics::DiagnosticLogger;
use desktop_integration::notifications::{
    NotificationUrgency, NotifierBackend, NotifyOutcome, NotifyRequest,
};
use desktop_integration::tray_assets::{
    CloseAction, TrayStatusKind, generate_tray_icon_rgba, resolve_close_action,
};
use slint::{
    Color, ComponentHandle, Global, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString,
    VecModel,
};
use ui_kit::realtime_plot::{PlotSeriesConfig, RealtimePlotEngine};
use ui_kit::toast_manager::{ToastManager, ToastSeverity};

use crate::{AppTray, PlotLegendItem, StarterWindow, ToastItemData, UiI18n};

pub const PLOT_WIDTH: u32 = 640;
pub const PLOT_HEIGHT: u32 = 210;

pub struct StarterServices {
    pub settings_path: PathBuf,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub notifier: Arc<dyn NotifierBackend>,
    pub logger: DiagnosticLogger,
    pub tokio_handle: Option<tokio::runtime::Handle>,
}

struct ControllerState {
    settings: AppSettings,
    settings_path: PathBuf,
    plot: RealtimePlotEngine,
    plot_paused: bool,
    plot_tick: u64,
    hover_ratio: Option<f32>,
    last_rgba: Vec<u8>,
    last_raster_ms: f64,
    tray_status: TrayStatusKind,
    tray_visible: bool,
    toasts: ToastManager,
    toast_model: Rc<VecModel<ToastItemData>>,
    legend_model: Rc<VecModel<PlotLegendItem>>,
    activation_model: Rc<VecModel<SharedString>>,
    clipboard: Arc<dyn ClipboardBackend>,
    notifier: Arc<dyn NotifierBackend>,
    logger: DiagnosticLogger,
    tasks: AsyncTaskManager,
    tokio_handle: Option<tokio::runtime::Handle>,
}

pub struct StarterController {
    state: Rc<RefCell<ControllerState>>,
}

impl StarterController {
    pub fn attach(
        ui: &StarterWindow,
        tray: Option<Rc<AppTray>>,
        services: StarterServices,
    ) -> Self {
        let (settings, load_warn) = load_settings(&services.settings_path);
        let plot = RealtimePlotEngine::new(
            vec![
                PlotSeriesConfig::new("Load", "%", [59, 130, 246, 255]),
                PlotSeriesConfig::new("Frame", "ms", [16, 185, 129, 255]),
            ],
            240,
        )
        .with_fixed_range(0.0, 100.0);

        let toast_model = Rc::new(VecModel::default());
        let legend_model = Rc::new(VecModel::default());
        let activation_model = Rc::new(VecModel::default());

        ui.set_active_toasts(ModelRc::from(toast_model.clone()));
        ui.set_plot_legend(ModelRc::from(legend_model.clone()));
        ui.set_activation_log(ModelRc::from(activation_model.clone()));
        ui.set_settings_path(SharedString::from(
            services.settings_path.display().to_string(),
        ));

        let mut logger = services.logger;
        logger.record("INFO", "boot", "StarterController initialized");
        if let Some(warn) = load_warn {
            logger.record("WARN", "settings", &warn);
        }

        let initial_lang = settings.language.clone();
        let initial_theme = settings.theme;
        let initial_min_tray = settings.minimize_to_tray;

        let state = Rc::new(RefCell::new(ControllerState {
            settings,
            settings_path: services.settings_path,
            plot,
            plot_paused: false,
            plot_tick: 0,
            hover_ratio: None,
            last_rgba: Vec::new(),
            last_raster_ms: 0.0,
            tray_status: TrayStatusKind::Normal,
            tray_visible: false,
            toasts: ToastManager::new(),
            toast_model,
            legend_model,
            activation_model,
            clipboard: services.clipboard,
            notifier: services.notifier,
            logger,
            tasks: AsyncTaskManager::new(),
            tokio_handle: services.tokio_handle,
        }));

        // Apply persisted language (must happen AFTER StarterWindow::new()) & theme
        apply_language(ui, &state, &initial_lang, false);
        apply_theme(ui, &state, initial_theme, false);
        ui.set_minimize_to_tray(initial_min_tray);
        ui.set_tray_status_label(TrayStatusKind::Normal.label().into());

        // Seed initial samples so chart renders immediately on first frame
        {
            let mut st = state.borrow_mut();
            for _ in 0..48 {
                let tick = st.plot_tick;
                let (v1, v2) = synthetic_metrics(tick);
                st.plot.push_frame(&[v1, v2]);
                st.plot_tick += 1;
            }
        }
        render_plot_to_ui(ui, &state);

        wire_callbacks(ui, tray, &state);

        Self { state }
    }

    pub fn set_tray_visible(&self, ui: &StarterWindow, tray: Option<&AppTray>, visible: bool) {
        {
            let mut st = self.state.borrow_mut();
            st.tray_visible = visible;
            st.logger.record(
                "INFO",
                "tray",
                &format!("SystemTrayIcon visible={visible}"),
            );
        }
        ui.set_tray_visible(visible);
        if let Some(tray) = tray {
            let status = self.state.borrow().tray_status;
            tray.set_tray_icon(build_tray_slint_image(status));
            tray.set_tray_visible(visible);
        }
    }

    pub fn set_single_instance_info(&self, ui: &StarterWindow, status: &str, endpoint: &str) {
        ui.set_single_instance_status(status.into());
        ui.set_single_instance_endpoint(endpoint.into());
    }

    pub fn record_activation(&self, ui: &StarterWindow, args: &[String]) {
        let summary = if args.is_empty() {
            "Secondary instance activated (no args)".to_string()
        } else {
            format!("Secondary args received: {}", args.join(" "))
        };
        let mut st = self.state.borrow_mut();
        st.logger.record("INFO", "ipc", &summary);
        st.activation_model.insert(0, SharedString::from(&summary));
        st.toasts.push(
            ToastSeverity::Info,
            "Secondary Launch Forwarded",
            summary.clone(),
            "",
            "",
        );
        sync_toasts(&st);
        ui.set_status_text(SharedString::from(summary));
    }

    pub fn step_plot_frame(&self, ui: &StarterWindow) {
        {
            let mut st = self.state.borrow_mut();
            if st.plot_paused {
                return;
            }
            let tick = st.plot_tick;
            let (v1, v2) = synthetic_metrics(tick);
            st.plot.push_frame(&[v1, v2]);
            st.plot_tick += 1;
        }
        render_plot_to_ui(ui, &self.state);
    }

    pub fn resolve_window_close(&self) -> CloseAction {
        let st = self.state.borrow();
        resolve_close_action(st.tray_visible, st.settings.minimize_to_tray)
    }

    #[cfg(test)]
    pub fn last_raster_ms(&self) -> f64 {
        self.state.borrow().last_raster_ms
    }
}

pub fn build_tray_slint_image(status: TrayStatusKind) -> Image {
    let (w, h, rgba) = generate_tray_icon_rgba(status);
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, w, h);
    Image::from_rgba8(buf)
}

fn wire_callbacks(
    ui: &StarterWindow,
    tray: Option<Rc<AppTray>>,
    state: &Rc<RefCell<ControllerState>>,
) {
    // Language switch (runtime bundled translations)
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_switch_language(move |lang| {
            let Some(ui) = ui_weak.upgrade() else { return };
            apply_language(&ui, &state, lang.as_str(), true);
        });
    }

    // Theme switch
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_set_theme(move |mode| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let parsed = match mode.as_str() {
                "light" => ThemeMode::Light,
                "dark" => ThemeMode::Dark,
                _ => ThemeMode::System,
            };
            apply_theme(&ui, &state, parsed, true);
            render_plot_to_ui(&ui, &state);
        });
    }

    // Plot controls
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_plot_pause(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let paused = {
                let mut st = state.borrow_mut();
                st.plot_paused = !st.plot_paused;
                st.plot_paused
            };
            ui.set_plot_paused(paused);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_reset_plot(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                st.plot.clear();
                st.plot_tick = 0;
                st.hover_ratio = None;
            }
            ui.set_plot_hover_readout("".into());
            render_plot_to_ui(&ui, &state);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_plot_hover_changed(move |ratio| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                st.hover_ratio = if ratio >= 0.0 { Some(ratio) } else { None };
            }
            render_plot_to_ui(&ui, &state);
        });
    }

    // Tray toggles
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let tray_clone = tray.clone();
        ui.on_toggle_tray_visible(move |visible| {
            let Some(ui) = ui_weak.upgrade() else { return };
            let status = {
                let mut st = state.borrow_mut();
                st.tray_visible = visible;
                st.tray_status
            };
            ui.set_tray_visible(visible);
            if let Some(t) = tray_clone.as_ref() {
                t.set_tray_icon(build_tray_slint_image(status));
                t.set_tray_visible(visible);
            }
            ui.set_status_text(SharedString::from(format!("SystemTrayIcon visible={visible}")));
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_toggle_minimize_to_tray(move |enabled| {
            let Some(ui) = ui_weak.upgrade() else { return };
            {
                let mut st = state.borrow_mut();
                st.settings.minimize_to_tray = enabled;
                let _ = save_settings_atomic(&st.settings_path, &st.settings);
            }
            ui.set_minimize_to_tray(enabled);
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        let tray_clone = tray.clone();
        ui.on_cycle_tray_status(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            cycle_tray_status_inner(&ui, tray_clone.as_deref(), &state);
        });
    }

    // Clipboard integration
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_summary_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let latest = st.plot.latest_values();
            let summary = format!(
                "SlintRust App Starter | lang={} | samples={} | load={:.1}% | frame={:.2}ms | raster={:.2}ms",
                st.settings.language,
                st.plot.sample_count(),
                latest.first().copied().unwrap_or(0.0),
                latest.get(1).copied().unwrap_or(0.0),
                st.last_raster_ms,
            );
            match st.clipboard.set_text(&summary) {
                Ok(()) => {
                    st.logger.record("INFO", "clipboard", "Copied metrics summary");
                    ui.set_clipboard_status("Copied summary to clipboard".into());
                    ui.set_clipboard_preview(summary.into());
                }
                Err(err) => {
                    st.logger.record("WARN", "clipboard", &err.to_string());
                    ui.set_clipboard_status(err.to_string().into());
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_read_clipboard_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            match st.clipboard.get_text() {
                Ok(text) => {
                    ui.set_clipboard_status(format!("Read {} chars", text.chars().count()).into());
                    ui.set_clipboard_preview(text.into());
                }
                Err(err) => {
                    st.logger.record("WARN", "clipboard", &err.to_string());
                    ui.set_clipboard_status(err.to_string().into());
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_copy_chart_image_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let res = st.clipboard.set_rgba_image(
                PLOT_WIDTH as usize,
                PLOT_HEIGHT as usize,
                &st.last_rgba,
            );
            match res {
                Ok(()) => {
                    st.logger.record("INFO", "clipboard", "Copied chart RGBA image");
                    ui.set_clipboard_status(
                        format!("Copied {PLOT_WIDTH}x{PLOT_HEIGHT} RGBA chart image").into(),
                    );
                }
                Err(err) => {
                    st.logger.record("WARN", "clipboard", &err.to_string());
                    ui.set_clipboard_status(err.to_string().into());
                }
            }
        });
    }

    // OS Notification + In-App Toast fallback
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_send_notification_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            send_notification_inner(&ui, &state);
        });
    }

    // Tokio cancellable async job
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_start_job_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            let Some(handle) = st.tokio_handle.clone() else {
                ui.set_job_status_text("Tokio runtime unavailable in headless unit mode".into());
                return;
            };
            ui.set_job_running(true);
            ui.set_job_progress(0.0);
            ui.set_job_status_text("Starting async job...".into());

            let ui_cb = ui.as_weak();
            st.tasks.start_cancellable_job(&handle, 10, 180, move |ev| {
                let ui_cb = ui_cb.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    let Some(ui) = ui_cb.upgrade() else { return };
                    match ev {
                        AppEvent::JobProgress {
                            step,
                            total,
                            progress,
                            label,
                        } => {
                            ui.set_job_running(true);
                            ui.set_job_progress(progress);
                            ui.set_job_status_text(format!("{step}/{total}: {label}").into());
                        }
                        AppEvent::JobFinished { summary } => {
                            ui.set_job_running(false);
                            ui.set_job_progress(1.0);
                            ui.set_job_status_text(summary.into());
                        }
                        AppEvent::JobCancelled => {
                            ui.set_job_running(false);
                            ui.set_job_status_text("Cancelled".into());
                        }
                        _ => {}
                    }
                });
            });
        });
    }
    {
        let state = state.clone();
        ui.on_cancel_job_clicked(move || {
            let mut st = state.borrow_mut();
            st.tasks.cancel_current();
        });
    }

    // Settings & Diagnostics
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_save_settings_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            match save_settings_atomic(&st.settings_path, &st.settings) {
                Ok(()) => {
                    st.logger.record("INFO", "settings", "Settings saved atomically");
                    let path_text = st.settings_path.display().to_string();
                    st.toasts.push(
                        ToastSeverity::Success,
                        "Settings Saved",
                        path_text,
                        "",
                        "",
                    );
                    sync_toasts(&st);
                    ui.set_status_text("Settings saved".into());
                }
                Err(err) => {
                    st.logger.record("ERROR", "settings", &err);
                    ui.set_status_text(err.into());
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let state = state.clone();
        ui.on_export_diagnostics_clicked(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let mut st = state.borrow_mut();
            st.logger.record("INFO", "diagnostics", "Manual snapshot requested");
            match st.logger.export_snapshot() {
                Ok(path) => {
                    ui.set_diagnostics_status(format!("Exported: {}", path.display()).into());
                }
                Err(err) => {
                    ui.set_diagnostics_status(err.into());
                }
            }
        });
    }
    {
        let state = state.clone();
        ui.on_toast_dismissed(move |id| {
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&st);
        });
    }
    {
        let state = state.clone();
        ui.on_toast_action_clicked(move |id, _key| {
            let mut st = state.borrow_mut();
            st.toasts.dismiss_active(id as u64);
            sync_toasts(&st);
        });
    }

    // Optional SystemTrayIcon callbacks
    if let Some(tray) = tray {
        let ui_weak = ui.as_weak();
        tray.on_toggle_window(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            if ui.window().is_visible() {
                let _ = ui.hide();
            } else {
                let _ = ui.show();
            }
        });

        let ui_weak = ui.as_weak();
        let state_notif = state.clone();
        tray.on_send_test_notification(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            send_notification_inner(&ui, &state_notif);
        });

        let ui_weak = ui.as_weak();
        let state_cycle = state.clone();
        let tray_weak = tray.as_weak();
        tray.on_cycle_tray_status(move || {
            let Some(ui) = ui_weak.upgrade() else { return };
            let tray_strong = tray_weak.upgrade();
            cycle_tray_status_inner(&ui, tray_strong.as_ref(), &state_cycle);
        });

        let tray_weak = tray.as_weak();
        tray.on_quit_app(move || {
            if let Some(t) = tray_weak.upgrade() {
                t.set_tray_visible(false);
                let _ = t.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }
}

fn apply_language(
    ui: &StarterWindow,
    state: &Rc<RefCell<ControllerState>>,
    lang: &str,
    persist: bool,
) {
    let normalized = if lang == "en" { "en" } else { "ja" };
    let res = slint::select_bundled_translation(normalized);
    UiI18n::get(ui).set_lang(normalized.into());
    let mut st = state.borrow_mut();
    st.settings.language = normalized.to_string();
    match res {
        Ok(()) => {
            st.logger
                .record("INFO", "i18n", &format!("Switched language to {normalized}"));
            ui.set_status_text(format!("Language: {normalized}").into());
        }
        Err(err) => {
            st.logger
                .record("WARN", "i18n", &format!("Translation select failed: {err:?}"));
        }
    }
    ui.set_current_language(normalized.into());
    if persist {
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }
}

fn apply_theme(
    ui: &StarterWindow,
    state: &Rc<RefCell<ControllerState>>,
    mode: ThemeMode,
    persist: bool,
) {
    let mode_str = match mode {
        ThemeMode::System => "system",
        ThemeMode::Light => "light",
        ThemeMode::Dark => "dark",
    };
    ui.invoke_apply_color_scheme(mode_str.into());
    ui.set_theme_label(mode.label().into());
    let mut st = state.borrow_mut();
    st.settings.theme = mode;
    if persist {
        let _ = save_settings_atomic(&st.settings_path, &st.settings);
    }
}

fn cycle_tray_status_inner(
    ui: &StarterWindow,
    tray: Option<&AppTray>,
    state: &Rc<RefCell<ControllerState>>,
) {
    let next = {
        let mut st = state.borrow_mut();
        st.tray_status = st.tray_status.next();
        let next = st.tray_status;
        st.logger.record(
            "INFO",
            "tray",
            &format!("Tray status -> {}", next.label()),
        );
        next
    };
    ui.set_tray_status_label(next.label().into());
    if let Some(t) = tray {
        t.set_tray_icon(build_tray_slint_image(next));
        t.set_tray_tooltip(format!("SlintRust App Starter ({})", next.label()).into());
    }
}

fn send_notification_inner(ui: &StarterWindow, state: &Rc<RefCell<ControllerState>>) {
    let req = NotifyRequest {
        app_name: "SlintRust App Starter".to_string(),
        title: ui.get_notify_title().to_string(),
        body: ui.get_notify_body().to_string(),
        urgency: NotificationUrgency::Normal,
        timeout_ms: 4_000,
    };
    let mut st = state.borrow_mut();
    match st.notifier.send(&req) {
        NotifyOutcome::DeliveredOsNative => {
            st.logger.record("INFO", "notify", "OS notification delivered");
            ui.set_notify_outcome_text("Delivered via OS native notification".into());
        }
        NotifyOutcome::FallbackRequired { reason } => {
            st.logger.record(
                "WARN",
                "notify",
                &format!("OS notification fallback to Toast: {reason}"),
            );
            st.toasts.push(
                ToastSeverity::Info,
                req.title,
                format!("{} (fallback: {reason})", req.body),
                "",
                "",
            );
            sync_toasts(&st);
            ui.set_notify_outcome_text("Fallback -> In-App Toast".into());
        }
    }
}

fn render_plot_to_ui(ui: &StarterWindow, state: &Rc<RefCell<ControllerState>>) {
    let dark_mode = ui.get_theme_label().as_str() == "Dark";
    let (rgba, raster_ms, samples, legend_rows, hover_text) = {
        let mut st = state.borrow_mut();
        let t0 = Instant::now();
        let rgba = st
            .plot
            .render_rgba(PLOT_WIDTH, PLOT_HEIGHT, dark_mode, st.hover_ratio);
        let raster_ms = t0.elapsed().as_secs_f64() * 1000.0;
        st.last_raster_ms = raster_ms;
        st.last_rgba = rgba.clone();

        let latest = st.plot.latest_values();
        let legend_rows: Vec<PlotLegendItem> = st
            .plot
            .series_configs()
            .iter()
            .enumerate()
            .map(|(i, cfg)| PlotLegendItem {
                label: cfg.name.clone().into(),
                value_text: format!("{:.1} {}", latest.get(i).copied().unwrap_or(0.0), cfg.unit)
                    .into(),
                swatch: Color::from_argb_u8(cfg.color[3], cfg.color[0], cfg.color[1], cfg.color[2]),
            })
            .collect();

        let hover_text = st
            .hover_ratio
            .and_then(|r| st.plot.inspect_at_ratio(r))
            .map(|info| {
                let parts: Vec<String> = info
                    .values
                    .iter()
                    .map(|(name, v, unit)| format!("{name}: {v:.1}{unit}"))
                    .collect();
                format!("#{}/{}  {}", info.index + 1, info.total_samples, parts.join(" | "))
            })
            .unwrap_or_default();

        (rgba, raster_ms, st.plot.sample_count(), legend_rows, hover_text)
    };

    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(&rgba, PLOT_WIDTH, PLOT_HEIGHT);
    ui.set_plot_image(Image::from_rgba8(buf));
    ui.set_kpi_frame_ms(format!("{raster_ms:.2} ms").into());
    ui.set_kpi_samples(samples.to_string().into());
    ui.set_plot_hover_readout(hover_text.into());
    if let Some(rss) = read_process_rss_mib() {
        ui.set_kpi_rss(format!("{rss:.1} MiB").into());
    }
    state.borrow().legend_model.set_vec(legend_rows);
}

fn sync_toasts(st: &ControllerState) {
    let rows: Vec<ToastItemData> = st
        .toasts
        .active_toasts()
        .iter()
        .map(|t| ToastItemData {
            id: t.id as i32,
            severity: t.severity.as_str().into(),
            title: t.title.clone().into(),
            message: t.message.clone().into(),
            action_label: t.action_label.clone().into(),
            undo_token: t.undo_token.clone().into(),
            seq_label: format!("#{}", t.id).into(),
        })
        .collect();
    st.toast_model.set_vec(rows);
}

fn synthetic_metrics(tick: u64) -> (f32, f32) {
    let t = tick as f32 * 0.14;
    let load = (46.0 + t.sin() * 24.0 + (t * 0.37).cos() * 14.0).clamp(4.0, 96.0);
    let frame = (14.5 + (t * 0.7).cos() * 4.5 + (t * 1.9).sin() * 2.0).clamp(2.0, 36.0);
    (load, frame)
}

#[cfg(target_os = "linux")]
pub fn read_process_rss_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb / 1024.0);
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
pub fn read_process_rss_mib() -> Option<f64> {
    None
}
