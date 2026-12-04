fn main() {
    // ONNX Runtime, which runs the grouping model, is built with CoreML
    // support on macOS and needs a helper from Apple's compiler runtime that
    // Rust does not link by default.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-fapple-link-rtlib");
    }
    tauri_build::build()
}
