//! Settings, saved servers and the user's identity.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tsclientlib::Identity;

use crate::hotkeys::{Hotkey, Hotkeys};
use crate::ui::Look;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceMode {
    #[default]
    Activation,
    PushToTalk,
    Always,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    #[default]
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub fn right(self) -> bool {
        matches!(self, Self::TopRight | Self::BottomRight)
    }

    pub fn bottom(self) -> bool {
        matches!(self, Self::BottomLeft | Self::BottomRight)
    }
}

/// The small window above a game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlaySettings {
    pub on: bool,
    /// Also people who are not talking.
    pub everybody: bool,
    pub corner: Corner,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bookmark {
    pub address: String,
    pub name: String,
    /// Encrypted server password, see `secret`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    /// Channel passwords by channel number, encrypted the same way.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub channels: BTreeMap<u64, String>,
    /// Used instead of the usual nickname when not empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nickname: String,
    /// The channel to start in.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub channel: String,
    /// Connect when the program starts. At most one server has it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
}

impl Bookmark {
    fn new(address: &str) -> Self {
        Self {
            address: address.into(),
            name: address.into(),
            password: None,
            channels: BTreeMap::new(),
            nickname: String::new(),
            channel: String::new(),
            auto: false,
        }
    }

    /// Set up by the user, so visiting other servers must not push it out of the list.
    fn kept(&self) -> bool {
        self.name != self.address || !self.nickname.is_empty() || !self.channel.is_empty() || self.auto
    }
}

/// What the user can change about a saved server.
#[derive(Clone, Debug, Default)]
pub struct BookmarkForm {
    pub address: String,
    pub name: String,
    pub nickname: String,
    pub channel: String,
    pub auto: bool,
    /// `None` leaves the password alone, an empty one removes it.
    pub password: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub nickname: String,
    pub bookmarks: Vec<Bookmark>,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub mode: VoiceMode,
    /// Voice activation threshold in dBFS.
    pub threshold_db: f32,
    pub mic_gain: f32,
    pub volume: f32,
    /// Shows also the buttons for things the server does not allow.
    pub show_all: bool,
    /// Removes the sound of the speakers from the microphone.
    pub echo_cancel: bool,
    /// Removes steady noise from the microphone.
    pub noise: bool,
    /// Makes quiet speech louder.
    pub level: bool,
    /// Experimental: sharing and watching screens.
    pub screen_sharing: bool,
    /// People the user does not want to hear: unique ID and the last known name.
    pub silenced: BTreeMap<String, String>,
    /// How loud single people are, by unique ID. Nobody at the usual volume is listed.
    pub volumes: BTreeMap<String, f32>,
    pub overlay: OverlaySettings,
    /// Friends: unique ID and the last known name.
    pub friends: BTreeMap<String, String>,
    /// Messages are saved on disk and shown again after connecting.
    pub keep_history: bool,
    /// Whether other people's whispers are heard.
    pub whispers: bool,
    pub hotkeys: Hotkeys,
    /// Event sounds.
    pub sounds: bool,
    pub sounds_volume: f32,
    /// Language code; empty follows the system.
    pub language: String,
    pub animations: bool,
    pub look: Look,
    /// Colors of the custom theme, 0xRRGGBB.
    pub accent: u32,
    pub background: u32,
    /// Fields from version 0.1, moved to `hotkeys` when loading.
    #[serde(skip_serializing)]
    ptt_key: u16,
    #[serde(skip_serializing)]
    ptt_label: String,
}

impl Settings {
    /// Moves the server to the top of the list, keeping its saved password.
    pub fn visit(&mut self, address: &str) {
        let known = self.bookmarks.iter().position(|b| b.address == address);
        let bookmark = known.map(|i| self.bookmarks.remove(i)).unwrap_or_else(|| Bookmark::new(address));
        self.bookmarks.insert(0, bookmark);
        while self.bookmarks.len() > 12 {
            let Some(i) = self.bookmarks.iter().rposition(|b| !b.kept()).filter(|i| *i > 0) else { break };
            self.bookmarks.remove(i);
        }
    }

    pub fn channel_password(&self, address: &str, channel: u64) -> Option<String> {
        let b = self.bookmarks.iter().find(|b| b.address == address)?;
        crate::secret::open(b.channels.get(&channel)?)
    }

