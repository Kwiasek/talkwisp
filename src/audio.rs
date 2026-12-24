//! Microphone -> Opus -> network, and network -> speakers.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc as std_mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use audiopus::coder::Encoder;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, Stream};
use tokio::sync::mpsc;
use tsclientlib::audio::AudioHandler;
use tsclientlib::ClientId;
use tsproto_packets::packets::{AudioData, CodecType, InAudioBuf, OutAudio, OutPacket};

use crate::voice::{Clean, Voice};
use crate::settings::{Settings, VoiceMode};
use crate::sounds::Sound;

const RATE: u32 = 48_000;
/// 20 ms at 48 kHz, mono.
const FRAME: usize = 960;
/// How many frames to keep sending after silence (300 ms), so word endings are not cut off.
const HANGOVER: u32 = 15;

/// The sound waiting for the echo canceller is limited to 200 ms.
const PLAYED_LIMIT: usize = 9600;

/// Who hears a whisper. Empty means the person who whispered last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Targets {
    pub channels: Vec<u64>,
    pub clients: Vec<u16>,
}

impl Targets {
    pub fn is_empty(&self) -> bool {
        self.channels.is_empty() && self.clients.is_empty()
    }
}

/// 48 kHz stereo from the network, with a small reserve because packets come unevenly.
#[derive(Default)]
struct StreamSound {
    queue: VecDeque<f32>,
    playing: bool,
    /// Volume lowered by the user, from 0 (full) to 1 (silent).
    lowered: f32,
}

impl StreamSound {
    const RESERVE: usize = 48 * 2 * 60;
    const LIMIT: usize = 48 * 2 * 350;

    fn push(&mut self, pcm: &[f32]) {
        self.queue.extend(pcm);
        // Too much waiting sound would lag behind the picture.
        if self.queue.len() > Self::LIMIT {
            self.queue.drain(..self.queue.len() - Self::RESERVE);
        }
    }

    fn mix(&mut self, mix: &mut [f32], volume: f32) {
        self.playing |= self.queue.len() >= Self::RESERVE;
        if !self.playing || self.queue.len() < mix.len() {
            self.playing = false;
            return;
        }
        let volume = volume * (1.0 - self.lowered);
        let part = self.queue.drain(..mix.len());
        for (m, s) in mix.iter_mut().zip(part) {
            *m += s * volume;
        }
    }
}

/// State shared with the audio threads.
#[derive(Default)]
pub struct Shared {
    handler: Mutex<AudioHandler<ClientId>>,
    /// Unique IDs of the people on the server, to recognize those the user silenced or made louder.
    people: Mutex<HashMap<ClientId, String>>,
    sink: Mutex<Option<mpsc::Sender<OutPacket>>>,
    config: Mutex<Settings>,
    pub muted: AtomicBool,
    pub deaf: AtomicBool,
    pub transmitting: AtomicBool,
    pub ptt_down: AtomicBool,
    pub whisper_to: Mutex<Targets>,
    /// The whisper hotkey is held.
    pub whisper_down: AtomicBool,
    /// Whispering was switched on with the button.
    pub whisper_on: AtomicBool,
    /// Who whispers to us, and when the last packet came.
    whispers: Mutex<HashMap<u16, Instant>>,
    last_whisper: Mutex<Option<u16>>,
    /// Sound sent to the speakers, for the echo canceller.
    played: Mutex<Vec<f32>>,
    /// Event sounds being played: 48 kHz mono samples and the position.
    effects: Mutex<Vec<(Vec<f32>, usize)>>,
    /// Sound of the screen we watch.
    stream: Mutex<StreamSound>,
    output_ok: AtomicBool,
    input_failed: AtomicBool,
    output_failed: AtomicBool,
    level_db: AtomicU32,
}

enum Cmd {
    Configure,
    Active(bool),
    Test(bool),
}

#[derive(Clone)]
pub struct Audio {
    pub shared: Arc<Shared>,
    tx: std_mpsc::Sender<Cmd>,
}

impl Audio {
    /// `on_error` gets a message when a device cannot be opened.
    pub fn start(settings: Settings, on_error: impl Fn(String) + Send + 'static) -> Self {
        let shared = Arc::new(Shared::default());
        *shared.config.lock().unwrap() = settings;
        let (tx, rx) = std_mpsc::channel();
        let s = shared.clone();
        std::thread::Builder::new()
            .name("audio".into())
            .spawn(move || device_loop(s, rx, on_error))
            .expect("cannot start the audio thread");
        Self { shared, tx }
    }

