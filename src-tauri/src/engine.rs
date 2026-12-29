use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};
use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

pub trait TranscriptionEngine {
    fn transcribe(&mut self, pcm: &[f32]) -> Result<String, String>;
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
        let mut cfg = OfflineRecognizerConfig::default();
        cfg.model_config.transducer = OfflineTransducerModelConfig {
            encoder: component(dir, "encoder"),
            decoder: component(dir, "decoder"),
            joiner: component(dir, "joiner"),
        };
        cfg.model_config.tokens = Some(dir.join("tokens.txt").to_string_lossy().into());
        cfg.model_config.model_type = Some("nemo_transducer".into());
        cfg.model_config.num_threads = 4;
        OfflineRecognizer::create(&cfg)
            .map(Self)
            .ok_or("Could not load Parakeet ONNX".into())
    }
}
impl TranscriptionEngine for Parakeet {
    fn transcribe(&mut self, pcm: &[f32]) -> Result<String, String> {
        // Attention memory grows with duration. Split long takes at low-energy
        // boundaries and leave ordinary dictations in one pass.
        let mut remaining = pcm;
        let mut parts = Vec::new();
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
            let stream = self.0.create_stream();
            stream.accept_waveform(16000, &remaining[..end]);
            self.0.decode(&stream);
            let result = stream.get_result().ok_or("Parakeet decode failed")?;
            parts.push(result.text);
            remaining = &remaining[end..];
        }
        Ok(parts.join(" "))
    }
}

struct Metal(WhisperContext);
impl TranscriptionEngine for Metal {
    fn transcribe(&mut self, pcm: &[f32]) -> Result<String, String> {
        let mut state = self.0.create_state().map_err(|e| e.to_string())?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_no_timestamps(true);
        params.set_no_context(true);
        params.set_n_threads(4);
        params.set_language(None);
        state.full(params, pcm).map_err(|e| e.to_string())?;
        Ok(state.as_iter().map(|seg| seg.to_string()).collect())
    }
}

// Explicitly selected local executables only. Never invoke a shell.
struct Cli {
    binary: PathBuf,
    model: PathBuf,
}
impl TranscriptionEngine for Cli {
    fn transcribe(&mut self, pcm: &[f32]) -> Result<String, String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let wav = dir.path().join("audio.wav");
        std::fs::write(&wav, encode(pcm)?).map_err(|e| e.to_string())?;
        let output = dir.path().join("output");
        let mut command = Command::new(&self.binary);
        if !self.model.as_os_str().is_empty() {
            command.arg("-m").arg(&self.model);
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
    let mut params = WhisperContextParameters::default();
    params.use_gpu(true);
    WhisperContext::new_with_params(path, params)
        .map(|ctx| Box::new(Metal(ctx)) as Box<dyn TranscriptionEngine>)
        .map_err(|e| e.to_string())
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
    #[ignore = "requires local model and 16 kHz speech sample"]
    fn local_decode() {
        let model = std::env::var("SOTTO_MODEL").unwrap();
        let wav = std::fs::read(std::env::var("SOTTO_WAV").unwrap()).unwrap();
        let pcm = decode(&wav).unwrap();
        let mut engine = load(&model, "").unwrap();
        for _ in 0..2 {
            let start = std::time::Instant::now();
            let text = engine.transcribe(&pcm).unwrap();
            eprintln!("{:?} for {} ms: {text}", start.elapsed(), pcm.len() / 16);
            assert!(!text.trim().is_empty());
        }
    }
}
