//! Cross-platform desktop OS integration helpers for Slint + Rust apps.
//!
//! Designed to stay Slint-independent so domain logic and unit tests run cleanly
//! in headless CI environments on both Linux and Windows.

pub mod clipboard;
pub mod diagnostics;
pub mod notifications;
pub mod single_instance;
pub mod tray_assets;
