fn main() {
    // tauri-build strips the target suffix and replaces the sibling executable,
    // which is Cargo's own ratatoskr binary in this workspace. Hide externalBin
    // only from this process. The Tauri CLI still bundles it from tauri.conf.json.
    let mut config: serde_json::Value = std::env::var_os("TAURI_CONFIG")
        .map(|s| {
            serde_json::from_str(s.to_str().expect("TAURI_CONFIG must be UTF-8"))
                .expect("Invalid TAURI_CONFIG")
        })
        .unwrap_or_else(|| serde_json::json!({}));
    config["bundle"]["externalBin"] = serde_json::Value::Null;
    // SAFETY: this build script is single-threaded before calling tauri_build.
    unsafe { std::env::set_var("TAURI_CONFIG", config.to_string()) };
    tauri_build::build();
}
