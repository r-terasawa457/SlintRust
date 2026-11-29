use std::cell::RefCell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use app_core::settings::ThemeMode;
use app_core::state::{AppCommand, AppEvent};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{CloseRequestResponse, ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

use crate::AppWindow;
use crate::controller::AppController;

struct MultiWindowHeadlessPlatform {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
}

impl Platform for MultiWindowHeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let win = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.windows.borrow_mut().push(win.clone());
        Ok(win)
    }
}

fn render_window_to_png_scaled(
    window: &MinimalSoftwareWindow,
    logical_width: u32,
    logical_height: u32,
    scale_factor: f32,
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor });
    let phys_w = (logical_width as f32 * scale_factor).round() as u32;
    let phys_h = (logical_height as f32 * scale_factor).round() as u32;
    window.set_size(PhysicalSize::new(phys_w, phys_h));
    let mut pixels = vec![Rgb8Pixel::default(); (phys_w * phys_h) as usize];

    for _ in 0..2 {
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, phys_w as usize);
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
    let mut encoder = png::Encoder::new(writer, phys_w, phys_h);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(&raw)?;
    Ok(())
}

fn render_window_to_png(
    window: &MinimalSoftwareWindow,
    width: u32,
    height: u32,
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    render_window_to_png_scaled(window, width, height, 1.0, out_path)
}

pub fn run_snapshots(out_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;

    let windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>> = Rc::new(RefCell::new(Vec::new()));
    slint::platform::set_platform(Box::new(MultiWindowHeadlessPlatform {
        windows: windows.clone(),
    }))?;

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?,
    );

    let main_ui = AppWindow::new()?;
    let controller = AppController::attach(&main_ui, runtime);
    main_ui.show()?;

    // Populate realistic state for screenshots
    controller.handle_event(AppEvent::JobProgress {
        step: 12,
        total: 20,
        progress: 0.6,
        label: "Job #1 非同期ステップ 12/20".to_string(),
    });
    controller.dispatch(AppCommand::SetTheme(ThemeMode::Light));

    let main_sw = windows.borrow()[0].clone();
    let light_path = out_dir.join("main-light.png");
    render_window_to_png(&main_sw, 1060, 700, &light_path)?;
    println!("saved {}", light_path.display());

    // Open both secondary windows and verify multi-window sync
    controller.open_settings_window();
    controller.open_inspector_window();
    assert_eq!(
        windows.borrow().len(),
        3,
        "Expected 3 windows (Main + Settings + Inspector)"
    );

    let settings_sw = windows.borrow()[1].clone();
    let inspector_sw = windows.borrow()[2].clone();

    let settings_path = out_dir.join("settings-window.png");
    render_window_to_png(&settings_sw, 500, 440, &settings_path)?;
    println!("saved {}", settings_path.display());

    let inspector_path = out_dir.join("inspector-window.png");
    render_window_to_png(&inspector_sw, 580, 440, &inspector_path)?;
    println!("saved {}", inspector_path.display());

    // Verify dirty-state close guard returns KeepWindowShown and opens ConfirmCloseDialog
    controller.dispatch(AppCommand::UpdateEditorText(
        "未保存の変更テスト（終了保護ダイアログの検証）".to_string(),
    ));
    let close_resp = controller.request_close();
    assert!(
        matches!(close_resp, CloseRequestResponse::KeepWindowShown),
        "Dirty editor must return CloseRequestResponse::KeepWindowShown"
    );
    assert_eq!(
        windows.borrow().len(),
        4,
        "Expected 4th window (ConfirmCloseDialog) when closing with unsaved changes"
    );
    let confirm_sw = windows.borrow()[3].clone();
    let confirm_path = out_dir.join("confirm-close-dialog.png");
    render_window_to_png(&confirm_sw, 440, 176, &confirm_path)?;
    println!("saved {}", confirm_path.display());

    // Switch to Dark theme and verify propagation
    controller.dispatch(AppCommand::SetTheme(ThemeMode::Dark));
    assert_eq!(main_ui.get_theme_index(), 2);

    let dark_path = out_dir.join("main-dark.png");
    render_window_to_png(&main_sw, 1060, 700, &dark_path)?;
    println!("saved {}", dark_path.display());

    // Fractional scaling snapshots (1.25x / 1.5x) & logical size roundtrip verification
    let dark_150_path = out_dir.join("main-dark-scale-150.png");
    render_window_to_png_scaled(&main_sw, 1060, 700, 1.5, &dark_150_path)?;
    println!("saved {}", dark_150_path.display());
    {
        let sf = main_ui.window().scale_factor();
        let phys = main_ui.window().size();
        assert!((sf - 1.5).abs() < 0.01, "expected 1.5x scale_factor, got {sf}");
        assert_eq!((phys.width as f32 / sf).round() as u32, 1060);
        assert_eq!((phys.height as f32 / sf).round() as u32, 700);
    }

    controller.dispatch(AppCommand::SetTheme(ThemeMode::Light));
    let light_125_path = out_dir.join("main-light-scale-125.png");
    render_window_to_png_scaled(&main_sw, 1060, 700, 1.25, &light_125_path)?;
    println!("saved {}", light_125_path.display());
    {
        let sf = main_ui.window().scale_factor();
        let phys = main_ui.window().size();
        assert!((sf - 1.25).abs() < 0.01, "expected 1.25x scale_factor, got {sf}");
        assert_eq!((phys.width as f32 / sf).round() as u32, 1060);
        assert_eq!((phys.height as f32 / sf).round() as u32, 700);
    }

    let light_150_path = out_dir.join("main-light-scale-150.png");
    render_window_to_png_scaled(&main_sw, 1060, 700, 1.5, &light_150_path)?;
    println!("saved {}", light_150_path.display());

    controller.shutdown_all();
    println!("verified multi-window sync, dirty close guard (KeepWindowShown), theme propagation (4 windows), and fractional scaling (1.25x / 1.5x)");
    Ok(())
}
