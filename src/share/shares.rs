//! Who shares, who watches, and what to tell the others about it.

use std::collections::HashMap;
use std::time::Duration;

use tokio::sync::mpsc;

use super::host::Host;
use super::signal::{Parts, Signal};
use super::watch::Watch;
use super::{Screen, ShareCmd, ShareView};
use crate::audio::Audio;
use crate::model::Snapshot;
use crate::session::{Sink, Ui};

/// News from the connections and devices.
pub enum Note {
    Send(u16, Signal),
    HostEnded(u32, Option<String>),
    ViewerGone(u32),
    WatchEnded(u32, String),
    Tick,
}

pub struct Shares {
    ui: Sink,
    audio: Audio,
    tx: mpsc::UnboundedSender<Note>,
    rx: mpsc::UnboundedReceiver<Note>,
    host: Option<Host>,
    watch: Option<Watch>,
    screen: Screen,
    /// Who shares, with the number of the sharing.
    live: HashMap<u16, u32>,
    /// People in our channel, without us.
    near: Vec<u16>,
    own: u16,
    channel: Option<u64>,
    parts: Parts,
    outgoing: Vec<(Option<u16>, Signal)>,
    shown: ShareView,
    count: u32,
}

impl Shares {
    pub fn new(ui: Sink, audio: Audio) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            ui,
            audio,
            tx,
            rx,
            host: None,
            watch: None,
            screen: Screen::default(),
            live: HashMap::new(),
            near: Vec::new(),
            own: 0,
            channel: None,
            parts: Parts::default(),
            outgoing: Vec::new(),
            shown: ShareView::default(),
            // Numbers from an earlier run of the program must not match.
            count: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_millis() as u32),
        }
    }

    pub async fn next(&mut self) -> Note {
        if !self.outgoing.is_empty() {
            return Note::Tick;
        }
        // Without a time limit a person who does not answer would be waited for forever.
        let wait = Duration::from_secs(if self.watch.is_some() || self.host.is_some() { 1 } else { 3600 });
        match tokio::time::timeout(wait, self.rx.recv()).await {
            Ok(Some(n)) => n,
            _ => Note::Tick,
        }
    }

    fn number(&mut self) -> u32 {
        self.count = self.count.wrapping_add(1);
        self.count
    }

    fn say(&self, text: String) {
        (self.ui)(Ui::Toast(text));
    }

    /// Returns messages to send; without a recipient they go to the whole channel.
    pub fn note(&mut self, note: Note) -> Vec<(Option<u16>, Signal)> {
        match note {
            Note::Send(to, s) => self.outgoing.push((Some(to), s)),
            Note::HostEnded(share, error) if self.host.as_ref().is_some_and(|h| h.share == share) => {
                self.stop();
                self.say(match error {
                    Some(e) => trf!("Sharing stopped: {error}", error = e),
                    None => tr!("Sharing stopped because the window was closed").into(),
                });
            }
            Note::ViewerGone(call) => {
                if let Some(h) = &self.host {
                    h.viewers.lock().unwrap().retain(|v| v.call != call);
                }
            }
            Note::WatchEnded(call, error) if self.watch.as_ref().is_some_and(|w| w.call == call) => {
                self.unwatch();
                if !error.is_empty() {
                    self.say(error);
                }
            }
            _ => {}
        }
        if self.watch.as_ref().is_some_and(|w| !w.answered && w.since.elapsed() > Duration::from_secs(12)) {
            tracing::info!("Watching: no offer came");
            self.unwatch();
            self.say(tr!("The other person's program does not respond").into());
        }
        self.show();
        std::mem::take(&mut self.outgoing)
    }

    pub fn command(&mut self, cmd: ShareCmd) {
        match cmd {
            ShareCmd::Switched if self.audio.screen_sharing() => self.outgoing.push((None, Signal::Who)),
            ShareCmd::Switched => {
                self.stop();
                self.unwatch();
                self.live.clear();
            }
            ShareCmd::Start { item, quality, sound } => {
                self.stop();
                let (share, tx) = (self.number(), self.tx.clone());
                let ended = move |e| {
                    let _ = tx.send(Note::HostEnded(share, e));
                };
                match Host::start(share, item, quality, sound, ended) {
                    Ok(h) => {
                        self.host = Some(h);
                        self.outgoing.push((None, Signal::Live { share }));
                    }
                    Err(e) => self.say(trf!("Sharing stopped: {error}", error = e)),
                }
            }
            ShareCmd::Stop => self.stop(),
            ShareCmd::Watch(client) => {
                self.unwatch();
                if let Some(share) = self.live.get(&client).copied() {
                    let call = self.number();
                    self.watch = Some(Watch::new(client, call));
                    self.outgoing.push((Some(client), Signal::Join { share, call }));
                }
            }
            ShareCmd::Unwatch => self.unwatch(),
        }
        self.show();
    }

    fn stop(&mut self) {
        if let Some(h) = self.host.take() {
            self.outgoing.push((None, Signal::Stop { share: h.share }));
        }
    }

    fn unwatch(&mut self) {
        if let Some(w) = self.watch.take() {
            self.outgoing.push((Some(w.client), Signal::Leave { call: w.call }));
        }
        *self.screen.lock().unwrap() = None;
        self.audio.stream_end();
    }

    /// A message from another program. Only people in our channel can share and watch.
    pub fn signal(&mut self, from: u16, data: &str) {
        if from == self.own || !self.audio.screen_sharing() {
            return;
        }
        let Some(signal) = self.parts.add(from, data) else { return };
        // Messages can overtake the list of people. These two are harmless before the sender is on
        // it: we answer what the whole channel was told, and show only people who are here.
        if !self.near.contains(&from) && !matches!(signal, Signal::Live { .. } | Signal::Who) {
            return;
        }
        match signal {
            Signal::Who => {
                if let Some(h) = &self.host {
                    self.outgoing.push((Some(from), Signal::Live { share: h.share }));
                }
            }
            Signal::Live { share } => {
                self.live.insert(from, share);
            }
            Signal::Stop { share } if self.live.get(&from) == Some(&share) => self.ended(from),
            Signal::Join { share, call } => {
                tracing::info!(from, "Viewer: wants to watch");
                let Some(h) = self.host.as_ref().filter(|h| h.share == share) else { return };
                let (offers, gone) = (self.tx.clone(), self.tx.clone());
                let added = h.add(
                    from,
                    call,
                    move |sdp, nat| drop(offers.send(Note::Send(from, Signal::Offer { call, sdp, nat }))),
                    move || drop(gone.send(Note::ViewerGone(call))),
                );
                if !added {
                    self.outgoing.push((Some(from), Signal::Full { call }));
                }
            }
            Signal::Offer { call, sdp, nat } => {
                let Some(w) = self.watch.as_mut().filter(|w| (w.client, w.call, w.answered) == (from, call, false)) else { return };
                let (answers, ended) = (self.tx.clone(), self.tx.clone());
                let ui = self.ui.clone();
                w.connect(
                    sdp,
                    nat,
                    self.screen.clone(),
                    self.audio.clone(),
                    move |sdp, nat| drop(answers.send(Note::Send(from, Signal::Answer { call, sdp, nat }))),
                    {
                        let screen = self.screen.clone();
                        move || ui(Ui::Screen(screen.clone()))
                    },
                    move |e| drop(ended.send(Note::WatchEnded(call, e))),
                );
            }
            Signal::Answer { call, sdp, nat } => {
                let Some(h) = &self.host else { return };
                let mut viewers = h.viewers.lock().unwrap();
                if let Some(a) = viewers.iter_mut().find(|v| (v.client, v.call) == (from, call)).and_then(|v| v.answer.take()) {
                    let _ = a.send((sdp, nat));
                }
            }
            Signal::Leave { call } => {
                if let Some(h) = &self.host {
                    h.viewers.lock().unwrap().retain(|v| (v.client, v.call) != (from, call));
                }
            }
            Signal::Full { call } if self.watch.as_ref().is_some_and(|w| (w.client, w.call) == (from, call)) => {
                self.unwatch();
                self.say(tr!("Too many people are watching already").into());
            }
            _ => {}
        }
        self.show();
    }

    fn ended(&mut self, client: u16) {
        self.live.remove(&client);
        if self.watch.as_ref().is_some_and(|w| w.client == client) {
            self.unwatch();
        }
    }

    /// Follows who is in our channel: newcomers learn that we share, and those who left stop watching.
    pub fn people(&mut self, snap: &Snapshot) {
        let Some(me) = snap.clients.iter().find(|c| c.id == snap.own) else { return };
        let near = snap.clients.iter().filter(|c| c.channel == me.channel && c.id != me.id).map(|c| c.id).collect();
        self.arrange(snap.own, me.channel, near);
    }

    fn arrange(&mut self, own: u16, channel: u64, near: Vec<u16>) {
        self.own = own;
        if self.channel.replace(channel) != Some(channel) && self.audio.screen_sharing() {
            self.outgoing.push((None, Signal::Who));
        }
        if near == self.near {
            return;
        }
        let old = std::mem::replace(&mut self.near, near);
        let left: Vec<u16> = old.iter().filter(|id| !self.near.contains(id)).copied().collect();
        for gone in left {
            self.ended(gone);
        }
        if let Some(h) = &self.host {
            h.viewers.lock().unwrap().retain(|v| self.near.contains(&v.client));
            let share = h.share;
            self.outgoing.extend(self.near.iter().filter(|id| !old.contains(id)).map(|id| (Some(*id), Signal::Live { share })));
        }
        self.show();
    }

    fn show(&mut self) {
        let mut live: Vec<u16> = self.live.keys().filter(|id| self.near.contains(id)).copied().collect();
        live.sort_unstable();
        let viewers = self.host.as_ref().map(|h| h.viewers.lock().unwrap().iter().filter(|v| v.connected()).count());
        let now = ShareView { live, viewers, watching: self.watch.as_ref().map(|w| w.client) };
        if now != self.shown {
            self.shown = now.clone();
            (self.ui)(Ui::Shares(now));
        }
    }

    /// The connection with the server is gone; numbers of people mean nothing now.
    pub fn reset(&mut self) {
        self.host = None;
        self.unwatch();
        self.live.clear();
        self.near.clear();
        self.channel = None;
        self.outgoing.clear();
        self.parts = Parts::default();
        self.show();
    }
}

