//! Microphone and speakers as 16-bit mono sound. Linux uses the sound server's own programs, so the system shows who is listening;
//! Windows and macOS use the system audio interface through cpal.
use anyhow::Result;
use serde_json::Value;
use tokio::io::AsyncRead;

pub struct Mic {
    pub out: Box<dyn AsyncRead + Send + Unpin>,
    /// Where the capture program explains a failure.
    pub why: Option<tokio::process::ChildStderr>,
    /// Dropping this closes the microphone.
    _open: Box<dyn std::any::Any + Send>,
}

#[cfg(target_os = "linux")]
mod system {
    use super::*;
    use anyhow::Context;
    use serde_json::json;
    use std::{process::Stdio, time::Duration};
    use tokio::{io::AsyncWriteExt, process::{Child, Command}};

    pub fn mic(rate: u32, device: &str) -> Result<Mic> {
        let mut c = Command::new("parec");
        // The names appear in the system's own microphone indicator.
        c.args(["--raw", "--format=s16le", "--channels=1", "--latency-msec=100", "--client-name=Velatura", "--stream-name=Velatura microphone"]).arg(format!("--rate={rate}"));
        if !device.is_empty() {
            c.arg(format!("--device={device}"));
        }
        let mut child = c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn().context("could not open the microphone (is pulseaudio-utils installed?)")?;
        Ok(Mic { out: Box::new(child.stdout.take().context("no audio stream")?), why: child.stderr.take(), _open: Box::new(child) })
    }

    /// Dropping it silences it at once.
    pub struct Speaker(Child);

    impl Speaker {
        pub fn open(rate: u32) -> Result<Self> {
            Ok(Self(Command::new("pacat").args(["--playback", "--raw", "--format=s16le", "--channels=1", "--latency-msec=80", "--client-name=Velatura", "--stream-name=Velatura voice"]).arg(format!("--rate={rate}"))
                .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true).spawn().context("could not open the speakers")?))
        }
        /// False when the speaker stopped taking sound; it must not block the conversation.
        pub async fn write(&mut self, pcm: &[u8]) -> bool {
            let Some(p) = self.0.stdin.as_mut() else { return false };
            matches!(tokio::time::timeout(Duration::from_secs(5), p.write_all(pcm)).await, Ok(Ok(())))
        }
    }

    pub async fn devices() -> Result<Vec<Value>> {
        let mut c = Command::new("pactl");
        c.args(["--format=json", "list", "sources"]);
        let o = crate::sandbox::run(c, None, Duration::from_secs(10)).await?;
        let v: Value = serde_json::from_str(&o.text).context("could not list the microphones")?;
        Ok(v.as_array().into_iter().flatten().filter(|s| !s["name"].as_str().unwrap_or("").ends_with(".monitor")).map(|s| json!({ "id": s["name"], "name": s["description"] })).collect())
    }
}

#[cfg(not(target_os = "linux"))]
mod system {
    use super::*;
    use anyhow::{anyhow, bail, Context};
    use cpal::{traits::{DeviceTrait, HostTrait, StreamTrait}, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
    use serde_json::json;
    use std::{collections::VecDeque, sync::{mpsc, Arc, Mutex}};
    use tokio::io::AsyncWriteExt;

    /// Streams may not move between threads, so one thread owns each stream until the returned guard is dropped.
    fn hold<T: Send + 'static>(make: impl FnOnce() -> Result<(Stream, T)> + Send + 'static) -> Result<(T, mpsc::Sender<()>)> {
        let (ready, answer) = mpsc::channel();
        let (guard, closed) = mpsc::channel::<()>();
        std::thread::spawn(move || match make().and_then(|(s, v)| { s.play()?; Ok((s, v)) }) {
            Ok((_stream, v)) => {
                let _ = ready.send(Ok(v));
                let _ = closed.recv();
            }
            Err(e) => { let _ = ready.send(Err(e)); }
        });
        Ok((answer.recv().context("the audio thread stopped")??, guard))
    }

