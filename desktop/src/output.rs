//! Shared, output-only audio. Only the playback worker constructs an OutputDevice.
//! The real-time callback consumes a bounded ring and updates an atomic playhead.
use crate::jobs::Output;
use anyhow::{Result, ensure};
use dubplate_engine::{
    media::Track,
    playback::{self, Frame},
    tools::Cancel,
};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicU32, AtomicU64, Ordering},
};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

pub enum Event {
    Position(f64),
    Ended,
    Failed(String),
}

pub struct Request {
    pub track: Track,
    pub start: f64,
    pub repeat: Option<(f64, f64)>,
    pub gain: Arc<AtomicU32>,
    #[cfg(test)]
    pub disconnected: Arc<std::sync::atomic::AtomicBool>,
}

type Sample = (Frame, u64);

#[derive(Default)]
struct Clock {
    position: AtomicU64,
    played: AtomicU64,
}

struct Reader {
    frames: Consumer<Sample>,
    clock: Arc<Clock>,
    gain: Arc<AtomicU32>,
    cancel: Cancel,
    level: f32,
}
impl Reader {
    fn render(&mut self, data: &mut [f32]) {
        data.fill(0.);
        if self.cancel.cancelled() {
            return;
        }
        let target = f32::from_bits(self.gain.load(Ordering::Relaxed)).clamp(0., 1.);
        let mut count = 0u64;
        let mut pos = 0;
        for out in data.as_chunks_mut::<2>().0 {
            let Ok(([l, r], time)) = self.frames.pop() else {
                break;
            };
            self.level += (target - self.level) * 0.02;
            out[0] = (l * self.level).clamp(-1., 1.);
            out[1] = (r * self.level).clamp(-1., 1.);
            count += 1;
            pos = time;
        }
        if count > 0 {
            self.clock.position.store(pos, Ordering::Relaxed);
            self.clock.played.fetch_add(count, Ordering::Release);
        }
    }
}

#[cfg(all(not(test), target_os = "macos"))]
mod backend {
    use super::*;
    use anyhow::Context;
    use coreaudio::audio_unit::{
        AudioUnit, Element, IOType, SampleFormat, Scope, StreamFormat,
        audio_format::LinearPcmFlags,
        macos_helpers::get_default_device_id,
        render_callback::{self, data},
    };
    use objc2_audio_toolbox::kAudioOutputUnitProperty_CurrentDevice;

    pub(super) struct OutputDevice {
        unit: AudioUnit,
        id: u32,
        pub(super) rate: u32,
        checked: Instant,
    }
    impl OutputDevice {
        pub(super) fn open(_req: &Request) -> Result<Self> {
            let id = get_default_device_id(false)
                .filter(|id| *id != 0)
                .context("No default audio output")?;
            // Bind this unit to the current device. It cannot spontaneously
            // reroute headphones to speakers. Never set a hardware property.
            let mut unit = AudioUnit::new_uninitialized(IOType::HalOutput)?;
            unit.set_property(
                kAudioOutputUnitProperty_CurrentDevice,
                Scope::Global,
                Element::Output,
                Some(&id),
            )?;
            let rate = unit.output_stream_format()?.sample_rate.round() as u32;
            ensure!(
                (8_000..=384_000).contains(&rate),
                "Unsupported audio output rate"
            );
            let format = StreamFormat {
                sample_rate: rate as f64,
                sample_format: SampleFormat::F32,
                channels: 2,
                flags: LinearPcmFlags::IS_FLOAT | LinearPcmFlags::IS_PACKED,
            };
            // Only specify the PCM format supplied by Dubplate to its unit.
            unit.set_stream_format(format, Scope::Input, Element::Output)?;
            Ok(Self {
                unit,
                rate,
                id,
                checked: Instant::now(),
            })
        }
        pub(super) fn start(&mut self, mut reader: Reader) -> Result<()> {
            self.unit.set_render_callback(
                move |args: render_callback::Args<data::Interleaved<f32>>| {
                    reader.render(args.data.buffer);
                    Ok(())
                },
            )?;
            self.unit.initialize()?;
            ensure!(
                get_default_device_id(false) == Some(self.id),
                "Output changed. Press Play to resume."
            );
            self.unit.start()?;
            Ok(())
        }
        pub(super) fn check(&mut self) -> Result<()> {
            if self.checked.elapsed() >= Duration::from_millis(100) {
                self.checked = Instant::now();
                ensure!(
                    get_default_device_id(false) == Some(self.id),
                    "Output changed. Press Play to resume."
                );
            }
            Ok(())
        }
    }
    impl Drop for OutputDevice {
        fn drop(&mut self) {
            let _ = self.unit.stop();
        }
    }
}