impl Drop for Shares {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;
    use crate::share::{signal, Item, Source, QUALITIES};
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::Arc;

    #[test]
    fn a_newcomer_learns_who_shares() {
        let mut s = Shares::new(Arc::new(|_| {}), Audio::start(sharing(), |_| {}));
        let say = |s: &mut Shares, from, signal: Signal| signal::pack(&signal, 1).iter().for_each(|p| s.signal(from, p));
        // The news comes before the list of people.
        say(&mut s, 5, Signal::Live { share: 9 });
        assert!(s.shown.live.is_empty(), "nobody is here yet");
        s.arrange(1, 10, vec![5]);
        assert_eq!(s.shown.live, [5]);
        assert_eq!(s.note(Note::Tick), [(None, Signal::Who)], "asks once after joining");
        s.arrange(1, 10, vec![5, 6]);
        assert!(s.note(Note::Tick).is_empty());
        // The same people in another channel, and coming back to the server.
        s.arrange(1, 11, vec![5, 6]);
        assert_eq!(s.note(Note::Tick), [(None, Signal::Who)]);
        s.reset();
        assert!(s.shown.live.is_empty());
        s.arrange(2, 11, vec![5]);
        assert_eq!(s.note(Note::Tick), [(None, Signal::Who)]);
        // Someone who does not share has nothing to answer.
        say(&mut s, 5, Signal::Who);
        assert!(s.note(Note::Tick).is_empty());
        // Switched off: nothing is shown, asked or heard, until it is switched on again.
        say(&mut s, 5, Signal::Live { share: 9 });
        assert_eq!(s.shown.live, [5]);
        s.audio.configure(Settings::default());
        s.command(ShareCmd::Switched);
        say(&mut s, 5, Signal::Live { share: 10 });
        s.arrange(2, 12, vec![5]);
        assert!(s.shown.live.is_empty() && s.note(Note::Tick).is_empty());
        s.audio.configure(sharing());
        s.command(ShareCmd::Switched);
        assert_eq!(s.note(Note::Tick), [(None, Signal::Who)]);
    }

