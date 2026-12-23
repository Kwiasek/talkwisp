//! Removes the sound of the speakers from the microphone.

use sonora::config::EchoCanceller;
use sonora::{AudioProcessing, Config, StreamConfig};

/// 10 ms at 48 kHz, the unit the canceller works in.
const PART: usize = 480;

pub struct Echo {
    apm: AudioProcessing,
    /// Played sound that does not fill a whole part yet.
    played: Vec<f32>,
    out: [f32; PART],
}

impl Echo {
    pub fn new() -> Self {
        let mono = StreamConfig::new(48_000, 1);
        let config = Config { echo_canceller: Some(EchoCanceller::default()), ..Default::default() };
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

    fn run(far: &[f32], mic: &[f32]) -> Vec<f32> {
        let mut echo = Echo::new();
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

        let out = run(&far, &echo);
        let removed = power(&echo[end.clone()]) - power(&out[end.clone()]);
        assert!(removed > 20.0, "echo is quieter by {removed} dB");

        // Nothing is played, so the voice has to pass.
        let out = run(&vec![0.0; near.len()], &near);
        let lost = power(&near[end.clone()]) - power(&out[end]);
        assert!(lost.abs() < 3.0, "voice changed by {lost} dB");
    }

    /// Run in release mode: `cargo test --release -- --ignored echo_speed --nocapture`.
    #[test]
    #[ignore]
    fn echo_speed() {
        let far = speech(10, 1, 3.0);
        let start = std::time::Instant::now();
        run(&far, &far);
        let share = start.elapsed().as_secs_f32() * 10.0;
        println!("one core busy {share:.2}%");
        assert!(share < 5.0);
    }
}
