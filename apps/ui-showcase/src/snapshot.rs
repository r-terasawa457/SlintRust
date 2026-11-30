use std::cell::RefCell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

use crate::ShowcaseWindow;
use crate::controller::{ShowcaseController, UiTheme};
use crate::pro_controller::ProController;

struct HeadlessPlatform {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
}

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.windows.borrow_mut().push(win.clone());
        Ok(win)
    }
}

fn render_png(
    window: &MinimalSoftwareWindow,
    width: u32,
    height: u32,
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    window.set_size(PhysicalSize::new(width, height));
    let mut pixels = vec![Rgb8Pixel::default(); (width * height) as usize];

    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, width as usize);
        });
    }

    let mut raw = Vec::with_capacity(pixels.len() * 3);
    for p in &pixels {
        raw.push(p.r);
        raw.push(p.g);
        raw.push(p.b);
    }

    let file = File::create(out_path)?;
    let writer = BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(&raw)?;
    Ok(())
}

pub fn run_snapshots(out_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;

    let windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(HeadlessPlatform {
        windows: windows.clone(),
    }))?;

    let ui = ShowcaseWindow::new()?;
    let controller = ShowcaseController::attach(&ui);
    let pro = ProController::attach(&ui);
    ui.show()?;

    let win = windows
        .borrow()
        .first()
        .cloned()
        .ok_or("headless window adapter was not created")?;

    // 1-2. Workspace Light & Dark
    pro.clear_active_toasts(&ui);
    controller.set_theme(&ui, UiTheme::Light);
    controller.dismiss_overlays(&ui);
    render_png(&win, 1280, 800, &out_dir.join("01-workspace-light-1280x800.png"))?;

    controller.set_theme(&ui, UiTheme::Dark);
    render_png(&win, 1280, 800, &out_dir.join("02-workspace-dark-1280x800.png"))?;

    // 3-5. Command Palette & Shortcut Overlay
    controller.set_theme(&ui, UiTheme::Light);
    controller.open_command_palette_with_query(&ui, "テーマ");
    render_png(&win, 1280, 800, &out_dir.join("03-command-palette-light.png"))?;

    controller.set_theme(&ui, UiTheme::Dark);
    controller.open_command_palette_with_query(&ui, "");
    render_png(&win, 1280, 800, &out_dir.join("04-command-palette-dark.png"))?;

    controller.set_theme(&ui, UiTheme::Light);
    controller.open_shortcuts(&ui);
    render_png(&win, 1280, 800, &out_dir.join("05-shortcut-overlay-light.png"))?;

    // 6. Compact Responsive
    controller.dismiss_overlays(&ui);
    controller.set_nav_collapsed(&ui, true);
    render_png(&win, 900, 700, &out_dir.join("06-compact-responsive-900x700.png"))?;

    // 7-8. DataGrid + TreeView
    controller.set_inspector_open(&ui, false);
    controller.set_bottom_panel_open(&ui, false);
    controller.open_section(&ui, "data");
    controller.apply_demo_grid_filter(&ui);
    controller.set_theme(&ui, UiTheme::Light);
    render_png(&win, 1280, 800, &out_dir.join("07-data-grid-tree-light.png"))?;

    controller.set_theme(&ui, UiTheme::Dark);
    render_png(&win, 1280, 800, &out_dir.join("08-data-grid-tree-dark.png"))?;

    // 9-10. Advanced Inputs
    controller.open_section(&ui, "inputs");
    ui.set_suggest_open(true);
    controller.set_theme(&ui, UiTheme::Light);
    render_png(&win, 1280, 800, &out_dir.join("09-inputs-light.png"))?;

    controller.set_theme(&ui, UiTheme::Dark);
    render_png(&win, 1280, 800, &out_dir.join("10-inputs-dark.png"))?;

    // 11-12. Overlays & States + Toast + Notification Drawer
    controller.open_section(&ui, "overlays");
    ui.set_skeleton_loading(false);
    ui.set_show_empty_state(true);
    pro.push_demo_undo_toast(&ui);
    controller.set_theme(&ui, UiTheme::Light);
    render_png(&win, 1280, 800, &out_dir.join("11-overlays-light.png"))?;

    controller.set_theme(&ui, UiTheme::Dark);
    pro.open_notification_drawer(&ui);
    render_png(&win, 1280, 800, &out_dir.join("12-overlays-dark.png"))?;

    // 13. DnD ReorderableList + 3-column KanbanBoard
    ui.set_notification_drawer_open(false);
    pro.clear_active_toasts(&ui);
    controller.open_section(&ui, "dnd");
    controller.set_theme(&ui, UiTheme::Light);
    render_png(&win, 1280, 800, &out_dir.join("13-dnd-kanban-light.png"))?;

    // 14. Pro Tools: 100k LogViewer (Dark)
    controller.open_section(&ui, "pro");
    ui.set_pro_sub_tab(0);
    controller.set_theme(&ui, UiTheme::Dark);
    render_png(&win, 1280, 800, &out_dir.join("14-pro-log100k-dark.png"))?;

    // 15. Pro Tools: Split Diff Viewer (Light)
    ui.set_pro_sub_tab(1);
    ui.set_pro_diff_mode(1);
    controller.set_theme(&ui, UiTheme::Light);
    render_png(&win, 1280, 800, &out_dir.join("15-pro-diff-split-light.png"))?;

    // 16. Pro Tools: Charts & PropertyGrid (Dark)
    ui.set_pro_sub_tab(2);
    controller.set_theme(&ui, UiTheme::Dark);
    render_png(
        &win,
        1280,
        800,
        &out_dir.join("16-pro-charts-inspector-dark.png"),
    )?;

    println!("Wrote 16 snapshots to {}", out_dir.display());
    Ok(())
}
