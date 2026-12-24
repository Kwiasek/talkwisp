//! Connects the interface with the connection, audio, hotkeys and settings.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::audio::Audio;
use crate::hotkeys::{Action, Listener};
use crate::session::{self, Cmd, Params, Sink, State, Ui};
use crate::settings::{BookmarkForm, Settings, Store};
use crate::sounds::Sound;
use crate::update::{self, Release, Update};

struct Running {
    tx: mpsc::UnboundedSender<Cmd>,
    task: JoinHandle<()>,
}

/// The folder with the settings and the identity.
pub fn data_dir() -> anyhow::Result<PathBuf> {
    if let Some(dir) = std::env::var_os("TALKWISP_DATA") {
        return Ok(dir.into());
    }
    #[cfg(windows)]
    {
        let base = PathBuf::from(std::env::var_os("APPDATA").ok_or_else(|| anyhow::anyhow!("APPDATA is not set"))?);
        let dir = base.join("Talkwisp");
        adopt(&base.join("app.szept.client"), &dir)?;
        Ok(dir)
    }
    #[cfg(not(windows))]
    {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let config = config.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
        Ok(config.ok_or_else(|| anyhow::anyhow!("HOME is not set"))?.join("talkwisp"))
    }
}

/// Before version 0.8 the program had another name. Its files are copied, because permissions
/// on servers are tied to the identity.
#[cfg(any(windows, test))]
fn adopt(old: &Path, new: &Path) -> anyhow::Result<()> {
    if new.join("identity.json").exists() || !old.join("identity.json").exists() {
        return Ok(());
    }
    std::fs::create_dir_all(new)?;
    // The identity goes last: it marks a finished copy.
    for name in ["settings.json", "identity.json"] {
        if old.join(name).exists() {
            let part = new.join(format!("{name}.part"));
            std::fs::copy(old.join(name), &part)?;
            std::fs::rename(&part, new.join(name))?;
        }
    }
    Ok(())
}

pub struct Core {
    pub audio: Audio,
    store: Arc<Store>,
    settings: Mutex<Settings>,
    session: Mutex<Option<Running>>,
    /// Address of the server we are connecting or connected to.
    address: Mutex<String>,
    /// Address and password typed for this connection, saved once it succeeds.
    typed: Mutex<Option<(String, String)>>,
    away: Arc<AtomicBool>,
    rt: tokio::runtime::Runtime,
    ui: Sink,
    hotkeys: Mutex<Listener>,
}

impl Core {
    pub fn new(ui: Sink) -> anyhow::Result<Arc<Self>> {
        let dir = data_dir()?;
        let store = Arc::new(Store::new(dir));
        let settings = store.load();
        crate::i18n::set(&settings.language);
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let on_error = ui.clone();
        let audio = Audio::start(settings.clone(), move |e| on_error(Ui::Toast(e)));
        let core = Arc::new(Self {
            audio: audio.clone(),
            store,
            settings: Mutex::new(settings.clone()),
            session: Mutex::new(None),
            address: Mutex::default(),
            typed: Mutex::default(),
            away: Arc::default(),
            rt,
            ui,
            hotkeys: Mutex::default(),
        });
        let weak = Arc::downgrade(&core);
        let listener = Listener::start(
            settings.hotkeys,
            move |action| {
                // Hotkeys work system-wide, so they act only while connected.
                if let Some(core) = weak.upgrade().filter(|c| c.connected()) {
                    core.act(action);
                }
            },
            move |held| {
                audio.shared.ptt_down.store(held.talk, Relaxed);
                audio.shared.whisper_down.store(held.whisper, Relaxed);
            },
        );
        *core.hotkeys.lock().unwrap() = listener;
        Ok(core)
    }

    pub fn act(&self, action: Action) {
        match action {
            Action::Ptt => {}
            // The key is held while whispering; pressing it without a recipient deserves a hint.
            Action::Whisper => {
                if !self.audio.can_whisper() {
                    (self.ui)(Ui::Toast(tr!("Right-click a person or a channel to choose who hears your whisper.").into()));
                }
            }
            Action::Mute => self.toggle_mute(),
            Action::Deafen => self.toggle_deaf(),
            Action::Away => self.send(Cmd::Away(!self.away.load(Relaxed))),
        }
    }

    pub fn muted(&self) -> bool {
        self.audio.shared.muted.load(Relaxed)
    }

    pub fn deaf(&self) -> bool {
        self.audio.shared.deaf.load(Relaxed)
    }

    pub fn away(&self) -> bool {
        self.away.load(Relaxed)
    }

    pub fn notify(&self, event: Ui) {
        (self.ui)(event);
    }

    pub fn connected(&self) -> bool {
        self.session.lock().unwrap().as_ref().is_some_and(|r| !r.task.is_finished())
    }

