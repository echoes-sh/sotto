use crate::learn;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{Emitter, Manager, State};

type Result<T> = std::result::Result<T, String>;
pub struct Store {
    db: Mutex<Connection>,
    path: PathBuf,
    settings_cache: Mutex<Settings>,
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
    pub language: String,
    pub adapt_voice: bool,
    pub style_notes: String,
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
            language: String::new(),
            adapt_voice: true,
            style_notes: String::new(),
        }
    }
}
#[derive(Serialize)]
pub struct Snapshot {
    settings: Settings,
    pub history: Vec<(i64, i64, String, i64, bool)>,
    words: Vec<(String, String)>,
    learned: Vec<(String, i64)>,
}
fn error(e: impl ToString) -> String {
    e.to_string()
}
impl Store {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(&dir).map_err(error)?;
        let db = Connection::open(dir.join("sotto.sqlite3")).map_err(error)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA temp_store = MEMORY;
             CREATE TABLE IF NOT EXISTS history(
               id INTEGER PRIMARY KEY, created INTEGER NOT NULL DEFAULT (strftime('%s','now')),
               duration_ms INTEGER NOT NULL, transcript TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS replacements(
               phrase TEXT PRIMARY KEY COLLATE NOCASE, replacement TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS vocabulary(
               term TEXT PRIMARY KEY COLLATE NOCASE,
               display TEXT NOT NULL,
               uses INTEGER NOT NULL DEFAULT 1,
               updated INTEGER NOT NULL DEFAULT (strftime('%s','now')));",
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
        let path = dir.join("settings.json");
        let initial = if path.exists() {
            serde_json::from_slice(&fs::read(&path).map_err(error)?).map_err(error)?
        } else {
            Settings::default()
        };
        let s = Self {
            db: Mutex::new(db),
            path,
            settings_cache: Mutex::new(initial.clone()),
        };
        if !s.path.exists() {
            s.save(&initial)?;
        }
        Ok(s)
    }
    pub fn settings(&self) -> Result<Settings> {
        Ok(self.settings_cache.lock().map_err(error)?.clone())
    }
    pub fn save(&self, settings: &Settings) -> Result<()> {
        let mut cache = self.settings_cache.lock().map_err(error)?;
        self.write_settings(settings)?;
        *cache = settings.clone();
        Ok(())
    }
    fn write_settings(&self, settings: &Settings) -> Result<()> {
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, serde_json::to_vec_pretty(settings).map_err(error)?).map_err(error)?;
        fs::rename(temp, &self.path).map_err(error)
    }
    /// Atomically assign a default model only if no CLI or valid model is configured.
    pub fn set_default_model_if_missing(&self, path: &str) -> Result<bool> {
        let mut cache = self.settings_cache.lock().map_err(error)?;
        if !cache.cli.is_empty()
            || (!cache.model.is_empty() && std::path::Path::new(&cache.model).exists())
        {
            return Ok(false);
        }
        let mut next = cache.clone();
        next.model = path.to_string();
        self.write_settings(&next)?;
        *cache = next;
        Ok(true)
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
    pub fn record_complete(
        &self,
        duration_ms: i64,
        text: &str,
        audio: Option<&[u8]>,
    ) -> Result<i64> {
        let db = self.db.lock().map_err(error)?;
        db.execute(
            "INSERT INTO history(duration_ms,transcript,audio) VALUES(?1,?2,?3)",
            params![duration_ms, text, audio],
        )
        .map_err(error)?;
        Ok(db.last_insert_rowid())
    }
    pub fn complete(&self, id: i64, text: &str, keep_audio: bool) -> Result<()> {
        self.db
            .lock()
            .map_err(error)?
            .execute(
                "UPDATE history SET transcript=?1,audio=CASE WHEN ?2 THEN audio ELSE NULL END WHERE id=?3",
                params![text, keep_audio, id],
            )
            .map_err(error)?;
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
    pub fn learned(&self, limit: usize) -> Result<Vec<(String, i64)>> {
        let db = self.db.lock().map_err(error)?;
        let mut stmt = db
            .prepare("SELECT display,uses FROM vocabulary ORDER BY uses DESC, updated DESC LIMIT ?1")
            .map_err(error)?;
        let rows = stmt
            .query_map([limit as i64], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(error)?;
        rows.collect::<rusqlite::Result<_>>().map_err(error)
    }
    pub fn observe_transcript(&self, text: &str) -> Result<()> {
        let terms = learn::extract_terms(text);
        if terms.is_empty() {
            return Ok(());
        }
        let db = self.db.lock().map_err(error)?;
        for term in terms {
            db.execute(
                "INSERT INTO vocabulary(term,display,uses,updated) VALUES(?1,?2,1,strftime('%s','now'))
                 ON CONFLICT(term) DO UPDATE SET
                   display=excluded.display,
                   uses=uses+1,
                   updated=strftime('%s','now')",
                params![term.to_lowercase(), term],
            )
            .map_err(error)?;
        }
        Ok(())
    }
    pub fn edit_history(&self, id: i64, corrected: &str) -> Result<Vec<(String, String)>> {
        let corrected = corrected.trim();
        if corrected.is_empty() {
            return Err("Transcript cannot be empty".into());
        }
        let db = self.db.lock().map_err(error)?;
        let tx = db.unchecked_transaction().map_err(error)?;
        let original: String = tx
            .query_row("SELECT transcript FROM history WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .map_err(error)?;
        tx.execute(
            "UPDATE history SET transcript=?1 WHERE id=?2",
            params![corrected, id],
        )
        .map_err(error)?;
        let learned = learn::extract_corrections(&original, corrected);
        for (from, to) in &learned {
            tx.execute(
                "INSERT OR REPLACE INTO replacements VALUES(?1,?2)",
                params![from, to],
            )
            .map_err(error)?;
            tx.execute(
                "INSERT INTO vocabulary(term,display,uses,updated) VALUES(?1,?2,3,strftime('%s','now'))
                 ON CONFLICT(term) DO UPDATE SET
                   display=excluded.display,
                   uses=uses+3,
                   updated=strftime('%s','now')",
                params![to.to_lowercase(), to],
            )
            .map_err(error)?;
        }
        tx.commit().map_err(error)?;
        drop(db);
        let _ = self.observe_transcript(corrected);
        Ok(learned)
    }
    pub fn remove_learned(&self, term: &str) -> Result<()> {
        self.db
            .lock()
            .map_err(error)?
            .execute(
                "DELETE FROM vocabulary WHERE term=?1 OR display=?2",
                params![term.to_lowercase(), term],
            )
            .map_err(error)?;
        Ok(())
    }
    pub fn clear_learned(&self) -> Result<()> {
        self.db
            .lock()
            .map_err(error)?
            .execute("DELETE FROM vocabulary", [])
            .map_err(error)?;
        Ok(())
    }
    pub fn voice_prompt(&self, settings: &Settings, session_tail: &str) -> Result<String> {
        if !settings.adapt_voice {
            return Ok(learn::build_prompt("", &[], &[], &[], session_tail));
        }
        let dict_targets: Vec<String> = self
            .words()?
            .into_iter()
            .map(|(_, to)| to)
            .collect();
        let learned_terms: Vec<String> = self
            .learned(24)?
            .into_iter()
            .map(|(display, _)| display)
            .collect();
        let recent_texts: Vec<String> = self
            .recent()?
            .into_iter()
            .take(3)
            .map(|(_, text)| text)
            .collect();
        Ok(learn::build_prompt(
            &settings.style_notes,
            &dict_targets,
            &learned_terms,
            &recent_texts,
            session_tail,
        ))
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
            .prepare(
                "SELECT created,duration_ms,transcript,id,audio IS NOT NULL FROM history ORDER BY id DESC",
            )
            .map_err(error)?
            .query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .map_err(error)?
            .collect::<rusqlite::Result<_>>()
            .map_err(error)?;
        drop(db);
        let words = self.words()?;
        let learned = self.learned(40)?;
        Ok(Snapshot {
            settings: self.settings()?,
            history,
            words,
            learned,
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
#[tauri::command]
pub fn edit_history(
    app: tauri::AppHandle,
    store: State<Store>,
    id: i64,
    text: String,
) -> Result<Vec<(String, String)>> {
    let learned = store.edit_history(id, &text)?;
    let _ = app.emit("history-changed", ());
    crate::menu::refresh(&app);
    Ok(learned)
}
#[tauri::command]
pub fn remove_learned(store: State<Store>, term: String) -> Result<()> {
    store.remove_learned(&term)
}
#[tauri::command]
pub fn clear_learned(store: State<Store>) -> Result<()> {
    store.clear_learned()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_install_defaults() {
        let settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.binding, vec![54]);
        assert!(settings.toggle && settings.paste && !settings.restore_clipboard);
        assert!(settings.adapt_voice && settings.language.is_empty());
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
    fn edit_learns_corrections_and_builds_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().into()).unwrap();
        let id = store
            .record_complete(2000, "Let's load the mobile fast in soto.", None)
            .unwrap();
        let learned = store
            .edit_history(id, "Let's load the model fast in Sotto.")
            .unwrap();
        assert!(learned.contains(&("mobile".into(), "model".into())));
        assert!(learned.contains(&("soto".into(), "Sotto".into())));
        let prompt = store.voice_prompt(&store.settings().unwrap(), "").unwrap();
        assert!(prompt.contains("Sotto"));
        assert!(prompt.contains("model"));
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
