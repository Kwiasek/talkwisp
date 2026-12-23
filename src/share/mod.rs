//! Sharing the screen or a window, with sound, directly between Talkwisp users.
//!
//! The TeamSpeak server only carries the short messages that set up a connection. Pictures and
//! sound go straight from one computer to the other, encrypted. For now it works on Windows only.

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod codec;
#[cfg(windows)]
mod host;
#[cfg(windows)]
mod link;
#[cfg_attr(not(windows), allow(dead_code))]
mod picture;
#[cfg(windows)]
mod shares;
pub mod signal;
#[cfg(windows)]
mod sound;
#[cfg(windows)]
mod watch;

use std::sync::{Arc, Mutex};

#[cfg(windows)]
pub use capture::list;
#[cfg(windows)]
pub use shares::Shares;

pub const SUPPORTED: bool = cfg!(windows);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Number of the screen, from 1.
    Screen(usize),
    Window(isize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub source: Source,
    pub name: String,
    /// The program a window belongs to.
    pub process: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

pub const QUALITIES: [(&str, Quality); 3] = [
    ("720p, 30 fps", Quality { width: 1280, height: 720, fps: 30, bitrate: 3_500_000 }),
    ("1080p, 30 fps", Quality { width: 1920, height: 1080, fps: 30, bitrate: 6_000_000 }),
    ("1080p, 60 fps", Quality { width: 1920, height: 1080, fps: 60, bitrate: 8_000_000 }),
];

#[derive(Clone, Debug)]
pub enum ShareCmd {
    Start { item: Item, quality: Quality, sound: bool },
    Stop,
    Watch(u16),
    Unwatch,
}

/// A picture to draw, in BGRA.
#[derive(Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

/// Holds only the newest picture, so a slow window skips some instead of falling behind.
pub type Screen = Arc<Mutex<Option<Picture>>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShareView {
    /// People in our channel who share now.
    pub live: Vec<u16>,
    /// How many people watch our own screen, if we share it.
    pub viewers: Option<usize>,
    /// Whose screen we watch.
    pub watching: Option<u16>,
}

/// On other systems there is nothing to share with yet.
#[cfg(not(windows))]
mod none {
    use super::*;
    use crate::audio::Audio;
    use crate::model::Snapshot;
    use crate::session::Sink;

    pub struct Shares;

    pub enum Note {}

    impl Shares {
        pub fn new(_: Sink, _: Audio) -> Self {
            Self
        }
        pub async fn next(&mut self) -> Note {
            std::future::pending().await
        }
        pub fn note(&mut self, note: Note) -> Vec<(Option<u16>, signal::Signal)> {
            match note {}
        }
        pub fn command(&mut self, _: ShareCmd) {}
        pub fn signal(&mut self, _: u16, _: &str) {}
        pub fn people(&mut self, _: &Snapshot) {}
        pub fn reset(&mut self) {}
    }
}
#[cfg(not(windows))]
pub use none::Shares;

#[cfg(not(windows))]
pub fn list() -> Vec<Item> {
    Vec::new()
}
