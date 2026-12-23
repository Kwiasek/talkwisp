//! Global hotkeys that also work outside the program's window.
//!
//! Normally only the keys assigned by the user are checked.
//! The others are read only while a new hotkey is being assigned.

#[cfg(windows)]
#[path = "hotkeys/windows.rs"]
mod imp;
#[cfg(not(windows))]
#[path = "hotkeys/linux.rs"]
mod imp;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkey {
    /// Windows virtual key code (VK), used on every system.
    pub vk: u16,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub label: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hotkeys {
    pub ptt: Option<Hotkey>,
    pub mute: Option<Hotkey>,
    pub deafen: Option<Hotkey>,
    pub away: Option<Hotkey>,
    pub whisper: Option<Hotkey>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Ptt,
    Mute,
    Deafen,
    Away,
    Whisper,
}

impl Action {
    pub const ALL: [Action; 5] = [Action::Ptt, Action::Mute, Action::Deafen, Action::Away, Action::Whisper];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ptt => tr!("Push to talk"),
            Self::Mute => tr!("Mute microphone"),
            Self::Deafen => tr!("Mute sound"),
            Self::Away => tr!("Away"),
            Self::Whisper => tr!("Whisper"),
        }
    }
}

impl Hotkeys {
    pub fn get(&self, a: Action) -> &Option<Hotkey> {
        match a {
            Action::Ptt => &self.ptt,
            Action::Mute => &self.mute,
            Action::Deafen => &self.deafen,
            Action::Away => &self.away,
            Action::Whisper => &self.whisper,
        }
    }

    /// Assigns a hotkey and takes it away from another action that had it.
    pub fn set(&mut self, a: Action, key: Option<Hotkey>) {
        for slot in [&mut self.ptt, &mut self.mute, &mut self.deafen, &mut self.away, &mut self.whisper] {
            if key.is_some() && *slot == key {
                *slot = None;
            }
        }
        *match a {
            Action::Ptt => &mut self.ptt,
            Action::Mute => &mut self.mute,
            Action::Deafen => &mut self.deafen,
            Action::Away => &mut self.away,
            Action::Whisper => &mut self.whisper,
        } = key;
    }
}

const ESC: u16 = 0x1B;
const SHIFT: u16 = 0x10;
const CTRL: u16 = 0x11;
const ALT: u16 = 0x12;

fn is_modifier(vk: u16) -> bool {
    matches!(vk, SHIFT | CTRL | ALT | 0xA0..=0xA5)
}

impl Hotkey {
    fn down(&self, down: &impl Fn(u16) -> bool) -> bool {
        self.vk != 0 && down(self.vk)
    }

    /// Toggles require exactly the saved modifiers.
    fn matches(&self, down: &impl Fn(u16) -> bool) -> bool {
        self.down(down)
            && (is_modifier(self.vk)
                || (down(CTRL), down(ALT), down(SHIFT)) == (self.ctrl, self.alt, self.shift))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub talk: bool,
    pub whisper: bool,
}

#[derive(Default)]
struct Tracker {
    held: [bool; 5],
}

impl Tracker {
    /// Returns the actions whose key was just pressed and the held keys: push to talk and whisper.
    fn poll(&mut self, keys: &Hotkeys, down: &impl Fn(u16) -> bool) -> (Vec<Action>, Held) {
        let mut fired = Vec::new();
        for (a, held) in Action::ALL.into_iter().zip(&mut self.held) {
            let Some(key) = keys.get(a) else {
                *held = false;
                continue;
            };
            // Once pressed, a hotkey lasts until its key is released, even if the modifier goes first.
            let now = if *held { key.down(down) } else { key.matches(down) };
            if now && !*held && a != Action::Ptt {
                fired.push(a);
            }
            *held = now;
        }
        (fired, Held { talk: self.held[0], whisper: self.held[4] })
    }
}

/// Result of assigning: `None` means the user gave up (Esc).
type Captured = Box<dyn FnOnce(Option<Hotkey>) + Send>;

#[derive(Default)]
struct Capture {
    /// Keys held at the start have to be released first.
    armed: bool,
    modifier: Option<u16>,
}

impl Capture {
    fn poll(&mut self, down: &impl Fn(u16) -> bool) -> Option<Option<Hotkey>> {
        // Without the left and right mouse buttons.
        let key = (0x04..0xFEu16).filter(|vk| *vk != 0x07 && !is_modifier(*vk)).find(|vk| down(*vk));
        let modifier = (0xA0..=0xA5u16).find(|vk| down(*vk));
        if !self.armed {
            self.armed = key.is_none() && modifier.is_none();
            return None;
        }
        if let Some(vk) = key {
            if vk == ESC {
                return Some(None);
            }
            let (ctrl, alt, shift) = (down(CTRL), down(ALT), down(SHIFT));
            return Some(Some(Hotkey { vk, ctrl, alt, shift, label: String::new() }));
        }
        // A lone modifier (e.g. right Ctrl) is saved only when released.
        match modifier {
            Some(m) => {
                self.modifier = Some(m);
                None
            }
            None => self.modifier.take().map(|vk| Some(Hotkey { vk, ..Default::default() })),
        }
    }
}

#[derive(Clone, Default)]
pub struct Listener {
    keys: Arc<Mutex<Hotkeys>>,
    capture: Arc<Mutex<Option<(Capture, Captured)>>>,
}

impl Listener {
    pub fn start(
        keys: Hotkeys,
        on_action: impl Fn(Action) + Send + 'static,
        on_held: impl Fn(Held) + Send + 'static,
    ) -> Self {
        let this = Self { keys: Arc::new(Mutex::new(keys)), ..Default::default() };
        let l = this.clone();
        std::thread::Builder::new()
            .name("hotkeys".into())
            .spawn(move || {
                let mut tracker = Tracker::default();
                loop {
                    std::thread::sleep(Duration::from_millis(10));
                    let done = {
                        let mut c = l.capture.lock().unwrap();
                        match c.as_mut().map(|c| c.0.poll(&imp::key_down)) {
                            Some(Some(key)) => c.take().map(|c| (c.1, key)),
                            Some(None) => continue,
                            None => None,
                        }
                    };
                    if let Some((callback, key)) = done {
                        // A new hotkey must not fire right after being assigned.
                        tracker.held = [true; 5];
                        callback(key.map(with_label));
                        continue;
                    }
                    let keys = l.keys.lock().unwrap().clone();
                    let (fired, held) = tracker.poll(&keys, &imp::key_down);
                    on_held(held);
                    fired.into_iter().for_each(&on_action);
                }
            })
            .expect("cannot start the hotkey thread");
        this
    }