    fn toggle_mute(&self) {
        let muted = !self.muted();
        self.audio.shared.muted.store(muted, Relaxed);
        if !muted {
            // Turning the microphone on while deafened restores both.
            self.audio.shared.deaf.store(false, Relaxed);
        }
        self.mute_changed(if muted { Sound::Muted } else { Sound::Unmuted });
    }

    fn toggle_deaf(&self) {
        let deaf = !self.deaf();
        self.audio.shared.deaf.store(deaf, Relaxed);
        self.mute_changed(if deaf { Sound::Deafened } else { Sound::Undeafened });
    }

    fn mute_changed(&self, sound: Sound) {
        self.audio.effect(sound);
        self.send(Cmd::SyncMute);
        (self.ui)(Ui::MuteChanged);
    }

    pub fn send(&self, cmd: Cmd) {
        if let Some(r) = &*self.session.lock().unwrap() {
            let _ = r.tx.send(cmd);
        }
    }

    pub fn file(&self, cmd: crate::transfers::FileCmd) {
        let password = cmd.channel().and_then(|c| self.channel_password(c));
        self.send(Cmd::File(cmd, password));
    }

    pub fn connect(
        &self,
        address: String,
        nickname: String,
        password: String,
        channel: String,
    ) -> Result<(), String> {
        let address = address.trim().to_string();
        let nickname = nickname.trim().to_string();
        if address.is_empty() {
            return Err(tr!("Enter a server address").into());
        }
        if !(3..=30).contains(&nickname.chars().count()) {
            return Err(tr!("The nickname must have 3 to 30 characters").into());
        }
        // A nickname just typed in the form wins over the one saved for the server.
        let usual = self.settings().nickname == nickname;
        self.update_settings(true, |s| {
            s.nickname = nickname.clone();
            s.visit(&address);
        });
        let saved = self.settings().bookmarks.into_iter().find(|b| b.address == address);
        let (own_nickname, own_channel) = saved.map(|b| (b.nickname, b.channel)).unwrap_or_default();
        let nickname = if own_nickname.is_empty() || !usual { nickname } else { own_nickname };
        let channel = if channel.trim().is_empty() { own_channel } else { channel };
        *self.address.lock().unwrap() = address.clone();
        *self.typed.lock().unwrap() =
            (!password.is_empty()).then(|| (address.clone(), password.clone()));
        let password = if password.is_empty() {
            self.settings().password(&address).unwrap_or_default()
        } else {
            password
        };

        let (tx, rx) = mpsc::unbounded_channel();
        let previous = self.session.lock().unwrap().take();
        let (audio, store, ui, away) =
            (self.audio.clone(), self.store.clone(), self.ui.clone(), self.away.clone());
        let server = address.clone();
        let task = self.rt.spawn(async move {
            if let Some(p) = previous {
                let _ = p.tx.send(Cmd::Disconnect);
                let _ = p.task.await;
            }
            away.store(false, Relaxed);
            let result = async {
                let s = store.clone();
                let identity = tokio::task::spawn_blocking(move || s.identity()).await??;
                let filled = |s: String| Some(s).filter(|s| !s.is_empty());
                let params = Params {
                    address,
                    nickname,
                    password: filled(password),
                    channel: filled(channel),
                    identity,
                };
                let save = move |id: &_| {
                    if let Err(error) = store.save_level(id) {
                        tracing::error!(%error, "Identity not saved");
                    }
                };
                session::run(ui.clone(), audio.clone(), away, params, rx, save).await
            }
            .await;
            audio.disconnect();
            let detail = result.err().map(|e| format!("{e:#}")).unwrap_or_default();
            if !detail.is_empty() {
                tracing::warn!(%server, reason = %detail, "Disconnected");
            }
            ui(Ui::Status(State::Offline, detail));
        });
        *self.session.lock().unwrap() = Some(Running { tx, task });
        Ok(())
    }

    /// Saves the password only after the server accepted it, so a typo cannot replace a good one.
    pub fn remember_password(&self) {
        let Some((address, password)) = self.typed.lock().unwrap().take() else { return };
        let Some(sealed) = crate::secret::seal(&password) else {
            return (self.ui)(Ui::Toast(tr!("The password could not be saved").into()));
        };
        self.update_settings(true, |s| {
            if let Some(b) = s.bookmarks.iter_mut().find(|b| b.address == address) {
                b.password = Some(sealed);
            }
        });
    }

    pub fn channel_password(&self, channel: u64) -> Option<String> {
        self.settings().channel_password(&self.address.lock().unwrap(), channel)
    }