    fn sharing() -> Settings {
        let mut s = Settings::default();
        s.screen_sharing = true;
        s
    }

    /// Two programs on this computer, with the real screen, encoder and network.
    /// The test itself carries their messages, as the server would.
    #[test]
    #[ignore]
    fn real_share_from_end_to_end() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let drawn = Arc::new(AtomicUsize::new(0));
            let side = |own: u16, other: u16, drawn: Arc<AtomicUsize>| {
                let ui: Sink = Arc::new(move |e| match e {
                    Ui::Screen(s) => {
                        if let Some(p) = s.lock().unwrap().take() {
                            assert_eq!(p.data.len(), (p.width * p.height * 4) as usize);
                            drawn.fetch_add(1, Relaxed);
                        }
                    }
                    Ui::Shares(v) => println!("{own}: {v:?}"),
                    Ui::Toast(t) => println!("{own}: {t}"),
                    _ => {}
                });
                let mut s = Shares::new(ui, Audio::start(sharing(), |_| {}));
                (s.own, s.near) = (own, vec![other]);
                s
            };
            let (mut a, mut b) = (side(1, 2, drawn.clone()), side(2, 1, drawn.clone()));
            let item = Item { source: Source::Screen(1), name: String::new(), process: None };
            a.command(ShareCmd::Start { item, quality: QUALITIES[2].1, sound: true });
            let until = tokio::time::Instant::now() + Duration::from_secs(12);
            let (mut n, mut asked, mut longest) = (0, false, 0);
            while tokio::time::Instant::now() < until {
                let (from, list) = tokio::select! {
                    x = a.next() => (1, a.note(x)),
                    x = b.next() => (2, b.note(x)),
                };
                for (_, s) in list {
                    n += 1;
                    let parts = signal::pack(&s, n);
                    longest = longest.max(parts.len());
                    for p in parts {
                        if from == 1 { b.signal(1, &p) } else { a.signal(2, &p) }
                    }
                }
                if !asked && b.live.contains_key(&1) {
                    asked = true;
                    b.command(ShareCmd::Watch(1));
                }
            }
            let seen = drawn.load(Relaxed);
            println!("{seen} pictures, longest message in {longest} parts");
            assert!(a.shown.viewers == Some(1) && b.shown.watching == Some(1));
            assert!(seen > 20, "only {seen} pictures arrived");
            // Someone who is not on the list yet asks and gets an answer.
            for p in signal::pack(&Signal::Who, 999) {
                a.signal(3, &p);
            }
            assert!(a.note(Note::Tick).iter().any(|m| matches!(m, (Some(3), Signal::Live { .. }))));
            // Leaving the channel ends it on both sides.
            a.ended(2);
            a.near.clear();
            a.host.as_ref().unwrap().viewers.lock().unwrap().retain(|v| v.client != 2);
            b.ended(1);
            assert_eq!(b.shown.live.len(), 1);
            b.show();
            assert_eq!(b.shown, ShareView::default());
        });
    }
}
