// Keep the native model warm across requests, outside the UI process. A
// blocked pipe, native crash or hung decoder is bounded by the same deadline.
use crate::engine::{self, TranscriptionEngine};
use crossbeam_channel::{bounded, Sender};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    time::Duration,
};

type Reply = Result<String, String>;
struct Process {
    child: Child,
    requests: Sender<Vec<u8>>,
    replies: crossbeam_channel::Receiver<Reply>,
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Process {
    fn receive(&self, seconds: u64) -> Reply {
        self.replies
            .recv_timeout(Duration::from_secs(seconds))
            .map_err(|e| {
                format!("Local model stopped responding ({e}). Check the model and retry.")
            })?
    }
}
impl TranscriptionEngine for Process {
    fn transcribe(&mut self, pcm: &[f32]) -> Reply {
        self.requests
            .try_send(engine::encode(pcm)?)
            .map_err(|_| "Local engine stopped")?;
        self.receive(120)
    }
}
pub fn start(model: &str, cli: &str) -> Result<Box<dyn TranscriptionEngine>, String> {
    if !cli.is_empty() {
        return engine::load(model, cli);
    }
    let mut child = Command::new(std::env::current_exe().map_err(|e| e.to_string())?)
        .args(["--inference-worker", model])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let (requests, rx) = bounded::<Vec<u8>>(1);
    let (tx, replies) = bounded(1);
    std::thread::spawn(move || loop {
        let mut line = String::new();
        if !matches!(output.read_line(&mut line),Ok(n) if n>0) {
            break;
        }
        let Ok(result) = serde_json::from_str::<Reply>(&line) else {
            break;
        };
        if tx.send(result).is_err() {
            break;
        }
        let Ok(bytes) = rx.recv() else { break };
        if input
            .write_all(&(bytes.len() as u32).to_le_bytes())
            .and_then(|_| input.write_all(&bytes))
            .is_err()
        {
            break;
        }
    });
    let process = Process {
        child,
        requests,
        replies,
    };
    process.receive(60)?;
    Ok(Box::new(process))
}
pub fn serve(model: &str) -> io::Result<()> {
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut reply = |result: Reply| -> io::Result<()> {
        serde_json::to_writer(&mut output, &result)?;
        output.write_all(b"\n")?;
        output.flush()
    };
    let mut engine = match engine::load(model, "") {
        Ok(e) => e,
        Err(e) => return reply(Err(e)),
    };
    reply(Ok(String::new()))?;
    let mut header = [0; 4];
    while input.read_exact(&mut header).is_ok() {
        let size = u32::from_le_bytes(header) as usize;
        if size > 21_000_000 {
            break;
        }
        let mut bytes = vec![0; size];
        input.read_exact(&mut bytes)?;
        reply(engine::decode(&bytes).and_then(|pcm| engine.transcribe(&pcm)))?;
    }
    Ok(())
}
