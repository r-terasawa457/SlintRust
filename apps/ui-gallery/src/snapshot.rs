use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, Rgb8Pixel};

use crate::{AppWindow, setup_ui};

struct HeadlessPlatform {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for HeadlessPlatform {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
}

fn render_to_png(
    window: &MinimalSoftwareWindow,
    width: u32,
    height: u32,
    out_path: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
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

fn verify_headless_interactions(
    ui: &AppWindow,
    window: &MinimalSoftwareWindow,
    width: u32,
    height: u32,
) {
    let mut scratch = vec![Rgb8Pixel::default(); (width * height) as usize];

    // 1. Verify Ctrl+2 keyboard shortcut switches from Home (0) to Basic Inputs (2)
    ui.set_active_page(0);
    window.dispatch_event(WindowEvent::WindowActiveChanged(true));
    slint::platform::update_timers_and_animations();
    window.draw_if_needed(|r| {
        r.render(&mut scratch, width as usize);
    });

    window.dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    window.dispatch_event(WindowEvent::KeyPressed { text: "2".into() });
    window.dispatch_event(WindowEvent::KeyReleased { text: "2".into() });
    window.dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    slint::platform::update_timers_and_animations();

    assert_eq!(
        ui.get_active_page(),
        2,
        "Ctrl+2 shortcut should navigate to Basic Inputs (page 2)"
    );
    println!(
        "verified WindowEvent keyboard shortcut: Ctrl+2 -> page {} ({})",
        ui.get_active_page(),
        ui.get_last_shortcut_log()
    );

    // 2. Verify pointer drag on Layouts split-pane handle updates split-left-width
    ui.set_active_page(5);
    ui.set_split_left_width(220.0);
    slint::platform::update_timers_and_animations();
    window.request_redraw();
    window.draw_if_needed(|r| {
        r.render(&mut scratch, width as usize);
    });

    // Sidebar (244) + ScrollView padding (24) + SectionCard padding (16) + border (1) + left pane (220) + half handle (4) = ~509
    // MenuBar (~28) + TopBar (52) + ScrollView pad (24) + Card pad (16) + header (~38) + status row (~36) + half box (50) = ~244
    let start = LogicalPosition::new(509.0, 244.0);
    let end = LogicalPosition::new(589.0, 244.0);
    window.dispatch_event(WindowEvent::PointerMoved { position: start });
    window.dispatch_event(WindowEvent::PointerPressed {
        position: start,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerMoved { position: end });
    window.dispatch_event(WindowEvent::PointerReleased {
        position: end,
        button: PointerEventButton::Left,
    });
    slint::platform::update_timers_and_animations();

    let new_width = ui.get_split_left_width();
    assert!(
        new_width > 240.0,
        "Split pane drag should widen left pane from 220px, got {new_width}px"
    );
    println!("verified WindowEvent pointer drag: split-left-width 220px -> {new_width:.0}px");
}

pub fn run_snapshots(out_dir: &Path) -> Result<(), Box<dyn std::error::Error>> {
    fs::create_dir_all(out_dir)?;

    let width: u32 = 1120;
    let height: u32 = 760;
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(HeadlessPlatform {
        window: window.clone(),
    }))?;

    let ui = AppWindow::new()?;
    setup_ui(&ui);
    window.set_size(PhysicalSize::new(width, height));
    ui.show()?;

    let pages = [
        (0, "page-0-home.png"),
        (1, "page-1-theme-metrics.png"),
        (2, "page-2-basic-inputs.png"),
        (3, "page-3-pickers.png"),
        (4, "page-4-text-ime.png"),
        (5, "page-5-layouts.png"),
        (6, "page-6-collections.png"),
        (7, "page-7-dialogs-menus.png"),
        (8, "page-8-status-graphics.png"),
        (9, "page-9-desktop-about.png"),
    ];

    ui.invoke_set_theme_mode(1); // Light
    for (idx, filename) in pages {
        ui.set_active_page(idx);
        let path = out_dir.join(filename);
        render_to_png(&window, width, height, &path)?;
        println!("saved {}", path.display());
    }

    // Dark theme samples
    ui.invoke_set_theme_mode(2); // Dark
    for (idx, filename) in [
        (1, "page-1-theme-metrics-dark.png"),
        (6, "page-6-collections-dark.png"),
    ] {
        ui.set_active_page(idx);
        let path = out_dir.join(filename);
        render_to_png(&window, width, height, &path)?;
        println!("saved {}", path.display());
    }

    // Automated headless WindowEvent interaction verification
    verify_headless_interactions(&ui, &window, width, height);

    Ok(())
}
