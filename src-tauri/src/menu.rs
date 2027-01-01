use crate::{
    runtime::{self, Action},
    store::Store,
};
use std::sync::Mutex;
use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager,
};
pub struct Available(pub Mutex<Vec<crate::models::Model>>);
fn tray_icon() -> Image<'static> {
    tauri::include_image!("icons/menu.png")
}
fn build(app: &AppHandle) -> Result<Menu<tauri::Wry>, Box<dyn std::error::Error>> {
    let menu = Menu::new(app)?;
    let store = app.state::<Store>();
    let s = store.settings()?;
    let item = |id: &str, title: &str| MenuItem::with_id(app, id, title, true, None::<&str>);
    let recent = Submenu::new(app, "Copy Recent Transcript", true)?;
    for (id, text) in store.recent()? {
        let short = text
            .replace(['\n', '\r'], " ")
            .chars()
            .take(68)
            .collect::<String>();
        recent.append(&item(&format!("copy:{id}"), &short)?)?;
    }
    recent.append(&PredefinedMenuItem::separator(app)?)?;
    recent.append(&item("History", "Show History")?)?;
    menu.append(&recent)?;
    menu.append(&item("Dictionary", "Word Replacements")?)?;
    menu.append(&item("toggle", "Start / Stop Dictation")?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let models = Submenu::new(app, "Local Models", true)?;
    let available = app.state::<Available>().0.lock().unwrap().clone();
    for m in available
        .iter()
        .filter(|m| m.backend != "External CLI" || !s.cli.is_empty())
    {
        models.append(&CheckMenuItem::with_id(
            app,
            format!("model:{}", m.path),
            &m.name,
            true,
            s.model == m.path,
            None::<&str>,
        )?)?;
    }
    models.append(&PredefinedMenuItem::separator(app)?)?;
    models.append(&item("Models", "Show All Models")?)?;
    menu.append(&models)?;
    let modes = Submenu::new(app, "Mode", true)?;
    for (id, on) in [("Push-to-Talk", !s.toggle), ("Toggle", s.toggle)] {
        modes.append(&CheckMenuItem::with_id(
            app,
            id,
            id,
            true,
            on,
            None::<&str>,
        )?)?;
    }
    menu.append(&modes)?;
    for page in ["Hotkeys & Audio", "Settings", "History"] {
        menu.append(&item(page, page)?)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if let Some(version) = crate::updates::available_update(app.state()) {
        menu.append(&item("update", &format!("Sotto {version} Available…"))?)?;
    } else {
        menu.append(&item("check-updates", "Check for Updates…")?)?;
    }
    menu.append(&item("quit", "Quit Sotto")?)?;
    Ok(menu)
}
pub fn refresh(app: &AppHandle) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let (Some(tray), Ok(menu)) = (h.tray_by_id("sotto"), build(&h)) {
            let _ = tray.set_menu(Some(menu));
        }
    });
}
fn select(app: &AppHandle, id: &str) -> Result<(), Box<dyn std::error::Error>> {
    let store = app.state::<Store>();
    if let Some(raw) = id.strip_prefix("copy:") {
        let key = raw.parse::<i64>()?;
        if let Some(row) = store.snapshot()?.history.into_iter().find(|r| r.3 == key) {
            crate::paste::copy(&row.2)?;
        }
    } else if matches!(id, "Toggle" | "Push-to-Talk") || id.starts_with("model:") {
        let mut s = store.settings()?;
        if let Some(path) = id.strip_prefix("model:") {
            s.model = path.into()
        } else {
            s.toggle = id == "Toggle"
        }
        crate::store::save_settings(app.clone(), store, s)?;
        app.emit("settings-changed", ())?;
    } else {
        match id {
            "toggle" => runtime::send(app, Action::Toggle)?,
            "update" => crate::open_main(app)?,
            "check-updates" => {
                crate::open_main(app)?;
                app.emit("navigate", "Settings")?;
                app.emit("check-updates", ())?;
            }
            "quit" => app.exit(0),
            page => {
                crate::open_main(app)?;
                app.emit("navigate", page)?;
            }
        }
    }
    Ok(())
}
pub fn install(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    TrayIconBuilder::with_id("sotto")
        .icon_templated(tray_icon())
        .tooltip("Sotto")
        .menu(&build(app)?)
        .on_menu_event(|app, event| {
            if let Err(e) = select(app, event.id().as_ref()) {
                let _ = app.emit("storage-error", e.to_string());
            }
        })
        .build(app)?;
    Ok(())
}