    fn input<T: SizedSample + Send + 'static>(d: &cpal::Device, c: StreamConfig, mut send: impl FnMut(Vec<i16>) + Send + 'static) -> Result<Stream> where i16: FromSample<T> {
        let n = c.channels.max(1) as usize;
        Ok(d.build_input_stream(c, move |x: &[T], _: &cpal::InputCallbackInfo| {
            send(x.chunks(n).map(|f| (f.iter().map(|s| i16::from_sample(*s) as i32).sum::<i32>() / f.len() as i32) as i16).collect());
        }, |e| eprintln!("microphone: {e}"), None)?)
    }

    fn output<T: SizedSample + FromSample<i16> + Send + 'static>(d: &cpal::Device, c: StreamConfig, queue: Arc<Mutex<VecDeque<i16>>>) -> Result<Stream> {
        let n = c.channels.max(1) as usize;
        Ok(d.build_output_stream(c, move |x: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut q = queue.lock().unwrap();
            for f in x.chunks_mut(n) {
                f.fill(T::from_sample(q.pop_front().unwrap_or(0)));
            }
        }, |e| eprintln!("speakers: {e}"), None)?)
    }

    pub fn mic(rate: u32, device: &str) -> Result<Mic> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Vec<i16>>();
        let device = device.to_string();
        let (_, guard) = hold(move || {
            let host = cpal::default_host();
            let d = if device.is_empty() { host.default_input_device() } else { host.input_devices()?.find(|d| d.id().is_ok_and(|i| i.to_string() == device)) }.context("no microphone was found")?;
            let c = d.default_input_config()?;
            let mut r = Resample::new(c.sample_rate(), rate);
            let send = move |x: Vec<i16>| { let _ = tx.send(r.push(&x)); };
            let (f, c) = (c.sample_format(), StreamConfig::from(c));
            Ok((match f {
                SampleFormat::F32 => input::<f32>(&d, c, send)?,
                SampleFormat::I16 => input::<i16>(&d, c, send)?,
                SampleFormat::I32 => input::<i32>(&d, c, send)?,
                SampleFormat::U16 => input::<u16>(&d, c, send)?,
                f => bail!("this microphone uses an unsupported format ({f:?})"),
            }, ()))
        })?;
        let (mut w, out) = tokio::io::duplex(1 << 20);
        tokio::spawn(async move {
            while let Some(x) = rx.recv().await {
                if w.write_all(&x.iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>()).await.is_err() {
                    break;
                }
            }
        });
        Ok(Mic { out: Box::new(out), why: None, _open: Box::new(guard) })
    }

    pub struct Speaker {
        queue: Arc<Mutex<VecDeque<i16>>>,
        fit: Resample,
        _open: mpsc::Sender<()>,
    }

    impl Speaker {
        pub fn open(rate: u32) -> Result<Self> {
            let queue = Arc::new(Mutex::new(VecDeque::new()));
            let q = queue.clone();
            let (to, guard) = hold(move || {
                let d = cpal::default_host().default_output_device().ok_or_else(|| anyhow!("no speakers were found"))?;
                let c = d.default_output_config()?;
                let (to, f, c) = (c.sample_rate(), c.sample_format(), StreamConfig::from(c));
                Ok((match f {
                    SampleFormat::F32 => output::<f32>(&d, c, q)?,
                    SampleFormat::I16 => output::<i16>(&d, c, q)?,
                    SampleFormat::I32 => output::<i32>(&d, c, q)?,
                    SampleFormat::U16 => output::<u16>(&d, c, q)?,
                    f => bail!("these speakers use an unsupported format ({f:?})"),
                }, to))
            })?;
            Ok(Self { queue, fit: Resample::new(rate, to), _open: guard })
        }
        pub async fn write(&mut self, pcm: &[u8]) -> bool {
            let x: Vec<i16> = pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            self.queue.lock().unwrap().extend(self.fit.push(&x));
            true
        }
    }

    pub async fn devices() -> Result<Vec<Value>> {
        Ok(cpal::default_host().input_devices()?.filter_map(|d| Some(json!({ "id": d.id().ok()?.to_string(), "name": d.description().ok()?.name() }))).collect())
    }
}

pub use system::{devices, mic, Speaker};

/// Changes the sample rate of a stream that arrives in pieces.
// shortcut: averaging and straight lines instead of a proper filter, replace it if speech recognition suffers on Windows.
#[cfg_attr(target_os = "linux", allow(dead_code))]
struct Resample {
    step: f64,
    pos: f64,
    last: f64,
    sum: f64,
    n: u32,
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
impl Resample {
    fn new(from: u32, to: u32) -> Self {
        Self { step: from as f64 / to as f64, pos: 0.0, last: 0.0, sum: 0.0, n: 0 }
    }
    fn push(&mut self, x: &[i16]) -> Vec<i16> {
        let mut out = Vec::with_capacity((x.len() as f64 / self.step) as usize + 1);
        for s in x.iter().map(|s| *s as f64) {
            if self.step > 1.0 {
                self.sum += s;
                self.n += 1;
                self.pos += 1.0;
                if self.pos >= self.step {
                    out.push((self.sum / self.n as f64) as i16);
                    self.pos -= self.step;
                    (self.sum, self.n) = (0.0, 0);
                }
            } else {
                while self.pos < 1.0 {
                    out.push((self.last + (s - self.last) * self.pos) as i16);
                    self.pos += self.step;
                }
                self.pos -= 1.0;
                self.last = s;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_keeps_length_and_pitch() {
        for (from, to) in [(48000, 16000), (44100, 16000), (24000, 48000), (24000, 44100), (16000, 16000)] {
            let tone: Vec<i16> = (0..from).map(|i| ((i as f64 * 440.0 * std::f64::consts::TAU / from as f64).sin() * 20000.0) as i16).collect();
            let mut r = Resample::new(from, to);
            // Pieces of an awkward size must join without clicks.
            let out: Vec<i16> = tone.chunks(441).flat_map(|c| r.push(c)).collect();
            assert!((out.len() as i64 - to as i64).abs() <= 2, "{from}->{to}: {}", out.len());
            let crossings = out.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
            assert!((438..=441).contains(&crossings), "{from}->{to}: {crossings}");
            let jump = out.windows(2).map(|w| (w[0] as i32 - w[1] as i32).abs()).max().unwrap();
            assert!(jump < 4000, "{from}->{to}: jump {jump}");
        }
    }
}
