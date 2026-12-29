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
    segment: Vec<f32>,
    rate: u32,
}
impl Capture {
    pub fn start(name: &str) -> Self {
        let now = Instant::now();
        Self {
            name: name.into(),
            link: Link::Opening(connect(name.into()), now),
            recovery: Recovery::default(),
            started: now,
            pcm: vec![],
            segment: vec![],
            rate: 16000,
        }
    }
    fn flush(&mut self) -> Result<(), String> {
        if !self.segment.is_empty() {
            self.pcm
                .extend(resample(self.rate, std::mem::take(&mut self.segment))?);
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
                let start = self.segment.len();
                self.segment.extend(feed.queue.pop_iter());
                let block = &self.segment[start..];
                if !block.is_empty() {
                    *last = now;
                }
                if feed.failed.load(Ordering::Acquire)
                    || last.elapsed() > Duration::from_millis(1500)
                {
                    self.lost(now)?;
                } else if !block.is_empty() {
                    self.recovery.received();
                    return Ok(
                        (block.iter().map(|x| x * x).sum::<f32>() / block.len() as f32).sqrt(),
                    );
                }
            }
            _ => {}
        }
        Ok(0.)
    }
    pub fn finish(mut self) -> Result<Vec<f32>, String> {
        if let Link::Live(feed, _) = &mut self.link {
            self.segment.extend(feed.queue.pop_iter())
        }
        self.flush()?;
        if self.pcm.is_empty() {
            return Err("No audio received. Check the microphone.".into());
        }
        Ok(self.pcm)
    }
}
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
            segment: vec![],
            rate: 48000,
            recovery: Recovery::default(),
        };
        c.poll().unwrap();
        assert!(matches!(c.link, Link::Retry(_)));
        assert_eq!(c.pcm.len(), 16000);
        c.link = live(44100, false);
        c.rate = 44100;
        assert!(c.poll().unwrap() > 0.);
        assert!(c.recovery.outage.is_none());
        assert_eq!(c.finish().unwrap().len(), 32000);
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
