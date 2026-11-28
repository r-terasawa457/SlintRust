use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use slint::{
    FilterModel, Image, Model, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, SortModel,
    StandardListViewItem, StyledText, VecModel,
};

use crate::{AppWindow, GalleryListItem};

const CATEGORIES: [&str; 5] = ["Performance", "UI/UX", "Layout", "Platform", "Architecture"];

pub fn count_text_metrics(text: &str) -> (i32, i32) {
    let chars = text.chars().count() as i32;
    let lines = if text.is_empty() {
        0
    } else {
        text.lines().count().max(1) as i32
    };
    (chars, lines)
}

pub fn parse_markdown_styled(input: &str) -> Result<StyledText, String> {
    StyledText::from_markdown(input).map_err(|e| e.to_string())
}

pub fn generate_gallery_items(count: usize) -> Vec<GalleryListItem> {
    (1..=count)
        .map(|i| {
            let category = CATEGORIES[(i - 1) % CATEGORIES.len()];
            GalleryListItem {
                id: i as i32,
                title: SharedString::from(format!("サンプル項目 #{i:05} — {category} 検証レコード")),
                category: SharedString::from(category),
            }
        })
        .collect()
}

pub fn create_standard_list_items() -> Vec<StandardListViewItem> {
    [
        "Overview — Theme & StyleMetrics",
        "Inputs — Basic Inputs & RadioGroup",
        "Pickers — DatePickerPopup & TimePickerPopup",
        "Text — LineEdit / TextEdit / StyledText",
        "Layouts — FlexboxLayout / GridBox / TabWidget",
        "Collections — ListView / StandardListView / DataTable",
        "Overlays — Dialog / PopupWindow / ContextMenuArea / MenuBar",
        "Desktop — SystemTrayIcon / AboutSlint",
    ]
    .into_iter()
    .map(StandardListViewItem::from)
    .collect()
}

pub fn filter_matches(item: &GalleryListItem, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return true;
    }
    let needle = trimmed.to_lowercase();
    item.title.to_lowercase().contains(&needle)
        || item.category.to_lowercase().contains(&needle)
        || format!("#{}", item.id).contains(&needle)
}

pub fn build_filtered_model(
    source: Rc<VecModel<GalleryListItem>>,
    query: String,
) -> ModelRc<GalleryListItem> {
    let filtered = FilterModel::new(source, move |item| filter_matches(item, &query));
    ModelRc::new(filtered)
}

pub fn create_sample_table_rows() -> Rc<VecModel<ModelRc<StandardListViewItem>>> {
    let raw_rows = [
        ("Button / RadioGroup", "Inputs", "14", "std-widgets.slint"),
        ("DatePickerPopup / TimePicker", "Pickers", "32", "std-widgets.slint"),
        ("LineEdit / StyledText", "Text & IME", "28", "IME 実機確認済"),
        ("FlexboxLayout / GridBox", "Layouts", "45", "Slint 1.18+"),
        ("ListView (仮想化)", "Collections", "120", "10,000 件対応"),
        ("DataTable (独自実装)", "Collections", "64", "右端 6px ズレ解消"),
        ("Dialog / ContextMenuArea", "Overlays", "24", "Built-in"),
        ("SystemTrayIcon / AboutSlint", "Desktop", "18", "Built-in + 帰属表示"),
    ];

    let rows: Vec<ModelRc<StandardListViewItem>> = raw_rows
        .into_iter()
        .map(|(name, cat, size, status)| {
            let cells = vec![
                StandardListViewItem::from(name),
                StandardListViewItem::from(cat),
                StandardListViewItem::from(size),
                StandardListViewItem::from(status),
            ];
            ModelRc::new(VecModel::from(cells))
        })
        .collect();

    Rc::new(VecModel::from(rows))
}

fn compare_table_cells(lhs: &str, rhs: &str, col_index: usize) -> std::cmp::Ordering {
    if col_index == 2
        && let (Ok(a), Ok(b)) = (lhs.parse::<i64>(), rhs.parse::<i64>())
    {
        return a.cmp(&b);
    }
    lhs.to_lowercase().cmp(&rhs.to_lowercase())
}

pub fn sort_table_rows(
    source: Rc<VecModel<ModelRc<StandardListViewItem>>>,
    col_index: usize,
    ascending: bool,
) -> ModelRc<ModelRc<StandardListViewItem>> {
    let sorted = SortModel::new(source, move |lhs, rhs| {
        let l = lhs
            .row_data(col_index)
            .map(|c| c.text.to_string())
            .unwrap_or_default();
        let r = rhs
            .row_data(col_index)
            .map(|c| c.text.to_string())
            .unwrap_or_default();
        let ord = compare_table_cells(&l, &r, col_index);
        if ascending {
            ord
        } else {
            ord.reverse()
        }
    });
    ModelRc::new(sorted)
}

pub fn create_tray_icon_image() -> Image {
    const SIZE: u32 = 32;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    let pixels = buffer.make_mut_slice();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = (y * SIZE + x) as usize;
            let border = x < 3 || y < 3 || x >= SIZE - 3 || y >= SIZE - 3;
            let inner = (8..24).contains(&x) && (8..24).contains(&y);
            pixels[idx] = if border {
                Rgba8Pixel::new(15, 76, 156, 255)
            } else if inner {
                Rgba8Pixel::new(255, 255, 255, 255)
            } else {
                Rgba8Pixel::new(37, 99, 235, 255)
            };
        }
    }
    Image::from_rgba8(buffer)
}