    pub fn configure(&self, settings: Settings) {
        *self.shared.config.lock().unwrap() = settings;
        let _ = self.tx.send(Cmd::Configure);
    }

    pub fn screen_sharing(&self) -> bool {
        self.shared.config.lock().unwrap().screen_sharing
    }

    fn silenced(&self, id: ClientId) -> bool {
        let people = self.shared.people.lock().unwrap();
        people.get(&id).is_some_and(|uid| self.shared.config.lock().unwrap().silenced.contains_key(uid))
    }

    fn volume_of(&self, id: ClientId) -> f32 {
        let people = self.shared.people.lock().unwrap();
        let config = self.shared.config.lock().unwrap();
        // The file can be edited by hand.
        people.get(&id).and_then(|uid| config.volumes.get(uid)).map_or(1.0, |v| if v.is_finite() { v.clamp(0.0, 2.0) } else { 1.0 })
    }

    pub fn connect(&self, sink: mpsc::Sender<OutPacket>) {
        self.shared.handler.lock().unwrap().reset();
        self.shared.people.lock().unwrap().clear();
        // Numbers of people and channels belong to one connection.
        // The switch stays on, so that speech meant for one person does not go to the channel.
        *self.shared.whisper_to.lock().unwrap() = Targets::default();
        *self.shared.last_whisper.lock().unwrap() = None;
        self.shared.whispers.lock().unwrap().clear();
        *self.shared.sink.lock().unwrap() = Some(sink);
        let _ = self.tx.send(Cmd::Active(true));
    }

    pub fn disconnect(&self) {
        *self.shared.sink.lock().unwrap() = None;
        self.shared.handler.lock().unwrap().reset();
        let _ = self.tx.send(Cmd::Active(false));
    }

