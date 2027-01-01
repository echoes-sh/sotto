use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample, Stream,
};
use ringbuf::{
    traits::{Consumer, Producer, Split},
    HeapCons, HeapProd, HeapRb,
};
use sherpa_onnx::LinearResampler;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

#[tauri::command]
pub async fn microphones() -> Result<Vec<String>, String> {
    Ok(cpal::default_host()
        .input_devices()
        .map_err(|e| e.to_string())?
        .filter_map(|d| d.name().ok())
        .collect())
}

// CoreAudio callback: downmix directly into a bounded SPSC queue. No locks, UI, disk or allocation.
fn input<T: SizedSample + Copy>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut tx: HeapProd<f32>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, String>
where
    f32: FromSample<T>,
{
    let channels = config.channels as usize;
    let overflow = failed.clone();
    device
        .build_input_stream(
            config,
            move |samples: &[T], _| {
                for frame in samples.chunks_exact(channels) {
                    let mono =
                        frame.iter().map(|&s| f32::from_sample_(s)).sum::<f32>() / channels as f32;
                    if tx.try_push(mono).is_err() {
                        overflow.store(true, Ordering::Release);
                        break;
                    }
                }
            },
            move |_| failed.store(true, Ordering::Release),
            None,
        )
        .map_err(|e| e.to_string())
}
// Streams live on their own thread. A CoreAudio open/stop call on a disappearing
// Bluetooth device must never block the hotkey loop or the HUD.
struct Feed {
    queue: HeapCons<f32>,
    failed: Arc<AtomicBool>,
    rate: u32,
    _lifetime: crossbeam_channel::Sender<()>,
}
fn connect(name: String) -> crossbeam_channel::Receiver<Result<Feed, String>> {
    let (ready, rx) = crossbeam_channel::bounded(1);
    std::thread::spawn(move || {
        let (stream, feed, stop) = match open(&name) {
            Ok(v) => v,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let failed = feed.failed.clone();
        let initial = feed.rate;
        if ready.send(Ok(feed)).is_err() {
            return;
        }
        while let Err(crossbeam_channel::RecvTimeoutError::Timeout) =
            stop.recv_timeout(Duration::from_millis(750))
        {
            let current = resolve(&name).ok().and_then(|d| {
                Some((
                    d.name().ok()?,
                    d.default_input_config().ok()?.sample_rate().0,
                ))
            });
            if current.as_ref() != Some(&(stream.1.clone(), initial)) {
                failed.store(true, Ordering::Release);
                break;
            }
        }
        drop(stream);
    });
    rx
}
fn resolve(name: &str) -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    if name.is_empty() {
        host.default_input_device()
    } else {
        host.input_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.name().is_ok_and(|n| n == name))
    }
    .ok_or("Microphone unavailable. Choose a connected device or System default.".into())
}
type Opened = ((Stream, String), Feed, crossbeam_channel::Receiver<()>);
fn open(name: &str) -> Result<Opened, String> {
    let device = resolve(name)?;
    let actual = device.name().map_err(|e| e.to_string())?;
    let format = device.default_input_config().map_err(|e| e.to_string())?;
    let config = format.config();
    let rate = config.sample_rate.0;
    if !(8000..=384000).contains(&rate) || config.channels == 0 {
        return Err("Invalid audio format".into());
    }
    let (tx, queue) = HeapRb::new(rate as usize * 2).split();
    let failed = Arc::new(AtomicBool::new(false));
    let stream = match format.sample_format() {
        SampleFormat::F32 => input::<f32>(&device, &config, tx, failed.clone()),
        SampleFormat::I16 => input::<i16>(&device, &config, tx, failed.clone()),
        _ => Err("Unsupported microphone format".into()),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    let (lifetime, stop) = crossbeam_channel::bounded(1);
    Ok((
        (stream, actual),
        Feed {
            queue,
            failed,
            rate,
            _lifetime: lifetime,
        },
        stop,
    ))
}

#[derive(Default)]
struct Recovery {
    outage: Option<Instant>,
    attempts: u8,
}
impl Recovery {
    fn lost(&mut self, now: Instant) {
        self.outage.get_or_insert(now);
        self.attempts += 1;
    }
    fn received(&mut self) {
        *self = Self::default()
    }
    fn expired(&self, now: Instant) -> bool {
        self.attempts >= 10
            || self
                .outage
                .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(5))
    }
}
enum Link {
    Opening(crossbeam_channel::Receiver<Result<Feed, String>>, Instant),
    Live(Feed, Instant),
    Retry(Instant),
}
pub struct Capture {
    name: String,
    link: Link,
    recovery: Recovery,
    started: Instant,
    pcm: Vec<f32>,
    scratch: Vec<f32>,
    resampler: Option<LinearResampler>,
    rate: u32,
    chunk_start: usize,
    chunk_has_speech: bool,
    silence_samples: usize,
}
impl Capture {
    pub fn start(name: &str) -> Self {
        let now = Instant::now();
        Self {
            name: name.into(),
            link: Link::Opening(connect(name.into()), now),
            recovery: Recovery::default(),
            started: now,
            pcm: Vec::with_capacity(16000 * 15),
            scratch: Vec::with_capacity(4096),
            resampler: None,
            rate: 16000,
            chunk_start: 0,
            chunk_has_speech: false,
            silence_samples: 0,
        }
    }
    fn ensure_resampler(&mut self) -> Result<(), String> {
        if self.rate != 16000 && self.resampler.is_none() {
            self.resampler = Some(
                LinearResampler::create(self.rate as i32, 16000)
                    .ok_or("Resampler unavailable")?,
            );
        }
        Ok(())
    }
    fn push_samples(&mut self, samples: &[f32]) -> Result<f32, String> {
        if samples.is_empty() {
            return Ok(0.0);
        }
        let rms = (samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32).sqrt();
        let before = self.pcm.len();
        if self.rate == 16000 {
            self.pcm.extend_from_slice(samples);
        } else {
            self.ensure_resampler()?;
            if let Some(resampler) = self.resampler.as_ref() {
                self.pcm.extend(resampler.resample(samples, false));
            }
        }
        let added = self.pcm.len().saturating_sub(before);
        // Track speech activity and trailing pauses for background chunking.
        const SPEECH_RMS: f32 = 0.008;
        const SILENCE_RMS: f32 = 0.0045;
        if rms >= SPEECH_RMS {
            self.chunk_has_speech = true;
            self.silence_samples = 0;
        } else if rms < SILENCE_RMS {
            self.silence_samples = self.silence_samples.saturating_add(added);
        } else {
            self.silence_samples = 0;
        }
        Ok(rms)
    }
    fn flush(&mut self) -> Result<(), String> {
        if let Some(resampler) = self.resampler.take() {
            self.pcm.extend(resampler.resample(&[], true));
        }
        Ok(())
    }
    fn lost(&mut self, now: Instant) -> Result<(), String> {
        self.link = Link::Retry(now + Duration::from_millis(450));
        self.recovery.lost(now);
        self.flush()
    }
    pub fn poll(&mut self) -> Result<f32, String> {
        let now = Instant::now();
        if self.started.elapsed() >= Duration::from_secs(600) {
            return Err("Recording reached the ten-minute limit.".into());
        }
        if self.recovery.expired(now) {
            return Err("Microphone unavailable. Reconnect it or select another input.".into());
        }
        match &mut self.link {
            Link::Opening(rx, since) => match rx.try_recv() {
                Ok(Ok(feed)) => {
                    self.rate = feed.rate;
                    self.resampler = None;
                    self.link = Link::Live(feed, now);
                }
                Err(crossbeam_channel::TryRecvError::Empty)
                    if since.elapsed() < Duration::from_secs(2) => {}
                _ => self.lost(now)?,
            },
            Link::Retry(at) if now >= *at => {
                self.link = Link::Opening(connect(self.name.clone()), now)
            }
            Link::Live(feed, last) => {
                self.scratch.clear();
                self.scratch.extend(feed.queue.pop_iter());
                let has_data = !self.scratch.is_empty();
                if has_data {
                    *last = now;
                }
                let failed = feed.failed.load(Ordering::Acquire)
                    || last.elapsed() > Duration::from_millis(1500);
                let mut rms = 0.0;
                if has_data {
                    let block = std::mem::take(&mut self.scratch);
                    rms = self.push_samples(&block)?;
                    self.scratch = block;
                }
                if failed {
                    self.lost(now)?;
                } else if has_data {
                    self.recovery.received();
                    return Ok(rms);
                }
            }
            _ => {}
        }
        Ok(0.)
    }

