use crate::{menu, runtime};
use semver::Version;
use std::{sync::Mutex, time::Duration};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};

fn schedule() -> tokio::time::Interval {
    // The first tick is immediate. After sleep, make just one overdue check.
    let mut timer = tokio::time::interval(Duration::from_secs(6 * 60 * 60));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    timer
}

#[derive(Default)]
pub struct Updates(Mutex<Status>);

#[derive(Default)]
struct Status {
    available: Option<Update>,
    installing: bool,
}

fn newer_stable(current: &Version, next: &Version) -> bool {
    next.pre.is_empty() && next.build.is_empty() && next.cmp_precedence(current).is_gt()
}

async fn check(app: &AppHandle) -> tauri_plugin_updater::Result<Option<Update>> {
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(20))
        .version_comparator(|current, release| newer_stable(&current, &release.version))
        .build()?;
    Ok(updater.check().await?.filter(|update| {
        !update.signature.trim().is_empty()
            && update.download_url.as_str()
                == format!(
                    "https://github.com/echoes-sh/sotto/releases/download/v{}/Sotto.app.tar.gz",
                    update.version
                )
    }))
}

fn bundled(executable: &std::path::Path) -> bool {
    executable.ends_with("Contents/MacOS/sotto")
        && executable
            .ancestors()
            .nth(3)
            .and_then(|p| p.extension())
            .is_some_and(|ext| ext == "app")
}

pub fn start(app: &AppHandle) {
    // Only distribution builds have a trusted key. Never replace a development binary.
    if !std::env::current_exe().is_ok_and(|path| bundled(&path))
        || app.config().plugins.0["updater"]["pubkey"]
            .as_str()
            .unwrap_or_default()
            .is_empty()
    {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut timer = schedule();
        loop {
            timer.tick().await;
            // Keep the last known offer while offline. Never focus a hidden login window.
            if let Ok(next) = check(&app).await {
                let updates = app.state::<Updates>();
                let mut status = updates.0.lock().unwrap();
                if !status.installing {
                    let changed = status.available.as_ref().map(|u| &u.version)
                        != next.as_ref().map(|u| &u.version);
                    status.available = next;
                    drop(status);
                    if changed {
                        menu::refresh(&app);
                        let _ = app.emit("update-changed", ());
                    }
                }
            }
        }
    });
}

#[tauri::command]
pub fn available_update(updates: State<'_, Updates>) -> Option<String> {
    updates
        .0
        .lock()
        .unwrap()
        .available
        .as_ref()
        .map(|u| u.version.clone())
}

#[tauri::command]
pub async fn install_update(app: AppHandle, version: String) -> Result<(), String> {
    let updates = app.state::<Updates>();
    let update = {
        let mut status = updates.0.lock().unwrap();
        if status.installing {
            return Err("An update is already in progress.".into());
        }
        let update = status
            .available
            .as_ref()
            .filter(|u| u.version == version)
            .ok_or("The available update has changed.")?
            .clone();
        status.installing = true;
        update
    };
    let result = install(&app, update).await;
    updates.0.lock().unwrap().installing = false;
    result
}

async fn install(app: &AppHandle, mut update: Update) -> Result<(), String> {
    update.timeout = Some(Duration::from_secs(300));
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|_| "Could not download or verify the update. Try again later.")?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    runtime::send(
        app,
        runtime::Action::InstallWhenIdle(Box::new(move |idle| {
            if !idle {
                let _ = tx.send("Finish dictation before updating.");
            } else if update.install(bytes).is_err() {
                let _ = tx
                    .send("Installation failed. Check that Sotto is in Applications and writable.");
            } else {
                handle.restart();
            }
        })),
    )?;
    Err(rx.await.unwrap_or("Update interrupted.").into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_at_launch_and_every_six_hours_without_catch_up_bursts() {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .start_paused(true)
            .build()
            .unwrap()
            .block_on(async {
                use tokio::time::{advance, Instant};
                let start = Instant::now();
                let mut timer = schedule();
                assert_eq!(timer.tick().await, start);
                let period = Duration::from_secs(21600);
                assert_eq!(timer.tick().await, start + period);
                advance(period * 4).await;
                timer.tick().await;
                let resumed = Instant::now();
                assert_eq!(timer.tick().await, resumed + period);
            });
    }

    #[test]
    fn never_replace_an_unbundled_executable_directory() {
        assert!(bundled(
            "/Applications/Sotto.app/Contents/MacOS/sotto".as_ref()
        ));
        assert!(!bundled("/tmp/target/release/sotto".as_ref()));
        assert!(!bundled("/tmp/Contents/MacOS/sotto".as_ref()));
    }

    #[test]
    fn only_newer_stable_tags() {
        let current = Version::parse("1.9.9").unwrap();
        for version in ["1.9.8", "1.9.9", "2.0.0-beta.1", "1.9.9+build"] {
            assert!(!newer_stable(&current, &Version::parse(version).unwrap()));
        }
        assert!(newer_stable(&current, &Version::parse("1.10.0").unwrap()));
    }
}