    /// Without a password removes the saved one.
    pub fn set_channel_password(&mut self, address: &str, channel: u64, password: Option<&str>) {
        let Some(b) = self.bookmarks.iter_mut().find(|b| b.address == address) else { return };
        match password.and_then(crate::secret::seal) {
            Some(sealed) => b.channels.insert(channel, sealed),
            None => b.channels.remove(&channel),
        };
    }

    /// Changes the server saved as `old`, or adds one.
    pub fn save_bookmark(&mut self, old: Option<&str>, form: BookmarkForm) -> Result<(), &'static str> {
        let address = form.address.trim();
        if address.is_empty() {
            return Err(tr!("Enter a server address"));
        }
        if old != Some(address) && self.bookmarks.iter().any(|b| b.address == address) {
            return Err(tr!("This server is already on the list"));
        }
        let nickname = form.nickname.trim();
        if !nickname.is_empty() && !(3..=30).contains(&nickname.chars().count()) {
            return Err(tr!("The nickname must have 3 to 30 characters"));
        }
        let password = match form.password.as_deref() {
            None => None,
            Some("") => Some(None),
            Some(p) => Some(Some(crate::secret::seal(p).ok_or(tr!("The password could not be saved"))?)),
        };
        if form.auto {
            self.bookmarks.iter_mut().for_each(|b| b.auto = false);
        }
        let i = old.and_then(|old| self.bookmarks.iter().position(|b| b.address == old)).unwrap_or_else(|| {
            self.bookmarks.insert(0, Bookmark::new(address));
            0
        });
        let b = &mut self.bookmarks[i];
        let name = form.name.trim();
        b.address = address.into();
        b.name = if name.is_empty() { address } else { name }.into();
        b.nickname = nickname.into();
        b.channel = form.channel.trim().into();
        b.auto = form.auto;
        if let Some(p) = password {
            b.password = p;
        }
        Ok(())
    }

    pub fn password(&self, address: &str) -> Option<String> {
        let b = self.bookmarks.iter().find(|b| b.address == address)?;
        crate::secret::open(b.password.as_deref()?)
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            nickname: String::new(),
            bookmarks: Vec::new(),
            input_device: None,
            output_device: None,
            mode: VoiceMode::Activation,
            threshold_db: -42.0,
            mic_gain: 1.0,
            volume: 1.0,
            show_all: false,
            echo_cancel: true,
            noise: true,
            level: false,
            screen_sharing: false,
            silenced: BTreeMap::new(),
            volumes: BTreeMap::new(),
            overlay: OverlaySettings::default(),
            friends: BTreeMap::new(),
            keep_history: true,
            whispers: true,
            hotkeys: Hotkeys::default(),
            sounds: true,
            sounds_volume: 0.6,
            language: String::new(),
            animations: true,
            look: Look::System,
            accent: 0xff9f5a,
            background: 0x1c1512,
            ptt_key: 0,
            ptt_label: String::new(),
        }
    }
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn load(&self) -> Settings {
        let path = self.dir.join("settings.json");
        let mut s = match std::fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_else(|error| {
                tracing::error!(%error, "Damaged settings, keeping a copy");
                let _ = std::fs::rename(&path, self.dir.join("settings.broken.json"));
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        if s.ptt_key != 0 && s.hotkeys.ptt.is_none() {
            let label = std::mem::take(&mut s.ptt_label);
            s.hotkeys.ptt = Some(Hotkey { vk: s.ptt_key, label, ..Default::default() });
        }
        s
    }

    pub fn save(&self, s: &Settings) -> Result<()> {
        write_atomic(&self.dir.join("settings.json"), &serde_json::to_vec_pretty(s)?)
    }

    /// Loads the identity or creates a new one. A damaged file is not overwritten,
    /// because permissions on servers are tied to the identity.
    pub fn identity(&self) -> Result<Identity> {
        let path = self.dir.join("identity.json");
        match std::fs::read_to_string(&path) {
            Ok(s) => serde_json::from_str(&s)
                .with_context(|| trf!("The identity file is damaged: {path}", path = path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let id = Identity::create();
                self.save_identity(&id)?;
                Ok(id)
            }
            Err(e) => Err(e).context(tr!("The identity cannot be read")),
        }
    }

    pub fn save_identity(&self, id: &Identity) -> Result<()> {
        write_atomic(&self.dir.join("identity.json"), &serde_json::to_vec(id)?)
    }
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_password_is_kept_encrypted() {
        let dir = std::env::temp_dir().join(format!("talkwisp-pass-{}", std::process::id()));
        let store = Store::new(dir.clone());
        let mut s = Settings::default();
        s.visit("a");
        s.bookmarks[0].password = crate::secret::seal("tajne-haslo");
        s.set_channel_password("a", 7, Some("kanal-haslo"));
        s.visit("b");
        s.visit("a");
        store.save(&s).unwrap();
        let file = std::fs::read_to_string(dir.join("settings.json")).unwrap();
        assert!(!file.contains("tajne") && !file.contains("kanal-haslo"));
        let mut s = store.load();
        // The same channel number on another server is another channel.
        assert_eq!(s.channel_password("a", 7).as_deref(), Some("kanal-haslo"));
        assert_eq!((s.channel_password("a", 8), s.channel_password("b", 7)), (None, None));
        s.set_channel_password("a", 7, None);
        assert_eq!(s.channel_password("a", 7), None);
        assert_eq!(s.bookmarks.iter().map(|b| b.address.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!((s.password("a").as_deref(), s.password("b")), (Some("tajne-haslo"), None));
        // A list saved by an older version has no password field.
        std::fs::write(dir.join("settings.json"), r#"{"bookmarks":[{"address":"x","name":"x"}]}"#).unwrap();
        assert_eq!(store.load().bookmarks.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saved_servers_can_be_changed() {
        let form = |address: &str| BookmarkForm { address: address.into(), ..Default::default() };
        let mut s = Settings::default();
        s.visit("a");
        s.set_channel_password("a", 7, Some("x"));
        let full = BookmarkForm {
            name: " Friends ".into(),
            nickname: "Bob".into(),
            channel: "Lobby".into(),
            auto: true,
            password: Some("pass".into()),
            ..form("b")
        };
        s.save_bookmark(Some("a"), full.clone()).unwrap();
        assert_eq!((s.bookmarks.len(), s.bookmarks[0].name.as_str()), (1, "Friends"));
        assert_eq!(s.password("b").as_deref(), Some("pass"));
        assert_eq!(s.channel_password("b", 7).as_deref(), Some("x"), "kept after changing the address");
        // Only one server connects by itself, and an address cannot repeat.
        s.save_bookmark(None, BookmarkForm { auto: true, ..form("c") }).unwrap();
        assert_eq!(s.bookmarks.iter().filter(|b| b.auto).map(|b| b.address.as_str()).collect::<Vec<_>>(), ["c"]);
        assert!(s.save_bookmark(None, form("b")).is_err());
        assert!(s.save_bookmark(Some("c"), form("b")).is_err());
        assert!(s.save_bookmark(None, form(" ")).is_err());
        assert!(s.save_bookmark(None, BookmarkForm { nickname: "x".into(), ..form("d") }).is_err());
        // Without a new password the old one stays; an empty one removes it.
        s.save_bookmark(Some("b"), BookmarkForm { name: "Friends".into(), ..form("b") }).unwrap();
        assert!(s.password("b").is_some());
        s.save_bookmark(Some("b"), BookmarkForm { password: Some(String::new()), name: "Friends".into(), ..form("b") }).unwrap();
        assert!(s.password("b").is_none());
        // Many visits do not push out a server with its own name.
        (0..20).for_each(|i| s.visit(&format!("s{i}")));
        assert_eq!(s.bookmarks.len(), 12);
        assert!(s.bookmarks[0].address == "s19" && s.bookmarks.iter().any(|b| b.address == "b"));
    }

    #[test]
    fn identity_and_settings_survive_reload() {
        let dir = std::env::temp_dir().join(format!("talkwisp-test-{}", std::process::id()));
        let store = Store::new(dir.clone());
        let a = store.identity().unwrap();
        let b = store.identity().unwrap();
        assert_eq!(a.key().to_pub().get_uid(), b.key().to_pub().get_uid());
        assert!(b.level() >= 8);

        let s = Settings { nickname: "Łucja".into(), mode: VoiceMode::PushToTalk, ..Default::default() };
        store.save(&s).unwrap();
        assert_eq!(store.load().nickname, "Łucja");
        assert_eq!(store.load().mode, VoiceMode::PushToTalk);

        std::fs::write(dir.join("settings.json"), r#"{"ptt_key":5,"ptt_label":"Mysz 4"}"#).unwrap();
        let old = store.load();
        assert_eq!(old.hotkeys.ptt.unwrap().vk, 5);
        assert!(old.sounds);

        std::fs::write(dir.join("identity.json"), "zepsute").unwrap();
        assert!(store.identity().is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