    /// Pop a completed speech phrase while recording is still active so the
    /// worker can transcribe it in the background before the user stops.
    pub fn take_chunk(&mut self) -> Option<Vec<f32>> {
        const MIN_PAUSE_CHUNK: usize = 3 * 16000; // >= 3s before splitting on pause
        const PAUSE_SAMPLES: usize = 8000; // 500 ms of silence
        const MAX_CHUNK: usize = 22 * 16000; // 22s soft cap for continuous speech
        const GUARD_SAMPLES: usize = 1920; // 120 ms kept as lead-in for next chunk

        if !self.chunk_has_speech {
            return None;
        }
        let available = self.pcm.len().saturating_sub(self.chunk_start);
        let cut = if available >= MIN_PAUSE_CHUNK && self.silence_samples >= PAUSE_SAMPLES {
            self.pcm.len().saturating_sub(GUARD_SAMPLES)
        } else if available >= MAX_CHUNK {
            // Find the quietest 50 ms window in the last 3 seconds.
            let search_start = self.pcm.len().saturating_sub(3 * 16000).max(self.chunk_start);
            let search_end = self.pcm.len().saturating_sub(GUARD_SAMPLES);
            if search_end <= search_start + 800 {
                return None;
            }
            let silence = self.pcm[search_start..search_end]
                .as_chunks::<800>()
                .0
                .iter()
                .enumerate()
                .min_by_key(|(_, c)| (c.iter().map(|x| x * x).sum::<f32>() * 1e8) as u64)
                .map_or(0, |(idx, _)| idx);
            search_start + silence * 800 + 400
        } else {
            return None;
        };

        if cut <= self.chunk_start + 16000 {
            return None;
        }
        let chunk = self.pcm[self.chunk_start..cut].to_vec();
        self.chunk_start = cut;
        self.chunk_has_speech = false;
        self.silence_samples = 0;
        Some(chunk)
    }

