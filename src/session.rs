//! A single server connection: the protocol library's event loop.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures::StreamExt;
use tokio::sync::mpsc;
use tsclientlib::events::{Event, PropertyId, PropertyValue};
use tsclientlib::messages::c2s;
use tsclientlib::prelude::*;
use tsclientlib::{
    ChannelId, ClientId, ClientType, Connection, DisconnectOptions, Identity, InMessage, MessageTarget, Reason, StreamItem, TsError, Version,
};

use crate::admin::{self, Admin};
use crate::audio::Audio;
use crate::bans::{self, BanView};
use crate::model::{snapshot, Snapshot};
use crate::notices::{self, Cause, Change, Room};
use crate::perms::{self, PermView};
use crate::pictures::{self, Pic};
use crate::update::Update;
use crate::rights;
use crate::share::{signal, Screen, ShareCmd, ShareView, Shares};
use crate::sounds::Sound;
use crate::status::{self, Status};
use crate::transfers::{self, FileCmd, FileView, TransferView, Transfers};

#[derive(Debug, Clone)]
pub enum ChatTarget {
    Server,
    Channel,
    Private { id: u16 },
}

#[derive(Clone, Debug)]
pub enum Cmd {
    Admin(Admin),
    /// Fetches a person's details: version, dates and avatar.
    Profile(u16),
    Description(u64),
    ChannelPerms(u64),
    Bans,
    /// Removes all entries of one ban.
    Unban(Vec<u32>),
    /// The user's own avatar file, or `None` to remove it.
    Avatar(Option<Vec<u8>>),
    Move { channel: u64, password: Option<String> },
    Chat { target: ChatTarget, text: String },
    /// Announces microphone and sound muting according to the audio state.
    SyncMute,
    Away(bool),
    /// Channel files, with the channel password if one is saved.
    File(FileCmd, Option<String>),
    Share(ShareCmd),
    Disconnect,
}

#[derive(Clone, Debug)]
pub struct ChatMessage {
    pub room: RoomId,
    pub room_name: String,
    pub from: String,
    pub own: bool,
    pub text: String,
    pub poke: bool,
    /// Unique ID of the other person in a private conversation, if known.
    pub peer: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoomId {
    Channel,
    Server,
    Private(u16),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Offline,
    Connecting,
    Online,
    Reconnecting,
}

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Voice {
    pub talking: Vec<u16>,
    pub transmitting: bool,
    /// People whispering to us.
    pub whispering: Vec<u16>,
    /// The person the whisper hotkey answers when nobody is chosen.
    pub reply_to: Option<u16>,
}

/// Events for the interface.
#[derive(Debug)]
pub enum Ui {
    Status(State, String),
    Snapshot(Snapshot),
    Picture(Pic, image::RgbaImage),
    /// Permissions set on a channel.
    Perms(u64, Vec<PermView>),
    Bans(Vec<BanView>),
    /// Files in a channel's folder.
    Files(u64, String, Result<Vec<FileView>, String>),
    Transfers(Vec<TransferView>),
    /// The server accepted the channel password.
    PasswordAccepted(u64, String),
    /// The server rejected the channel password.
    PasswordRejected(u64),
    Voice(Voice),
    Chat(ChatMessage),
    Notice(Room, String),
    Toast(String),
    /// The tray menu asks to connect to a saved server.
    Connect(String),
    /// A poke notification was clicked.
    OpenRoom(RoomId),
    /// The microphone or sound was muted or unmuted.
    MuteChanged,
    Update(Update),
    Shares(ShareView),
    /// Unique ID of the server; comes just before `State::Online`.
    Server(String),
    /// A new picture of the screen we watch.
    Screen(Screen),
    /// Requests from the tray menu.
    Show,
    Toggle,
    Quit,
}

pub type Sink = Arc<dyn Fn(Ui) + Send + Sync>;

pub struct Params {
    pub address: String,
    pub nickname: String,
    pub password: Option<String>,
    pub channel: Option<String>,
    pub identity: Identity,
}

/// What to do with the server's answer to our command.
enum Ask {
    Plain,
    /// A refusal is not worth a message.
    Quiet,
    Perms(u64),
    PermChanged(u64),
    Bans,
    Unbanned,
    Files(u64, String),
    /// A folder was created or a file deleted.
    FilesChanged(u64, String),
    Transfer(u16),
    /// Entering a channel with a password.
    Enter(u64, String),
}

/// Queue of picture downloads, a few at a time.
#[derive(Default)]
struct Files {
    known: HashSet<Pic>,
    waiting: VecDeque<(Pic, String)>,
    active: HashMap<u16, (Pic, Instant)>,
    uploads: HashMap<u16, Vec<u8>>,
}

impl Files {
    fn want(&mut self, pic: Pic, path: String) {
        if self.known.insert(pic.clone()) {
            self.waiting.push_back((pic, path));
        }
    }

