//! Cleans the microphone: removes the sound of the speakers and noise, and boosts quiet speech.

use sonora::config::{AdaptiveDigital, EchoCanceller, GainController2, MaxProcessingRate, NoiseSuppression, Pipeline};
use sonora::{AudioProcessing, Config, StreamConfig};

/// 10 ms at 48 kHz, the unit the library works in.
const PART: usize = 480;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clean {
    pub echo: bool,
    pub noise: bool,
    pub level: bool,
}

impl Clean {
    pub fn any(self) -> bool {
        self.echo || self.noise || self.level
    }
}

pub struct Voice {
    apm: AudioProcessing,
    /// Played sound that does not fill a whole part yet.
    played: Vec<f32>,
    out: [f32; PART],
}

impl Voice {
    pub fn new(clean: Clean) -> Self {
        let mono = StreamConfig::new(48_000, 1);
        let config = Config {
            // The default rate would cut off everything above 16 kHz.
            pipeline: Pipeline { maximum_internal_processing_rate: MaxProcessingRate::Rate48kHz, ..Default::default() },
            echo_canceller: clean.echo.then(EchoCanceller::default),
            noise_suppression: clean.noise.then(NoiseSuppression::default),
            gain_controller2: clean.level.then(|| GainController2 {
                adaptive_digital: Some(AdaptiveDigital::default()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let apm = AudioProcessing::builder().config(config).capture_config(mono).render_config(mono).build();
        Self { apm, played: Vec::new(), out: [0.0; PART] }
    }

    /// `played` is what went to the speakers since the last call; `mic` is cleaned in place.
    pub fn process(&mut self, played: &mut Vec<f32>, mic: &mut [f32]) {
        self.played.append(played);
        let full = self.played.len() / PART * PART;
        for part in self.played[..full].chunks_exact(PART) {
            if let Err(error) = self.apm.process_render_f32(&[part], &mut [&mut self.out]) {
                tracing::debug!(?error, "Echo canceller refused the played sound");
            }
        }
        self.played.drain(..full);
        for part in mic.chunks_exact_mut(PART) {
            match self.apm.process_capture_f32(&[&*part], &mut [&mut self.out]) {
                Ok(()) => part.copy_from_slice(&self.out),
                Err(error) => tracing::debug!(?error, "Echo canceller refused the microphone"),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Noise in syllables, a stand-in for speech.
    fn speech(seconds: usize, seed: u32, rate: f32) -> Vec<f32> {
        let (mut n, mut low) = (seed, 0.0f32);
        (0..seconds * 48_000)
            .map(|i| {
                n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                low += ((n >> 16) as f32 / 32768.0 - 1.0 - low) * 0.2;
                let t = i as f32 / 48_000.0;
                low * 0.6 * (t * rate * std::f32::consts::TAU).sin().max(0.0)
            })
            .collect()
    }

    fn power(x: &[f32]) -> f32 {
        10.0 * (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).max(1e-12).log10()
    }

    const ECHO: Clean = Clean { echo: true, noise: false, level: false };

    fn run(clean: Clean, far: &[f32], mic: &[f32]) -> Vec<f32> {
        let mut echo = Voice::new(clean);
        let mut out = mic.to_vec();
        for (f, m) in far.chunks_exact(960).zip(out.chunks_exact_mut(960)) {
            echo.process(&mut f.to_vec(), m);
        }
        out
    }

    #[test]
    fn echo_disappears_and_own_voice_stays() {
        let far = speech(8, 1, 3.0);
        let near = speech(8, 99, 2.2);
        // The room: 70 ms later, quieter, with one reflection.
        let echo: Vec<f32> = (0..far.len())
            .map(|i| {
                let at = |d: usize| i.checked_sub(d).map_or(0.0, |j| far[j]);
                0.4 * at(3360) + 0.15 * at(4100)
            })
            .collect();
        let end = 5 * 48_000..8 * 48_000;

        let out = run(ECHO, &far, &echo);
        let removed = power(&echo[end.clone()]) - power(&out[end.clone()]);
        assert!(removed > 20.0, "echo is quieter by {removed} dB");

        // Nothing is played, so the voice has to pass.
        let out = run(ECHO, &vec![0.0; near.len()], &near);
        let lost = power(&near[end.clone()]) - power(&out[end]);
        assert!(lost.abs() < 3.0, "voice changed by {lost} dB");
    }

    #[test]
    fn noise_disappears_and_voice_stays() {
        let clean = Clean { echo: false, noise: true, level: false };
        let quiet = vec![0.0; 8 * 48_000];
        let mut n = 7u32;
        let hiss: Vec<f32> = quiet
            .iter()
            .map(|_| {
                n = n.wrapping_mul(1664525).wrapping_add(1013904223);
                ((n >> 16) as f32 / 32768.0 - 1.0) * 0.02
            })
            .collect();
        let end = 5 * 48_000..8 * 48_000;
        let out = run(clean, &quiet, &hiss);
        let removed = power(&hiss[end.clone()]) - power(&out[end.clone()]);
        println!("noise {removed} dB");
        assert!(removed > 8.0, "noise is quieter by {removed} dB");

        let near = speech(8, 99, 2.2);
        let mixed: Vec<f32> = near.iter().zip(&hiss).map(|(a, b)| a + b).collect();
        let lost = power(&near[end.clone()]) - power(&run(clean, &quiet, &mixed)[end]);
        println!("voice {lost} dB");
        assert!(lost.abs() < 4.0, "voice changed by {lost} dB");
    }

    #[test]
    fn quiet_speech_gets_louder() {
        let clean = Clean { echo: false, noise: true, level: true };
        let near = speech(10, 99, 2.2);
        let end = 7 * 48_000..10 * 48_000;
        // Loudness before and after.
        let levels = |gain: f32| {
            let mic: Vec<f32> = near.iter().map(|s| s * gain).collect();
            let out = run(clean, &vec![0.0; mic.len()], &mic);
            assert!(out.iter().all(|s| s.abs() <= 1.0));
            (power(&mic[end.clone()]), power(&out[end.clone()]))
        };
        // Real speech gains more, see `real_speech`; this noise only partly passes for it.
        let (before, after) = levels(0.1);
        assert!(after - before > 4.0, "from {before} to {after} dB");
        let (before, after) = levels(3.0);
        assert!((after - before).abs() < 4.0, "from {before} to {after} dB");
    }

    /// `TALKWISP_WAV` is a recording of speech, 48 kHz, 16 bit, mono.
    #[test]
    #[ignore]
    fn real_speech() {
        let file = std::fs::read(std::env::var("TALKWISP_WAV").unwrap()).unwrap();
        let near: Vec<f32> = file[46..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect();
        let quiet = vec![0.0; near.len()];
        let second = |x: &[f32]| x.chunks(3 * 48_000).map(|c| power(c).round() as i32).collect::<Vec<_>>();
        println!("before {:?}", second(&near));
        for gain in [0.03, 0.1, 0.3, 1.0, 2.0] {
            let mic: Vec<f32> = near.iter().map(|s| (s * gain).clamp(-1.0, 1.0)).collect();
            let level = run(Clean { echo: false, noise: true, level: true }, &quiet, &mic);
            let noise = run(Clean { echo: false, noise: true, level: false }, &quiet, &mic);
            println!("x{gain}: noise only {:?}, level {:?}", second(&noise), second(&level));
        }
    }

    #[test]
    fn high_tones_survive() {
        let tone: Vec<f32> = (0..3 * 48_000).map(|i| 0.2 * (i as f32 * 18_000.0 / 48_000.0 * std::f32::consts::TAU).sin()).collect();
        let out = run(ECHO, &vec![0.0; tone.len()], &tone);
        let lost = power(&tone[48_000..]) - power(&out[48_000..]);
        assert!(lost.abs() < 3.0, "changed by {lost} dB");
    }

    /// Run in release mode: `cargo test --release -- --ignored voice_speed --nocapture`.
    #[test]
    #[ignore]
    fn voice_speed() {
        let far = speech(10, 1, 3.0);
        let start = std::time::Instant::now();
        run(Clean { echo: true, noise: true, level: true }, &far, &far);
        let share = start.elapsed().as_secs_f32() * 10.0;
        println!("one core busy {share:.2}%");
        assert!(share < 5.0);
    }
}