#[cfg(all(not(test), windows))]
mod backend {
    use super::*;
    use anyhow::Context;
    use cpal::{
        BufferSize, DeviceId, ErrorKind, Stream, StreamConfig,
        traits::{DeviceTrait, HostTrait, StreamTrait},
    };
    use std::sync::atomic::AtomicBool;

    fn current() -> Result<DeviceId> {
        let device = cpal::default_host()
            .default_output_device()
            .context("No default audio output")?;
        Ok(device.id()?)
    }

    pub(super) struct OutputDevice {
        stream: Option<Stream>,
        id: DeviceId,
        pub(super) rate: u32,
        checked: Instant,
        lost: Arc<AtomicBool>,
    }
    impl OutputDevice {
        pub(super) fn open(_req: &Request) -> Result<Self> {
            let id = current()?;
            let device = cpal::default_host()
                .device_by_id(&id)
                .context("No default audio output")?;
            let rate = device.default_output_config()?.sample_rate();
            ensure!(
                (8_000..=384_000).contains(&rate),
                "Unsupported audio output rate"
            );
            Ok(Self {
                stream: None,
                id,
                rate,
                checked: Instant::now(),
                lost: Arc::default(),
            })
        }
        pub(super) fn start(&mut self, mut reader: Reader) -> Result<()> {
            // Open the device by its identity. A stream on the default device
            // could move from headphones to speakers.
            let device = cpal::default_host()
                .device_by_id(&self.id)
                .context("Output changed. Press Play to resume.")?;
            // Windows maps stereo to the speaker layout in shared mode.
            let config = StreamConfig {
                channels: 2,
                sample_rate: self.rate,
                buffer_size: BufferSize::Default,
            };
            let lost = self.lost.clone();
            let stream = device.build_output_stream(
                config,
                move |data: &mut [f32], _| reader.render(data),
                move |error| {
                    if !matches!(error.kind(), ErrorKind::Xrun | ErrorKind::RealtimeDenied) {
                        lost.store(true, Ordering::Release);
                    }
                },
                None,
            )?;
            stream.play()?;
            self.stream = Some(stream);
            Ok(())
        }
        pub(super) fn check(&mut self) -> Result<()> {
            let mut same = !self.lost.load(Ordering::Acquire);
            if same && self.checked.elapsed() >= Duration::from_millis(100) {
                self.checked = Instant::now();
                same = current().is_ok_and(|id| id == self.id);
            }
            ensure!(same, "Output changed. Press Play to resume.");
            Ok(())
        }
    }
}

// Unit and Rune interaction tests exercise the real producer, buffer, clock
// and consumer through a paced discard sink. They cannot open a real device.
#[cfg(test)]
mod backend {
    use super::*;
    use std::sync::atomic::AtomicBool;
    pub(super) struct OutputDevice {
        pub(super) rate: u32,
        reader: Option<Reader>,
        disconnected: Arc<AtomicBool>,
    }
    impl OutputDevice {
        pub(super) fn open(req: &Request) -> Result<Self> {
            Ok(Self {
                rate: 48000,
                reader: None,
                disconnected: req.disconnected.clone(),
            })
        }
        pub(super) fn start(&mut self, reader: Reader) -> Result<()> {
            self.reader = Some(reader);
            Ok(())
        }
        pub(super) fn check(&mut self) -> Result<()> {
            ensure!(
                !self.disconnected.load(Ordering::Acquire),
                "Output changed. Press Play to resume."
            );
            self.reader.as_mut().unwrap().render(&mut [0.; 960]);
            Ok(())
        }
    }
}

