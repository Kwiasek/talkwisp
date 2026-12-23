//! Sharing the screen or a window, with sound, directly between Talkwisp users.
//!
//! The TeamSpeak server only carries the short messages that set up a connection. Pictures and
//! sound go straight from one computer to the other, encrypted. Sharing works on Windows only for
//! now; watching works everywhere.

#[cfg(windows)]
mod capture;
#[cfg(windows)]
mod codec;
#[cfg(not(windows))]
#[path = "codec_soft.rs"]
mod codec;
#[cfg(all(windows, test))]
mod codec_soft;
#[cfg(windows)]
mod host;
#[cfg(not(windows))]
#[path = "host_none.rs"]
mod host;
mod link;
#[cfg_attr(not(windows), allow(dead_code))]
mod picture;
mod shares;
pub mod signal;
#[cfg(windows)]
mod sound;
mod watch;

use std::sync::{Arc, Mutex};

#[cfg(windows)]
pub use capture::list;
pub use shares::Shares;

/// Whether our own screen can be shared.
pub const SUPPORTED: bool = cfg!(windows);

/// Values in one packet of sound: 20 ms in stereo.
const FRAME: usize = 960 * 2;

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
    /// Sharing was switched on or off in the settings.
    Switched,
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

/// On other systems one can only watch for now.
#[cfg(not(windows))]
pub fn list() -> Vec<Item> {
    Vec::new()
}
