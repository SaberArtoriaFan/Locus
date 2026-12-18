// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod windows_runtime;

fn main() {
    // Install before Tauri lazily creates its global runtime. Keep the owner
    // alive through the event loop; Tauri stores only the handle.
    #[cfg(windows)]
    let _runtime = {
        let runtime = windows_runtime::build().expect("failed to create Locus async runtime");
        tauri::async_runtime::set(runtime.handle().clone());
        runtime
    };

    locus_lib::run()
}
