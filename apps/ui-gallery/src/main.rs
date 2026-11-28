mod bench;
mod models;
mod snapshot;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

slint::include_modules!();

pub(crate) fn setup_ui(ui: &AppWindow) {
    // Runtime environment info
    let os_info = format!("{} / {}", std::env::consts::OS, std::env::consts::ARCH);
    let backend_info =
        std::env::var("SLINT_BACKEND").unwrap_or_else(|_| "default (winit-femtovg)".to_string());
    ui.set_os_info(SharedString::from(os_info));
    ui.set_backend_info(SharedString::from(backend_info));
    ui.set_slint_version_info(SharedString::from("1.19.1"));

    // Initial IME metrics
    let initial_ime = "Slint + Rust の日本語入力（IME）とフォント描画を確認するテスト領域です。\n漢字変換・プリエディット下線・変換候補ウィンドウの位置を確認してください。";
    let (chars, lines) = models::count_text_metrics(initial_ime);
    ui.set_ime_char_count(chars);
    ui.set_ime_line_count(lines);

    {
        let ui_weak = ui.as_weak();
        ui.on_ime_text_changed(move |text| {
            let (c, l) = models::count_text_metrics(text.as_str());
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_ime_char_count(c);
                ui.set_ime_line_count(l);
            }
        });
    }

    // Dynamic Markdown -> StyledText
    let initial_md = "**Slint 1.19** の *StyledText* は `from_markdown` で動的に [Slint 公式](https://slint.dev) のようなリンクや装飾を描画できます。";
    if let Ok(styled) = models::parse_markdown_styled(initial_md) {
        ui.set_parsed_markdown(styled);
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_markdown_input_changed(move |input| {
            if let Some(ui) = ui_weak.upgrade() {
                match models::parse_markdown_styled(input.as_str()) {
                    Ok(styled) => {
                        ui.set_parsed_markdown(styled);
                        ui.set_markdown_error(SharedString::default());
                    }
                    Err(err) => {
                        ui.set_markdown_error(SharedString::from(err));
                    }
                }
            }
        });
    }

    // Collections: virtualized ListView model + live filter
    let source_items = Rc::new(VecModel::from(models::generate_gallery_items(1_000)));
    let current_query = Rc::new(RefCell::new(String::new()));

    let apply_filter = {
        let ui_weak = ui.as_weak();
        let source_items = source_items.clone();
        let current_query = current_query.clone();
        move || {
            let query = current_query.borrow().clone();
            let filtered = models::build_filtered_model(source_items.clone(), query);
            let visible = filtered.row_count() as i32;
            let total = source_items.row_count() as i32;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_list_items(filtered);
                ui.set_visible_item_count(visible);
                ui.set_total_item_count(total);
            }
        }
    };
    apply_filter();

    {
        let source_items = source_items.clone();
        let apply_filter = apply_filter.clone();
        ui.on_set_item_count(move |count| {
            let n = count.max(0) as usize;
            source_items.set_vec(models::generate_gallery_items(n));
            apply_filter();
        });
    }

    {
        let current_query = current_query.clone();
        let apply_filter = apply_filter.clone();
        ui.on_filter_changed(move |query| {
            *current_query.borrow_mut() = query.to_string();
            apply_filter();
        });
    }

    {
        let source_items = source_items.clone();
        let apply_filter = apply_filter.clone();
        ui.on_add_item(move || {
            let next_id = (source_items.row_count() + 1) as i32;
            source_items.push(GalleryListItem {
                id: next_id,
                title: SharedString::from(format!("動的追加アイテム #{next_id:05} — 実行時追加")),
                category: SharedString::from("Dynamic"),
            });
            apply_filter();
        });
    }

    // StandardListView model
    let std_list = Rc::new(VecModel::from(models::create_standard_list_items()));
    ui.set_standard_list_items(ModelRc::from(std_list));

    // DataTable + SortModel
    let table_source = models::create_sample_table_rows();
    ui.set_table_rows(ModelRc::from(table_source.clone()));

    let column_names = ["コンポーネント名", "カテゴリ", "サイズ (KB)", "検証ステータス"];
    {
        let ui_weak = ui.as_weak();
        let table_source = table_source.clone();
        ui.on_sort_table_ascending(move |col| {
            let idx = col.max(0) as usize;
            let sorted = models::sort_table_rows(table_source.clone(), idx, true);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_table_rows(sorted);
                let name = column_names.get(idx).copied().unwrap_or("列");
                ui.set_table_sort_status(SharedString::from(format!("ソート中: {name}（昇順）")));
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let table_source = table_source.clone();
        ui.on_sort_table_descending(move |col| {
            let idx = col.max(0) as usize;
            let sorted = models::sort_table_rows(table_source.clone(), idx, false);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_table_rows(sorted);
                let name = column_names.get(idx).copied().unwrap_or("列");
                ui.set_table_sort_status(SharedString::from(format!("ソート中: {name}（降順）")));
            }
        });
    }

    // Dialog launcher
    let active_dialog: Rc<RefCell<Option<SampleDialog>>> = Rc::new(RefCell::new(None));
    {
        let ui_weak = ui.as_weak();
        let active_dialog = active_dialog.clone();
        ui.on_open_sample_dialog(move || {
            if let Ok(dialog) = SampleDialog::new() {
                let ui_weak_cb = ui_weak.clone();
                let dialog_weak = dialog.as_weak();
                dialog.on_decided(move |msg| {
                    if let Some(ui) = ui_weak_cb.upgrade() {
                        ui.set_dialog_result(msg);
                    }
                    if let Some(d) = dialog_weak.upgrade() {
                        let _ = d.hide();
                    }
                });
                let _ = dialog.show();
                *active_dialog.borrow_mut() = Some(dialog);
            }
        });
    }

    // MenuBar quit
    ui.on_quit_requested(|| {
        let _ = slint::quit_event_loop();
    });

    // Demo images for Image (image-fit / colorize)
    ui.set_demo_banner_image(models::create_demo_banner_image());
    ui.set_demo_glyph_image(models::create_demo_glyph_image());

    // Background worker demo
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let ui_weak = ui.as_weak();
        let cancel_flag = cancel_flag.clone();
        ui.on_start_worker(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_worker_running(true);
                ui.set_worker_progress(0.0);
                ui.set_worker_status(SharedString::from("バックグラウンド処理を開始しました..."));
            }
            models::spawn_progress_worker(ui_weak.clone(), cancel_flag.clone());
        });
    }
    {
        let cancel_flag = cancel_flag.clone();
        ui.on_cancel_worker(move || {
            cancel_flag.store(true, Ordering::SeqCst);
        });
    }

    // SystemTrayIcon toggle (lazy creation so headless snapshot mode stays clean)
    let tray_holder: Rc<RefCell<Option<GalleryTrayIcon>>> = Rc::new(RefCell::new(None));
    {
        let ui_weak = ui.as_weak();
        let tray_holder = tray_holder.clone();
        ui.on_toggle_tray(move || {
            let mut slot = tray_holder.borrow_mut();
            if let Some(tray) = slot.take() {
                let _ = tray.hide();
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_tray_active(false);
                    ui.set_tray_status(SharedString::from("トレイアイコンを非表示にしました"));
                }
                return;
            }

            match GalleryTrayIcon::new() {
                Ok(tray) => {
                    tray.set_tray_icon(models::create_tray_icon_image());
                    let ui_weak_show = ui_weak.clone();
                    tray.on_show_window(move || {
                        if let Some(ui) = ui_weak_show.upgrade() {
                            let _ = ui.show();
                            ui.set_tray_status(SharedString::from(
                                "トレイメニューからウィンドウを表示しました",
                            ));
                        }
                    });
                    tray.on_quit_app(|| {
                        let _ = slint::quit_event_loop();
                    });
                    match tray.show() {
                        Ok(()) => {
                            *slot = Some(tray);
                            if let Some(ui) = ui_weak.upgrade() {
                                ui.set_tray_active(true);
                                ui.set_tray_status(SharedString::from(
                                    "トレイアイコン表示中（右クリックでメニュー確認可能）",
                                ));
                            }
                        }
                        Err(err) => {
                            if let Some(ui) = ui_weak.upgrade() {
                                ui.set_tray_active(false);
                                ui.set_tray_status(SharedString::from(format!(
                                    "トレイ表示エラー: {err}"
                                )));
                            }
                        }
                    }
                }
                Err(err) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_tray_active(false);
                        ui.set_tray_status(SharedString::from(format!("トレイ初期化エラー: {err}")));
                    }
                }
            }
        });
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let t0 = Instant::now();
    let args: Vec<String> = std::env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--snapshot") {
        let out_dir = args
            .get(pos + 1)
            .map(String::as_str)
            .unwrap_or("_agents/working/snapshots");
        return snapshot::run_snapshots(Path::new(out_dir));
    }
    if args.iter().any(|a| a == "--perf-probe") {
        return bench::run_perf_probe(&args, t0);
    }
    if args.iter().any(|a| a == "--bench-list") {
        return bench::run_list_bench();
    }

    let ui = AppWindow::new()?;
    setup_ui(&ui);
    ui.run()?;
    Ok(())
}
