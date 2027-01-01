mod audio;
mod cleanup;
mod engine;
mod keys;
mod learn;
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
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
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
        .manage(models::Cached::default())
        .invoke_handler(tauri::generate_handler![
            login,
            updates::available_update,
            updates::install_update,
            store::snapshot,
            store::save_settings,
            store::replace_word,
            store::edit_history,
            store::remove_learned,
            store::clear_learned,
            permissions::permissions,
            permissions::open_permission,
            runtime::clip,
            runtime::transcribe,
            runtime::dictate,
            runtime::tap_ready,
            keys::record_shortcut,
            audio::microphones,
            models::cached_catalog,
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
            let shortcut = keys::describe(&s.binding);
            if s.shortcut != shortcut {
                s.shortcut = shortcut;
                store.save(&s)?;
            }
            app.manage(menu::Available(std::sync::Mutex::new(Vec::new())));
            menu::install(app.handle())?;
            // Start the inference worker and warm the configured model immediately
            // without waiting on the 22-directory disk scan.
            runtime::start(app.handle(), &s);
            updates::start(app.handle());
            panel::prepare(objc2::MainThreadMarker::new().unwrap());
            let bg = app.handle().clone();
            let models_dir = store.models();
            let custom_folder = s.folder.clone();
            std::thread::spawn(move || {
                let catalog = models::scan(&models_dir, &custom_folder);
                *bg.state::<models::Cached>().0.lock().unwrap() = Some(catalog.clone());
                *bg.state::<menu::Available>().0.lock().unwrap() = catalog.models.clone();
                let store = bg.state::<Store>();
                if let Ok(mut current) = store.settings() {
                    if current.cli.is_empty()
                        && (current.model.is_empty()
                            || !std::path::Path::new(&current.model).exists())
                    {
                        if let Some(best) = catalog
                            .models
                            .iter()
                            .find(|m| m.backend != "External CLI")
                        {
                            current.model = best.path.clone();
                            if store.save(&current).is_ok() {
                                let _ = runtime::send(&bg, runtime::Action::Warm);
                                let _ = bg.emit("settings-changed", ());
                            }
                        }
                    }
                }
                menu::refresh(&bg);
                let _ = bg.emit("catalog-changed", ());
            });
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
