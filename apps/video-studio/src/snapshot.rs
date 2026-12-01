use std::cell::RefCell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;

use app_core::settings::ThemeMode;
use desktop_integration::diagnostics::DiagnosticLogger;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};

use crate::VideoStudioWindow;
use crate::controller::{VideoStudioController, VideoStudioServices};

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

    let ui = VideoStudioWindow::new()?;
    let ctrl = VideoStudioController::attach(
        &ui,
        VideoStudioServices {
            settings_path: out_dir.join("snapshot-settings.toml"),
            logger: DiagnosticLogger::new(out_dir.join("diag.log"), 4096, 32),
            tokio_handle: None,
            #[cfg(feature = "wgpu-preview")]
            gpu_params: None,
        },
    );
    ui.show()?;

    let win = windows
        .borrow()
        .first()
        .cloned()
        .ok_or("headless window not created")?;

    // 1. Dark pro NLE timeline + PiP + lower-third preview
    ctrl.set_theme_direct(&ui, ThemeMode::Dark);
    ui.invoke_seek_ratio(0.22);
    render_png(&win, 1400, 890, &out_dir.join("01-video-studio-dark-nle.png"))?;

    // 2. Sunset Wipe transition + Split clip view
    ui.invoke_seek_ratio(0.45);
    ui.invoke_set_grade_preset(2); // Noir B&W
    render_png(&win, 1400, 890, &out_dir.join("02-video-studio-graded.png"))?;

    // 3. Light theme + About modal
    ctrl.set_theme_direct(&ui, ThemeMode::Light);
    ui.set_about_open(true);
    render_png(&win, 1400, 890, &out_dir.join("03-video-studio-about.png"))?;

    println!("Wrote 3 snapshots to {}", out_dir.display());
    Ok(())
}
