use crate::{
    audio::Capture,
    engine::{self, Options, TranscriptionEngine},
    keys::Keys,
    panel::{self, Stage},
    store::{Settings, Store},
};
use crossbeam_channel::{bounded, unbounded, Receiver, RecvTimeoutError, Sender};
use std::{
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager};

pub enum Action {
    Start,
    Stop,
    Cancel,
    Interrupt,
    Toggle,
    Binding(Vec<u16>),
    Warm,
    Retry(i64),
    Finished(Result<(), String>),
    InstallWhenIdle(Box<dyn FnOnce(bool) + Send>),
}
struct Control(Sender<Action>);
pub fn send(app: &AppHandle, action: Action) -> Result<(), String> {
    app.state::<Control>()
        .0
        .send(action)
        .map_err(|_| "Audio worker stopped".into())
}

#[tauri::command]
pub fn dictate(app: AppHandle, cancel: bool) -> Result<(), String> {
    send(
        &app,
        if cancel {
            Action::Cancel
        } else {
            Action::Toggle
        },
    )
}
#[tauri::command]
pub fn transcribe(app: AppHandle, id: i64) -> Result<(), String> {
    send(&app, Action::Retry(id))
}
#[tauri::command]
pub fn clip(store: tauri::State<Store>, id: i64) -> Result<tauri::ipc::Response, String> {
    Ok(tauri::ipc::Response::new(store.audio(id)?))
}
#[tauri::command]
pub fn tap_ready(keys: tauri::State<Keys>) -> bool {
    keys.ready.load(Ordering::Acquire)
}

enum Job {
    Warm,
    Discard(u64),
    Chunk {
        session_id: u64,
        pcm: Vec<f32>,
    },
    Speech {
        session_id: u64,
        full_pcm: Vec<f32>,
        tail_pcm: Vec<f32>,
        target: Option<i32>,
    },
    Retry(i64),
}

fn has_speech(pcm: &[f32]) -> bool {
    pcm.len() >= 2666 && pcm.iter().any(|v| v.abs() >= 0.0001)
}