    pub fn effect(&self, sound: Sound) {
        if !self.shared.config.lock().unwrap().sounds {
            return;
        }
        // While deafened, only confirmations of the user's own switches are heard.
        if self.shared.deaf.load(Relaxed) && !sound.is_own_action() {
            return;
        }
        let mut effects = self.shared.effects.lock().unwrap();
        if effects.len() < 4 {
            effects.push((sound.samples(), 0));
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn stream(&self, pcm: &[f32]) {
        if self.shared.output_ok.load(Relaxed) {
            self.shared.stream.lock().unwrap().push(pcm);
        }
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn stream_end(&self) {
        let mut s = self.shared.stream.lock().unwrap();
        s.queue.clear();
        s.playing = false;
    }

    pub fn set_stream_volume(&self, volume: f32) {
        self.shared.stream.lock().unwrap().lowered = 1.0 - volume.clamp(0.0, 1.0);
    }

    /// Waits for event sounds to finish; used when closing the program.
    pub fn drain(&self) {
        let until = Instant::now() + Duration::from_millis(1500);
        while Instant::now() < until && !self.shared.effects.lock().unwrap().is_empty() {
            std::thread::sleep(Duration::from_millis(10));
        }
        // The tail is already in the sound card's buffer.
        std::thread::sleep(Duration::from_millis(80));
    }

    /// Microphone level preview in the settings.
    pub fn test(&self, on: bool) {
        let _ = self.tx.send(Cmd::Test(on));
    }

    pub fn level_db(&self) -> f32 {
        f32::from_bits(self.shared.level_db.load(Relaxed))
    }

    pub fn play(&self, packet: InAudioBuf) {
        // Without a working output nobody drains the queues.
        if !self.shared.output_ok.load(Relaxed) {
            return;
        }
        let from = match packet.data().data() {
            AudioData::S2C { from, .. } if self.silenced(ClientId(*from)) => return,
            AudioData::S2C { from, .. } => ClientId(*from),
            AudioData::S2CWhisper { from, data, .. } => {
                if !self.shared.config.lock().unwrap().whispers || self.silenced(ClientId(*from)) {
                    return;
                }
                if data.len() > 1 {
                    self.shared.whispers.lock().unwrap().insert(*from, Instant::now());
                    *self.shared.last_whisper.lock().unwrap() = Some(*from);
                }
                ClientId(*from)
            }
            _ => return,
        };
        let volume = self.volume_of(from);
        let mut handler = self.shared.handler.lock().unwrap();
        if let Err(error) = handler.handle_packet(from, packet) {
            tracing::debug!(%error, "Rejected audio packet");
        }
        if let Some(q) = handler.get_mut_queues().get_mut(&from) {
            q.volume = volume;
        }
    }

    pub fn reply_to(&self) -> Option<u16> {
        *self.shared.last_whisper.lock().unwrap()
    }

    /// The server gives the numbers of people who left to others, who must not get the whisper
    /// or stay silenced.
    pub fn people(&self, snap: &crate::model::Snapshot) {
        *self.shared.people.lock().unwrap() = snap.clients.iter().map(|c| (ClientId(c.id), c.uid.clone())).collect();
        let here = |id: &u16| snap.clients.iter().any(|c| c.id == *id);
        let mut to = self.shared.whisper_to.lock().unwrap();
        to.clients.retain(here);
        to.channels.retain(|id| snap.channels.iter().any(|c| c.id == *id));
        let mut last = self.shared.last_whisper.lock().unwrap();
        *last = last.filter(here);
    }

    pub fn can_whisper(&self) -> bool {
        !self.shared.whisper_to.lock().unwrap().is_empty() || self.shared.last_whisper.lock().unwrap().is_some()
    }

    /// People whispering to us right now.
    pub fn whispering(&self) -> Vec<u16> {
        let mut w = self.shared.whispers.lock().unwrap();
        w.retain(|_, at| at.elapsed() < Duration::from_millis(400));
        let mut v: Vec<u16> = w.keys().copied().collect();
        v.sort_unstable();
        v
    }

    pub fn talking(&self) -> Vec<u16> {
        let mut v: Vec<u16> =
            self.shared.handler.lock().unwrap().get_queues().keys().map(|c| c.0).collect();
        v.sort_unstable();
        v
    }
}

/// Names of the microphones and speakers.
///
/// Runs on its own thread because cpal switches COM on the calling thread to apartment mode.
/// The thread pool is shared with Windows, which cannot open the microphone on such a thread.
pub fn device_names() -> (Vec<String>, Vec<String>) {
    std::thread::spawn(list_devices).join().unwrap_or_default()
}

fn list_devices() -> (Vec<String>, Vec<String>) {
    let host = cpal::default_host();
    let names = |it: Vec<Device>| {
        it.iter().filter_map(|d| d.description().ok().map(|d| d.name().to_string())).collect()
    };
    (
        names(host.input_devices().map(|d| d.collect()).unwrap_or_default()),
        names(host.output_devices().map(|d| d.collect()).unwrap_or_default()),
    )
}

fn device_loop(shared: Arc<Shared>, rx: std_mpsc::Receiver<Cmd>, on_error: impl Fn(String)) {
    let (mut active, mut test) = (false, false);
    let mut input: Option<Stream> = None;
    let mut output: Option<Stream> = None;
    let mut opened = (None, None);
    let mut retry_at = Instant::now();
    let mut reported = false;
    let mut failures = 0u32;
    loop {
        match rx.recv_timeout(Duration::from_millis(10)) {
            Ok(Cmd::Active(on)) => {
                active = on;
                reported = false;
                retry_at = Instant::now();
            }
            Ok(Cmd::Test(on)) => {
                test = on;
                retry_at = Instant::now();
            }
            Ok(Cmd::Configure) => {
                // Closing a stream waits for its callback, which reads the settings,
                // so the lock must not be held here.
                let wanted = {
                    let c = shared.config.lock().unwrap();
                    (c.input_device.clone(), c.output_device.clone())
                };
                if wanted != opened {
                    tracing::info!("Changing the audio devices");
                    (input, output) = (None, None);
                    reported = false;
                    retry_at = Instant::now();
                }
            }
            Err(std_mpsc::RecvTimeoutError::Timeout) => {}
            Err(std_mpsc::RecvTimeoutError::Disconnected) => return,
        }

        // The disconnect sound has to play after the connection has ended.
        let effects = !shared.effects.lock().unwrap().is_empty();
        let want_output = active || effects;
        if want_output && output.is_none() && !reported {
            retry_at = Instant::now();
        }

        // The microphone is open only while connected or being tested in the settings.
        if !active && !test {
            input = None;
            shared.transmitting.store(false, Relaxed);
        }
        if !want_output {
            output = None;
        }
        // A microphone failure must not stop the speakers, or the other way round.
        for (failed, stream) in [(&shared.input_failed, &mut input), (&shared.output_failed, &mut output)] {
            if failed.swap(false, Relaxed) {
                *stream = None;
                retry_at = Instant::now() + Duration::from_millis(500);
            }
        }
        if Instant::now() >= retry_at {
            retry_at = Instant::now() + Duration::from_secs(3);
            let c = shared.config.lock().unwrap().clone();
            opened = (c.input_device.clone(), c.output_device.clone());
            let mut errors = Vec::new();
            if input.is_none() && (active || test) {
                match open_input(&shared, c.input_device.as_deref()) {
                    Ok(s) => input = Some(s),
                    Err(e) => errors.push(trf!("Microphone: {error}", error = e)),
                }
            }
            if output.is_none() && want_output {
                match open_output(&shared, c.output_device.as_deref()) {
                    Ok(s) => output = Some(s),
                    Err(e) => errors.push(trf!("Speakers: {error}", error = e)),
                }
            }
            if errors.is_empty() {
                failures = 0;
            } else {
                failures += 1;
                tracing::warn!(failures, "{}", errors.join(". "));
                // The system has momentary errors; the first failure is retried quietly.
                if failures == 1 {
                    retry_at = Instant::now() + Duration::from_millis(300);
                } else {
                    shared.effects.lock().unwrap().clear();
                    if !reported {
                        reported = true;
                        on_error(errors.join(". "));
                    }
                }
            }
        }
        shared.output_ok.store(output.is_some(), Relaxed);
    }
}

/// The chosen device, or the default one when it is missing.
fn pick(devices: Vec<Device>, name: Option<&str>, default: Option<Device>) -> Option<Device> {
    name.and_then(|n| {
        devices.into_iter().find(|d| d.description().is_ok_and(|x| x.name() == n))
    })
    .or(default)
}

/// Whether the stream has to be reopened. Some drivers report a lost buffer
/// a dozen times a second although the sound keeps flowing.
fn breaks_stream(error: &cpal::Error) -> bool {
    use cpal::ErrorKind::*;
    !matches!(error.kind(), Xrun | DeviceChanged | RealtimeDenied)
}

fn open_input(shared: &Arc<Shared>, name: Option<&str>) -> Result<Stream> {
    let host = cpal::default_host();
    let devices = host.input_devices()?.collect();
    let device = pick(devices, name, host.default_input_device())
        .ok_or_else(|| anyhow!(tr!("device not found")))?;
    let config = device.default_input_config()?;
    if config.sample_format() != SampleFormat::F32 {
        return Err(anyhow!(trf!("unsupported format {format}", format = config.sample_format())));
    }
    let channels = config.channels() as usize;
    let mut resampler = Resampler::new(config.sample_rate(), RATE);
    let mut capture = Capture::new(shared.clone())?;
    let (mut mono, mut pending) = (Vec::new(), Vec::new());
    let failed = shared.clone();
    let stream = device.build_input_stream(
        config.config(),
        move |data: &[f32], _: &_| {
            mono.clear();
            mono.extend(data.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32));
            resampler.push(&mono, &mut pending);
            let full = pending.len() / FRAME * FRAME;
            for frame in pending[..full].chunks_exact_mut(FRAME) {
                capture.frame(frame);
            }
            pending.drain(..full);
        },
        move |error| {
            if breaks_stream(&error) {
                tracing::warn!(%error, "Microphone error");
                failed.input_failed.store(true, Relaxed);
            }
        },
        Some(Duration::from_secs(5)),
    )?;
    stream.play()?;
    Ok(stream)
}

fn open_output(shared: &Arc<Shared>, name: Option<&str>) -> Result<Stream> {
    let host = cpal::default_host();
    let devices = host.output_devices()?.collect();
    let device = pick(devices, name, host.default_output_device())
        .ok_or_else(|| anyhow!(tr!("device not found")))?;
    let config = device.default_output_config()?;
    if config.sample_format() != SampleFormat::F32 {
        return Err(anyhow!(trf!("unsupported format {format}", format = config.sample_format())));
    }
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let mut res = [Resampler::new(RATE, rate), Resampler::new(RATE, rate)];
    let mut ready = [VecDeque::<f32>::new(), VecDeque::new()];
    let s = shared.clone();
    let failed = shared.clone();
    let stream = device.build_output_stream(
        config.config(),
        move |data: &mut [f32], _: &_| {
            data.fill(0.0);
            let frames = data.len() / channels;
            let mut mix = [0.0f32; FRAME]; // 10 ms stereo
            while ready[0].len() < frames {
                mix.fill(0.0);
                s.handler.lock().unwrap().fill_buffer(&mut mix);
                let (volume, effects_volume, echo) = {
                    let c = s.config.lock().unwrap();
                    (if s.deaf.load(Relaxed) { 0.0 } else { c.volume }, c.sounds_volume, c.echo_cancel)
                };
                mix.iter_mut().for_each(|x| *x *= volume);
                s.stream.lock().unwrap().mix(&mut mix, volume);
                mix_effects(&mut s.effects.lock().unwrap(), &mut mix, effects_volume);
                if echo {
                    let mut played = s.played.lock().unwrap();
                    // Without a microphone nobody takes the sound away.
                    if played.len() >= PLAYED_LIMIT {
                        played.clear();
                    }
                    played.extend(mix.chunks_exact(2).map(|f| (f[0] + f[1]) / 2.0));
                }
                for (side, (r, out)) in res.iter_mut().zip(ready.iter_mut()).enumerate() {
                    let one: Vec<f32> = mix.iter().skip(side).step_by(2).copied().collect();
                    let mut tmp = Vec::new();
                    r.push(&one, &mut tmp);
                    out.extend(tmp);
                }
            }
            for frame in data.chunks_exact_mut(channels) {
                let l = ready[0].pop_front().unwrap_or(0.0);
                let r = ready[1].pop_front().unwrap_or(0.0);
                if channels == 1 {
                    frame[0] = ((l + r) / 2.0).clamp(-1.0, 1.0);
                } else {
                    frame[0] = l.clamp(-1.0, 1.0);
                    frame[1] = r.clamp(-1.0, 1.0);
                }
            }
        },
        move |error| {
            if breaks_stream(&error) {
                tracing::warn!(%error, "Audio output error");
                failed.output_failed.store(true, Relaxed);
            }
        },
        Some(Duration::from_secs(5)),
    )?;
    stream.play()?;
    Ok(stream)
}

/// Adds event sounds to the stereo buffer and removes finished ones.
fn mix_effects(effects: &mut Vec<(Vec<f32>, usize)>, mix: &mut [f32], volume: f32) {
    for (samples, pos) in effects.iter_mut() {
        for (frame, s) in mix.chunks_exact_mut(2).zip(&samples[*pos..]) {
            frame[0] += s * volume;
            frame[1] += s * volume;
        }
        *pos = (*pos + mix.len() / 2).min(samples.len());
    }
    effects.retain(|(s, pos)| *pos < s.len());
}

/// Linear interpolation that keeps its state between blocks.
struct Resampler {
    step: f64,
    pos: f64,
    last: f32,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Self {
        Self { step: from as f64 / to as f64, pos: 1.0, last: 0.0 }
    }

    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if input.is_empty() {
            return;
        }
        if self.step == 1.0 {
            out.extend_from_slice(input);
            return;
        }
        // Index 0 is the last sample of the previous block.
        let at = |i: usize| if i == 0 { self.last } else { input[i - 1] };
        while self.pos < input.len() as f64 {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            out.push(at(i) * (1.0 - t) + at(i + 1) * t);
            self.pos += self.step;
        }
        self.pos -= input.len() as f64;
        self.last = input[input.len() - 1];
    }
}

/// Decides whether a given frame should be sent.
#[derive(Default)]
struct Gate {
    hold: u32,
}

impl Gate {
    fn open(&mut self, mode: VoiceMode, level_db: f32, threshold_db: f32, ptt: bool) -> bool {
        match mode {
            VoiceMode::Always => true,
            VoiceMode::PushToTalk => ptt,
            VoiceMode::Activation => {
                if level_db >= threshold_db {
                    self.hold = HANGOVER;
                    true
                } else {
                    self.hold = self.hold.saturating_sub(1);
                    self.hold > 0
                }
            }
        }
    }
}

struct Capture {
    shared: Arc<Shared>,
    encoder: Encoder,
    gate: Gate,
    /// Cleans the microphone, together with the settings it was made for.
    voice: Option<(Clean, Voice)>,
    /// Where the current phrase goes.
    sending: Option<Route>,
}

#[derive(Clone, Debug, PartialEq)]
enum Route {
    Channel,
    Whisper(Targets),
}

impl Capture {
    fn new(shared: Arc<Shared>) -> Result<Self> {
        let mut encoder = Encoder::new(
            audiopus::SampleRate::Hz48000,
            audiopus::Channels::Mono,
            audiopus::Application::Voip,
        )?;
        encoder.enable_inband_fec()?;
        encoder.set_packet_loss_perc(5)?;
        Ok(Self { shared, encoder, gate: Gate::default(), voice: None, sending: None })
    }

