use serde::{Deserialize, Serialize};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;
use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Options {
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub prompt: String,
}

pub trait TranscriptionEngine {
    fn transcribe(&mut self, pcm: &[f32], options: &Options) -> Result<String, String>;
    fn warmup(&mut self) {}
}

/// Detect Apple Silicon performance cores so inference never stalls on slow
/// efficiency cores during thread-pool barriers.
pub fn perf_cores() -> i32 {
    #[cfg(target_os = "macos")]
    {
        extern "C" {
            fn sysctlbyname(
                name: *const std::ffi::c_char,
                oldp: *mut std::ffi::c_void,
                oldlenp: *mut usize,
                newp: *const std::ffi::c_void,
                newlen: usize,
            ) -> i32;
        }
        let mut count: i32 = 0;
        let mut size = std::mem::size_of::<i32>();
        let ok = unsafe {
            sysctlbyname(
                c"hw.perflevel0.physicalcpu".as_ptr(),
                (&mut count as *mut i32).cast(),
                &mut size,
                std::ptr::null(),
                0,
            ) == 0
        };
        if ok && count > 0 {
            return count.clamp(2, 8);
        }
    }
    std::thread::available_parallelism()
        .map(|n| (n.get() as i32).clamp(2, 8))
        .unwrap_or(4)
}

/// Hint macOS to prefetch model files sequentially into the unified buffer cache
/// so mmap/read hits NVMe sequential throughput instead of scattered 4 KB faults.
pub fn prefetch_path(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::io::AsRawFd;
        const F_RDAHEAD: i32 = 45;
        const F_RDADVISE: i32 = 44;
        #[repr(C)]
        struct Radvisory {
            ra_offset: i64,
            ra_count: i32,
        }
        extern "C" {
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
        }
        let advise_file = |p: &Path| {
            let Ok(file) = std::fs::File::open(p) else {
                return;
            };
            let Ok(meta) = file.metadata() else {
                return;
            };
            let len = meta.len();
            if len == 0 {
                return;
            }
            let fd = file.as_raw_fd();
            unsafe {
                fcntl(fd, F_RDAHEAD, 1i32);
                // Advise kernel in 64 MB asynchronous chunks to avoid blocking.
                let mut offset: u64 = 0;
                while offset < len {
                    let chunk = (len - offset).min(64 * 1024 * 1024) as i32;
                    let adv = Radvisory {
                        ra_offset: offset as i64,
                        ra_count: chunk,
                    };
                    fcntl(fd, F_RDADVISE, &adv);
                    offset += chunk as u64;
                }
            }
        };
        if path.is_dir() {
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.extension().is_some_and(|e| e == "onnx") {
                        advise_file(&p);
                    }
                }
            }
        } else if path.is_file() {
            advise_file(path);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

/// Trim leading and trailing dead air while keeping generous consonant padding
/// (160 ms lead-in, 220 ms tail) so plosives and endings are never clipped.
pub fn trim_silence(pcm: &[f32]) -> &[f32] {
    const FRAME: usize = 160; // 10 ms at 16 kHz
    const THRESHOLD: f32 = 0.005;
    const LEAD_PAD: usize = 2560; // 160 ms
    const TAIL_PAD: usize = 3520; // 220 ms

    if pcm.len() <= LEAD_PAD + TAIL_PAD {
        return pcm;
    }
    let frame_active = |frame: &[f32]| -> bool {
        let mut energy = 0.0f32;
        for &s in frame {
            energy += s * s;
        }
        (energy / frame.len() as f32).sqrt() >= THRESHOLD
    };
    let n_frames = pcm.len() / FRAME;
    let first = (0..n_frames).find(|&i| frame_active(&pcm[i * FRAME..(i + 1) * FRAME]));
    let Some(first) = first else {
        return pcm;
    };
    let last = (0..n_frames)
        .rev()
        .find(|&i| frame_active(&pcm[i * FRAME..(i + 1) * FRAME]))
        .unwrap_or(first);
    let start = (first * FRAME).saturating_sub(LEAD_PAD);
    let end = ((last + 1) * FRAME + TAIL_PAD).min(pcm.len());
    if end <= start {
        pcm
    } else {
        &pcm[start..end]
    }
}

fn component(dir: &Path, name: &str) -> Option<String> {
    [format!("{name}.int8.onnx"), format!("{name}.onnx")]
        .into_iter()
        .map(|n| dir.join(n))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into())
}
pub fn parakeet_dir(dir: &Path) -> bool {
    dir.join("tokens.txt").is_file()
        && ["encoder", "decoder", "joiner"]
            .iter()
            .all(|n| component(dir, n).is_some())
}