struct Worker {
    dictionary: crate::cleanup::Dictionary,
    current: (String, String),
    engine: Option<Box<dyn TranscriptionEngine>>,
    chunks_session: u64,
    chunks: Vec<String>,
    chunks_failed: bool,
}
impl Worker {
    fn prepare(&mut self, s: &Settings) -> Result<(), String> {
        let id = (s.model.clone(), s.cli.clone());
        if self.engine.is_none() || self.current != id {
            self.engine = None;
            self.engine = Some(crate::worker::start(&s.model, &s.cli)?);
            self.current = id;
        }
        Ok(())
    }
    fn options(&self, store: &Store, s: &Settings, session_tail: &str) -> Result<Options, String> {
        Ok(Options {
            language: s.language.clone(),
            prompt: store.voice_prompt(s, session_tail)?,
        })
    }
    fn decode_pcm(&mut self, pcm: &[f32], options: &Options) -> Result<String, String> {
        let result = self.engine.as_mut().unwrap().transcribe(pcm, options);
        if result.is_err() {
            self.engine = None;
        }
        result
    }
    fn run(&mut self, app: &AppHandle, s: &Settings, job: Job) -> Result<(), String> {
        let store = app.state::<Store>();
        match job {
            Job::Warm => self.prepare(s),
            Job::Discard(sid) => {
                if self.chunks_session == sid {
                    self.chunks.clear();
                    self.chunks_failed = false;
                }
                Ok(())
            }
            Job::Chunk { session_id, pcm } => {
                if self.chunks_session != session_id {
                    self.chunks_session = session_id;
                    self.chunks.clear();
                    self.chunks_failed = false;
                }
                if self.chunks_failed || !has_speech(&pcm) {
                    return Ok(());
                }
                let decode = (|| -> Result<String, String> {
                    self.prepare(s)?;
                    let tail_ctx = self.chunks.join(" ");
                    let opts = self.options(&store, s, &tail_ctx)?;
                    self.decode_pcm(&pcm, &opts)
                })();
                match decode {
                    Ok(text) => {
                        let trimmed = text.trim();
                        if !trimmed.is_empty() {
                            self.chunks.push(trimmed.to_string());
                        }
                        Ok(())
                    }
                    Err(e) => {
                        // Mark session chunks failed so Job::Speech falls back to decoding
                        // full_pcm cleanly instead of delivering a truncated transcript.
                        self.chunks.clear();
                        self.chunks_failed = true;
                        Err(e)
                    }
                }
            }
            Job::Speech {
                session_id,
                full_pcm,
                tail_pcm,
                target,
            } => {
                let fallback_full = self.chunks_session == session_id && self.chunks_failed;
                let mut parts = if self.chunks_session == session_id && !self.chunks_failed {
                    std::mem::take(&mut self.chunks)
                } else {
                    self.chunks.clear();
                    Vec::new()
                };
                self.chunks_failed = false;
                let decode_slice: &[f32] = if fallback_full {
                    &full_pcm
                } else {
                    &tail_pcm
                };
                let duration_ms = (full_pcm.len() / 16) as i64;
                let save_on_failure = |store: &Store, pcm: &[f32]| {
                    if let Ok(wav) = engine::encode(pcm) {
                        let _ = store.preserve(duration_ms, &wav);
                    }
                };
                if parts.is_empty() && !has_speech(decode_slice) {
                    save_on_failure(&store, &full_pcm);
                    return Err("No speech detected. Recording saved.".into());
                }
                if has_speech(decode_slice) {
                    if let Err(e) = self.prepare(s) {
                        save_on_failure(&store, &full_pcm);
                        return Err(e);
                    }
                    let tail_ctx = parts.join(" ");
                    let opts = self.options(&store, s, &tail_ctx)?;
                    match self.decode_pcm(decode_slice, &opts) {
                        Ok(t) => {
                            let trimmed = t.trim();
                            if !trimmed.is_empty() {
                                parts.push(trimmed.to_string());
                            }
                        }
                        Err(e) => {
                            save_on_failure(&store, &full_pcm);
                            return Err(e);
                        }
                    }
                }
                let raw = parts.join(" ");
                let text = self.dictionary.clean(&raw, store.words()?)?;
                if text.is_empty() {
                    save_on_failure(&store, &full_pcm);
                    return Err("No speech detected. Recording saved.".into());
                }
                // Paste first so the user sees text immediately; persist & learn right after.
                crate::paste::deliver(
                    app,
                    text.clone(),
                    target.filter(|_| s.paste),
                    s.restore_clipboard,
                );
                let audio = if s.keep_audio {
                    Some(engine::encode(&full_pcm)?)
                } else {
                    None
                };
                store.record_complete(duration_ms, &text, audio.as_deref())?;
                if s.adapt_voice {
                    let _ = store.observe_transcript(&text);
                }
                Ok(())
            }
            Job::Retry(id) => {
                let pcm = engine::decode(&store.audio(id)?)?;
                if !has_speech(&pcm) {
                    return Err("No speech detected. Recording saved.".into());
                }
                self.prepare(s)?;
                let opts = self.options(&store, s, "")?;
                let raw = self.decode_pcm(&pcm, &opts)?;
                let text = self.dictionary.clean(&raw, store.words()?)?;
                if text.is_empty() {
                    return Err("No speech detected. Recording saved.".into());
                }
                store.complete(id, &text, true)?;
                if s.adapt_voice {
                    let _ = store.observe_transcript(&text);
                }
                crate::paste::deliver(app, text, None, s.restore_clipboard);
                Ok(())
            }
        }
    }
}
fn inference(app: AppHandle, jobs: Receiver<Job>) {
    let mut worker = Worker {
        dictionary: Default::default(),
        engine: None,
        current: Default::default(),
        chunks_session: 0,
        chunks: Vec::new(),
        chunks_failed: false,
    };
    let mut idle = 0;
    loop {
        let job = if idle == 0 || worker.engine.is_none() {
            match jobs.recv() {
                Ok(v) => v,
                Err(_) => return,
            }
        } else {
            match jobs.recv_timeout(Duration::from_secs(idle)) {
                Ok(v) => v,
                Err(RecvTimeoutError::Timeout) => {
                    worker.engine = None;
                    continue;
                }
                Err(_) => return,
            }
        };
        let background = matches!(job, Job::Warm | Job::Chunk { .. } | Job::Discard(_));
        let warm = matches!(job, Job::Warm);
        let chunk_session = match &job {
            Job::Chunk { session_id, .. } => Some(*session_id),
            _ => None,
        };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.state::<Store>().settings().and_then(|s| {
                idle = s.idle.saturating_mul(60);
                worker.run(&app, &s, job)
            })
        }))
        .unwrap_or_else(|_| {
            worker.engine = None;
            worker.chunks.clear();
            if let Some(sid) = chunk_session {
                worker.chunks_session = sid;
                worker.chunks_failed = true;
            }
            Err("Engine stopped. Retry from History.".into())
        });
        if !background {
            history_changed(&app);
            let _ = send(&app, Action::Finished(result));
        } else if warm {
            if let Err(e) = result {
                let _ = app.emit("storage-error", e);
            }
        }
    }
}