    fn want_icon(&mut self, icon: u32) {
        if !pictures::builtin(icon) {
            self.want(Pic::Icon(icon), format!("/icon_{icon}"));
        }
    }

    fn want_avatar(&mut self, c: &crate::model::ClientView) {
        if !c.avatar.is_empty() && !c.avatar_file.is_empty() {
            self.want(Pic::Avatar(c.avatar.clone()), c.avatar_file.clone());
        }
    }

    /// Everyone's icons, but avatars only for people in our channel.
    fn want_visible(&mut self, s: &Snapshot) {
        self.want_icon(s.icon);
        for g in s.server_groups.iter().chain(&s.channel_groups) {
            self.want_icon(g.icon);
        }
        for c in &s.channels {
            self.want_icon(c.icon);
        }
        let here = s.clients.iter().find(|c| c.id == s.own).map(|c| c.channel);
        for c in &s.clients {
            for b in &c.badges {
                self.want_icon(b.icon);
            }
            if Some(c.channel) == here {
                self.want_avatar(c);
            }
        }
    }

    fn start(&mut self, con: &mut Connection) {
        // A server without a file port never answers, and the queue has to move on.
        self.active.retain(|_, (_, since)| since.elapsed() < Duration::from_secs(20));
        while self.active.len() < 4 {
            let Some((pic, path)) = self.waiting.pop_front() else { break };
            match con.download_file(ChannelId(0), &path, None, None) {
                Ok(h) => {
                    self.active.insert(h.0, (pic, Instant::now()));
                }
                Err(error) => tracing::debug!(%error, path, "The file cannot be downloaded"),
            }
        }
    }
}

fn toast(ui: &Sink, text: impl Into<String>) {
    ui(Ui::Toast(text.into()));
}

/// Runs until disconnected; returns an error if the connection failed for good.
pub async fn run(
    ui: Sink,
    audio: Audio,
    away: Arc<AtomicBool>,
    params: Params,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    save_identity: impl Fn(&Identity),
) -> Result<()> {
    ui(Ui::Status(State::Connecting, params.address.clone()));
    let mut options = Connection::build(params.address)
        .name(params.nickname)
        .identity(params.identity)
        .version(if cfg!(windows) { Version::Windows_3_X_X__1 } else { Version::Linux_3_X_X })
        .input_muted(audio.shared.muted.load(Relaxed))
        .output_muted(audio.shared.deaf.load(Relaxed));
    if let Some(p) = params.password {
        options = options.password(p);
    }
    if let Some(c) = params.channel {
        options = options.channel(c);
    }
    let mut con = options.connect()?;

    let (audio_tx, mut audio_rx) = mpsc::channel(10);
    let mut tick = tokio::time::interval(Duration::from_millis(80));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut online = false;
    let mut dirty = false;
    let mut voice = Voice::default();
    let mut asks: HashMap<u16, Ask> = HashMap::new();
    let mut files = Files::default();
    let mut perm_names = perms::Names::new();
    let mut ban_list = Vec::new();
    let mut own = rights::Own::default();
    let mut shares = Shares::new(ui.clone(), audio.clone());
    let mut status = status::Sync::default();
    let mut want_away = None;
    let mut messages = 0u32;
    let mut transfers = Transfers::default();
    let mut shown = Vec::new();
    let mut file_list = Vec::new();
    // The folder on screen: channel, path and password.
    let mut folder: Option<(u64, String, Option<String>)> = None;
    let (uploaded_tx, mut uploaded_rx) = mpsc::unbounded_channel::<Result<String>>();

    enum Step {
        Event(Option<Result<StreamItem, tsclientlib::Error>>),
        Cmd(Option<Cmd>),
        Audio(tsproto_packets::packets::OutPacket),
        Uploaded(Result<String>),
        Transferred(u16, Result<()>),
        Share(Vec<(Option<u16>, signal::Signal)>),
        Tick,
    }

    loop {
        let step = tokio::select! {
            e = async { con.events().next().await } => Step::Event(e),
            c = rx.recv() => Step::Cmd(c),
            Some(p) = audio_rx.recv() => Step::Audio(p),
            Some(u) = uploaded_rx.recv() => Step::Uploaded(u),
            // A cancelled transfer has nothing to say.
            Some(Ok((id, r))) = transfers.tasks.join_next() => Step::Transferred(id, r),
            n = shares.next() => Step::Share(shares.note(n)),
            _ = tick.tick() => Step::Tick,
        };
        let mut refresh = None;
        match step {
            Step::Event(None) => return Err(anyhow!(tr!("The connection was closed"))),
            Step::Event(Some(Err(e))) => return Err(describe(e)),
            Step::Event(Some(Ok(item))) => match item {
                StreamItem::BookEvents(events) => {
                    dirty = true;
                    if !online {
                        online = true;
                        con.get_state()?.server.set_subscribed(true).send(&mut con)?;
                        audio.connect(audio_tx.clone());
                        let server = con.get_state()?.server.name.to_string();
                        ui(Ui::Server(con.get_state()?.server.public_key.get_uid()));
                        ui(Ui::Status(State::Online, server));
                        audio.effect(Sound::Connected);
                        let info = &con.get_state()?.server;
                        for text in [&info.welcome_message, &info.hostmessage] {
                            if !text.trim().is_empty() {
                                ui(Ui::Notice(Room::Server, text.to_string()));
                            }
                        }
                        // Permission names are needed for understandable refusal messages.
                        let list = con.get_state()?.server.perm_list();
                        asks.insert(list.send_with_result(&mut con)?.0, Ask::Quiet);
                    } else {
                        announce(&ui, &audio, &con, &events)?;
                    }
                    for event in events {
                        if let Event::Message { target, invoker, message } = event {
                            on_message(&ui, &audio, &con, target, invoker.id, invoker.name, message)?;
                        }
                    }
                }
                StreamItem::Audio(packet) => audio.play(packet),
                StreamItem::DisconnectedTemporarily(reason) => {
                    online = false;
                    status = Default::default();
                    asks.clear();
                    own = rights::Own::default();
                    files.active.clear();
                    files.uploads.clear();
                    transfers.interrupted();
                    shares.reset();
                    audio.disconnect();
                    audio.effect(Sound::Disconnected);
                    tracing::warn!(?reason, "Connection interrupted");
                    ui(Ui::Status(State::Reconnecting, String::new()));
                }
                StreamItem::IdentityLevelIncreasing(level) => {
                    ui(Ui::Status(
                        State::Connecting,
                        trf!("the server requires identity level {level}, calculating", level),
                    ));
                }
                StreamItem::IdentityLevelIncreased => {
                    if let Some(id) = con.get_options().get_identity() {
                        save_identity(id);
                    }
                }
                StreamItem::MessageResult(handle, result) => {
                    // Channel descriptions and client details arrive without a change event.
                    dirty = true;
                    match status.answer(handle.0, result.is_ok(), Instant::now()) {
                        status::Outcome::Refused => {
                            tracing::warn!(?result, "Mute or away change refused, trying again");
                            toast(&ui, tr!("The server has not accepted your last mute or away change yet. Trying again…"));
                        }
                        status::Outcome::RefusedAgain => tracing::warn!(?result, "Mute or away change refused again"),
                        _ => {}
                    }
                    let ask = asks.remove(&handle.0);
                    // After the last removed entry, even a failed one, show the state from the server.
                    if matches!(ask, Some(Ask::Unbanned))
                        && !asks.values().any(|a| matches!(a, Ask::Unbanned))
                    {
                        ban_list.clear();
                        let list = c2s::OutBanListRequestMessage::new();
                        asks.insert(list.send_with_result(&mut con)?.0, Ask::Bans);
                    }
                    match (ask, result) {
                        (Some(Ask::Bans), Ok(())) => ui(Ui::Bans(std::mem::take(&mut ban_list))),
                        (Some(Ask::Bans), Err(e)) if perms::is_empty(&e) => ui(Ui::Bans(Vec::new())),
                        (Some(Ask::Perms(id)), Err(e)) if perms::is_empty(&e) => {
                            ui(Ui::Perms(id, Vec::new()));
                        }
                        (Some(Ask::Enter(id, password)), Ok(())) => {
                            ui(Ui::PasswordAccepted(id, password));
                        }
                        (Some(Ask::Enter(id, _)), Err(e))
                            if e.error == TsError::ChannelInvalidPassword =>
                        {
                            ui(Ui::PasswordRejected(id));
                        }
                        (Some(Ask::Files(channel, path)), result) => {
                            let result = match result {
                                Err(e) if !perms::is_empty(&e) => Err(perms::refusal(&e, &perm_names)),
                                _ => {
                                    let mut list = std::mem::take(&mut file_list);
                                    transfers::sort(&mut list);
                                    Ok(list)
                                }
                            };
                            ui(Ui::Files(channel, path, result));
                        }
                        (Some(Ask::FilesChanged(channel, path)), Ok(())) => refresh = Some((channel, path)),
                        (Some(Ask::Transfer(id)), Err(e)) => {
                            transfers.failed(id, perms::refusal(&e, &perm_names));
                        }
                        (Some(Ask::PermChanged(id)), Ok(())) => {
                            if let Some(c) = con.get_state()?.channels.get(&ChannelId(id)) {
                                let list = c.perm_list();
                                asks.insert(list.send_with_result(&mut con)?.0, Ask::Perms(id));
                            }
                        }
                        (Some(Ask::Quiet) | None, _) | (_, Ok(())) => {}
                        (Some(_), Err(e)) => toast(&ui, perms::refusal(&e, &perm_names)),
                    }
                }
                StreamItem::MessageEvent(msg) => {
                    for (from, data) in signal::read(&msg) {
                        shares.signal(from, data);
                    }
                    bans::add(&mut ban_list, &msg);
                    if let Some((channel, path, _)) = &folder {
                        transfers::add(&mut file_list, &msg, (*channel, path));
                    }
                    if let Some((id, list)) = perms::channel(&msg, &perm_names) {
                        ui(Ui::Perms(id, list));
                    } else if matches!(msg, InMessage::PermList(_)) {
                        perm_names = perms::names(&msg);
                        dirty = true;
                    } else if own.add(&msg) {
                        dirty = true;
                    }
                }
                StreamItem::FileDownload(handle, file) => {
                    if let Some((pic, _)) = files.active.remove(&handle.0) {
                        let ui = ui.clone();
                        tokio::spawn(async move {
                            match pictures::download(pic.clone(), file.size, file.stream).await {
                                Ok(img) => ui(Ui::Picture(pic, img)),
                                Err(error) => tracing::debug!(%error, ?pic, "Picture not downloaded"),
                            }
                        });
                    } else {
                        transfers.connected(handle.0, file.size, file.stream);
                    }
                }
                StreamItem::FileUpload(handle, file) => {
                    if let Some(bytes) = files.uploads.remove(&handle.0) {
                        let done = uploaded_tx.clone();
                        tokio::spawn(async move {
                            let result = pictures::upload(&bytes, file.stream).await;
                            let _ = done.send(result.map(|_| pictures::hash(&bytes)));
                        });
                    } else {
                        transfers.connected(handle.0, file.seek_position, file.stream);
                    }
                }
                StreamItem::FiletransferFailed(handle, error) => {
                    tracing::debug!(%error, "File transfer failed");
                    files.active.remove(&handle.0);
                    if files.uploads.remove(&handle.0).is_some() {
                        toast(&ui, trf!("The server did not accept the avatar: {error}", error));
                    } else {
                        match error {
                            // Said also after a successful transfer.
                            tsclientlib::Error::CommandError(e) if e.error == TsError::FileTransferComplete => {}
                            tsclientlib::Error::CommandError(e) => transfers.failed(handle.0, perms::refusal(&e, &perm_names)),
                            e => transfers.failed(handle.0, e.to_string()),
                        }
                    }
                }
                _ => {}
            },
            Step::Cmd(None | Some(Cmd::Disconnect)) => {
                audio.disconnect();
                if online {
                    audio.effect(Sound::Disconnected);
                    con.disconnect(DisconnectOptions::new())?;
                    // Wait for the confirmation, but not forever.
                    let _ = tokio::time::timeout(
                        Duration::from_secs(2),
                        con.events().for_each(|_| async {}),
                    )
                    .await;
                }
                return Ok(());
            }
            Step::Cmd(Some(cmd)) if online => {
                match cmd {
                    Cmd::Avatar(Some(bytes)) => {
                        let size = bytes.len() as u64;
                        let h = con.upload_file(ChannelId(0), "/avatar", None, size, true, false)?;
                        files.uploads.insert(h.0, bytes);
                    }
                    Cmd::Avatar(None) => {
                        let state = con.get_state()?;
                        let file = state
                            .clients
                            .get(&state.own_client)
                            .and_then(|c| c.uid.as_ref())
                            .map(|u| format!("/avatar_{}", u.as_avatar()));
                        let update = state.client_update().set_avatar_hash("").to_packet();
                        let delete = file.map(|f| state.server.delete_file(&f).to_packet());
                        asks.insert(update.send_with_result(&mut con)?.0, Ask::Plain);
                        if let Some(d) = delete {
                            asks.insert(d.send_with_result(&mut con)?.0, Ask::Quiet);
                        }
                    }
                    Cmd::Profile(id) => {
                        let snap = snapshot(con.get_state()?);
                        if let Some(c) = snap.clients.iter().find(|c| c.id == id) {
                            files.want_avatar(c);
                        }
                        if let Some(c) = con.get_state()?.clients.get(&ClientId(id)) {
                            let ask = c.variables();
                            asks.insert(ask.send_with_result(&mut con)?.0, Ask::Quiet);
                        }
                    }
                    Cmd::Description(id) => {
                        if let Some(c) = con.get_state()?.channels.get(&ChannelId(id)) {
                            let ask = c.description();
                            asks.insert(ask.send_with_result(&mut con)?.0, Ask::Quiet);
                        }
                    }
                    Cmd::ChannelPerms(id) => {
                        if let Some(c) = con.get_state()?.channels.get(&ChannelId(id)) {
                            let ask = c.perm_list();
                            asks.insert(ask.send_with_result(&mut con)?.0, Ask::Perms(id));
                        }
                    }
                    Cmd::Bans => {
                        ban_list.clear();
                        let list = c2s::OutBanListRequestMessage::new();
                        asks.insert(list.send_with_result(&mut con)?.0, Ask::Bans);
                    }
                    Cmd::Unban(ids) => {
                        for id in ids {
                            if let Some(p) = admin::command(con.get_state()?, &Admin::Unban(id))? {
                                asks.insert(p.send_with_result(&mut con)?.0, Ask::Unbanned);
                            }
                        }
                    }
                    // Sent below, together with changes that are still waiting.
                    Cmd::SyncMute => {}
                    Cmd::Away(on) => want_away = Some(on),
                    Cmd::Share(cmd) => shares.command(cmd),
                    Cmd::File(cmd, password) => match cmd {
                        FileCmd::List { channel, folder: path } => {
                            folder = Some((channel, path.clone(), password));
                            refresh = Some((channel, path));
                        }
                        FileCmd::Download { channel, path, to } => transfers.download(channel, path, to, password),
                        FileCmd::Upload { channel, folder, from, replace } => {
                            if let Err(e) = transfers.upload(channel, &folder, from, password, replace) {
                                toast(&ui, trf!("The file cannot be sent: {error}", error = e));
                            }
                        }
                        FileCmd::NewFolder { channel, folder, name } => {
                            let p = transfers::new_folder(channel, &transfers::join(&folder, &name), &password);
                            asks.insert(p.send_with_result(&mut con)?.0, Ask::FilesChanged(channel, folder));
                        }
                        FileCmd::Delete { channel, folder, name } => {
                            let p = transfers::delete(channel, &transfers::join(&folder, &name), &password);
                            asks.insert(p.send_with_result(&mut con)?.0, Ask::FilesChanged(channel, folder));
                        }
                        FileCmd::Drop(id) => transfers.drop_job(id),
                    },
                    Cmd::Admin(a) => match admin::command(con.get_state()?, &a) {
                        Ok(Some(packet)) => {
                            let ask = match a {
                                Admin::ChannelPerm { channel, .. } => Ask::PermChanged(channel),
                                _ => Ask::Plain,
                            };
                            asks.insert(packet.send_with_result(&mut con)?.0, ask);
                        }
                        Ok(None) => {}
                        Err(e) => toast(&ui, e.to_string()),
                    },
                    cmd => {
                        let ask = match &cmd {
                            Cmd::Move { channel, password: Some(p) } => Ask::Enter(*channel, p.clone()),
                            _ => Ask::Plain,
                        };
                        if let Some(handle) = execute(&mut con, cmd)? {
                            asks.insert(handle, ask);
                        }
                    }
                }
            }
            Step::Cmd(Some(_)) => {}
            Step::Uploaded(Ok(hash)) if online => {
                let update = con.get_state()?.client_update().set_avatar_hash(&hash).to_packet();
                asks.insert(update.send_with_result(&mut con)?.0, Ask::Plain);
            }
            Step::Uploaded(Ok(_)) => {}
            Step::Transferred(id, result) => refresh = transfers.finished(id, result),
            Step::Uploaded(Err(e)) => toast(&ui, trf!("Avatar not sent: {error}", error = e)),
            Step::Audio(packet) => {
                if online && con.can_send_audio() {
                    if let Err(error) = con.send_audio(packet) {
                        tracing::debug!(%error, "Audio not sent");
                    }
                }
            }
            Step::Share(list) => {
                for (to, s) in list.into_iter().filter(|_| online) {
                    messages += 1;
                    for data in signal::pack(&s, messages) {
                        let packet = signal::packet(to, &data);
                        asks.insert(packet.send_with_result(&mut con)?.0, Ask::Plain);
                    }
                }
            }
            Step::Tick => {
                if dirty && online {
                    dirty = false;
                    let mut snap = snapshot(con.get_state()?);
                    snap.rights = own.rights(&perm_names);
                    let me = snap.clients.iter().find(|c| c.id == snap.own);
                    away.store(me.is_some_and(|c| c.away.is_some()), Relaxed);
                    files.want_visible(&snap);
                    audio.people(&snap);
                    shares.people(&snap);
                    ui(Ui::Snapshot(snap));
                }
                if online {
                    files.start(&mut con);
                    for (id, packet) in transfers.start() {
                        asks.insert(packet.send_with_result(&mut con)?.0, Ask::Transfer(id));
                    }
                }
                let list = transfers.view();
                if list != shown {
                    shown = list.clone();
                    ui(Ui::Transfers(list));
                }
                let now = Voice {
                    whispering: audio.whispering(),
                    reply_to: audio.reply_to(),
                    talking: audio.talking(),
                    transmitting: audio.shared.transmitting.load(Relaxed) && con.can_send_audio(),
                };
                if now != voice {
                    voice = now;
                    ui(Ui::Voice(voice.clone()));
                }
            }
        }
        if online {
            // This also covers a microphone switched while connecting.
            let want = Status {
                muted: audio.shared.muted.load(Relaxed),
                deaf: audio.shared.deaf.load(Relaxed),
                away: want_away,
            };
            if status.due(want, Instant::now()) {
                let handle = send_status(&mut con, want)?;
                status.sent(handle, want, Instant::now());
            }
        }
        // Read the folder again if it is still the one on screen.
        if let (true, Some((channel, path)), Some((c, f, password))) = (online, refresh, &folder) {
            if (channel, path.as_str()) == (*c, f.as_str()) {
                file_list.clear();
                let list = transfers::list(channel, &path, password);
                asks.insert(list.send_with_result(&mut con)?.0, Ask::Files(channel, path));
            }
        }
    }
}

fn cause(reason: Option<Reason>) -> Cause {
    match reason {
        Some(Reason::LostConnection) => Cause::Timeout,
        Some(Reason::Moved) => Cause::Moved,
        Some(Reason::KickChannel | Reason::KickServer) => Cause::Kick,
        Some(Reason::KickServerBan) => Cause::Ban,
        _ => Cause::Normal,
    }
}

/// Turns changes of the server state into notices and sounds.
fn announce(ui: &Sink, audio: &Audio, con: &Connection, events: &[Event]) -> Result<()> {
    let state = con.get_state()?;
    let here = state.clients.get(&state.own_client).map_or(0, |c| c.channel.0);
    for event in events {
        let change = match event {
            // Subscribing to a channel only reveals people who were already there.
            Event::PropertyAdded { extra, .. } | Event::PropertyRemoved { extra, .. }
                if extra.reason == Some(Reason::Subscription) =>
            {
                continue
            }
            Event::PropertyAdded { id: PropertyId::Client(id), .. } => match state.clients.get(id) {
                Some(c) if c.client_type == ClientType::Normal && *id != state.own_client => {
                    Change::Connected { name: c.name.to_string(), channel: c.channel.0 }
                }
                _ => continue,
            },
            Event::PropertyRemoved { old: PropertyValue::Client(c), invoker, extra, .. }
                if c.client_type == ClientType::Normal && c.id != state.own_client =>
            {
                Change::Gone {
                    name: c.name.to_string(),
                    channel: c.channel.0,
                    cause: cause(extra.reason),
                    by: invoker.as_ref().map(|i| i.name.clone()),
                }
            }
            Event::PropertyChanged {
                id: PropertyId::ClientChannel(id),
                old: PropertyValue::ChannelId(from),
                invoker,
                extra,
            } => match state.clients.get(id) {
                Some(c) if c.client_type == ClientType::Normal => Change::Switched {
                    own: *id == state.own_client,
                    name: c.name.to_string(),
                    from: from.0,
                    to: c.channel.0,
                    to_name: state
                        .channels
                        .get(&c.channel)
                        .map(|c| c.name.to_string())
                        .unwrap_or_default(),
                    cause: cause(extra.reason),
                    by: invoker.as_ref().map(|i| i.name.clone()),
                },
                _ => continue,
            },
            Event::PropertyChanged {
                id: PropertyId::ClientName(id),
                old: PropertyValue::String(old),
                ..
            } => match state.clients.get(id) {
                Some(c) if c.name.as_str() != old => Change::Renamed {
                    old: old.clone(),
                    new: c.name.to_string(),
                    channel: c.channel.0,
                },
                _ => continue,
            },
            _ => continue,
        };
        let notice = notices::describe(change, here);
        for (room, text) in notice.lines {
            ui(Ui::Notice(room, text));
        }
        if let Some(sound) = notice.sound {
            audio.effect(sound);
        }
    }
    Ok(())
}

fn send_status(con: &mut Connection, s: Status) -> Result<u16> {
    let mut update = con.get_state()?.client_update().set_input_muted(s.muted).set_output_muted(s.deaf);
    if let Some(on) = s.away {
        update = update.set_away(on.then_some(""));
    }
    Ok(update.send_with_result(con)?.0)
}

fn execute(con: &mut Connection, cmd: Cmd) -> Result<Option<u16>> {
    let state = con.get_state()?;
    let handle = match cmd {
        Cmd::Move { channel, password } => {
            let own = state
                .clients
                .get(&state.own_client)
                .ok_or_else(|| anyhow!("Own client missing from the server state"))?;
            let id = ChannelId(channel);
            match password {
                Some(p) => own.client_move(id).set_password(&p).send_with_result(con)?,
                None => own.client_move(id).send_with_result(con)?,
            }
        }
        Cmd::Chat { target, text } => {
            let target = match target {
                ChatTarget::Server => MessageTarget::Server,
                ChatTarget::Channel => MessageTarget::Channel,
                ChatTarget::Private { id } => MessageTarget::Client(ClientId(id)),
            };
            state.send_message(target, &text).send_with_result(con)?
        }
        _ => return Ok(None),
    };
    Ok(Some(handle.0))
}

fn on_message(
    ui: &Sink,
    audio: &Audio,
    con: &Connection,
    target: MessageTarget,
    from: ClientId,
    name: String,
    text: String,
) -> Result<()> {
    let state = con.get_state()?;
    let own = from == state.own_client;
    let poke = matches!(target, MessageTarget::Poke(_));
    let (room, room_name) = match target {
        MessageTarget::Server => (RoomId::Server, tr!("Server").to_string()),
        MessageTarget::Channel => (RoomId::Channel, tr!("Channel").to_string()),
        MessageTarget::Poke(_) => (RoomId::Private(from.0), name.clone()),
        // The server also echoes our own private messages; then the peer is the recipient.
        MessageTarget::Client(to) => {
            let peer = if own { to } else { from };
            let peer_name = state
                .clients
                .get(&peer)
                .map(|c| c.name.to_string())
                .unwrap_or_else(|| name.clone());
            (RoomId::Private(peer.0), peer_name)
        }
    };
    let peer = match room {
        RoomId::Private(id) => state.clients.get(&ClientId(id)).and_then(|c| c.uid.as_ref()).map(|u| u.to_string()),
        _ => None,
    }
    .unwrap_or_default();
    if !own {
        audio.effect(if poke { Sound::Poke } else { Sound::Message });
    }
    ui(Ui::Chat(ChatMessage { room, room_name, from: name, own, text, poke, peer }));
    Ok(())
}

fn describe(e: tsclientlib::Error) -> anyhow::Error {
    use tsclientlib::Error as E;
    match e {
        E::ConnectTs(e) => anyhow!(trf!("The server rejected the connection: {error}", error = e)),
        E::ResolveAddress(_) => anyhow!(tr!("No server was found at this address")),
        E::ConnectFailed { address, errors } => {
            tracing::warn!(%address, ?errors, "Connection failed");
            match errors.into_iter().next() {
                Some(E::ConnectTs(e)) => anyhow!(trf!("The server rejected the connection: {error}", error = e)),
                // An empty list: the name gave no address to try.
                None | Some(E::ResolveAddress(_)) => anyhow!(tr!("No server was found at this address")),
                _ => anyhow!(trf!("The server {address} is not responding", address)),
            }
        }
        e => anyhow!("{e}"),
    }
}
