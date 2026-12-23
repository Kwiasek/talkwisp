//! The side that shares: one capture and one encoder, and a connection to every viewer.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use str0m::bwe::BweKind;
use str0m::change::SdpAnswer;
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid};
use str0m::{Event, IceConnectionState};
use tokio::sync::{mpsc, oneshot};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};

use super::capture::{Capture, Next};
use super::codec::Encoder;
use super::link::Link;
use super::signal::Nat;
use super::{picture, sound, Item, Quality};

pub const MAX_VIEWERS: usize = 5;

#[derive(Clone)]
pub enum Media {
    /// Time since the start in microseconds.
    Video { data: Arc<[u8]>, key: bool, time: u64 },
    /// Number of the first sample.
    Sound { data: Arc<[u8]>, at: u64 },
}

pub struct Viewer {
    pub client: u16,
    pub call: u32,
    pub answer: Option<oneshot::Sender<(String, Nat)>>,
    media: mpsc::Sender<Media>,
    /// Estimated speed of the connection; zero before it is made.
    speed: Arc<AtomicU32>,
    task: tokio::task::JoinHandle<()>,
}

impl Viewer {
    pub fn connected(&self) -> bool {
        self.speed.load(Relaxed) > 0
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub struct Host {
    pub share: u32,
    quality: Quality,
    stop: Arc<AtomicBool>,
    /// Someone needs a full picture.
    key: Arc<AtomicBool>,
    pub viewers: Arc<Mutex<Vec<Viewer>>>,
}

impl Host {
    /// `ended` is called when the sharing stops by itself, for example with the window.
    pub fn start(share: u32, item: Item, quality: Quality, with_sound: bool, ended: impl Fn(Option<String>) + Send + Clone + 'static) -> Result<Self> {
        let host = Self { share, quality, stop: Arc::default(), key: Arc::default(), viewers: Arc::default() };
        let (stop, key, viewers) = (host.stop.clone(), host.key.clone(), host.viewers.clone());
        let end = ended.clone();
        let process = item.process;
        std::thread::Builder::new().name("share-video".into()).spawn(move || {
            unsafe { timeBeginPeriod(1) };
            let result = video(&item, quality, &stop, &key, &viewers);
            unsafe { timeEndPeriod(1) };
            if !stop.swap(true, Relaxed) {
                end(result.err().map(|e| format!("{e:#}")));
            }
        })?;
        if with_sound {
            let (stop, viewers) = (host.stop.clone(), host.viewers.clone());
            std::thread::Builder::new().name("share-sound".into()).spawn(move || {
                let start = Instant::now();
                let mut at = 0;
                let result = sound::run(process, stop, |packet| {
                    // Silence gives no packets, so after a break continue from the present moment.
                    let now = start.elapsed().as_micros() as u64 * 48 / 1000;
                    if now > at + 48 * 200 {
                        at = now;
                    }
                    let data: Arc<[u8]> = packet.into();
                    for v in viewers.lock().unwrap().iter() {
                        let _ = v.media.try_send(Media::Sound { data: data.clone(), at });
                    }
                    at += sound::FRAME as u64 / 2;
                });
                // The picture alone is still useful.
                if let Err(error) = result {
                    tracing::warn!(%error, "Sound is not shared");
                }
            })?;
        }
        Ok(host)
    }

    /// Prepares a connection for a viewer. `offer` gets the text to send them.
    pub fn add(&self, client: u16, call: u32, offer: impl FnOnce(String, Nat) + Send + 'static, gone: impl FnOnce() + Send + 'static) -> bool {
        let mut viewers = self.viewers.lock().unwrap();
        // Someone who joins again has lost the previous connection.
        viewers.retain(|v| v.client != client);
        if viewers.len() >= MAX_VIEWERS {
            return false;
        }
        let (media, rx) = mpsc::channel(120);
        let (answer, answered) = oneshot::channel();
        let (speed, key, quality) = (Arc::new(AtomicU32::new(0)), self.key.clone(), self.quality);
        let s = speed.clone();
        let task = tokio::spawn(async move {
            if let Err(error) = serve(quality, rx, answered, offer, &s, &key).await {
                tracing::info!(%error, "Viewer: gone");
            }
            gone();
        });
        viewers.push(Viewer { client, call, answer: Some(answer), media, speed, task });
        true
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
    }
}

fn video(item: &Item, q: Quality, stop: &AtomicBool, key: &AtomicBool, viewers: &Mutex<Vec<Viewer>>) -> Result<()> {
    let capture = Capture::start(item.source, q.fps)?;
    let (mut raw, mut small, mut nv12) = (Vec::new(), Vec::new(), Vec::new());
    let mut encoder: Option<(Encoder, (u32, u32))> = None;
    let start = Instant::now();
    let step = Duration::from_secs(1) / q.fps;
    let mut next = Instant::now();
    let (mut sent, mut checked) = (Instant::now(), Instant::now());
    let mut bitrate = q.bitrate;
    while !stop.load(Relaxed) {
        std::thread::sleep(next.saturating_duration_since(Instant::now()));
        next = (next + step).max(Instant::now());
        let changed = match capture.next(&mut raw, step) {
            Next::Closed => return Ok(()),
            Next::Same => false,
            Next::Picture(w, h) => {
                if (w as usize * h as usize * 4) != raw.len() || w < 2 || h < 2 {
                    continue;
                }
                let to = picture::fit(w, h, q.width, q.height);
                let bgra = if to == (w, h) {
                    &raw
                } else {
                    picture::resize(&raw, w as usize, h as usize, to.0 as usize, to.1 as usize, &mut small);
                    &small
                };
                picture::to_nv12(bgra, to.0 as usize, to.1 as usize, &mut nv12);
                if encoder.as_ref().is_none_or(|e| e.1 != to) {
                    // Some cards allow few encoders at once.
                    drop(encoder.take());
                    let e = Encoder::new(to.0, to.1, q.fps, bitrate)?;
                    tracing::info!(encoder = %e.name, width = to.0, height = to.1, "Sharing");
                    encoder = Some((e, to));
                }
                true
            }
        };
        let Some((e, _)) = &mut encoder else { continue };
        let speeds: Vec<u32> = viewers.lock().unwrap().iter().map(|v| v.speed.load(Relaxed)).filter(|s| *s > 0).collect();
        if speeds.is_empty() {
            continue;
        }
        // One encoder serves everyone, so the slowest viewer decides.
        if checked.elapsed() > Duration::from_secs(1) {
            checked = Instant::now();
            let slowest = speeds.iter().min().map_or(q.bitrate, |s| (*s as f32 * 0.85) as u32);
            let wanted = slowest.clamp(700_000, q.bitrate);
            if wanted.abs_diff(bitrate) > bitrate / 10 {
                bitrate = wanted;
                e.set_bitrate(bitrate);
            }
        }
        // A still screen is repeated now and then, which sharpens it.
        let full = key.swap(false, Relaxed);
        if !changed && !full && sent.elapsed() < Duration::from_millis(300) {
            continue;
        }
        sent = Instant::now();
        let time = start.elapsed().as_micros() as u64;
        for out in e.encode(&nv12, time as i64 * 10, full)? {
            let data: Arc<[u8]> = out.data.into();
            for v in viewers.lock().unwrap().iter() {
                if v.media.try_send(Media::Video { data: data.clone(), key: out.key, time }).is_err() {
                    key.store(true, Relaxed);
                }
            }
        }
    }
    Ok(())
}

async fn serve(q: Quality, mut media: mpsc::Receiver<Media>, answered: oneshot::Receiver<(String, Nat)>, offer: impl FnOnce(String, Nat), speed: &AtomicU32, key: &AtomicBool) -> Result<()> {
    let mut link = Link::new(q.bitrate / 2).await?;
    let mut changes = link.rtc.sdp_api();
    let video = changes.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
    let sound = changes.add_media(MediaKind::Audio, Direction::SendOnly, None, None, None);
    let (text, pending) = changes.apply().ok_or_else(|| anyhow!("nothing to offer"))?;
    offer(text.to_sdp_string(), link.nat);
    tracing::info!(own = ?link.nat, "Viewer: offer sent");
    let (answer, other) = tokio::time::timeout(Duration::from_secs(20), answered).await??;
    link.other_side(&answer);
    link.rtc.sdp_api().accept_answer(pending, SdpAnswer::from_sdp_string(&answer)?)?;
    tracing::info!(own = ?link.nat, ?other, "Viewer: connecting");
    link.rtc.bwe().set_bitrate(300_000.into(), (q.bitrate as u64 * 5 / 4).into());

    let made = Instant::now();
    let (mut events, mut connected, mut started) = (Vec::new(), false, false);
    loop {
        let until = link.flush(&mut events).await?;
        for e in events.drain(..) {
            match e {
                Event::Connected => {
                    tracing::info!("Viewer: connected");
                    connected = true;
                    speed.store(q.bitrate / 2, Relaxed);
                    key.store(true, Relaxed);
                }
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => bail!("disconnected"),
                Event::KeyframeRequest(_) => key.store(true, Relaxed),
                Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) if connected => {
                    speed.store((estimate.as_u64() as u32).max(1), Relaxed);
                }
                _ => {}
            }
        }
        if !link.rtc.is_alive() || (!connected && made.elapsed() > Duration::from_secs(20)) {
            bail!("no connection, own network {:?}, other {other:?}", link.nat);
        }
        tokio::select! {
            r = link.receive(until) => r?,
            m = media.recv() => {
                let Some(m) = m else { return Ok(()) };
                if connected {
                    write(&mut link, m, video, sound, &mut started)?;
                }
            }
        }
    }
}

fn write(link: &mut Link, m: Media, video: Mid, sound: Mid, started: &mut bool) -> Result<()> {
    let (mid, codec, time, data) = match m {
        Media::Video { data, key, time } => {
            // Before the first full picture the rest means nothing.
            *started |= key;
            if !*started {
                return Ok(());
            }
            (video, Codec::H264, MediaTime::from_90khz(time * 9 / 100), data)
        }
        Media::Sound { data, at } => (sound, Codec::Opus, MediaTime::new(at, Frequency::FORTY_EIGHT_KHZ), data),
    };
    let Some(writer) = link.rtc.writer(mid) else { return Ok(()) };
    let pt = writer
        .payload_params()
        .find(|p| p.spec().codec == codec && (codec != Codec::H264 || p.spec().format.packetization_mode == Some(1)))
        .map(|p| p.pt())
        .ok_or_else(|| anyhow!("the other side does not know this format"))?;
    writer.write(pt, Instant::now(), time, data)?;
    Ok(())
}