    pub fn set_channel_password(&self, channel: u64, password: Option<&str>) {
        let address = self.address.lock().unwrap().clone();
        self.update_settings(true, |s| s.set_channel_password(&address, channel, password));
    }

    pub fn save_bookmark(&self, old: Option<&str>, form: BookmarkForm) -> Result<(), &'static str> {
        let mut result = Ok(());
        self.update_settings(true, |s| result = s.save_bookmark(old, form));
        result
    }

    /// Stops or lets through the voice of a person, on every server and after a restart.
    pub fn silence(&self, uid: &str, name: &str, on: bool) {
        self.update_settings(true, |s| {
            if on {
                s.silenced.insert(uid.into(), name.into());
            } else {
                s.silenced.remove(uid);
            }
        });
    }

    pub fn befriend(&self, uid: &str, name: &str, on: bool) {
        self.update_settings(true, |s| {
            if on {
                s.friends.insert(uid.into(), name.into());
            } else {
                s.friends.remove(uid);
            }
        });
    }

    /// Removes the server from the list together with its password.
    pub fn forget(&self, address: &str) {
        self.update_settings(true, |s| s.bookmarks.retain(|b| b.address != address));
    }

    pub fn dir(&self) -> &Path {
        self.store.dir()
    }

    pub fn identity_state(&self) -> anyhow::Result<(String, bool)> {
        self.store.identity_state()
    }

    pub fn import_identity(&self, file: &Path) -> anyhow::Result<()> {
        self.store.replace_identity(&crate::identity::read(file)?)
    }

    pub fn restore_identity(&self) -> anyhow::Result<()> {
        self.store.restore_identity()
    }

    pub fn check_update(&self) {
        let ui = self.ui.clone();
        ui(Ui::Update(Update::Checking));
        self.rt.spawn(async move {
            ui(Ui::Update(match update::check().await {
                Ok(Some(release)) => Update::Found(release),
                Ok(None) => Update::Latest,
                Err(e) => Update::Failed(format!("{e:#}")),
            }));
        });
    }

    pub fn install_update(&self, release: Release) {
        let ui = self.ui.clone();
        ui(Ui::Update(Update::Loading(0)));
        self.rt.spawn(async move {
            match update::install(&release, |p| ui(Ui::Update(Update::Loading(p)))).await {
                Ok(()) => ui(Ui::Quit),
                Err(e) => ui(Ui::Update(Update::Failed(format!("{e:#}")))),
            }
        });
    }

    /// Disconnects before the program closes, so no ghost client stays on the server.
    pub fn shutdown(&self) {
        let running = self.session.lock().unwrap().take();
        if let Some(r) = running {
            let _ = r.tx.send(Cmd::Disconnect);
            self.rt.block_on(async {
                let _ = tokio::time::timeout(Duration::from_millis(2500), r.task).await;
            });
            self.audio.drain();
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// `save` = false while dragging a slider, to avoid writing to disk every frame.
    pub fn update_settings(&self, save: bool, change: impl FnOnce(&mut Settings)) {
        let mut s = self.settings.lock().unwrap();
        change(&mut s);
        self.audio.configure(s.clone());
        self.hotkeys.lock().unwrap().configure(s.hotkeys.clone());
        if save {
            if let Err(e) = self.store.save(&s) {
                (self.ui)(Ui::Toast(trf!("Settings not saved: {error}", error = format!("{e:#}"))));
            }
        }
    }

    /// Remembered on every server, because the unique ID stays the same.
    pub fn set_user_volume(&self, uid: &str, volume: f32, save: bool) {
        self.update_settings(save, |s| {
            if (volume - 1.).abs() < 0.01 {
                s.volumes.remove(uid);
            } else {
                s.volumes.insert(uid.into(), volume);
            }
        });
    }

    pub fn user_volume(&self, uid: &str) -> f32 {
        self.settings.lock().unwrap().volumes.get(uid).copied().unwrap_or(1.)
    }

    pub fn overlay(&self) -> crate::settings::OverlaySettings {
        self.settings.lock().unwrap().overlay
    }

    pub fn hotkeys(&self) -> Listener {
        self.hotkeys.lock().unwrap().clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_from_the_old_name_are_copied_once() {
        let base = std::env::temp_dir().join(format!("talkwisp-adopt-{}", std::process::id()));
        let (old, new) = (base.join("old"), base.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        adopt(&old, &new).unwrap();
        assert!(!new.exists());
        std::fs::write(old.join("settings.json"), "s").unwrap();
        std::fs::write(old.join("identity.json"), "one").unwrap();
        adopt(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "s");
        std::fs::write(new.join("identity.json"), "two").unwrap();
        adopt(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(new.join("identity.json")).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(old.join("identity.json")).unwrap(), "one");
        std::fs::remove_dir_all(base).unwrap();
    }
}
