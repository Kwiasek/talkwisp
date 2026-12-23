//! Sound of the shared application, or of the whole system without Talkwisp.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use audiopus::coder::Encoder;
use audiopus::{Application, Bitrate, Channels, SampleRate};
use wasapi::{AudioClient, Direction, SampleType, StreamMode, WaveFormat};

/// 20 ms of stereo at 48 kHz.
pub const FRAME: usize = 960 * 2;

/// Sends encoded packets until stopped. `process` = `None` means everything except this program,
/// so that people do not hear themselves.
pub fn run(process: Option<u32>, stop: Arc<AtomicBool>, mut send: impl FnMut(Vec<u8>)) -> Result<()> {
    let fail = |e: wasapi::WasapiError| anyhow!("{e}");
    wasapi::initialize_mta().ok()?;
    let mut encoder = Encoder::new(SampleRate::Hz48000, Channels::Stereo, Application::Audio)?;
    encoder.set_bitrate(Bitrate::BitsPerSecond(128_000))?;
    let format = WaveFormat::new(32, 32, SampleType::Float, 48000, 2, None);
    let (id, only) = process.map_or((std::process::id(), false), |id| (id, true));
    let mut client = AudioClient::new_application_loopback_client(id, only).map_err(fail)?;
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
    client.initialize_client(&format, Direction::Capture, mode, None).map_err(fail)?;
    let ready = client.set_get_eventhandle().map_err(fail)?;
    let capture = client.get_audiocaptureclient().map_err(fail)?;
    client.start_stream().map_err(fail)?;
    let mut queue: VecDeque<u8> = VecDeque::new();
    let mut packet = [0u8; 1500];
    while !stop.load(Relaxed) {
        // While nothing plays, Windows may stay silent; then there is nothing to send.
        let _ = ready.wait_for_event(200);
        while capture.get_next_packet_size().map_err(fail)?.unwrap_or(0) > 0 {
            capture.read_from_device_to_deque(&mut queue).map_err(fail)?;
        }
        while queue.len() >= FRAME * 4 {
            let raw: Vec<u8> = queue.drain(..FRAME * 4).collect();
            let pcm: Vec<f32> = raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
            let n = encoder.encode_float(&pcm, &mut packet)?;
            send(packet[..n].to_vec());
        }
    }
    let _ = client.stop_stream();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Plays a short system sound in another program and listens to that program only,
    /// and then to everything except this program.
    #[test]
    #[ignore]
    fn real_sound_of_one_program() {
        for whole in [false, true] {
            let play = "$p = New-Object Media.SoundPlayer 'C:\\Windows\\Media\\Windows Notify.wav'; Start-Sleep -Milliseconds 900; $p.PlaySync()";
            // Programs started by this one are left out together with it, so the second player
            // has to be started by the system.
            let script = if whole {
                let line = format!("powershell -NoProfile -WindowStyle Hidden -Command \"{play}\"");
                format!("Invoke-CimMethod Win32_Process Create -Arguments @{{CommandLine='{}'}} | Out-Null", line.replace('\'', "''"))
            } else {
                play.to_string()
            };
            let mut player = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &script]).spawn().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let (s, begin) = (stop.clone(), Instant::now());
            let mut opus = audiopus::coder::Decoder::new(SampleRate::Hz48000, Channels::Stereo).unwrap();
            let (mut packets, mut loudest) = (0, 0.0f32);
            let process = (!whole).then_some(player.id());
            let ender = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(4));
                s.store(true, Relaxed);
            });
            run(process, stop, |p| {
                packets += 1;
                let mut pcm = vec![0.0f32; FRAME];
                opus.decode_float(Some((&p[..]).try_into().unwrap()), (&mut pcm[..]).try_into().unwrap(), false).unwrap();
                loudest = pcm.iter().fold(loudest, |m, x| m.max(x.abs()));
            })
            .unwrap();
            ender.join().unwrap();
            let _ = player.wait();
            println!("whole system: {whole}, {packets} packets in {:?}, loudest {loudest:.3}", begin.elapsed());
            assert!(packets > 10 && loudest > 0.001);
        }
    }

    /// Talkwisp's own sound must not come back to the people who are talking.
    /// Listening to this program alone proves that it was really playing.
    #[test]
    #[ignore]
    fn real_own_sound_is_left_out() {
        use crate::{audio::Audio, settings::Settings, sounds::Sound};
        let audio = Audio::start(Settings::default(), |e| println!("{e}"));
        let (sink, _keep) = tokio::sync::mpsc::channel(10);
        audio.connect(sink);
        std::thread::sleep(Duration::from_millis(1500));
        let listen = |process: Option<u32>| {
            std::thread::spawn(move || {
                let (stop, begin) = (Arc::new(AtomicBool::new(false)), Instant::now());
                let mut opus = audiopus::coder::Decoder::new(SampleRate::Hz48000, Channels::Stereo).unwrap();
                let mut loudest = 0.0f32;
                let s = stop.clone();
                run(process, stop, |p| {
                    let mut pcm = vec![0.0f32; FRAME];
                    opus.decode_float(Some((&p[..]).try_into().unwrap()), (&mut pcm[..]).try_into().unwrap(), false).unwrap();
                    loudest = pcm.iter().fold(loudest, |m, x| m.max(x.abs()));
                    s.store(begin.elapsed() > Duration::from_secs(4), Relaxed);
                })
                .unwrap();
                loudest
            })
        };
        let (own, others) = (listen(Some(std::process::id())), listen(None));
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(900));
            audio.effect(Sound::Connected);
        }
        let (own, others) = (own.join().unwrap(), others.join().unwrap());
        println!("own program {own:.4}, everything else {others:.4}");
        assert!(own > 0.01, "nothing was played");
        assert!(others < own / 20.0, "own sound is shared (or something else was playing)");
    }
}