pub fn create_demo_banner_image() -> Image {
    const W: u32 = 96;
    const H: u32 = 48;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(W, H);
    let pixels = buffer.make_mut_slice();
    for y in 0..H {
        for x in 0..W {
            let idx = (y * W + x) as usize;
            let dx = x as i32 - 30;
            let dy = y as i32 - 24;
            let in_circle = dx * dx + dy * dy <= 14 * 14;
            let in_diamond = (x as i32 - 68).abs() + (y as i32 - 24).abs() <= 14;
            let border = x < 2 || y < 2 || x >= W - 2 || y >= H - 2;
            pixels[idx] = if border {
                Rgba8Pixel::new(255, 255, 255, 255)
            } else if in_circle {
                Rgba8Pixel::new(250, 204, 21, 255)
            } else if in_diamond {
                Rgba8Pixel::new(34, 211, 238, 255)
            } else {
                let r = (37 + (x * 160) / W) as u8;
                let g = (99 + (y * 80) / H) as u8;
                let b = (235 - (x * 70) / W) as u8;
                Rgba8Pixel::new(r, g, b, 255)
            };
        }
    }
    Image::from_rgba8(buffer)
}

pub fn create_demo_glyph_image() -> Image {
    const SIZE: u32 = 32;
    let mut buffer = SharedPixelBuffer::<Rgba8Pixel>::new(SIZE, SIZE);
    let pixels = buffer.make_mut_slice();
    for y in 0..SIZE {
        for x in 0..SIZE {
            let idx = (y * SIZE + x) as usize;
            let cx = (x as i32 - 16).abs();
            let cy = (y as i32 - 16).abs();
            let in_diamond = cx + cy <= 12 && cx + cy >= 5;
            let in_center = cx <= 2 && cy <= 2;
            pixels[idx] = if in_diamond || in_center {
                Rgba8Pixel::new(255, 255, 255, 255)
            } else {
                Rgba8Pixel::new(0, 0, 0, 0)
            };
        }
    }
    Image::from_rgba8(buffer)
}

pub fn spawn_progress_worker(ui_weak: slint::Weak<AppWindow>, cancel_flag: Arc<AtomicBool>) {
    cancel_flag.store(false, Ordering::SeqCst);
    thread::spawn(move || {
        const TOTAL_STEPS: u32 = 20;
        for step in 1..=TOTAL_STEPS {
            if cancel_flag.load(Ordering::SeqCst) {
                let _ = ui_weak.upgrade_in_event_loop(|ui| {
                    ui.set_worker_running(false);
                    ui.set_worker_status(SharedString::from("キャンセルされました"));
                });
                return;
            }
            thread::sleep(Duration::from_millis(120));
            let progress = step as f32 / TOTAL_STEPS as f32;
            let _ = ui_weak.upgrade_in_event_loop(move |ui| {
                ui.set_worker_progress(progress);
                ui.set_worker_status(SharedString::from(format!(
                    "バックグラウンド処理中: ステップ {step}/{TOTAL_STEPS}"
                )));
            });
        }
        let _ = ui_weak.upgrade_in_event_loop(|ui| {
            ui.set_worker_running(false);
            ui.set_worker_progress(1.0);
            ui.set_worker_status(SharedString::from(
                "完了しました（UI スレッドをブロックせずに更新）",
            ));
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_requested_item_count() {
        let items = generate_gallery_items(10_000);
        assert_eq!(items.len(), 10_000);
        assert_eq!(items[0].id, 1);
        assert_eq!(items[9_999].id, 10_000);
    }

    #[test]
    fn filters_items_case_insensitively() {
        let items = generate_gallery_items(10);
        assert!(filter_matches(&items[0], "performance"));
        assert!(filter_matches(&items[0], "#1"));
        assert!(!filter_matches(&items[0], "nonexistent-keyword"));
    }

    #[test]
    fn counts_utf8_japanese_metrics() {
        let (chars, lines) = count_text_metrics("あいう\nえお");
        assert_eq!(chars, 6);
        assert_eq!(lines, 2);
        assert_eq!(count_text_metrics(""), (0, 0));
    }

    #[test]
    fn sorts_numeric_table_column_properly() {
        let rows = create_sample_table_rows();
        let asc = sort_table_rows(rows.clone(), 2, true);
        let first_asc = asc.row_data(0).unwrap().row_data(2).unwrap().text;
        assert_eq!(first_asc.as_str(), "14");

        let desc = sort_table_rows(rows, 2, false);
        let first_desc = desc.row_data(0).unwrap().row_data(2).unwrap().text;
        assert_eq!(first_desc.as_str(), "120");
    }

    #[test]
    fn parses_inline_markdown_and_rejects_headings() {
        assert!(parse_markdown_styled("**Slint** *1.19* `code`").is_ok());
        assert!(parse_markdown_styled("# Heading not supported").is_err());
    }

    #[test]
    fn creates_standard_list_and_tray_icon() {
        let items = create_standard_list_items();
        assert_eq!(items.len(), 8);
        let icon = create_tray_icon_image();
        assert_eq!(icon.size().width, 32);
        assert_eq!(icon.size().height, 32);
    }

    #[test]
    fn creates_demo_images_with_expected_dimensions() {
        let banner = create_demo_banner_image();
        assert_eq!(banner.size().width, 96);
        assert_eq!(banner.size().height, 48);
        let glyph = create_demo_glyph_image();
        assert_eq!(glyph.size().width, 32);
        assert_eq!(glyph.size().height, 32);
    }
}
