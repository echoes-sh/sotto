use crate::{
    audio::Capture,
    engine::{self, TranscriptionEngine},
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
    Speech(i64, Option<i32>),
    Retry(i64),
}
struct Worker {
    dictionary: crate::cleanup::Dictionary,
    current: (String, String),
    engine: Option<Box<dyn TranscriptionEngine>>,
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
    fn run(&mut self, app: &AppHandle, s: &Settings, job: Job) -> Result<(), String> {
        let store = app.state::<Store>();
        let (id, target, keep) = match job {
            Job::Warm => return self.prepare(s),
            Job::Speech(id, target) => (id, target, s.keep_audio),
            Job::Retry(id) => (id, None, true),
        };
        let pcm = engine::decode(&store.audio(id)?)?;
        if pcm.len() < 2666 || pcm.iter().all(|v| v.abs() < 0.0001) {
            return Err("No speech detected. Recording saved.".into());
        }
        self.prepare(s)?;
        let result = self.engine.as_mut().unwrap().transcribe(&pcm);
        if result.is_err() {
            self.engine = None;
        }
        let text = self.dictionary.clean(&result?, store.words()?)?;
        if text.is_empty() {
            return Err("No speech detected. Recording saved.".into());
        }
        store.complete(id, &text, keep)?;
        crate::paste::deliver(app, text, target.filter(|_| s.paste), s.restore_clipboard);
        Ok(())
    }
}
fn inference(app: AppHandle, jobs: Receiver<Job>) {
    let mut worker = Worker {
        dictionary: Default::default(),
        engine: None,
        current: Default::default(),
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
        let warm = matches!(job, Job::Warm);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            app.state::<Store>().settings().and_then(|s| {
                idle = s.idle.saturating_mul(60);
                worker.run(&app, &s, job)
            })
        }))
        .unwrap_or_else(|_| {
            worker.engine = None;
            Err("Engine stopped. Retry from History.".into())
        });
        if !warm {
            history_changed(&app);
            let _ = send(&app, Action::Finished(result));
        } else if let Err(e) = result {
            let _ = app.emit("storage-error", e);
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
        self.jobs
            .try_send(job)
            .map_err(|_| "Transcription queue is full")?;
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
                if s.model.is_empty() && s.cli.is_empty() {
                    return Err("Select a model first".into());
                }
                if matches!(
                    crate::permissions::permissions().microphone,
                    "Denied" | "Restricted"
                ) {
                    return Err("Enable Microphone access in Settings".into());
                }
                self.target = crate::paste::front();
                self.capture = Some(Capture::start(&s.microphone));
                self.show(app, Stage::Listening);
            }
            Action::Interrupt if self.capture.is_some() => {
                return Err("Recording interrupted. Check History for captured audio.".into())
            }
            Action::Stop => {
                if let Some(recording) = self.capture.take() {
                    let id = preserve(app, recording)?;
                    let target = self.target.take();
                    self.queue(app, Job::Speech(id, target))?;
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
        }
        Ok(())
    }
}
pub fn start(app: &AppHandle, s: &Settings) {
    let (tx, rx) = unbounded();
    let (jobs, receiver) = bounded(5);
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