fn history_changed(app: &AppHandle) {
    let _ = app.emit("history-changed", ());
    crate::menu::refresh(app);
}
fn preserve(app: &AppHandle, recording: Capture) -> Result<i64, String> {
    let pcm = recording.finish()?;
    app.state::<Store>()
        .preserve((pcm.len() / 16) as i64, &engine::encode(&pcm)?)
}

struct Session {
    capture: Option<Capture>,
    jobs: Sender<Job>,
    pending: usize,
    hide: Option<Instant>,
    notch: bool,
    target: Option<i32>,
    session_id: u64,
    cli_mode: bool,
}
impl Session {
    fn show(&mut self, app: &AppHandle, stage: Stage) {
        self.hide = match stage {
            Stage::Done => Some(Instant::now() + Duration::from_millis(650)),
            Stage::Error => Some(Instant::now() + Duration::from_millis(1800)),
            _ => None,
        };
        let notch = self.notch;
        let _ = app.run_on_main_thread(move || {
            panel::show(objc2::MainThreadMarker::new().unwrap(), stage, notch)
        });
        let _ = app.emit("stage", format!("{stage:?}"));
        app.state::<Keys>()
            .active
            .store(stage == Stage::Listening, Ordering::Release);
    }
    fn queue(&mut self, app: &AppHandle, job: Job) -> Result<(), String> {
        if let Err(err) = self.jobs.try_send(job) {
            // Never drop captured audio when the inference queue is saturated.
            if let Job::Speech { full_pcm, .. } = err.into_inner() {
                if let Ok(wav) = engine::encode(&full_pcm) {
                    let _ = app
                        .state::<Store>()
                        .preserve((full_pcm.len() / 16) as i64, &wav);
                }
            }
            return Err("Transcription queue is full. Recording saved to History.".into());
        }
        self.pending += 1;
        if self.capture.is_none() {
            self.show(app, Stage::Transcribing)
        }
        Ok(())
    }
    fn handle(&mut self, app: &AppHandle, action: Action) -> Result<(), String> {
        match action {
            // Serialize bundle replacement with shortcuts and queued transcriptions.
            Action::InstallWhenIdle(install) => {
                install(self.capture.is_none() && self.pending == 0)
            }
            Action::Warm => {
                let _ = self.jobs.try_send(Job::Warm);
            }
            Action::Binding(keys) => {
                let _ = app.emit("shortcut", (crate::keys::describe(&keys), keys));
            }
            Action::Toggle => {
                return self.handle(
                    app,
                    if self.capture.is_some() {
                        Action::Stop
                    } else {
                        Action::Start
                    },
                )
            }
            Action::Start if self.capture.is_none() => {
                let s = app.state::<Store>().settings()?;
                self.notch = s.style == "Encoche";
                self.cli_mode = !s.cli.is_empty();
                if s.model.is_empty() && s.cli.is_empty() {
                    return Err("Select a model first".into());
                }
                if matches!(
                    crate::permissions::permissions().microphone,
                    "Denied" | "Restricted"
                ) {
                    return Err("Enable Microphone access in Settings".into());
                }
                self.session_id = self.session_id.wrapping_add(1);
                self.target = crate::paste::front();
                self.capture = Some(Capture::start(&s.microphone));
                self.show(app, Stage::Listening);
            }
            Action::Interrupt if self.capture.is_some() => {
                let _ = self.jobs.try_send(Job::Discard(self.session_id));
                return Err("Recording interrupted. Check History for captured audio.".into());
            }
            Action::Stop => {
                if let Some(recording) = self.capture.take() {
                    let (full_pcm, tail_pcm, _) = recording.finish_split()?;
                    let target = self.target.take();
                    self.queue(
                        app,
                        Job::Speech {
                            session_id: self.session_id,
                            full_pcm,
                            tail_pcm,
                            target,
                        },
                    )?;
                }
            }
            Action::Retry(id) => {
                if self.capture.is_none() {
                    self.notch = app.state::<Store>().settings()?.style == "Encoche";
                }
                self.queue(app, Job::Retry(id))?;
            }
            Action::Finished(result) => {
                self.pending = self.pending.saturating_sub(1);
                if let Err(e) = result {
                    let _ = app.emit("storage-error", e);
                    if self.capture.is_none() && self.pending == 0 {
                        self.show(app, Stage::Error)
                    }
                } else if self.capture.is_none() && self.pending == 0 {
                    self.show(app, Stage::Done)
                }
            }
            Action::Cancel => {
                self.capture = None;
                let _ = self.jobs.try_send(Job::Discard(self.session_id));
                self.show(
                    app,
                    if self.pending == 0 {
                        Stage::Hidden
                    } else {
                        Stage::Transcribing
                    },
                );
            }
            _ => {}
        }
        Ok(())
    }
    fn tick(&mut self, app: &AppHandle) -> Result<(), String> {
        if self.hide.is_some_and(|t| Instant::now() >= t) {
            self.show(app, Stage::Hidden)
        }
        if let Some(capture) = self.capture.as_mut() {
            let rms = capture.poll()?;
            let _ = app.run_on_main_thread(move || panel::level(rms));
            // Transcribe completed phrases while the user is still speaking.
            if !self.cli_mode && !self.jobs.is_full() {
                if let Some(chunk) = capture.take_chunk() {
                    let _ = self.jobs.try_send(Job::Chunk {
                        session_id: self.session_id,
                        pcm: chunk,
                    });
                }
            }
        }
        Ok(())
    }
}
pub fn start(app: &AppHandle, s: &Settings) {
    let (tx, rx) = unbounded();
    let (jobs, receiver) = bounded(16);
    app.manage(Control(tx.clone()));
    let keys = Keys::default();
    keys.configure(s.binding.clone(), s.toggle);
    app.manage(keys.clone());
    keys.launch(app.clone(), tx);
    let handle = app.clone();
    thread::spawn(move || inference(handle, receiver));
    if !s.model.is_empty() || !s.cli.is_empty() {
        let _ = jobs.send(Job::Warm);
    }
    let handle = app.clone();
    thread::spawn(move || {
        let mut session = Session {
            capture: None,
            jobs,
            pending: 0,
            hide: None,
            notch: false,
            target: None,
            session_id: 0,
            cli_mode: false,
        };
        loop {
            let wait = if session.capture.is_some() {
                Duration::from_millis(24)
            } else {
                session
                    .hide
                    .map(|d| d.saturating_duration_since(Instant::now()))
                    .unwrap_or(Duration::from_secs(3600))
            };
            let result = match rx.recv_timeout(wait) {
                Ok(action) => session.handle(&handle, action),
                Err(RecvTimeoutError::Timeout) => session.tick(&handle),
                Err(_) => return,
            };
            if let Err(e) = result {
                if let Some(recording) = session.capture.take() {
                    if let Err(problem) = preserve(&handle, recording) {
                        let _ = handle.emit("storage-error", problem);
                    }
                }
                history_changed(&handle);
                session.show(&handle, Stage::Error);
                let _ = handle.emit("storage-error", e);
            }
        }
    });
}