    pub fn finish_split(mut self) -> Result<(Vec<f32>, Vec<f32>, bool), String> {
        let trailing: Vec<f32> = if let Link::Live(feed, _) = &mut self.link {
            feed.queue.pop_iter().collect()
        } else {
            Vec::new()
        };
        if !trailing.is_empty() {
            let _ = self.push_samples(&trailing)?;
        }
        self.flush()?;
        if self.pcm.is_empty() {
            return Err("No audio received. Check the microphone.".into());
        }
        let had_chunks = self.chunk_start > 0;
        let tail = if had_chunks {
            self.pcm[self.chunk_start..].to_vec()
        } else {
            self.pcm.clone()
        };
        Ok((self.pcm, tail, had_chunks))
    }

    pub fn finish(self) -> Result<Vec<f32>, String> {
        self.finish_split().map(|(full, _, _)| full)
    }
}
#[cfg(test)]
fn resample(rate: u32, samples: Vec<f32>) -> Result<Vec<f32>, String> {
    if rate == 16000 {
        return Ok(samples);
    }
    let filter = LinearResampler::create(rate as i32, 16000).ok_or("Resampler unavailable")?;
    Ok(filter.resample(&samples, true))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn live(rate: u32, failed: bool) -> Link {
        let (mut tx, queue) = HeapRb::new(rate as usize + 1).split();
        tx.push_slice(&vec![0.1; rate as usize]);
        Link::Live(
            Feed {
                queue,
                failed: Arc::new(AtomicBool::new(failed)),
                rate,
                _lifetime: crossbeam_channel::bounded(1).0,
            },
            Instant::now(),
        )
    }
    #[test]
    fn loss_recovery_and_resampling() {
        let mut c = Capture {
            name: String::new(),
            link: live(48000, true),
            started: Instant::now(),
            pcm: vec![],
            scratch: vec![],
            resampler: None,
            rate: 48000,
            recovery: Recovery::default(),
            chunk_start: 0,
            chunk_has_speech: false,
            silence_samples: 0,
        };
        c.poll().unwrap();
        assert!(matches!(c.link, Link::Retry(_)));
        assert_eq!(c.pcm.len(), 16000);
        c.link = live(44100, false);
        c.rate = 44100;
        c.resampler = None;
        assert!(c.poll().unwrap() > 0.);
        assert!(c.recovery.outage.is_none());
        assert_eq!(c.finish().unwrap().len(), 32000);
    }
    #[test]
    fn splits_completed_phrase_on_pause() {
        let mut c = Capture {
            name: String::new(),
            link: Link::Retry(Instant::now() + Duration::from_secs(10)),
            started: Instant::now(),
            pcm: vec![],
            scratch: vec![],
            resampler: None,
            rate: 16000,
            recovery: Recovery::default(),
            chunk_start: 0,
            chunk_has_speech: false,
            silence_samples: 0,
        };
        // 3.5 seconds of speech
        c.push_samples(&vec![0.05; 56000]).unwrap();
        assert!(c.take_chunk().is_none());
        // 0.6 seconds of silence
        c.push_samples(&vec![0.0; 9600]).unwrap();
        let chunk = c.take_chunk().expect("should emit phrase chunk");
        assert!(chunk.len() >= 56000);
        assert!(c.take_chunk().is_none());
    }
    #[test]
    fn stalled_open_expires() {
        let now = Instant::now();
        let mut recovery = Recovery::default();
        recovery.lost(now);
        assert!(recovery.expired(now + Duration::from_secs(6)));
        recovery.received();
        assert!(!recovery.expired(now + Duration::from_secs(6)));
    }
    #[test]
    fn anti_alias() {
        for rate in [44100, 48000] {
            for hz in [1000., 12000.] {
                let samples = (0..rate)
                    .map(|i| (std::f32::consts::TAU * hz * i as f32 / rate as f32).sin())
                    .collect();
                let pcm = super::resample(rate, samples).unwrap();
                assert_eq!(pcm.len(), 16000);
                let rms = (pcm.iter().map(|x| x * x).sum::<f32>() / 16000.).sqrt();
                assert!(if hz < 8000. { rms > 0.65 } else { rms < 0.03 });
            }
        }
    }
}