struct Parakeet(OfflineRecognizer);
impl Parakeet {
    fn load(dir: &Path) -> Result<Self, String> {
        if !parakeet_dir(dir) {
            return Err("Incomplete Parakeet transducer".into());
        }
        prefetch_path(dir);
        let mut cfg = OfflineRecognizerConfig::default();
        cfg.model_config.transducer = OfflineTransducerModelConfig {
            encoder: component(dir, "encoder"),
            decoder: component(dir, "decoder"),
            joiner: component(dir, "joiner"),
        };
        cfg.model_config.tokens = Some(dir.join("tokens.txt").to_string_lossy().into());
        cfg.model_config.model_type = Some("nemo_transducer".into());
        cfg.model_config.num_threads = perf_cores().min(6);
        cfg.decoding_method = Some("greedy_search".into());
        OfflineRecognizer::create(&cfg)
            .map(Self)
            .ok_or("Could not load Parakeet ONNX".into())
    }
}
impl TranscriptionEngine for Parakeet {
    fn warmup(&mut self) {
        let stream = self.0.create_stream();
        stream.accept_waveform(16000, &[0.0; 4000]);
        self.0.decode(&stream);
    }
    fn transcribe(&mut self, pcm: &[f32], _options: &Options) -> Result<String, String> {
        let pcm = trim_silence(pcm);
        // Attention memory grows quadratically with duration. Split long takes
        // at low-energy boundaries and batch-decode all chunks in one pass.
        let mut remaining = pcm;
        let mut slices = Vec::new();
        while !remaining.is_empty() {
            let end = if remaining.len() > 30 * 16000 {
                let base = 24 * 16000;
                let silence = remaining[base..29 * 16000]
                    .as_chunks::<800>()
                    .0
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, chunk)| {
                        (chunk.iter().map(|x| x * x).sum::<f32>() * 1e8) as u64
                    })
                    .map_or(0, |(index, _)| index);
                base + silence * 800 + 400
            } else {
                remaining.len()
            };
            slices.push(&remaining[..end]);
            remaining = &remaining[end..];
        }
        if slices.len() == 1 {
            let stream = self.0.create_stream();
            stream.accept_waveform(16000, slices[0]);
            self.0.decode(&stream);
            return stream
                .get_result()
                .map(|r| r.text)
                .ok_or("Parakeet decode failed".into());
        }
        let mut parts = Vec::with_capacity(slices.len());
        for batch in slices.chunks(4) {
            let streams: Vec<_> = batch
                .iter()
                .map(|slice| {
                    let stream = self.0.create_stream();
                    stream.accept_waveform(16000, slice);
                    stream
                })
                .collect();
            let refs: Vec<_> = streams.iter().collect();
            self.0.decode_multiple_streams(&refs);
            for stream in streams {
                let result = stream.get_result().ok_or("Parakeet decode failed")?;
                parts.push(result.text);
            }
        }
        Ok(parts.join(" "))
    }
}

struct Metal {
    _ctx: WhisperContext,
    state: WhisperState,
    threads: i32,
}
impl Metal {
    fn load(path: &str) -> Result<Self, String> {
        prefetch_path(Path::new(path));
        let mut params = WhisperContextParameters::default();
        params.use_gpu(true);
        params.flash_attn(true);
        let ctx = WhisperContext::new_with_params(path, params).map_err(|e| e.to_string())?;
        let state = ctx.create_state().map_err(|e| e.to_string())?;
        Ok(Self {
            _ctx: ctx,
            state,
            threads: perf_cores(),
        })
    }
    fn run(&mut self, pcm: &[f32], options: &Options, audio_ctx: i32) -> Result<String, String> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_no_timestamps(true);
        params.set_no_context(true);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_temperature_inc(0.0);
        params.set_n_threads(self.threads);
        if audio_ctx > 0 {
            params.set_audio_ctx(audio_ctx);
        }
        let lang = options.language.trim();
        if lang.is_empty() || lang.eq_ignore_ascii_case("auto") {
            params.set_language(None);
        } else {
            params.set_language(Some(lang));
        }
        let prompt = options.prompt.trim();
        if !prompt.is_empty() {
            params.set_initial_prompt(prompt);
        }
        self.state.full(params, pcm).map_err(|e| e.to_string())?;
        Ok(self.state.as_iter().map(|seg| seg.to_string()).collect())
    }
}
impl TranscriptionEngine for Metal {
    fn warmup(&mut self) {
        // Trigger Metal compute pipeline & residency-set warmup on a tiny clip.
        let silent = [0.0f32; 4000];
        let _ = self.run(
            &silent,
            &Options {
                language: "en".into(),
                prompt: String::new(),
            },
            128,
        );
    }
    fn transcribe(&mut self, pcm: &[f32], options: &Options) -> Result<String, String> {
        let pcm = trim_silence(pcm);
        let audio_ctx = if pcm.len() < 22 * 16000 {
            let secs = pcm.len() as f32 / 16000.0;
            let raw = ((secs + 3.0) * 50.0).ceil() as i32;
            (((raw + 63) / 64) * 64).clamp(512, 1500)
        } else {
            0
        };
        self.run(pcm, options, audio_ctx)
    }
}

