use std::time::Duration;

use slint::ComponentHandle;

slint::include_modules!();

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let probe = std::env::args().any(|a| a == "--probe");
    let ui = SizeBenchWindow::new()?;
    if probe {
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(500),
            || {
                let _ = slint::quit_event_loop();
            },
        );
        ui.run()?;
        println!("size-bench probe ok");
        return Ok(());
    }
    ui.run()?;
    Ok(())
}
