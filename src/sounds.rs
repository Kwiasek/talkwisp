//! Short event signals, synthesised on the fly.

const RATE: f32 = 48_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sound {
    Connected,
    Disconnected,
    Joined,
    Left,
    Moved,
    Message,
    Poke,
    Muted,
    Unmuted,
    Deafened,
    Undeafened,
}

impl Sound {
    pub fn is_own_action(self) -> bool {
        matches!(
            self,
            Self::Muted | Self::Unmuted | Self::Deafened | Self::Undeafened | Self::Disconnected
        )
    }

    /// Notes: frequency in Hz, start and length in seconds.
    fn notes(self) -> &'static [(f32, f32, f32)] {
        match self {
            Self::Connected => &[(392.0, 0.0, 0.25), (523.3, 0.09, 0.25), (784.0, 0.18, 0.4)],
            Self::Disconnected => &[(523.3, 0.0, 0.25), (392.0, 0.1, 0.25), (261.6, 0.2, 0.4)],
            Self::Joined => &[(587.3, 0.0, 0.16), (880.0, 0.08, 0.3)],
            Self::Left => &[(880.0, 0.0, 0.16), (587.3, 0.08, 0.3)],
            Self::Moved => &[(659.3, 0.0, 0.14), (987.8, 0.07, 0.14), (659.3, 0.14, 0.26)],
            Self::Message => &[(1318.5, 0.0, 0.22)],
            Self::Poke => &[(987.8, 0.0, 0.14), (987.8, 0.15, 0.14), (1318.5, 0.3, 0.3)],
            Self::Muted => &[(440.0, 0.0, 0.1), (330.0, 0.06, 0.16)],
            Self::Unmuted => &[(330.0, 0.0, 0.1), (440.0, 0.06, 0.16)],
            Self::Deafened => &[(330.0, 0.0, 0.1), (220.0, 0.06, 0.2)],
            Self::Undeafened => &[(220.0, 0.0, 0.1), (330.0, 0.06, 0.2)],
        }
    }

    pub fn samples(self) -> Vec<f32> {
        let end = self.notes().iter().map(|n| n.1 + n.2).fold(0.0, f32::max);
        let mut out = vec![0.0; (end * RATE) as usize];
        for &(freq, start, len) in self.notes() {
            let first = (start * RATE) as usize;
            for (i, s) in out[first..].iter_mut().take((len * RATE) as usize).enumerate() {
                let t = i as f32 / RATE;
                // Soft start, exponential decay and a fade to zero.
                let env = (t / 0.004).min(1.0) * (-5.0 * t / len).exp() * (1.0 - t / len);
                let w = std::f32::consts::TAU * freq * t;
                *s += 0.3 * env * (w.sin() + 0.25 * (2.0 * w).sin());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::Sound::*;

    #[test]
    fn sounds_are_short_audible_and_click_free() {
        for s in [
            Connected, Disconnected, Joined, Left, Moved, Message, Poke, Muted, Unmuted, Deafened,
            Undeafened,
        ] {
            let v = s.samples();
            let peak = v.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(v.len() < 48_000 && peak > 0.1 && peak < 1.0, "{s:?}: {peak}");
            assert!(v[0].abs() < 0.01 && v[v.len() - 1].abs() < 0.01, "{s:?}");
        }
    }
}