// Explicitly selected local executables only. Never invoke a shell.
struct Cli {
    binary: PathBuf,
    model: PathBuf,
}
impl TranscriptionEngine for Cli {
    fn transcribe(&mut self, pcm: &[f32], options: &Options) -> Result<String, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let wav = dir.path().join("audio.wav");
        std::fs::write(&wav, encode(trim_silence(pcm))?).map_err(|e| e.to_string())?;
        let output = dir.path().join("output");
        let mut command = Command::new(&self.binary);
        if !self.model.as_os_str().is_empty() {
            command.arg("-m").arg(&self.model);
        }
        if !options.language.is_empty() && !options.language.eq_ignore_ascii_case("auto") {
            command.arg("-l").arg(&options.language);
        }
        let mut child = command
            .arg("-f")
            .arg(wav)
            .arg("-nt")
            .stdin(Stdio::null())
            .stdout(std::fs::File::create(&output).map_err(|e| e.to_string())?)
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        match child.wait_timeout(Duration::from_secs(120)) {
            Ok(Some(s)) if s.success() => {}
            Ok(Some(s)) => return Err(format!("Local engine exited with {s}")),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Local engine timeout".into());
            }
        }
        let mut text = String::new();
        std::fs::File::open(output)
            .and_then(|f| f.take(1024 * 1024).read_to_string(&mut text))
            .map_err(|e| e.to_string())?;
        Ok(text)
    }
}

pub fn load(path: &str, cli: &str) -> Result<Box<dyn TranscriptionEngine>, String> {
    let model = PathBuf::from(path);
    if !cli.is_empty() {
        if !Path::new(cli).is_absolute() || !Path::new(cli).is_file() {
            return Err("Choose an absolute local CLI path".into());
        }
        return Ok(Box::new(Cli {
            binary: cli.into(),
            model,
        }));
    }
    if model.is_dir() {
        return Ok(Box::new(Parakeet::load(&model)?));
    }
    if !ggml(&model) {
        return Err("Choose a compatible local model in Models".into());
    }
    Metal::load(path).map(|m| Box::new(m) as Box<dyn TranscriptionEngine>)
}
pub fn ggml(path: &Path) -> bool {
    let mut header = [0; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && &header == b"lmgg"
}
pub fn encode(samples: &[f32]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(samples.len() * 2 + 44);
    let mut w = hound::WavWriter::new(
        std::io::Cursor::new(&mut bytes),
        hound::WavSpec {
            channels: 1,
            sample_rate: 16000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .map_err(|e| e.to_string())?;
    for &s in samples {
        w.write_sample((s.clamp(-1., 1.) * 32767.) as i16)
            .map_err(|e| e.to_string())?;
    }
    w.finalize().map_err(|e| e.to_string())?;
    Ok(bytes)
}
pub fn decode(bytes: &[u8]) -> Result<Vec<f32>, String> {
    let mut wav = hound::WavReader::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    if wav.spec().channels != 1 || wav.spec().sample_rate != 16000 {
        return Err("Expected mono 16 kHz audio".into());
    }
    wav.samples::<i16>()
        .map(|s| s.map(|i| i as f32 / 32768.).map_err(|e| e.to_string()))
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trims_leading_and_trailing_silence() {
        let mut pcm = vec![0.0f32; 16000]; // 1s silence
        pcm.extend(vec![0.1f32; 8000]); // 0.5s speech
        pcm.extend(vec![0.0f32; 16000]); // 1s silence
        let trimmed = trim_silence(&pcm);
        assert!(trimmed.len() < pcm.len() / 2);
        assert!(trimmed.len() >= 8000 + 2560 + 3520);
    }
    #[test]
    #[ignore = "requires local model and 16 kHz speech sample"]
    fn local_decode() {
        let model = std::env::var("SOTTO_MODEL").unwrap();
        let wav = std::fs::read(std::env::var("SOTTO_WAV").unwrap()).unwrap();
        let pcm = decode(&wav).unwrap();
        let load_start = std::time::Instant::now();
        let mut engine = load(&model, "").unwrap();
        eprintln!("load: {:?}", load_start.elapsed());
        let warm_start = std::time::Instant::now();
        engine.warmup();
        eprintln!("warmup: {:?}", warm_start.elapsed());
        let opts = Options {
            language: std::env::var("SOTTO_LANG").unwrap_or_default(),
            prompt: String::new(),
        };
        for i in 0..3 {
            let start = std::time::Instant::now();
            let text = engine.transcribe(&pcm, &opts).unwrap();
            eprintln!("run {i}: {:?} for {} ms: {text}", start.elapsed(), pcm.len() / 16);
            assert!(!text.trim().is_empty());
        }
    }
}
