use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{Manager, State};

type Result<T> = std::result::Result<T, String>;
pub struct Store {
    db: Mutex<Connection>,
    path: PathBuf,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub binding: Vec<u16>,
    pub toggle: bool,
    pub microphone: String,
    pub keep_audio: bool,
    pub folder: String,
    pub cli: String,
    pub idle: u64,
    pub theme: String,
    pub style: String,
    pub shortcut: String,
    pub paste: bool,
    pub restore_clipboard: bool,
    pub model: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "Dark".into(),
            style: "Capsule".into(),
            shortcut: "Right ⌘".into(),
            paste: true,
            restore_clipboard: false,
            model: String::new(),
            binding: vec![54],
            toggle: true,
            microphone: String::new(),
            keep_audio: false,
            folder: String::new(),
            cli: String::new(),
            idle: 0,
        }
    }
}
#[derive(Serialize)]
pub struct Snapshot {
    settings: Settings,
    pub history: Vec<(i64, i64, String, i64, bool)>,
    words: Vec<(String, String)>,
}
fn error(e: impl ToString) -> String {
    e.to_string()
}
impl Store {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir).map_err(error)?;
        let db = Connection::open(dir.join("sotto.sqlite3")).map_err(error)?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS history(
          id INTEGER PRIMARY KEY, created INTEGER NOT NULL DEFAULT (strftime('%s','now')),
          duration_ms INTEGER NOT NULL, transcript TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS replacements(
          phrase TEXT PRIMARY KEY COLLATE NOCASE, replacement TEXT NOT NULL);",
        )
        .map_err(error)?;
        let has_audio: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('history') WHERE name='audio')",
                [],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !has_audio {
            db.execute_batch("ALTER TABLE history ADD COLUMN audio BLOB")
                .map_err(error)?;
        }
        let s = Self {
            db: Mutex::new(db),
            path: dir.join("settings.json"),
        };
        if !s.path.exists() {
            s.save(&Settings::default())?;
        }
        Ok(s)
    }
    pub fn settings(&self) -> Result<Settings> {
        serde_json::from_slice(&fs::read(&self.path).map_err(error)?).map_err(error)
    }
    pub fn save(&self, settings: &Settings) -> Result<()> {
        let _lock = self.db.lock().map_err(error)?;
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, serde_json::to_vec_pretty(settings).map_err(error)?).map_err(error)?;
        fs::rename(temp, &self.path).map_err(error)
    }
    pub fn models(&self) -> PathBuf {
        self.path.with_file_name("models")
    }
    pub fn preserve(&self, duration_ms: i64, audio: &[u8]) -> Result<i64> {
        let db = self.db.lock().map_err(error)?;
        db.execute(
            "INSERT INTO history(duration_ms,transcript,audio) VALUES(?1,'',?2)",
            params![duration_ms, audio],
        )
        .map_err(error)?;
        Ok(db.last_insert_rowid())
    }
    pub fn complete(&self, id: i64, text: &str, keep_audio: bool) -> Result<()> {
        self.db.lock().map_err(error)?.execute("UPDATE history SET transcript=?1,audio=CASE WHEN ?2 THEN audio ELSE NULL END WHERE id=?3",params![text,keep_audio,id]).map_err(error)?;
        Ok(())
    }
    pub fn recent(&self) -> Result<Vec<(i64, String)>> {
        let db = self.db.lock().map_err(error)?;
        let mut stmt = db
            .prepare(
                "SELECT id,transcript FROM history WHERE transcript<>'' ORDER BY id DESC LIMIT 10",
            )
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(error)
    }
    pub fn words(&self) -> Result<Vec<(String, String)>> {
        let db = self.db.lock().map_err(error)?;
        let mut stmt = db
            .prepare("SELECT phrase,replacement FROM replacements ORDER BY phrase")
            .map_err(error)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(error)
    }
    pub fn audio(&self, id: i64) -> Result<Vec<u8>> {
        self.db
            .lock()
            .map_err(error)?
            .query_row("SELECT audio FROM history WHERE id=?1", [id], |r| r.get(0))
            .map_err(error)
    }
    pub fn snapshot(&self) -> Result<Snapshot> {
        let db = self.db.lock().map_err(error)?;
        let history = db
            .prepare("SELECT created,duration_ms,transcript,id,audio IS NOT NULL FROM history ORDER BY id DESC")
            .map_err(error)?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?,r.get(3)?,r.get(4)?)))
            .map_err(error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(error)?;
        drop(db);
        let words = self.words()?;
        Ok(Snapshot {
            settings: self.settings()?,
            history,
            words,
        })
    }
    fn replace(&self, phrase: &str, replacement: Option<&str>) -> Result<()> {
        let db = self.db.lock().map_err(error)?;
        let phrase = phrase.trim();
        if phrase.is_empty() {
            return Err("Enter a phrase".into());
        }
        match replacement {
            Some(text) if text.trim().is_empty() => return Err("Enter a replacement".into()),
            Some(text) => db.execute(
                "INSERT OR REPLACE INTO replacements VALUES(?1,?2)",
                params![phrase, text.trim()],
            ),
            None => db.execute("DELETE FROM replacements WHERE phrase=?1", [phrase]),
        }
        .map_err(error)?;
        Ok(())
    }
}
#[tauri::command]
pub fn snapshot(store: State<Store>) -> Result<Snapshot> {
    store.snapshot()
}
#[tauri::command]
pub fn save_settings(
    app: tauri::AppHandle,
    store: State<Store>,
    mut settings: Settings,
) -> Result<()> {
    if settings.binding.is_empty() || settings.binding.len() > 10 || settings.binding.contains(&53)
    {
        return Err("Invalid shortcut".into());
    }
    settings.shortcut = crate::keys::describe(&settings.binding);
    let old = store.settings()?;
    store.save(&settings)?;
    if settings.binding != old.binding || settings.toggle != old.toggle {
        app.state::<crate::keys::Keys>()
            .configure(settings.binding.clone(), settings.toggle);
        crate::runtime::send(&app, crate::runtime::Action::Cancel)?;
    }
    if settings.model != old.model || settings.cli != old.cli || settings.idle != old.idle {
        crate::runtime::send(&app, crate::runtime::Action::Warm)?;
    }
    crate::menu::refresh(&app);
    Ok(())
}
#[tauri::command]
pub fn replace_word(
    store: State<Store>,
    phrase: String,
    replacement: Option<String>,
) -> Result<()> {
    store.replace(&phrase, replacement.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_install_defaults() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.binding, vec![54]);
        assert!(settings.toggle && settings.paste && !settings.restore_clipboard);
    }
    #[test]
    fn failed_jobs_and_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("settings.json"),
            r#"{"toggle":true,"paste":true,"binding":[54]}"#,
        )
        .unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let settings = store.settings().unwrap();
        assert!(settings.toggle && settings.paste && !settings.restore_clipboard);
        let id = store.preserve(900, &[1, 2, 3]).unwrap();
        drop(store);
        let store = Store::open(dir.path().into()).unwrap();
        assert_eq!(store.audio(id).unwrap(), vec![1, 2, 3]);
        store.complete(id, "ok", false).unwrap();
        assert!(!store.snapshot().unwrap().history[0].4);
    }
    #[test]
    fn persists_across_reopen() {
        let dir = std::env::temp_dir().join(format!("sotto-test-{}", std::process::id()));
        let db = Store::open(dir.clone()).unwrap();
        let mut settings = db.settings().unwrap();
        settings.style = "Encoche".into();
        db.save(&settings).unwrap();
        db.replace("soto", Some("Sotto")).unwrap();
        db.replace("Soto", Some("Sotto.app")).unwrap();
        let id = db.preserve(4000, &[1, 2]).unwrap();
        db.complete(id, "Hello, world", true).unwrap();
        drop(db);
        let db = Store::open(dir.clone()).unwrap();
        let snapshot = db.snapshot().unwrap();
        assert_eq!(snapshot.settings, settings);
        assert_eq!(snapshot.words, vec![("Soto".into(), "Sotto.app".into())]);
        assert_eq!(snapshot.history[0].2, "Hello, world");
        assert_eq!(db.audio(snapshot.history[0].3).unwrap(), vec![1, 2]);
        db.replace("soto", None).unwrap();
        assert!(db.snapshot().unwrap().words.is_empty());
        drop(db);
        fs::remove_dir_all(dir).unwrap();
    }
}