    fn frame(&mut self, pcm: &mut [f32]) {
        let (mode, threshold, gain, clean) = {
            let c = self.shared.config.lock().unwrap();
            (c.mode, c.threshold_db, c.mic_gain, Clean { echo: c.echo_cancel, noise: c.noise, level: c.level })
        };
        if self.voice.as_ref().map(|v| v.0) != Some(clean) {
            self.voice = clean.any().then(|| (clean, Voice::new(clean)));
        }
        if let Some((_, voice)) = &mut self.voice {
            let mut played = std::mem::take(&mut *self.shared.played.lock().unwrap());
            voice.process(&mut played, pcm);
        }
        for s in pcm.iter_mut() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
        let level = rms_db(pcm);
        self.shared.level_db.store(level.to_bits(), Relaxed);

        let held = self.shared.whisper_down.load(Relaxed);
        let whisper = held || self.shared.whisper_on.load(Relaxed);
        // The whisper hotkey works like push to talk in every mode.
        let gate = self.gate.open(mode, level, threshold, self.shared.ptt_down.load(Relaxed)) || held;
        let on = gate && !self.shared.muted.load(Relaxed) && !self.shared.deaf.load(Relaxed);
        // A whisper without a recipient must never reach the channel.
        let route = match (on, whisper) {
            (false, _) => None,
            (true, false) => Some(Route::Channel),
            (true, true) => self.whisper_targets(held).map(Route::Whisper),
        };
        let open = route.is_some();
        if self.sending != route {
            if let Some(old) = self.sending.take() {
                // An empty packet marks the end of speech.
                self.send(&old, &[]);
            }
        }
        if let Some(route) = &route {
            let mut buf = [0u8; 1275];
            match self.encoder.encode_float(pcm, &mut buf[..]) {
                Ok(len) => self.send(route, &buf[..len]),
                Err(error) => tracing::warn!(%error, "Opus encoder error"),
            }
        }
        self.sending = route;
        let connected = self.shared.sink.lock().unwrap().is_some();
        self.shared.transmitting.store(open && connected, Relaxed);
    }

