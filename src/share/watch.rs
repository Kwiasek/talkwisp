//! The side that watches.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use audiopus::{coder::Decoder as Opus, Channels, SampleRate};
use str0m::change::SdpOffer;
use str0m::media::{KeyframeRequestKind, MediaKind, Mid};
use str0m::{Event, IceConnectionState};

use super::codec::Decoder;
use super::link::Link;
use super::signal::Nat;
use super::sound::FRAME;
use super::Screen;
use crate::audio::Audio;

pub struct Watch {
    pub client: u16,
    pub call: u32,
    pub since: Instant,
    pub answered: bool,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Watch {
    pub fn new(client: u16, call: u32) -> Self {
        Self { client, call, since: Instant::now(), answered: false, task: None }
    }

    /// The other side described the connection. `drawn` is called for every new picture.
    pub fn connect(&mut self, sdp: String, other: Nat, screen: Screen, audio: Audio, answer: impl FnOnce(String, Nat) + Send + 'static, drawn: impl Fn() + Send + 'static, ended: impl FnOnce(String) + Send + 'static) {
        self.answered = true;
        self.task = Some(tokio::spawn(async move {
            let e = match run(sdp, other, screen, audio, answer, drawn).await {
                Ok(()) => String::new(),
                Err(e) => format!("{e:#}"),
            };
            ended(e);
        }));
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(t) = &self.task {
            t.abort();
        }
    }
}

async fn run(sdp: String, other: Nat, screen: Screen, audio: Audio, answer: impl FnOnce(String, Nat), drawn: impl Fn() + Send + 'static) -> Result<()> {
    let mut link = Link::new(300_000).await?;
    link.other_side(&sdp);
    let reply = link.rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(&sdp)?)?;
    link.open().await?;
    answer(reply.to_sdp_string(), link.nat);
    tracing::info!(own = ?link.nat, ?other, "Watching: connecting");

    // Decoding takes a few milliseconds, too long for the thread that receives packets.
    let (frames, rx) = mpsc::sync_channel::<Arc<[u8]>>(30);
    let broken = Arc::new(AtomicBool::new(false));
    let b = broken.clone();
    std::thread::Builder::new().name("share-decoder".into()).spawn(move || {
        let mut decoder = None;
        while let Ok(data) = rx.recv() {
            if decoder.is_none() {
                decoder = Decoder::new().inspect_err(|error| tracing::warn!(%error, "No decoder")).ok();
            }
            let Some(d) = &mut decoder else { continue };
            match d.decode(&data) {
                Ok(Some(p)) => {
                    *screen.lock().unwrap() = Some(p);
                    drawn();
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::info!(%error, "Picture not decoded");
                    decoder = None;
                    b.store(true, Relaxed);
                }
            }
        }
    })?;

    let mut opus = Opus::new(SampleRate::Hz48000, Channels::Stereo)?;
    let mut pcm = vec![0.0f32; FRAME * 6];
    let made = Instant::now();
    let (mut events, mut connected, mut video): (_, _, Option<Mid>) = (Vec::new(), false, None);
    let mut asked = Instant::now();
    loop {
        let until = link.flush(&mut events).await?;
        for e in events.drain(..) {
            match e {
                Event::Connected => {
                    connected = true;
                    tracing::info!("Watching: connected");
                }
                Event::IceConnectionStateChange(IceConnectionState::Disconnected) => bail!(tr!("The connection was lost")),
                Event::MediaAdded(m) if m.kind == MediaKind::Video => video = Some(m.mid),
                Event::MediaData(d) if Some(d.mid) == video => {
                    // After a gap the picture would be damaged until the next full one.
                    if !d.contiguous || frames.try_send(d.data).is_err() {
                        broken.store(true, Relaxed);
                    }
                }
                Event::MediaData(d) => {
                    if let Ok(n) = decode(&mut opus, &d.data, &mut pcm) {
                        audio.stream(&pcm[..n * 2]);
                    }
                }
                _ => {}
            }
        }
        if !link.rtc.is_alive() || (!connected && made.elapsed() > Duration::from_secs(20)) {
            tracing::info!(own = ?link.nat, ?other, "Watching: no connection");
            bail!(tr!("No direct connection could be made. One of the networks probably does not allow it."));
        }
        if broken.load(Relaxed) && asked.elapsed() > Duration::from_millis(400) {
            if let Some(mut w) = video.and_then(|m| link.rtc.writer(m)) {
                if w.request_keyframe(None, KeyframeRequestKind::Pli).is_ok() {
                    broken.store(false, Relaxed);
                    asked = Instant::now();
                    continue;
                }
            }
        }
        link.receive(until.min(Instant::now() + Duration::from_millis(200))).await?;
    }
}

fn decode(opus: &mut Opus, data: &[u8], pcm: &mut [f32]) -> Result<usize> {
    Ok(opus.decode_float(Some(data.try_into()?), pcm.try_into()?, false)?)
}
