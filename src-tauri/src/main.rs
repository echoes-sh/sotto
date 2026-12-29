mod audio;
mod cleanup;
mod engine;
mod keys;
mod menu;
mod models;
mod panel;
mod paste;
mod permissions;
mod runtime;
mod store;
mod updates;
mod worker;
use store::Store;
use tauri::{AppHandle, Manager, WindowEvent};
fn open_main(app: &AppHandle) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window("main") {
        window.unminimize()?;
        window.show()?;
        window.set_focus()?;
    }
    Ok(())
}

#[tauri::command]
fn login(app: AppHandle, enabled: Option<bool>) -> Result<bool, String> {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    if let Some(value) = enabled {
        if value {
            manager.enable()
        } else {
            manager.disable()
        }
        .map_err(|e| e.to_string())?;
    }
    manager.is_enabled().map_err(|e| e.to_string())
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--inference-worker") {
        if let Some(model) = std::env::args().nth(2) {
            let _ = worker::serve(&model);
        }
        return;
    }
    tauri::Builder::default()
        .activate_ignoring_other_apps(false)
        .plugin(
            tauri_plugin_autostart::Builder::new()
                .app_name("app.sotto.mac")
                .arg("--background")
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(updates::Updates::default())
        .invoke_handler(tauri::generate_handler![
            login,
            updates::available_update,
            updates::install_update,
            store::snapshot,
            store::save_settings,
            store::replace_word,
            permissions::permissions,
            permissions::open_permission,
            runtime::clip,
            runtime::transcribe,
            runtime::dictate,
            runtime::tap_ready,
            keys::record_shortcut,
            audio::microphones,
            models::catalog,
            models::download
        ])
        .setup(|app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let dir = app.path().app_data_dir()?;
            #[cfg(debug_assertions)]
            let dir = std::env::var_os("SOTTO_TEST_DIR")
                .map(Into::into)
                .unwrap_or(dir);
            app.manage(Store::open(dir)?);
            let store = app.state::<Store>();
            let mut s = store.settings()?;
            let catalog = models::scan(&store.models(), &s.folder);
            if s.cli.is_empty() && (s.model.is_empty() || !std::path::Path::new(&s.model).exists())
            {
                s.model = catalog
                    .models
                    .iter()
                    .find(|m| m.backend != "External CLI")
                    .map(|m| m.path.clone())
                    .unwrap_or_default();
            }
            s.shortcut = keys::describe(&s.binding);
            store.save(&s)?;
            app.manage(menu::Available(std::sync::Mutex::new(catalog.models)));
            menu::install(app.handle())?;
            runtime::start(app.handle(), &s);
            updates::start(app.handle());
            panel::prepare(objc2::MainThreadMarker::new().unwrap());
            if !std::env::args().any(|a| a == "--background") {
                open_main(app.handle())?;
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Focused(false) = event {
                if let Some(keys) = window.try_state::<keys::Keys>() {
                    keys.cancel_recorder()
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .run(tauri::generate_context!())
        .expect("Sotto startup failed");
}
