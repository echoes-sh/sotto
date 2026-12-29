use std::{env, fs, path::PathBuf};
use tauri::test::{mock_builder, mock_context, noop_assets};
use tauri_plugin_updater::UpdaterExt;

// Exercise the actual release artifacts without touching the running app.
#[test]
#[ignore = "run via scripts/release.mjs with a signed bundle"]
fn signed_bundle() {
    let dir = PathBuf::from(env::var_os("SOTTO_BUNDLE").unwrap());
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("latest.json")).unwrap()).unwrap();
    let mut bytes = fs::read(dir.join("macos/Sotto.app.tar.gz")).unwrap();
    let temp = tempfile::tempdir().unwrap();
    let app_path = temp.path().join("Sotto.app");
    let executable = app_path.join("Contents/MacOS/sotto");
    fs::create_dir_all(executable.parent().unwrap()).unwrap();
    fs::write(&executable, "old").unwrap();

    let mut context = mock_context(noop_assets());
    context.package_info_mut().version = "0.0.0".parse().unwrap();
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
    context.config_mut().plugins = serde_json::from_value(config["plugins"].clone()).unwrap();
    let app = mock_builder()
        .plugin(
            tauri_plugin_updater::Builder::new()
                .pubkey(env::var("SOTTO_PUBLIC_KEY").unwrap())
                .build(),
        )
        .build(context)
        .unwrap();
    let updater = app
        .updater_builder()
        .executable_path(executable.clone())
        .build()
        .unwrap();
    let update = updater.restore_update(manifest.clone()).unwrap().unwrap();
    assert_eq!(update.version, config["version"]);
    assert_eq!(
        update.download_url.as_str(),
        format!(
            "https://github.com/echoes-sh/sotto/releases/download/v{}/Sotto.app.tar.gz",
            update.version
        )
    );
    let mut altered = manifest;
    altered["version"] = "9999.0.0".into();
    assert!(updater
        .restore_update(altered)
        .unwrap()
        .unwrap()
        .verify(&bytes)
        .is_err());
    bytes[0] ^= 1;
    assert!(update.install(&bytes).is_err());
    assert_eq!(fs::read(&executable).unwrap(), b"old");
    bytes[0] ^= 1;
    update.install(bytes).unwrap();
    assert!(executable.metadata().unwrap().len() > 3);
}
