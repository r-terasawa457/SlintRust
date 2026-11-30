use std::collections::HashMap;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is not set"),
    );
    let ui_kit_dir = manifest_dir.join("../../crates/ui-kit/ui");
    let ui_kit_entry = ui_kit_dir.join("index.slint");

    println!("cargo:rerun-if-changed={}", ui_kit_dir.display());
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=../../packaging/windows/dev.slintrust.ui-showcase.png");

    let emit_debug_info = std::env::var("PROFILE").as_deref() == Ok("debug");
    let library_paths = HashMap::from([("ui-kit".to_string(), ui_kit_entry)]);
    let config = slint_build::CompilerConfiguration::new()
        .with_edition((1, 19))
        .with_debug_info(emit_debug_info)
        .with_library_paths(library_paths);

    slint_build::compile_with_config("ui/main.slint", config)
        .expect("Failed to compile ui/main.slint");

    #[cfg(windows)]
    embed_windows_resources(&manifest_dir);
}

#[cfg(windows)]
fn embed_windows_resources(manifest_dir: &std::path::Path) {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }

    let icon_path = manifest_dir.join("../../packaging/windows/dev.slintrust.ui-showcase.ico");
    println!("cargo:rerun-if-changed={}", icon_path.display());

    let mut res = winresource::WindowsResource::new();
    res.set_icon(
        icon_path
            .to_str()
            .expect("Windows icon path must be valid UTF-8"),
    );
    res.set("ProductName", "SlintRust UI Showcase");
    res.set(
        "FileDescription",
        "Practical Slint 1.19 + Rust desktop UI showcase",
    );
    res.set(
        "LegalCopyright",
        "Copyright (c) 2026 SlintRust Contributors (MIT License; links Slint)",
    );
    res.set("OriginalFilename", "ui-showcase.exe");
    res.set("InternalName", "ui-showcase");
    res.compile()
        .expect("Failed to compile Windows icon and version resources");
}