    /// Only the hotkey answers the last person; the switch needs a chosen recipient.
    fn whisper_targets(&self, held: bool) -> Option<Targets> {
        let chosen = self.shared.whisper_to.lock().unwrap().clone();
        if !chosen.is_empty() {
            return Some(chosen);
        }
        if !held {
            return None;
        }
        let last = (*self.shared.last_whisper.lock().unwrap())?;
        Some(Targets { channels: Vec::new(), clients: vec![last] })
    }

    fn send(&self, route: &Route, data: &[u8]) {
        if let Some(sink) = &*self.shared.sink.lock().unwrap() {
            let codec = CodecType::OpusVoice;
            let packet = OutAudio::new(&match route {
                Route::Channel => AudioData::C2S { id: 0, codec, data },
                Route::Whisper(to) => AudioData::C2SWhisper {
                    id: 0,
                    codec,
                    channels: to.channels.clone(),
                    clients: to.clients.clone(),
                    data,
                },
            });
            let _ = sink.try_send(packet);
        }
    }
}

fn rms_db(pcm: &[f32]) -> f32 {
    let mean = pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len().max(1) as f32;
    (10.0 * mean.max(1e-10).log10()).max(-100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silenced_people_are_recognized_by_identity() {
        let audio = Audio::start(Settings::default(), |_| {});
        let who = |uid: &str| HashMap::from([(ClientId(5), uid.to_string())]);
        *audio.shared.people.lock().unwrap() = who("loud");
        assert!(!audio.silenced(ClientId(5)));
        let mut s = Settings::default();
        s.silenced.insert("loud".into(), "Loud".into());
        audio.configure(s);
        assert!(audio.silenced(ClientId(5)));
        assert!(!audio.silenced(ClientId(6)));
        // Someone else got the same number after that person left.
        *audio.shared.people.lock().unwrap() = who("other");
        assert!(!audio.silenced(ClientId(5)));
    }

    #[test]
    fn volume_follows_the_person_and_not_the_number() {
        let audio = Audio::start(Settings::default(), |_| {});
        let mut s = Settings::default();
        s.volumes.insert("quiet".into(), 1.6);
        s.volumes.insert("broken".into(), 90.0);
        audio.configure(s);
        *audio.shared.people.lock().unwrap() =
            HashMap::from([(ClientId(5), "quiet".into()), (ClientId(6), "other".into()), (ClientId(7), "broken".into())]);
        assert_eq!([4, 5, 6, 7].map(|n| audio.volume_of(ClientId(n))), [1.0, 1.6, 1.0, 2.0]);
        *audio.shared.people.lock().unwrap() = HashMap::from([(ClientId(9), "quiet".into())]);
        assert_eq!([5, 9].map(|n| audio.volume_of(ClientId(n))), [1.0, 1.6]);
    }

    #[test]
    fn resampler_keeps_length_and_pitch_across_blocks() {
        for (from, to) in [(44_100u32, 48_000u32), (48_000, 44_100), (16_000, 48_000), (96_000, 48_000)] {
            let mut r = Resampler::new(from, to);
            let mut out = Vec::new();
            let sine: Vec<f32> = (0..from)
                .map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / from as f32).sin())
                .collect();
            for block in sine.chunks(441) {
                r.push(block, &mut out);
            }
            assert!((out.len() as i64 - to as i64).abs() <= 2, "{from}->{to}: {}", out.len());
            let crossings = out.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
            assert!((438..=441).contains(&crossings), "{from}->{to}: {crossings} Hz");
            // no clicks at block boundaries
            let max = 440.0 * std::f32::consts::TAU / to as f32 * 1.1;
            assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < max));
        }
    }

    #[test]
    fn stream_sound_waits_for_a_reserve_and_does_not_lag() {
        let mut s = StreamSound::default();
        let mut mix = [0.0; FRAME];
        s.push(&[0.5; FRAME]);
        s.mix(&mut mix, 1.0);
        assert_eq!(mix[0], 0.0, "too little to start");
        s.push(&vec![0.5; StreamSound::RESERVE]);
        s.mix(&mut mix, 0.5);
        assert_eq!(mix[0], 0.25);
        s.push(&vec![0.5; StreamSound::LIMIT]);
        assert_eq!(s.queue.len(), StreamSound::RESERVE);
        while s.playing {
            s.mix(&mut mix, 1.0);
        }
        assert!(s.queue.len() < FRAME);
    }

    #[test]
    fn effects_play_to_the_end_and_disappear() {
        let mut fx = vec![(vec![0.5; 1000], 0)];
        let mut mix = [0.0f32; FRAME];
        mix_effects(&mut fx, &mut mix, 0.5);
        assert!(mix.iter().all(|s| *s == 0.25));
        mix_effects(&mut fx, &mut mix, 0.5);
        assert_eq!(fx.len(), 1);
        mix_effects(&mut fx, &mut mix, 0.5);
        assert!(fx.is_empty());
    }

    #[test]
    fn gate_modes() {
        let mut g = Gate::default();
        assert!(!g.open(VoiceMode::Activation, -60.0, -40.0, false));
        assert!(g.open(VoiceMode::Activation, -30.0, -40.0, false));
        let tail = (0..50).take_while(|_| g.open(VoiceMode::Activation, -60.0, -40.0, false)).count();
        assert_eq!(tail as u32, HANGOVER - 1);
        assert!(!g.open(VoiceMode::PushToTalk, 0.0, -40.0, false));
        assert!(g.open(VoiceMode::PushToTalk, -90.0, -40.0, true));
    }

    #[test]
    fn capture_sends_voice_then_single_end_marker_and_respects_mute() {
        let shared = Arc::new(Shared::default());
        let (tx, mut rx) = mpsc::channel(100);
        *shared.sink.lock().unwrap() = Some(tx);
        shared.config.lock().unwrap().mode = VoiceMode::Always;
        let mut c = Capture::new(shared.clone()).unwrap();
        let mut tone: Vec<f32> = (0..FRAME).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for _ in 0..3 {
            c.frame(&mut tone);
        }
        shared.muted.store(true, Relaxed);
        for _ in 0..3 {
            c.frame(&mut tone);
        }
        let mut sizes = Vec::new();
        while let Ok(p) = rx.try_recv() {
            sizes.push(p.content().len());
        }
        assert_eq!(sizes.len(), 4, "3 voice frames + end marker: {sizes:?}");
        assert!(sizes[3] < sizes[2]);
        assert!(!shared.transmitting.load(Relaxed));
    }

    #[test]
    fn whispers_never_reach_the_channel() {
        use tsproto_packets::packets::PacketType::{Voice, VoiceWhisper};
        let shared = Arc::new(Shared::default());
        let (tx, mut rx) = mpsc::channel(100);
        *shared.sink.lock().unwrap() = Some(tx);
        shared.config.lock().unwrap().mode = VoiceMode::Always;
        let mut c = Capture::new(shared.clone()).unwrap();
        let mut tone = vec![0.3; FRAME];
        let mut kinds = |c: &mut Capture| {
            c.frame(&mut tone);
            std::iter::from_fn(|| rx.try_recv().ok()).map(|p| p.header().packet_type()).collect::<Vec<_>>()
        };
        assert_eq!(kinds(&mut c), [Voice]);
        // Nobody chosen and nobody has whispered yet: silence, after ending the phrase.
        shared.whisper_down.store(true, Relaxed);
        assert_eq!(kinds(&mut c), [Voice]);
        assert_eq!(kinds(&mut c), []);
        *shared.last_whisper.lock().unwrap() = Some(9);
        assert_eq!(c.whisper_targets(true).unwrap().clients, [9]);
        shared.whisper_to.lock().unwrap().channels.push(4);
        assert_eq!(c.whisper_targets(true).unwrap(), Targets { channels: vec![4], clients: vec![] });
        assert_eq!(kinds(&mut c), [VoiceWhisper]);
        // The end of the whisper goes to its recipients, then the voice returns to the channel.
        shared.whisper_down.store(false, Relaxed);
        assert_eq!(kinds(&mut c), [VoiceWhisper, Voice]);
        shared.muted.store(true, Relaxed);
        shared.whisper_down.store(true, Relaxed);
        assert_eq!(kinds(&mut c), [Voice]);
    }

    #[test]
    fn glitches_do_not_close_the_stream() {
        use cpal::ErrorKind::*;
        for kind in [Xrun, DeviceChanged, RealtimeDenied] {
            assert!(!breaks_stream(&kind.into()), "{kind:?}");
        }
        for kind in [DeviceNotAvailable, StreamInvalidated, BackendError] {
            assert!(breaks_stream(&kind.into()), "{kind:?}");
        }
    }

    /// On real devices: `cargo test real_ -- --ignored --test-threads=1`.
    fn real(before: bool, during: bool, device: Option<String>) {
        let mut s = Settings::default();
        s.mode = VoiceMode::Always;
        s.output_device = device;
        let audio = Audio::start(s.clone(), |e| println!("ERROR {e}"));
        let settings = |s: &Settings| {
            audio.test(true);
            device_names();
            std::thread::sleep(Duration::from_millis(700));
            audio.test(false);
            audio.configure(s.clone());
        };
        if before {
            settings(&s);
        }
        let (tx, mut rx) = mpsc::channel(5000);
        audio.connect(tx);
        std::thread::sleep(Duration::from_millis(1200));
        if during {
            settings(&s);
        }
        while rx.try_recv().is_ok() {}
        let (mut ok, mut sent) = (0, 0);
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(150));
            ok += audio.shared.output_ok.load(Relaxed) as u32;
            while rx.try_recv().is_ok() {
                sent += 1;
            }
        }
        // Sounds leave the queue only when the speakers really consume them.
        s.sounds_volume = 0.0;
        audio.configure(s);
        audio.effect(Sound::Muted);
        audio.drain();
        let left = audio.shared.effects.lock().unwrap().len();
        println!("speakers open {ok}/20, voice packets {sent} of about 150, sounds left {left}");
        assert!(ok == 20 && sent > 130 && left == 0);
    }

    #[test]
    #[ignore = "needs speakers and a microphone"]
    fn real_plain() {
        real(false, false, None);
    }

    #[test]
    #[ignore = "needs speakers and a microphone"]
    fn real_settings_before() {
        real(true, false, None);
    }

    #[test]
    #[ignore = "needs speakers and a microphone"]
    fn real_settings_during() {
        real(false, true, None);
    }

    #[test]
    #[ignore = "needs speakers and a microphone"]
    fn real_named_device() {
        let name = device_names().1.into_iter().next();
        real(true, true, name);
    }

    /// Changing a device closes streams whose callbacks read the settings.
    #[test]
    #[ignore = "needs speakers and a microphone"]
    fn real_change_devices() {
        let (inputs, outputs) = device_names();
        let mut s = Settings::default();
        s.mode = VoiceMode::Always;
        let audio = Audio::start(s.clone(), |e| println!("ERROR {e}"));
        let (tx, mut rx) = mpsc::channel(5000);
        audio.connect(tx);
        std::thread::sleep(Duration::from_millis(1000));
        let (done, finished) = std_mpsc::channel();
        std::thread::spawn(move || {
            for i in 0..12 {
                s.input_device = inputs.get(i % (inputs.len() + 1)).cloned();
                s.output_device = outputs.get(i / 2 % (outputs.len() + 1)).cloned();
                audio.configure(s.clone());
                std::thread::sleep(Duration::from_millis(400));
            }
            (s.input_device, s.output_device) = (None, None);
            audio.configure(s);
            std::thread::sleep(Duration::from_millis(1500));
            while rx.try_recv().is_ok() {}
            std::thread::sleep(Duration::from_millis(1000));
            let sent = std::iter::from_fn(|| rx.try_recv().ok()).count();
            let _ = done.send((sent, audio.shared.output_ok.load(Relaxed)));
        });
        let (sent, speakers) = finished.recv_timeout(Duration::from_secs(25)).expect("the program froze");
        println!("voice packets {sent} of about 50, speakers {speakers}");
        assert!(sent > 40 && speakers);
    }
}