fn produce(req: &Request, rate: u32, mut tx: Producer<Sample>, cancel: &Cancel) -> Result<u64> {
    let mut total = 0;
    let mut start = req.start;
    let mut cache = Vec::new();
    let mut send = |frames: &[Frame], mut pos: u64| -> Result<u64> {
        cancel.check()?;
        for frame in frames {
            pos += 1;
            while tx.push((*frame, pos)).is_err() {
                cancel.check()?;
                thread::sleep(Duration::from_millis(3));
            }
        }
        total += frames.len() as u64;
        Ok(pos)
    };
    loop {
        let first = (start * rate as f64).round() as u64;
        let mut position = first;
        let remember = req
            .repeat
            .is_some_and(|(lo, hi)| start == lo && (hi - lo) * rate as f64 <= 480_000.);
        if !cache.is_empty() {
            send(&cache, first)?;
        } else {
            playback::decode(
                &req.track,
                rate,
                start,
                req.repeat.map(|(_, hi)| hi),
                cancel,
                |frames| {
                    position = send(frames, position)?;
                    if remember {
                        cache.extend_from_slice(frames)
                    }
                    Ok(())
                },
            )?;
        }
        let Some((lo, _)) = req.repeat else {
            break;
        };
        start = lo;
    }
    Ok(total)
}

fn awake(last: SystemTime, now: SystemTime) -> Result<()> {
    ensure!(
        now.duration_since(last)
            .is_ok_and(|d| d < Duration::from_secs(2)),
        "Playback interrupted. Press Play to resume."
    );
    Ok(())
}

pub fn play(req: Request, out: &Output<Event>) -> Result<()> {
    out.cancel.check()?;
    req.track.stamp.check(&req.track.path)?;
    let mut device = backend::OutputDevice::open(&req)?;
    let rate = device.rate;
    let (producer, consumer) = RingBuffer::<Sample>::new((rate / 3) as usize);
    let clock = Arc::new(Clock::default());
    let reader = Reader {
        frames: consumer,
        clock: clock.clone(),
        level: 0.,
        gain: req.gain.clone(),
        cancel: out.cancel.clone(),
    };
    out.cancel.check()?;
    device.start(reader)?;
    thread::scope(|scope| {
        let worker = scope.spawn(|| produce(&req, rate, producer, &out.cancel));
        let result = (|| -> Result<()> {
            let mut worker = Some(worker);
            let mut total = None;
            let mut last = SystemTime::now();
            let mut last_played = 0;
            let mut sent = Instant::now();
            let mut progress = Instant::now();
            loop {
                out.cancel.check()?;
                let now = SystemTime::now();
                awake(last, now)?;
                last = now;
                device.check()?;
                if worker.as_ref().is_some_and(|w| w.is_finished()) {
                    total = Some(
                        worker
                            .take()
                            .unwrap()
                            .join()
                            .map_err(|_| anyhow::anyhow!("Audio decoder stopped"))??,
                    );
                }
                let played = clock.played.load(Ordering::Acquire);
                if total == Some(played) {
                    return Ok(());
                }
                if played != last_played {
                    last_played = played;
                    progress = Instant::now();
                    if sent.elapsed() >= Duration::from_millis(32) {
                        out.try_send(Event::Position(
                            clock.position.load(Ordering::Relaxed) as f64 / rate as f64,
                        ));
                        sent = Instant::now();
                    }
                }
                ensure!(
                    progress.elapsed() < Duration::from_secs(3),
                    "Audio stopped responding. Press Play to retry."
                );
                thread::sleep(Duration::from_millis(10));
            }
        })();
        if result.is_err() {
            out.cancel.cancel();
        }
        drop(device);
        result
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wake_requires_explicit_resume() {
        let t = SystemTime::now();
        assert!(awake(t, t + Duration::from_millis(20)).is_ok());
        assert!(awake(t, t + Duration::from_secs(60)).is_err());
    }
    #[test]
    fn underrun_and_cancel_are_silent_and_do_not_advance_the_clock() {
        let (mut tx, rx) = RingBuffer::new(8);
        let mut reader = Reader {
            frames: rx,
            clock: Arc::default(),
            level: 0.5,
            gain: Arc::new(AtomicU32::new(0.5f32.to_bits())),
            cancel: Cancel::default(),
        };
        tx.push(([0.5, -1.], 42)).unwrap();
        let mut data = [9.; 6];
        reader.render(&mut data);
        assert_eq!(data, [0.25, -0.5, 0., 0., 0., 0.]);
        reader.cancel.cancel();
        tx.push(([0.5, 0.5], 43)).unwrap();
        reader.render(&mut data);
        assert_eq!(data, [0.; 6]);
        assert_eq!(reader.clock.position.load(Ordering::Acquire), 42);
    }
}
