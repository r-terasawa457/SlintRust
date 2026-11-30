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

    let emit_debug_info = std::env::var("PROFILE").as_deref() == Ok("debug");
    let library_paths = HashMap::from([("ui-kit".to_string(), ui_kit_entry)]);
    let config = slint_build::CompilerConfiguration::new()
        .with_edition((1, 19))
        .with_debug_info(emit_debug_info)
        .with_library_paths(library_paths);

    slint_build::compile_with_config("ui/main.slint", config)
        .expect("Failed to compile ui/main.slint");
}
