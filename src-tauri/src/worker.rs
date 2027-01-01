// Keep the native model warm across requests, outside the UI process. A
// blocked pipe, native crash or hung decoder is bounded by the same deadline.
use crate::engine::{self, Options, TranscriptionEngine};
use crossbeam_channel::{bounded, Sender};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, Command, Stdio},
    time::Duration,
};

type Reply = Result<String, String>;
struct Request {
    options: Options,
    pcm: Vec<u8>,
}
struct Process {
    child: Child,
    requests: Sender<Request>,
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
    fn transcribe(&mut self, pcm: &[f32], options: &Options) -> Reply {
        let mut raw = Vec::with_capacity(pcm.len() * 4);
        for &s in pcm {
            raw.extend_from_slice(&s.to_le_bytes());
        }
        self.requests
            .try_send(Request {
                options: options.clone(),
                pcm: raw,
            })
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
    let (requests, rx) = bounded::<Request>(1);
    let (tx, replies) = bounded(1);
    std::thread::spawn(move || loop {
        let mut line = String::new();
        if !matches!(output.read_line(&mut line), Ok(n) if n > 0) {
            break;
        }
        let Ok(result) = serde_json::from_str::<Reply>(&line) else {
            break;
        };
        if tx.send(result).is_err() {
            break;
        }
        let Ok(req) = rx.recv() else { break };
        let Ok(meta) = serde_json::to_vec(&req.options) else {
            break;
        };
        if input
            .write_all(&(meta.len() as u32).to_le_bytes())
            .and_then(|_| input.write_all(&meta))
            .and_then(|_| input.write_all(&(req.pcm.len() as u32).to_le_bytes()))
            .and_then(|_| input.write_all(&req.pcm))
            .and_then(|_| input.flush())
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
    // Run a tiny silent warmup pass while starting so GPU shaders, Metal
    // buffers, and ONNX Runtime memory arenas are hot before first dictation.
    engine.warmup();
    reply(Ok(String::new()))?;
    let mut header = [0u8; 4];
    let mut raw_buf = Vec::new();
    let mut pcm_buf = Vec::new();
    while input.read_exact(&mut header).is_ok() {
        let meta_len = u32::from_le_bytes(header) as usize;
        if meta_len > 64 * 1024 {
            break;
        }
        let mut meta = vec![0u8; meta_len];
        input.read_exact(&mut meta)?;
        let options: Options = match serde_json::from_slice(&meta) {
            Ok(o) => o,
            Err(e) => {
                reply(Err(e.to_string()))?;
                continue;
            }
        };
        if input.read_exact(&mut header).is_err() {
            break;
        }
        let pcm_bytes = u32::from_le_bytes(header) as usize;
        // Up to ~650 seconds of 16 kHz mono f32 audio (~41.6 MB).
        if pcm_bytes > 42_000_000 || pcm_bytes % 4 != 0 {
            break;
        }
        raw_buf.resize(pcm_bytes, 0);
        input.read_exact(&mut raw_buf)?;
        pcm_buf.clear();
        pcm_buf.reserve(pcm_bytes / 4);
        for chunk in raw_buf.chunks_exact(4) {
            pcm_buf.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        reply(engine.transcribe(&pcm_buf, &options))?;
    }
    Ok(())
}