    pub fn configure(&self, keys: Hotkeys) {
        *self.keys.lock().unwrap() = keys;
    }

    pub fn capture(&self, callback: impl FnOnce(Option<Hotkey>) + Send + 'static) {
        *self.capture.lock().unwrap() = Some((Capture::default(), Box::new(callback)));
    }

    pub fn cancel_capture(&self) {
        *self.capture.lock().unwrap() = None;
    }
}

fn with_label(mut key: Hotkey) -> Hotkey {
    let mut parts = Vec::new();
    for (on, name) in [(key.ctrl, "Ctrl"), (key.alt, "Alt"), (key.shift, "Shift")] {
        if on {
            parts.push(name.to_string());
        }
    }
    parts.push(key_name(key.vk));
    key.label = parts.join(" + ");
    key
}

fn key_name(vk: u16) -> String {
    if let 4..=6 = vk {
        return trf!("Mouse {number}", number = vk - 1);
    }
    imp::key_name(vk).unwrap_or_else(|| trf!("Key {number}", number = vk))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(vk: u16, ctrl: bool) -> Option<Hotkey> {
        Some(Hotkey { vk, ctrl, ..Default::default() })
    }

    #[test]
    fn toggles_fire_once_per_press_with_exact_modifiers() {
        let keys = Hotkeys { mute: key(0x4D, true), deafen: key(0x4D, false), ..Default::default() };
        let mut t = Tracker::default();
        let mut press = |k: &[u16]| t.poll(&keys, &|vk| k.contains(&vk)).0;
        assert_eq!(press(&[CTRL]), []);
        assert_eq!(press(&[CTRL, 0x4D]), [Action::Mute]);
        assert_eq!(press(&[CTRL, 0x4D]), []);
        assert_eq!(press(&[]), []);
        assert_eq!(press(&[0x4D]), [Action::Deafen]);
    }

    #[test]
    fn ptt_is_held_until_release() {
        let keys = Hotkeys { ptt: key(5, false), ..Default::default() };
        let mut t = Tracker::default();
        let mut ptt = |k: &[u16]| t.poll(&keys, &|vk| k.contains(&vk)).1.talk;
        assert!(ptt(&[5]));
        assert!(ptt(&[5, SHIFT]), "Shift must not interrupt talking");
        assert!(!ptt(&[]));
    }

    #[test]
    fn capture_waits_for_release_and_supports_combos_and_escape() {
        let poll = |c: &mut Capture, k: &[u16]| c.poll(&|vk| k.contains(&vk));
        let mut c = Capture::default();
        assert!(poll(&mut c, &[0x0D]).is_none());
        assert!(poll(&mut c, &[]).is_none());
        assert!(poll(&mut c, &[CTRL, 0xA2]).is_none());
        assert_eq!(poll(&mut c, &[CTRL, 0xA2, 0x4D]), Some(key(0x4D, true)));

        let mut c = Capture { armed: true, modifier: None };
        assert!(poll(&mut c, &[CTRL, 0xA3]).is_none());
        assert_eq!(poll(&mut c, &[]), Some(key(0xA3, false)));

        let mut c = Capture { armed: true, modifier: None };
        assert_eq!(poll(&mut c, &[ESC]), Some(None));
    }

    #[test]
    fn one_key_belongs_to_one_action() {
        let mut k = Hotkeys::default();
        k.set(Action::Mute, key(0x70, false));
        k.set(Action::Deafen, key(0x70, false));
        assert_eq!(k.mute, None);
        assert!(k.deafen.is_some());
    }
}
