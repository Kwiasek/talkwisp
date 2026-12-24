//! The interface, in GPUI.

mod look;
mod files;
mod identity;
mod share;
mod slider;
mod text;
mod menu;
mod motion;
mod overlay;
mod panels;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::mpsc::UnboundedReceiver;
use futures::StreamExt;
use gpui::prelude::*;
use gpui::{
    div, hsla, linear_color_stop, linear_gradient, px, relative, rgb, rgba, svg, AnyElement, App,
    BoxShadow, ClipboardItem, Context, Decorations, Div, Entity, Focusable, FontWeight, HighlightStyle, Hsla,
    KeyDownEvent, MouseButton, RenderImage, Rgba, ScrollHandle, SharedString, Stateful,
    Subscription, Task, UnderlineStyle, Window, WindowControlArea,
};
use gpui_base::ElementExt as _;
use gpui_component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_component::slider::{SliderEvent, SliderState};
use gpui_component::tooltip::Tooltip;
use gpui_component::color_picker::ColorPickerState;

use tsclientlib::ChannelType;

use crate::admin::Admin;
use crate::audio::device_names;
use crate::bans::BanView;
use crate::core::Core;
use crate::history::{self, History, Saved};
use crate::hotkeys::Action;
use crate::rights::Rights;
use crate::model::{ChannelCan, ChannelView, ClientCan, ClientView, Entry, Snapshot};
use crate::notices::Room;
use crate::perms::PermView;
use crate::pictures::Pic;
use crate::richtext::{self, Rich};
use crate::session::{ChatMessage, ChatTarget, Cmd, RoomId, State, Ui};
use crate::settings::{Settings, VoiceMode};
use crate::update::{Update, VERSION};
use look::{p, r};
#[cfg(windows)]
pub use look::make_icon;
#[cfg(not(windows))]
pub use look::draw_icon;
pub use look::Look;

const HISTORY: usize = 500;
/// How many saved messages are shown at once.
const HISTORY_PAGE: usize = 100;
/// The most messages shown while searching.
const FOUND: usize = 200;
const FONT: &str = if cfg!(windows) { "Segoe UI" } else { ".SystemUIFont" };
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

fn line() -> Rgba {
    p().line
}
fn hover() -> Rgba {
    p().hover
}

struct Line {
    time: String,
    /// `None` is a server notice.
    from: Option<(String, bool)>,
    body: Rich,
    poke: bool,
    /// Only new lines slide in, not the ones shown again after changing the tab. History has no time.
    born: Option<Instant>,
    number: usize,
}

struct ChatRoom {
    id: RoomId,
    name: String,
    lines: VecDeque<Line>,
    /// The conversation's name in the history; empty when the person is not known.
    key: String,
    /// Saved messages not shown yet, oldest first.
    older: Vec<Saved>,
    unread: bool,
}

/// The expanded part of a profile.
#[derive(Clone, Copy, PartialEq)]
enum Sub {
    None,
    Groups,
    Move,
}

enum Modal {
    None,
    Settings,
    Password { id: u64, name: String, wrong: bool },
    Profile(u16),
    Channel(u64),
    /// Without `id` this is a new channel inside `parent`.
    EditChannel { id: Option<u64>, parent: u64, described: bool },
    Perms(u64),
    Bans,
    Files { channel: u64, folder: String },
    Share,
    Identity,
    /// Without an address this is a new server.
    Bookmark(Option<String>),
    Friends,
    Server,
    Act { id: u16, name: String, act: panels::Act },
    Confirm { text: String, button: &'static str, admin: Admin },
}

#[derive(Clone, Copy, PartialEq)]
enum Picker {
    Input,
    Output,
}

pub struct Talkwisp {
    core: Arc<Core>,
    state: State,
    info: String,
    snap: Option<Arc<Snapshot>>,
    pictures: HashMap<Pic, Arc<RenderImage>>,
    perms: Option<(u64, Vec<PermView>)>,
    bans: Option<Vec<BanView>>,
    /// The ban waiting for a second click.
    unban: Option<u32>,
    sub: Sub,
    kind: ChannelType,
    drop_password: bool,
    /// The "connect when the program starts" switch in the dialog of a saved server.
    auto: bool,
    /// Where messages are saved while connected.
    history: Option<History>,
    /// Deleting the history waits for a second click.
    wipe: bool,
    /// Whether the system starts the program, read when the settings open.
    autostart: bool,
    ban_time: Option<i64>,
    talking: HashSet<u16>,
    whispering: Vec<u16>,
    reply_to: Option<u16>,
    show_all: bool,
    files: files::Files,
    share: share::Sharing,
    /// Unique ID, and whether an earlier identity can be restored.
    own_identity: Option<(String, bool)>,
    stream_volume: Entity<SliderState>,
    rooms: Vec<ChatRoom>,
    room: RoomId,
    log_scroll: ScrollHandle,
    toasts: Vec<(usize, String)>,
    next_toast: usize,
    next_line: usize,
    /// Whether the window has the focus; people pulse only then.
    active: bool,
    modal: Modal,
    menu: Option<(menu::Target, gpui::Point<gpui::Pixels>)>,
    picker: Option<Picker>,
    devices: (Vec<String>, Vec<String>),
    capturing: Option<Action>,
    more: bool,
    overlay: overlay::Shown,
    /// Text searched for in the channel list, while the field is open.
    find: Entity<InputState>,
    finding: bool,
    /// The same for messages of the open conversation, with the messages found.
    find_text: Entity<InputState>,
    finding_text: bool,
    found: Vec<Line>,
    address: Entity<InputState>,
    nickname: Entity<InputState>,
    password: Entity<InputState>,
    channel: Entity<InputState>,
    message: Entity<InputState>,
    channel_password: Entity<InputState>,
    // Form fields shared by all dialogs.
    f_name: Entity<InputState>,
    f_topic: Entity<InputState>,
    f_password: Entity<InputState>,
    f_max: Entity<InputState>,
    f_value: Entity<InputState>,
    f_key: Entity<InputState>,
    f_text: Entity<TextareaState>,
    volume: Entity<SliderState>,
    threshold: Entity<SliderState>,
    gain: Entity<SliderState>,
    sounds_volume: Entity<SliderState>,
    user_volume: Entity<SliderState>,
    meter: Option<Task<()>>,
    accent: Entity<ColorPickerState>,
    background: Entity<ColorPickerState>,
    window_icon: look::WindowIcon,
    /// The icon and saving wait until the color slider stops.
    settle: Option<Task<()>>,
    update: Update,
    /// Focused when no field is, because key presses reach only what is focused.
    idle: gpui::FocusHandle,
    _subs: Vec<Subscription>,
}

type Cx<'a> = Context<'a, Talkwisp>;


fn icon(name: &'static str, color: impl Into<Hsla>, size: f32) -> impl IntoElement {
    svg().path(name).size(px(size)).flex_none().text_color(color.into())
}

/// A person being dragged to another channel; drawn under the cursor.
#[derive(Clone)]
struct Dragged {
    id: u16,
    name: String,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py(px(6.))
            .rounded(r(10.))
            .border_1()
            .border_color(rgb(p().accent))
            .bg(rgb(p().popup))
            .text_color(rgb(p().ink))
            .child(self.name.clone())
    }
}

fn panel() -> Div {
    look::glass(div(), 26.)
}

/// A soft patch of color in the background: the blurred shadow of a small element.
fn glow(color: u32, alpha: f32) -> Div {
    let color: Hsla = rgb(color).into();
    div().absolute().size(px(10.)).rounded_full().shadow(vec![BoxShadow {
        color: color.opacity(alpha),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(260.),
        spread_radius: px(190.),
        inset: false,
    }])
}

fn initials(name: &str) -> String {
    let s: String = name.chars().filter(|c| c.is_alphanumeric()).take(2).collect();
    if s.is_empty() { "?".into() } else { s.to_uppercase() }
}

fn avatar(name: &str, size: f32, talking: bool) -> Div {
    let hue = name.chars().fold(0u32, |h, c| (h.wrapping_mul(31).wrapping_add(c as u32)) % 360);
    avatar_frame(size, talking)
        .bg(hsla(hue as f32 / 360., 0.55, 0.72, 1.))
        .text_color(rgb(0x0a1816))
        .text_size(px(size * 0.34))
        .font_weight(FontWeight::BOLD)
        .child(initials(name))
}

fn avatar_frame(size: f32, talking: bool) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(r(size * 0.36))
        .border_2()
        .border_color(if talking { rgb(p().accent).into() } else { hsla(0., 0., 0., 0.) })
        .when(talking, |d| {
            d.shadow(vec![BoxShadow {
                color: Hsla::from(rgb(p().accent)).opacity(0.5),
                offset: gpui::point(px(0.), px(0.)),
                blur_radius: px(18.),
                spread_radius: px(1.),
                inset: false,
            }])
        })
}

fn primary(id: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    look::drop(div())
        .id(id)
        .px_5()
        .py(px(10.))
        .rounded(r(21.))
        .bg(rgb(p().accent))
        .text_color(rgb(p().on_accent))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(p().accent_over)))
        .child(label.into())
}

fn chip(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_3()
        .py(px(6.))
        .rounded(r(16.))
        .cursor_pointer()
        .text_color(rgb(if on { p().link } else { p().muted }))
        .when(on, |d| look::drop(d.bg(p().soft())))
        .hover(|s| s.bg(hover()))
        .child(label.into())
}

fn field(label: &'static str, input: impl IntoElement) -> Div {
    div().flex().flex_col().gap(px(6.)).text_color(rgb(p().muted)).child(label).child(input)
}

/// What the user decided about people.
struct Marks {
    silenced: BTreeMap<String, String>,
    friends: BTreeMap<String, String>,
}

impl Marks {
    fn new(s: Settings) -> Self {
        Self { silenced: s.silenced, friends: s.friends }
    }
}

fn flags(c: &ClientView, marks: &Marks) -> Div {
    let silenced = marks.silenced.contains_key(&c.uid);
    let friend = marks.friends.contains_key(&c.uid);
    div()
        .flex()
        .flex_none()
        .gap_1()
        .when(friend, |d| d.child(icon("heart", rgb(p().accent), 15.)))
        .when(c.away.is_some(), |d| d.child(icon("moon", rgb(p().warn), 15.)))
        .when(c.deaf, |d| d.child(icon("ear", rgb(p().danger), 15.)))
        .when(c.mic_muted && !c.deaf, |d| d.child(icon("mic", rgb(p().danger), 15.)))
        .when(silenced, |d| {
            d.child(
                div()
                    .id("silenced")
                    .child(icon("hush", rgb(p().danger), 15.))
                    .tooltip(|w, cx| Tooltip::new(tr!("Muted for you")).build(w, cx)),
            )
        })
}

/// Icon, color and description of a channel's availability.
fn entry_look(e: Entry) -> (&'static str, u32, &'static str) {
    match e {
        Entry::Open => ("door", p().link, tr!("You can join")),
        Entry::Password => ("lock", p().warn, tr!("Password required")),
        Entry::Full => ("full", p().danger, tr!("The channel is full")),
        Entry::Denied => ("ban", p().danger, tr!("No permission to join")),
    }
}

fn open_link(url: &str, cx: &App) {
    if cfg!(feature = "demo") {
        println!("LINK {url}");
    } else {
        cx.open_url(url);
    }
}

fn local_now() -> time::OffsetDateTime {
    time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc())
}

fn now() -> String {
    let t = local_now();
    format!("{:02}:{:02}", t.hour(), t.minute())
}

/// The time of a saved message, with the date unless it is from today.
fn stamp(at: i64) -> String {
    let t = time::OffsetDateTime::from_unix_timestamp(at).unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
    let t = t.to_offset(time::UtcOffset::local_offset_at(t).unwrap_or(time::UtcOffset::UTC));
    let today = local_now().date();
    let clock = format!("{:02}:{:02}", t.hour(), t.minute());
    if t.date() == today {
        clock
    } else if t.year() == today.year() {
        format!("{:02}.{:02} {clock}", t.day(), t.month() as u8)
    } else {
        format!("{:02}.{:02}.{} {clock}", t.day(), t.month() as u8, t.year())
    }
}

impl Talkwisp {
    pub fn new(
        core: Arc<Core>,
        mut rx: UnboundedReceiver<Ui>,
        window: &mut Window,
        cx: &mut Cx,
    ) -> Self {
        let s = core.settings();
        let input = |cx: &mut Cx, window: &mut Window, hint: &'static str, secret: bool| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).masked(secret))
        };
        let slider = |cx: &mut Cx, min: f32, max: f32, step: f32, value: f32| {
            cx.new(|_| SliderState::new().min(min).max(max).step(step).default_value(value))
        };
        let address = input(cx, window, tr!("ts.example.com or 10.0.0.5:9987"), false);
        let nickname = input(cx, window, tr!("3 to 30 characters"), false);
        nickname.update(cx, |i, cx| i.set_value(s.nickname.clone(), window, cx));
        let password = input(cx, window, "", true);
        let channel = input(cx, window, tr!("e.g. Lobby/Games"), false);
        let message = input(cx, window, tr!("Message to the channel"), false);
        let channel_password = input(cx, window, tr!("Password"), true);
        let find = input(cx, window, tr!("Person or channel"), false);
        let find_text = input(cx, window, tr!("Find in this conversation"), false);
        let f_name = input(cx, window, "", false);
        let f_topic = input(cx, window, "", false);
        let f_password = input(cx, window, "", true);
        let f_max = input(cx, window, "", false);
        let f_value = input(cx, window, "", false);
        let f_key = input(cx, window, tr!("Paste the key from an administrator"), false);
        let f_text = cx.new(|cx| TextareaState::new(window, cx));
        let volume = slider(cx, 0., 2., 0.02, s.volume);
        let threshold = slider(cx, -80., 0., 1., s.threshold_db);
        let gain = slider(cx, 0., 4., 0.05, s.mic_gain);
        let sounds_volume = slider(cx, 0., 1., 0.02, s.sounds_volume);
        let user_volume = slider(cx, 0., 2., 0.05, 1.);
        let stream_volume = slider(cx, 0., 1., 0.02, 1.);

        look::refresh_desktop();
        look::apply(&s, window, cx);
        let picker = |cx: &mut Cx, window: &mut Window, color: u32| {
            cx.new(|cx| {
                let mut state = ColorPickerState::new(window, cx);
                state.set_value(rgb(color), window, cx);
                state
            })
        };
        let accent = picker(cx, window, s.accent);
        let background = picker(cx, window, s.background);

        let mut subs = Vec::new();
        let colors: [(&Entity<ColorPickerState>, fn(&mut Settings) -> &mut u32); 2] =
            [(&accent, |s| &mut s.accent), (&background, |s| &mut s.background)];
        for (picker, slot) in colors {
            subs.push(cx.observe_in(picker, window, move |this, picker, window, cx| {
                let Some(color) = picker.read(cx).displayed_color().map(look::hex) else { return };
                let mut s = this.core.settings();
                if *slot(&mut s) != color {
                    this.core.update_settings(false, |s| *slot(s) = color);
                    this.apply_look(window, cx);
                }
            }));
        }
        motion::set(s.animations, cx);
        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            this.active = window.is_window_active();
            this.sync_overlay(window, cx);
            motion::set(this.core.settings().animations, cx);
            cx.notify();
        }));
        subs.push(cx.observe_window_appearance(window, |this, window, cx| this.apply_look(window, cx)));
        for i in [&address, &nickname, &password, &channel] {
            subs.push(cx.subscribe_in(i, window, |this, _, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.connect(cx);
                }
            }));
        }
        subs.push(cx.subscribe_in(&message, window, |this, _, e: &InputEvent, window, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.send_message(window, cx);
            }
        }));
        subs.push(cx.subscribe_in(&channel_password, window, |this, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                this.join_with_password(w, cx);
            }
        }));
        subs.push(cx.subscribe_in(&f_name, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                match this.modal {
                    Modal::Bookmark(_) => this.save_bookmark(cx),
                    _ => this.submit_act(cx),
                }
            }
        }));
        let setters: [(&Entity<SliderState>, fn(&mut Settings, f32)); 4] = [
            (&volume, |s, v| s.volume = v),
            (&threshold, |s, v| s.threshold_db = v),
            (&gain, |s, v| s.mic_gain = v),
            (&sounds_volume, |s, v| s.sounds_volume = v),
        ];
        for (slider, set) in setters {
            subs.push(cx.subscribe(slider, move |this, _, e: &SliderEvent, cx| {
                let (v, save) = match e {
                    SliderEvent::Change(v) => (v.end(), false),
                    SliderEvent::Release(v) => (v.end(), true),
                };
                this.core.update_settings(save, |s| set(s, v));
                cx.notify();
            }));
        }
        subs.push(cx.subscribe(&stream_volume, |this, _, e: &SliderEvent, _| {
            let (SliderEvent::Change(v) | SliderEvent::Release(v)) = e;
            this.core.audio.set_stream_volume(v.end());
        }));
        subs.push(cx.subscribe(&user_volume, |this, _, e: &SliderEvent, cx| {
            let (v, done) = match e {
                SliderEvent::Change(v) => (v, false),
                SliderEvent::Release(v) => (v, true),
            };
            let Modal::Profile(id) = this.modal else { return };
            if let Some(uid) = this.client(id).map(|c| c.uid.clone()).filter(|uid| !uid.is_empty()) {
                this.core.set_user_volume(&uid, v.end(), done);
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&find, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        }));
        subs.push(cx.subscribe(&find_text, |this, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                this.find_messages(cx);
            }
        }));
        // The last window closed ends the program, so the overlay must not outlive this one.
        subs.push(cx.on_release(|this, cx| this.overlay.close(cx)));

        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.next().await {
                if this.update_in(cx, |this, window, cx| this.on_event(event, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // Omarchy announces no new theme to other programs, so its colors are read again now and then.
        if cfg!(target_os = "linux") {
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let alive = this.update_in(cx, |this, window, cx| {
                    if look::refresh_desktop() {
                        if this.core.settings().look == Look::System {
                            this.apply_look(window, cx);
                        } else {
                            // The settings show the System theme's colors.
                            cx.notify();
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            })
            .detach();
        }

        let idle = cx.focus_handle();
        subs.push(cx.on_focus_lost(window, |this, window, cx| this.idle.focus(window, cx)));
        let mut this = Self {
            core,
            state: State::Offline,
            info: String::new(),
            snap: None,
            pictures: HashMap::new(),
            perms: None,
            bans: None,
            unban: None,
            sub: Sub::None,
            kind: ChannelType::Temporary,
            drop_password: false,
            auto: false,
            history: None,
            wipe: false,
            autostart: false,
            ban_time: None,
            talking: HashSet::new(),
            whispering: Vec::new(),
            reply_to: None,
            show_all: s.show_all,
            files: Default::default(),
            share: Default::default(),
            own_identity: None,
            stream_volume,
            rooms: Vec::new(),
            room: RoomId::Channel,
            log_scroll: ScrollHandle::new(),
            toasts: Vec::new(),
            next_toast: 0,
            next_line: 0,
            active: window.is_window_active(),
            modal: Modal::None,
            menu: None,
            picker: None,
            devices: Default::default(),
            capturing: None,
            more: false,
            overlay: Default::default(),
            find,
            finding: false,
            find_text,
            finding_text: false,
            found: Vec::new(),
            address,
            nickname,
            password,
            channel,
            message,
            channel_password,
            f_name,
            f_topic,
            f_password,
            f_max,
            f_value,
            f_key,
            f_text,
            volume,
            threshold,
            gain,
            sounds_volume,
            user_volume,
            meter: None,
            accent,
            background,
            window_icon: Default::default(),
            settle: None,
            update: Update::Unknown,
            idle,
            _subs: subs,
        };
        this.reset_rooms();
        crate::tray::start(&this.core, look::handle(window));
        this.window_icon.update(window, this.core.dir());
        if cfg!(not(feature = "demo")) {
            if let Some(b) = this.core.settings().bookmarks.into_iter().find(|b| b.auto) {
                this.connect_to(b.address, window, cx);
            }
        }
        #[cfg(feature = "demo")]
        {
            for e in crate::demo::events() {
                this.on_event(e, window, cx);
            }
            if let Ok(view) = std::env::var("TALKWISP_DEMO_VIEW") {
                this.demo_view(&view, window, cx);
            }
        }
        this
    }

    // --- events ---

    fn on_event(&mut self, event: Ui, window: &mut Window, cx: &mut Cx) {
        if matches!(event, Ui::Status(..) | Ui::Snapshot(_)) {
            crate::tray::refresh();
        }
        let shown_above = matches!(event, Ui::Status(..) | Ui::Snapshot(_) | Ui::Voice(_));
        match event {
            Ui::Status(state, detail) => {
                match state {
                    State::Online => {
                        if self.state != State::Reconnecting {
                            self.reset_rooms();
                            self.select_room(RoomId::Channel, window, cx);
                        }
                        self.info.clear();
                        self.core.remember_password();
                        // The password should not stay in memory longer than needed.
                        self.password.update(cx, |i, cx| i.set_value("", window, cx));
                    }
                    State::Connecting => {
                        // Another server may have a different icon under the same number.
                        for (_, p) in self.pictures.drain() {
                            cx.drop_image(p, Some(window));
                        }
                        self.info = trf!("Connecting: {detail}", detail);
                    }
                    State::Offline => {
                        self.menu = None;
                        self.snap = None;
                        self.talking.clear();
                        self.whispering.clear();
                        // Another server starts with normal speech.
                        self.core.audio.shared.whisper_on.store(false, Relaxed);
                        self.reply_to = None;
                        self.files = Default::default();
                        self.info = detail;
                        if !matches!(self.modal, Modal::Settings) {
                            self.modal = Modal::None;
                        }
                    }
                    State::Reconnecting => self.talking.clear(),
                }
                self.state = state;
            }
            Ui::Snapshot(s) => {
                // When a description changes the server only says so; the text has to be fetched.
                if let Modal::Channel(id) = self.modal {
                    let new = s.channels.iter().find(|c| c.id == id);
                    let had = self.channel(id).is_some_and(|c| c.description.is_some());
                    if had && new.is_some_and(|c| c.description.is_none()) {
                        self.core.send(Cmd::Description(id));
                    }
                }
                self.greet_friends(&s, window, cx);
                self.snap = Some(Arc::new(s));
                // The description may have arrived after editing was opened from the menu.
                if let Modal::EditChannel { id: Some(id), described: false, .. } = self.modal {
                    if let Some(text) = self.channel(id).and_then(|c| c.description.clone()) {
                        self.f_text.update(cx, |i, cx| i.set_value(text, window, cx));
                        if let Modal::EditChannel { described, .. } = &mut self.modal {
                            *described = true;
                        }
                    }
                }
            }
            Ui::Picture(pic, image) => {
                let image = Arc::new(RenderImage::new(vec![image::Frame::new(image)]));
                if let Some(old) = self.pictures.insert(pic, image) {
                    cx.drop_image(old, Some(window));
                }
            }
            Ui::PasswordAccepted(id, password) => self.core.set_channel_password(id, Some(&password)),
            Ui::PasswordRejected(id) => {
                // The saved password may have been changed on the server.
                self.core.set_channel_password(id, None);
                let name = self.channel(id).map(|c| c.name.clone()).unwrap_or_default();
                self.ask_password(id, name, true, window, cx);
            }
            Ui::Bans(list) => self.bans = Some(list),
            Ui::Files(channel, folder, list) => {
                // The answer may be about a folder that was already left.
                if self.files.last == Some((channel, folder)) {
                    self.files.list = Some(list);
                }
            }
            Ui::Transfers(list) => self.files.transfers = list,
            Ui::Perms(id, list) => self.perms = Some((id, list)),
            Ui::Voice(v) => {
                self.talking = v.talking.into_iter().collect();
                self.whispering = v.whispering;
                self.reply_to = v.reply_to;
                if let (true, Some(s)) = (v.transmitting, &self.snap) {
                    self.talking.insert(s.own);
                }
            }
            Ui::Chat(m) if m.poke => {
                let plain = richtext::parse(m.text.trim()).text.to_string();
                if !window.is_window_active() {
                    crate::tray::tell(Some(m.room), trf!("{name} pokes you", name = m.from), &plain);
                } else if self.room != m.room {
                    self.toast(trf!("{name} pokes you", name = m.from), cx);
                }
                let text = if plain.is_empty() { tr!("pokes you").into() } else { trf!("pokes you: {text}", text = m.text) };
                self.receive(ChatMessage { text, ..m });
            }
            Ui::Chat(m) => self.receive(m),
            Ui::Server(uid) => self.history = Some(History::new(self.core.dir(), &uid)),
            Ui::OpenRoom(id) => {
                // After reconnecting this conversation may no longer exist.
                if self.rooms.iter().any(|r| r.id == id) {
                    self.close_modal(cx);
                    self.select_room(id, window, cx);
                }
            }
            Ui::Notice(Room::Server, t) => self.push(RoomId::Server, None, &t, false),
            Ui::Notice(Room::Channel, t) => self.push(RoomId::Channel, None, &t, false),
            Ui::Toast(t) => self.toast(t, cx),
            Ui::Connect(address) => {
                self.connect_to(address, window, cx);
            }
            Ui::MuteChanged => crate::tray::refresh(),
            Ui::Update(u) => self.update = u,
            Ui::Shares(view) => self.on_shares(view, window, cx),
            Ui::Screen(screen) => {
                let picture = screen.lock().unwrap().take();
                if picture.is_some() && self.share.view.watching.is_some() {
                    self.show_picture(picture, window, cx);
                }
            }
            Ui::Show => window.activate_window(),
            Ui::Toggle => {
                if window.is_window_active() {
                    window.minimize_window();
                } else {
                    window.activate_window();
                }
            }
            Ui::Quit => window.remove_window(),
        }
        if shown_above {
            self.sync_overlay(window, cx);
        }
        cx.notify();
    }

    fn receive(&mut self, m: ChatMessage) {
        let key = self.open_room(m.room, m.room_name, &m.peer).key.clone();
        self.push(m.room, Some((m.from.clone(), m.own)), &m.text, m.poke);
        if let Some(h) = self.history.as_ref().filter(|_| !key.is_empty() && self.core.settings().keep_history) {
            let at = time::OffsetDateTime::now_utc().unix_timestamp();
            h.add(&key, &Saved { at, from: m.from, own: m.own, poke: m.poke, text: m.text.trim().into() });
        }
    }

    fn push(&mut self, id: RoomId, from: Option<(String, bool)>, text: &str, poke: bool) {
        let current = self.room == id;
        let unread = !current && from.is_some();
        let line = Line { time: now(), from, body: richtext::parse(text.trim()), poke, born: Some(Instant::now()), number: self.next_line };
        self.next_line += 1;
        let room = self.open_room(id, String::new(), "");
        room.lines.push_back(line);
        if room.lines.len() > HISTORY {
            room.lines.pop_front();
        }
        room.unread |= unread;
        if current {
            self.log_scroll.scroll_to_bottom();
        }
    }

    /// `peer` is the other person's unique ID, or empty when the caller does not know it.
    fn open_room(&mut self, id: RoomId, name: String, peer: &str) -> &mut ChatRoom {
        let old = self.rooms.iter().position(|r| r.id == id);
        if let Some(i) = old {
            let room = &mut self.rooms[i];
            if peer.is_empty() || room.key == peer {
                return &mut self.rooms[i];
            }
            if room.key.is_empty() {
                room.key = peer.into();
                return &mut self.rooms[i];
            }
        }
        let key = match id {
            RoomId::Channel => history::CHANNEL.to_string(),
            RoomId::Server => history::SERVER.to_string(),
            RoomId::Private(n) if peer.is_empty() => self.client(n).map(|c| c.uid.clone()).unwrap_or_default(),
            RoomId::Private(_) => peer.into(),
        };
        let kept = self.history.as_ref().filter(|_| !key.is_empty() && self.core.settings().keep_history);
        let older = kept.map(|h| h.load(&key)).unwrap_or_default();
        // A closed conversation opened again, for example from a notification.
        let name = match id {
            RoomId::Private(n) if name.is_empty() => self.client(n).map(|c| c.name.clone()).unwrap_or_default(),
            _ => name,
        };
        let room = ChatRoom { id, name, lines: VecDeque::new(), key, older, unread: false };
        let i = match old {
            // The server gave the number of someone who left to another person.
            Some(i) => {
                self.rooms[i] = room;
                i
            }
            None => {
                self.rooms.push(room);
                self.rooms.len() - 1
            }
        };
        self.show_older(i);
        &mut self.rooms[i]
    }

    /// Closes the tab of a private conversation. Its saved messages stay on disk.
    fn close_room(&mut self, id: RoomId, window: &mut Window, cx: &mut Cx) {
        if !matches!(id, RoomId::Private(_)) {
            return;
        }
        self.rooms.retain(|r| r.id != id);
        if self.room == id {
            self.select_room(RoomId::Channel, window, cx);
        }
        cx.notify();
    }

    /// Moves a page of saved messages to the top of the conversation.
    fn show_older(&mut self, room: usize) {
        let room = &mut self.rooms[room];
        let page = room.older.split_off(room.older.len().saturating_sub(HISTORY_PAGE));
        for m in page.into_iter().rev() {
            let body = richtext::parse(&m.text);
            room.lines.push_front(Line { time: stamp(m.at), from: Some((m.from, m.own)), body, poke: m.poke, born: None, number: self.next_line });
            self.next_line += 1;
        }
    }

    /// Says when a friend comes to the server, and follows changes of their names.
    fn greet_friends(&mut self, new: &Snapshot, window: &Window, cx: &mut Cx) {
        let friends = self.core.settings().friends;
        if friends.is_empty() {
            return;
        }
        let here: Vec<_> = new.clients.iter().filter(|c| c.id != new.own && friends.contains_key(&c.uid)).collect();
        if here.iter().any(|c| friends[&c.uid] != c.name) {
            self.core.update_settings(true, |s| {
                here.iter().for_each(|c| drop(s.friends.insert(c.uid.clone(), c.name.clone())));
            });
        }
        // Right after connecting everybody is new.
        let Some(old) = self.snap.clone() else { return };
        for c in here.into_iter().filter(|c| !old.clients.iter().any(|o| o.uid == c.uid)) {
            let text = trf!("{name} is on the server", name = c.name);
            if window.is_window_active() {
                self.toast(text, cx);
            } else {
                crate::tray::tell(None, text, &new.server);
            }
        }
    }

    fn wipe_history(&mut self, cx: &mut Cx) {
        if !std::mem::replace(&mut self.wipe, true) {
            return cx.notify();
        }
        self.wipe = false;
        let note = match history::clear(self.core.dir()) {
            Ok(()) => {
                for room in &mut self.rooms {
                    room.lines.clear();
                    room.older.clear();
                }
                tr!("The chat history has been deleted").into()
            }
            Err(e) => trf!("The chat history could not be deleted: {error}", error = e),
        };
        self.toast(note, cx);
    }

    fn reset_rooms(&mut self) {
        self.rooms.clear();
        self.open_room(RoomId::Channel, tr!("Channel").into(), "");
        self.open_room(RoomId::Server, tr!("Server").into(), "");
        self.room = RoomId::Channel;
    }

    fn set_language(&mut self, code: &'static str, window: &mut Window, cx: &mut Cx) {
        crate::i18n::set(code);
        self.core.update_settings(true, |s| s.language = code.into());
        // The fields and fixed tabs keep a copy of their text.
        for (input, hint) in [
            (&self.address, tr!("ts.example.com or 10.0.0.5:9987")),
            (&self.nickname, tr!("3 to 30 characters")),
            (&self.channel, tr!("e.g. Lobby/Games")),
            (&self.channel_password, tr!("Password")),
            (&self.find, tr!("Person or channel")),
            (&self.find_text, tr!("Find in this conversation")),
            (&self.f_key, tr!("Paste the key from an administrator")),
        ] {
            input.update(cx, |i, cx| i.set_placeholder(hint, window, cx));
        }
        for room in &mut self.rooms {
            match room.id {
                RoomId::Channel => room.name = tr!("Channel").into(),
                RoomId::Server => room.name = tr!("Server").into(),
                RoomId::Private(_) => {}
            }
        }
        self.select_room(self.room, window, cx);
        crate::tray::refresh();
        cx.notify();
    }

    fn select_room(&mut self, id: RoomId, window: &mut Window, cx: &mut Cx) {
        self.room = id;
        let room = self.open_room(id, String::new(), "");
        room.unread = false;
        let hint = match id {
            RoomId::Channel => tr!("Message to the channel").to_string(),
            RoomId::Server => tr!("Message to the whole server").to_string(),
            RoomId::Private(_) => trf!("Message to {name}", name = room.name),
        };
        self.message.update(cx, |i, cx| i.set_placeholder(hint, window, cx));
        if self.finding_text {
            self.find_messages(cx);
        }
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn toast(&mut self, text: String, cx: &mut Cx) {
        let id = self.next_toast;
        self.next_toast += 1;
        self.toasts.push((id, text));
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            let _ = this.update(cx, |this, cx| {
                this.toasts.retain(|t| t.0 != id);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // --- actions ---

    /// Connects to a server from the list.
    fn connect_to(&mut self, address: String, window: &mut Window, cx: &mut Cx) {
        self.address.update(cx, |i, cx| i.set_value(address, window, cx));
        // A password typed for another server must not end up here.
        self.password.update(cx, |i, cx| i.set_value("", window, cx));
        self.channel.update(cx, |i, cx| i.set_value("", window, cx));
        self.connect(cx);
    }

    fn connect(&mut self, cx: &mut Cx) {
        if self.state != State::Offline {
            return;
        }
        let read = |i: &Entity<InputState>, cx: &Cx| i.read(cx).value().to_string();
        let result = self.core.connect(
            read(&self.address, cx),
            read(&self.nickname, cx),
            read(&self.password, cx),
            read(&self.channel, cx),
        );
        match result {
            Ok(()) => {
                self.state = State::Connecting;
                self.info = tr!("Connecting…").into();
            }
            Err(e) => self.info = e,
        }
        cx.notify();
    }

    fn send_message(&mut self, window: &mut Window, cx: &mut Cx) {
        let text = self.message.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        if self.state != State::Online {
            return self.toast(tr!("Not connected, the message was not sent").into(), cx);
        }
        // Limit of the TS3 protocol.
        if text.len() > 1024 {
            return self.toast(tr!("The message is too long (limit: 1024 bytes)").into(), cx);
        }
        let target = match self.room {
            RoomId::Channel => ChatTarget::Channel,
            RoomId::Server => ChatTarget::Server,
            RoomId::Private(id) => ChatTarget::Private { id },
        };
        self.core.send(Cmd::Chat { target, text });
        self.message.update(cx, |i, cx| i.set_value("", window, cx));
    }

    fn client(&self, id: u16) -> Option<&ClientView> {
        self.snap.as_ref().and_then(|s| s.clients.iter().find(|c| c.id == id))
    }

    fn channel(&self, id: u64) -> Option<&ChannelView> {
        self.snap.as_ref().and_then(|s| s.channels.iter().find(|c| c.id == id))
    }

    fn me(&self) -> Option<&ClientView> {
        self.snap.as_ref().and_then(|s| s.clients.iter().find(|c| c.id == s.own))
    }

    fn join(&mut self, id: u64, name: String, locked: bool, window: &mut Window, cx: &mut Cx) {
        if self.me().is_some_and(|c| c.channel == id) {
            return;
        }
        let saved = if locked { self.core.channel_password(id) } else { None };
        if locked && saved.is_none() {
            self.ask_password(id, name, false, window, cx);
        } else {
            self.core.send(Cmd::Move { channel: id, password: saved });
        }
    }

    fn ask_password(&mut self, id: u64, name: String, wrong: bool, window: &mut Window, cx: &mut Cx) {
        self.channel_password.update(cx, |i, cx| {
            i.set_value("", window, cx);
            i.focus(window, cx);
        });
        self.modal = Modal::Password { id, name, wrong };
        cx.notify();
    }

    fn join_with_password(&mut self, window: &mut Window, cx: &mut Cx) {
        if let Modal::Password { id, .. } = self.modal {
            let password = self.channel_password.read(cx).value().to_string();
            self.core.send(Cmd::Move { channel: id, password: Some(password) });
            self.channel_password.update(cx, |i, cx| i.set_value("", window, cx));
            self.close_modal(cx);
        }
    }

    fn open_settings(&mut self, cx: &mut Cx) {
        self.modal = Modal::Settings;
        self.picker = None;
        self.autostart = crate::autostart::is_on();
        self.core.audio.test(true);
        let names = cx.background_executor().spawn(async { device_names() });
        self.meter = Some(cx.spawn(async move |this, cx| {
            let devices = names.await;
            let _ = this.update(cx, |this, _| this.devices = devices);
            loop {
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(80)).await;
            }
        }));
        cx.notify();
    }

    fn close_modal(&mut self, cx: &mut Cx) {
        if matches!(self.modal, Modal::Settings) {
            self.core.audio.test(false);
            self.core.hotkeys().cancel_capture();
            self.capturing = None;
            self.meter = None;
            self.wipe = false;
            // Sliders save when released; this catches everything else.
            self.core.update_settings(true, |_| {});
        }
        self.modal = Modal::None;
        cx.notify();
    }

    fn capture(&mut self, action: Action, cx: &mut Cx) {
        self.capturing = Some(action);
        let (tx, rx) = futures::channel::oneshot::channel();
        self.core.hotkeys().capture(move |key| {
            let _ = tx.send(key);
        });
        cx.spawn(async move |this, cx| {
            // An error means that assigning was replaced or cancelled.
            let Ok(key) = rx.await else { return };
            let _ = this.update(cx, |this, cx| {
                this.capturing = None;
                if key.is_some() {
                    this.core.update_settings(true, |s| s.hotkeys.set(action, key));
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn on_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Cx) {
        if self.capturing.is_some() || e.is_held {
            return;
        }
        let k = &e.keystroke;
        if k.key == "escape" && self.menu.take().is_some() {
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && self.share.wide && matches!(self.modal, Modal::None) {
            self.widen(false, window, cx);
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && !matches!(self.modal, Modal::None) {
            self.close_modal(cx);
            cx.stop_propagation();
            return;
        }
        if k.key == "escape" && (self.finding || self.finding_text) {
            // The field being typed in closes first.
            let typing = self.find_text.read(cx).focus_handle(cx).is_focused(window);
            if self.finding_text && (typing || !self.finding) {
                self.toggle_find_text(false, window, cx);
            } else {
                self.toggle_find(false, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        let online = matches!(self.state, State::Online | State::Reconnecting) && matches!(self.modal, Modal::None);
        if online && k.key == "f" && k.modifiers.control && !k.modifiers.alt {
            if k.modifiers.shift {
                self.toggle_find_text(true, window, cx);
            } else {
                self.toggle_find(true, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        // Hotkeys inside the window, until the user assigns their own.
        if self.state == State::Online && k.modifiers.control && !k.modifiers.alt && !k.modifiers.shift {
            let keys = self.core.settings().hotkeys;
            let action = match k.key.as_str() {
                "m" if keys.mute.is_none() => Action::Mute,
                "d" if keys.deafen.is_none() => Action::Deafen,
                _ => return,
            };
            self.core.act(action);
            cx.stop_propagation();
        }
    }

    // --- views ---

    /// On Linux the desktop may draw its own title bar.
    fn own_titlebar(window: &Window) -> bool {
        cfg!(windows) || matches!(window.window_decorations(), Decorations::Client { .. })
    }

    fn titlebar(&self) -> impl IntoElement {
        let button = |id: &'static str, name: &'static str, area, over: Rgba| {
            div()
                .id(id)
                .w(px(46.))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(over))
                .window_control_area(area)
                // Only Windows acts on the area by itself.
                .when(cfg!(not(windows)), |d| {
                    d.on_click(move |_, window, _| match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        _ => window.remove_window(),
                    })
                })
                .child(icon(name, rgb(p().muted), 16.))
        };
        div()
            .h(px(38.))
            .flex_none()
            .flex()
            .child(
                div()
                    .id("drag")
                    .flex_1()
                    .h_full()
                    .pl_5()
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .window_control_area(WindowControlArea::Drag)
                    .when(cfg!(not(windows)), |d| {
                        d.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                    })
                    .child(motion::bars(matches!(self.state, State::Connecting | State::Reconnecting)))
                    .child(div().ml_2().font_weight(FontWeight::SEMIBOLD).child("Talkwisp")),
            )
            .child(button("min", "min", WindowControlArea::Min, hover()))
            .child(button("max", "max", WindowControlArea::Max, hover()))
            .child(button("close", "x", WindowControlArea::Close, rgb(p().danger_over)))
    }

    fn home(&self, cx: &mut Cx) -> impl IntoElement {
        let offline = self.state == State::Offline;
        let bookmarks = self.core.settings().bookmarks;
        div()
            .id("home")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .items_center()
            .gap(px(48.))
            .p_6()
            .child(
                panel()
                    .w(px(390.))
                    .p(px(28.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(div().text_size(px(26.)).font_weight(FontWeight::SEMIBOLD).child(tr!("Join the conversation")))
                    .child(div().text_color(rgb(p().muted)).child(tr!("Enter a TeamSpeak 3 server address and a nickname.")))
                    .child(field(tr!("Server address"), Input::new(&self.address)))
                    .child(field(tr!("Nickname"), Input::new(&self.nickname)))
                    .child(
                        div()
                            .id("more")
                            .cursor_pointer()
                            .text_color(rgb(p().muted))
                            .hover(|s| s.text_color(rgb(p().ink)))
                            .child(if self.more { tr!("Hide password and start channel") } else { tr!("Password and start channel…") })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.more = !this.more;
                                cx.notify();
                            })),
                    )
                    .when(self.more, |d| {
                        d.child(field(tr!("Server password (empty: use the saved one)"), Input::new(&self.password)))
                            .child(field(tr!("Channel"), Input::new(&self.channel)))
                    })
                    .child(if offline {
                        primary("go", tr!("Connect")).on_click(cx.listener(|this, _, _, cx| this.connect(cx)))
                    } else {
                        primary("cancel", tr!("Cancel")).on_click(cx.listener(|this, _, _, _| this.core.send(Cmd::Disconnect)))
                    })
                    .when(!self.info.is_empty(), |d| {
                        d.child(div().text_color(rgb(if offline { p().danger } else { p().muted })).child(self.info.clone()))
                    }),
            )
            .when(!bookmarks.is_empty(), |d| {
                d.child(
                    div()
                        .w(px(340.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(div().flex_1().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(tr!("Your servers")))
                                .child(
                                    self.round("add-server", "plus", 30., false)
                                        .tooltip(|w, cx| Tooltip::new(tr!("Add a server")).build(w, cx))
                                        .on_click(cx.listener(|this, _, w, cx| this.open_bookmark(None, w, cx))),
                                ),
                        )
                        .child(div().id("servers").max_h(px(560.)).m(px(-12.)).p(px(12.)).overflow_y_scroll().flex().flex_col().gap(px(10.)).children(bookmarks.into_iter().enumerate().map(|(i, b)| {
                            let (gone, edited) = (b.address.clone(), b.address.clone());
                            let titled = b.name != b.address;
                            look::glass(div(), 20.)
                                .id(("bookmark", i))
                                .px_4()
                                .py_3()
                                .flex()
                                .items_center()
                                .gap_3()
                                .cursor_pointer()
                                .hover(|s| s.bg(hover()))
                                .child(avatar(&b.name, 40., false))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(div().truncate().child(b.name.clone()))
                                        .when(titled, |d| d.child(div().truncate().text_size(px(12.)).text_color(rgb(p().muted)).child(b.address.clone()))),
                                )
                                .when(b.auto, |d| {
                                    d.child(
                                        div()
                                            .id("auto")
                                            .child(icon("star", rgb(p().accent), 16.))
                                            .tooltip(|w, cx| Tooltip::new(tr!("Connects when Talkwisp starts")).build(w, cx)),
                                    )
                                })
                                .when(b.password.is_some(), |d| d.child(icon("lock", rgb(p().muted), 16.)))
                                .child(
                                    div()
                                        .id("edit")
                                        .p_1()
                                        .rounded_full()
                                        .hover(|s| s.bg(hover()))
                                        .child(icon("pen", rgb(p().muted), 16.))
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            cx.stop_propagation();
                                            this.open_bookmark(Some(edited.clone()), w, cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id("forget")
                                        .p_1()
                                        .rounded_full()
                                        .hover(|s| s.bg(hover()))
                                        .child(icon("x", rgb(p().muted), 16.))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.core.forget(&gone);
                                            cx.notify();
                                        })),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let address = b.address.clone();
                                    this.connect_to(address, window, cx);
                                }))
                        }))),
                )
            })
    }

    /// Opens or closes the search in the channel list.
    fn toggle_find(&mut self, on: bool, window: &mut Window, cx: &mut Cx) {
        self.finding = on;
        self.find.update(cx, |i, cx| i.set_value("", window, cx));
        if on {
            self.find.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.idle.focus(window, cx);
        }
        cx.notify();
    }

    fn toggle_find_text(&mut self, on: bool, window: &mut Window, cx: &mut Cx) {
        self.finding_text = on;
        self.find_text.update(cx, |i, cx| i.set_value("", window, cx));
        self.found.clear();
        if on {
            self.find_text.read(cx).focus_handle(cx).focus(window, cx);
        } else {
            self.message.read(cx).focus_handle(cx).focus(window, cx);
        }
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    /// The text searched for in messages, or empty.
    fn sought(&self, cx: &App) -> String {
        if self.finding_text { crate::find::fold(self.find_text.read(cx).value().trim()) } else { String::new() }
    }

    /// Looks through the open conversation, together with the saved messages not shown yet.
    fn find_messages(&mut self, cx: &mut Cx) {
        let sought = self.sought(cx);
        self.found.clear();
        let Some(room) = self.rooms.iter().find(|r| r.id == self.room).filter(|_| !sought.is_empty()) else {
            return cx.notify();
        };
        let fits = |from: Option<&str>, text: &str| {
            crate::find::fold(text).contains(&sought) || from.is_some_and(|f| crate::find::fold(f).contains(&sought))
        };
        let mut found: Vec<Line> = Vec::new();
        for l in room.lines.iter().rev().filter(|l| fits(l.from.as_ref().map(|f| f.0.as_str()), &l.body.text)).take(FOUND) {
            found.push(Line { time: l.time.clone(), from: l.from.clone(), body: l.body.clone(), born: None, ..*l });
        }
        for m in room.older.iter().rev() {
            if found.len() >= FOUND {
                break;
            }
            let body = richtext::parse(&m.text);
            if fits(Some(&m.from), &body.text) {
                let number = self.next_line;
                self.next_line += 1;
                found.push(Line { time: stamp(m.at), from: Some((m.from.clone(), m.own)), body, poke: m.poke, born: None, number });
            }
        }
        found.reverse();
        self.found = found;
        self.log_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn channel_row(&self, i: usize, c: &ChannelView, here: bool, cx: &mut Cx) -> AnyElement {
        if let Some(s) = &c.spacer {
            let text = if s.align == '*' {
                let unit = if s.text.is_empty() { " " } else { &s.text };
                unit.chars().cycle().take(120).collect()
            } else {
                s.text.clone()
            };
            let id = c.id;
            return div()
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_menu(menu::Target::Channel(id), e.position, cx)))
                .flex()
                .when(s.align == 'c', |d| d.justify_center())
                .when(s.align == 'r', |d| d.justify_end())
                .px(px(10.))
                .pt_2()
                .pb_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.))
                .text_color(rgb(p().muted))
                .child(text)
                .into_any_element();
        }
        let (id, name, locked) = (c.id, c.name.clone(), c.locked);
        let row = div()
            .id(("channel", i))
            .group("channel")
            .flex()
            .items_center()
            .gap_2()
            .pl(px(10. + 14. * c.depth as f32))
            .pr(px(10.))
            .py(px(6.))
            .rounded(r(14.))
            .cursor_pointer()
            .hover(|s| s.bg(hover()))
            .when(here, |d| d.bg(p().soft()).text_color(rgb(p().link)))
            .child({
                let (name, color, text) = entry_look(c.entry);
                div()
                    .id("entry")
                    .child(icon(name, rgb(color), 16.))
                    .tooltip(move |w, cx| Tooltip::new(text).build(w, cx))
            })
            .children(self.icon_of(c.icon, 15.))
            .child(div().flex_1().min_w_0().truncate().child(c.name.clone()))
            .child(
                div()
                    .id("info")
                    .invisible()
                    .group_hover("channel", |s| s.visible())
                    .child(icon("info", rgb(p().muted), 16.))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_channel(id, cx);
                    })),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_menu(menu::Target::Channel(id), e.position, cx)))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                if e.click_count() == 2 {
                    this.join(id, name.clone(), locked, window, cx);
                }
            }));
        Self::drop_target(row, id, cx).into_any_element()
    }

    /// What we may do on this server.
    fn rights(&self) -> Rights {
        match &self.snap {
            Some(s) if !self.show_all => s.rights,
            _ => Rights::all(),
        }
    }

    /// What we may do with a person; both the hints about them and our own permissions have to agree.
    fn can(&self, c: &ClientView) -> ClientCan {
        if self.show_all {
            return ClientCan::default();
        }
        let r = self.rights();
        ClientCan {
            kick_server: c.can.kick_server && r.kick_server,
            kick_channel: c.can.kick_channel && r.kick_channel,
            ban: c.can.ban && r.ban,
            shift: c.can.shift && r.shift,
            ..c.can
        }
    }

    /// Whether there is any group we could give this person or take away.
    fn any_group(&self, c: &ClientView) -> bool {
        let (Some(s), rights) = (&self.snap, self.rights()) else { return false };
        let own = c.id == s.own;
        s.server_groups.iter().any(|g| rights.server_group(g, c.server_groups.iter().any(|x| x.id == g.id), own))
            || s.channel_groups.iter().any(|g| rights.set_channel_group(g, own))
    }

    /// Moves a person dropped on a channel; dropping ourselves means joining it.
    fn drop_person(&mut self, id: u16, channel: u64, window: &mut Window, cx: &mut Cx) {
        let Some(c) = self.client(id).filter(|c| c.channel != channel) else { return };
        if self.me().is_some_and(|m| m.id == id) {
            let Some((name, locked)) = self.channel(channel).map(|c| (c.name.clone(), c.locked)) else { return };
            self.join(channel, name, locked, window, cx);
        } else if self.can(c).shift {
            self.admin(Admin::MoveClient { id, channel });
        }
    }

    /// Lets a row or a card be dragged onto a channel, if we may move this person.
    fn draggable(&self, c: &ClientView, d: Stateful<Div>) -> Stateful<Div> {
        let own = self.snap.as_ref().is_some_and(|s| s.own == c.id);
        if !own && !self.can(c).shift {
            return d;
        }
        d.on_drag(Dragged { id: c.id, name: c.name.clone() }, |d, _, _, cx| cx.new(|_| d.clone()))
    }

    /// A place where a dragged person can be dropped.
    fn drop_target(d: Stateful<Div>, channel: u64, cx: &mut Cx) -> Stateful<Div> {
        d.drag_over::<Dragged>(|s, _, _, _| s.bg(p().soft()).text_color(rgb(p().link)))
            .on_drop(cx.listener(move |this, d: &Dragged, window, cx| this.drop_person(d.id, channel, window, cx)))
    }

    fn channel_can(&self, id: u64) -> ChannelCan {
        match self.channel(id) {
            // The hints compare only the power needed by the channel, and it is often zero.
            // Each change needs a permission of its own as well.
            Some(c) if !self.show_all => {
                let r = self.rights();
                ChannelCan {
                    modify: c.can.modify && r.edit_any(c.kind),
                    delete: c.can.delete && r.delete(c.kind),
                    perms: c.can.perms && r.set_perms,
                    browse: c.can.browse && r.browse,
                    download: c.can.download && r.download,
                    upload: c.can.upload && r.upload,
                    delete_file: c.can.delete_file && r.delete_file,
                    new_folder: c.can.new_folder && r.new_folder,
                }
            }
            _ => ChannelCan::all(true),
        }
    }

    fn sidebar(&self, snap: &Snapshot, cx: &mut Cx) -> impl IntoElement {
        let here = self.me().map(|c| c.channel);
        let marks = Marks::new(self.core.settings());
        let mut rows = Vec::new();
        let found = if self.finding { crate::find::tree(snap, &self.find.read(cx).value()) } else { None };
        for (i, ch) in snap.channels.iter().enumerate().filter(|(_, ch)| found.as_ref().is_none_or(|f| f.channels.contains(&ch.id))) {
            rows.push(self.channel_row(i, ch, here == Some(ch.id), cx));
            for c in snap.clients.iter().filter(|c| c.channel == ch.id && found.as_ref().is_none_or(|f| f.people.contains(&c.id))) {
                let talking = self.talking.contains(&c.id);
                let dot = if self.whispering.contains(&c.id) { p().info } else if talking { p().accent } else { p().faint };
                let id = c.id;
                let row = div()
                        .id(("person", c.id as usize))
                        .flex()
                        .items_center()
                        .gap_2()
                        .pl(px(24. + 14. * ch.depth as f32))
                        .pr(px(10.))
                        .py(px(3.))
                        .rounded(r(14.))
                        .cursor_pointer()
                        .hover(|s| s.bg(hover()))
                        .text_color(rgb(if talking { p().ink } else { p().muted }))
                        .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(dot)))
                        .child(div().flex_1().min_w_0().truncate().child(c.name.clone()))
                        .children(self.live_mark(c.id, cx))
                        .child(self.badges(&c.badges, 15.))
                        .child(flags(c, &marks))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_profile(id, window, cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_menu(menu::Target::Client(id), e.position, cx)));
                rows.push(Self::drop_target(self.draggable(c, row), ch.id, cx).into_any_element());
            }
        }
        panel()
            .w(px(280.))
            .flex_none()
            .flex()
            .flex_col()
            .pt_4()
            .px(px(10.))
            .pb(px(10.))
            .child(
                div()
                    .id("server")
                    .mb_2()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(r(14.))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(hover()))
                    .children(self.icon_of(snap.icon, 18.))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(snap.server.clone()))
                    .child(
                        div()
                            .id("find")
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(p().over))
                            .child(icon("search", rgb(if self.finding { p().accent } else { p().muted }), 16.))
                            .tooltip(|w, cx| Tooltip::new(tr!("Find a person or channel (Ctrl+F)")).build(w, cx))
                            .on_click(cx.listener(|this, _, w, cx| {
                                cx.stop_propagation();
                                this.toggle_find(!this.finding, w, cx);
                            })),
                    )
                    .child(
                        div()
                            .id("friends")
                            .p_1()
                            .rounded_full()
                            .hover(|s| s.bg(p().over))
                            .child(icon("heart", rgb(p().muted), 16.))
                            .tooltip(|w, cx| Tooltip::new(tr!("Friends")).build(w, cx))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal = Modal::Friends;
                                cx.notify();
                            })),
                    )
                    .child(icon("info", rgb(p().muted), 16.))
                    .on_click(cx.listener(|this, _, w, cx| this.open_server(w, cx))),
            )
            .when(self.finding, |d| d.child(div().flex_none().mb_2().child(Input::new(&self.find))))
            .when(rows.is_empty() && found.is_some(), |d| d.child(div().px(px(10.)).text_color(rgb(p().muted)).child(tr!("Nothing found"))))
            .child(div().id("tree").flex_1().min_h_0().overflow_y_scroll().children(rows))
    }

    fn people(&self, snap: &Snapshot, cx: &mut Cx) -> impl IntoElement {
        let here = self.me().map(|c| c.channel);
        let marks = Marks::new(self.core.settings());
        // The margin leaves room for the shadows of the cards.
        div().id("people").max_h(px(294.)).m(px(-12.)).p(px(12.)).flex_none().overflow_y_scroll().child(
            div().flex().flex_wrap().gap_3().children(
                snap.clients.iter().filter(|c| Some(c.channel) == here).map(|c| {
                    let talking = self.talking.contains(&c.id);
                    let id = c.id;
                    let card = look::glass(div(), 22.)
                        .id(("card", c.id as usize))
                        .relative()
                        .w(px(138.))
                        .pt_4()
                        .pb_3()
                        .px(px(10.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .when(talking, |d| d.border_color(rgb(p().accent)))
                        .cursor_pointer()
                        .hover(|s| s.bg(hover()))
                        .child(
                            div()
                                .relative()
                                .when(talking && self.active, |d| d.child(motion::ring(("ring", c.id as usize), 56.)))
                                .child(self.face(c, 56., talking)),
                        )
                        .child(div().max_w_full().truncate().font_weight(FontWeight::MEDIUM).child(c.name.clone()))
                        .child(div().flex().items_center().gap_2().child(self.badges(&c.badges, 16.)).children(self.live_mark(id, cx)))
                        .child(flags(c, &marks).absolute().top_2().right_2())
                        .on_click(cx.listener(move |this, _, window, cx| this.open_profile(id, window, cx)))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_menu(menu::Target::Client(id), e.position, cx)));
                    motion::appear(("card-in", c.id as usize), 12., self.draggable(c, card))
                }),
            ),
        )
    }

    fn message_row(&self, l: &Line, cx: &mut Cx) -> Stateful<Div> {
        let system = l.from.is_none();
        let copy = l.body.text.clone();
        div()
            .id(("line", l.number))
            .flex()
            .gap_2()
            .when(l.poke, |d| d.px_2().py_1().rounded(r(8.)).bg(p().danger_soft(0x26)))
            .child(div().flex_none().pt(px(2.)).text_size(px(11.)).text_color(rgb(p().muted)).child(l.time.clone()))
            .when_some(l.from.as_ref(), |d, (name, own)| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(160.))
                        .truncate()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(if *own { p().warn } else { p().link }))
                        .child(name.clone()),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(system, |d| d.text_color(rgb(p().muted)))
                    .child(text::rich_text(("text", l.number), &l.body)),
            )
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| {
                let (what, note) = match text::selected(window, cx) {
                    Some(t) => (t, tr!("Selected text copied")),
                    None => (copy.clone(), tr!("Message copied")),
                };
                text::copy(what, cx);
                this.toast(note.into(), cx);
            }))
    }

    fn chat(&self, cx: &mut Cx) -> impl IntoElement {
        let searching = !self.sought(cx).is_empty();
        let room = self.rooms.iter().find(|r| r.id == self.room).filter(|_| !searching);
        let rows: Vec<_> = room
            .into_iter()
            .flat_map(|r| r.lines.iter())
            .chain(self.found.iter().filter(|_| searching))
            .map(|l| {
                let row = self.message_row(l, cx);
                if l.born.is_some_and(|b| b.elapsed() < motion::APPEAR * 2) {
                    motion::appear(("new-line", l.number), 8., row.relative()).into_any_element()
                } else {
                    row.into_any_element()
                }
            })
            .collect();
        let empty = rows.is_empty();
        let more = self.rooms.iter().position(|r| r.id == self.room && !r.older.is_empty() && !searching);
        panel()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .p(px(10.))
            .child(
                div().flex_none().pb_1().flex().items_center().gap_2().child(div().id("tabs").flex_1().min_w_0().flex().gap_1().overflow_x_scroll().children(self.rooms.iter().enumerate().map(|(i, r)| {
                    let id = r.id;
                    chip(("tab", i), r.name.clone(), id == self.room)
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_2()
                        .when(r.unread, |d| d.child(div().size(px(6.)).rounded_full().bg(rgb(p().danger))))
                        .when(matches!(id, RoomId::Private(_)), |d| {
                            d.pr(px(6.))
                                .child(
                                    div()
                                        .id("close-tab")
                                        .p(px(2.))
                                        .rounded_full()
                                        .hover(|s| s.bg(p().over))
                                        .child(icon("x", rgb(p().muted), 12.))
                                        .tooltip(|w, cx| Tooltip::new(tr!("Close this conversation")).build(w, cx))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            cx.stop_propagation();
                                            this.close_room(id, window, cx);
                                        })),
                                )
                                .on_mouse_down(MouseButton::Middle, cx.listener(move |this, _, window, cx| this.close_room(id, window, cx)))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| this.select_room(id, window, cx)))
                })))
                .when(self.finding_text, |d| d.child(div().w(px(220.)).flex_none().child(Input::new(&self.find_text))))
                .child(
                    div()
                        .id("find-text")
                        .p_1()
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.bg(hover()))
                        .child(icon("search", rgb(if self.finding_text { p().accent } else { p().muted }), 16.))
                        .tooltip(|w, cx| Tooltip::new(tr!("Find a message (Ctrl+Shift+F)")).build(w, cx))
                        .on_click(cx.listener(|this, _, w, cx| this.toggle_find_text(!this.finding_text, w, cx))),
                ),
            )
            .child(
                div()
                    .id("log")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.log_scroll)
                    .child(
                        div()
                            .min_h_full()
                            .p(px(10.))
                            .flex()
                            .flex_col()
                            .gap(px(7.))
                            .when(empty, |d| d.text_color(rgb(p().muted)).child(if searching { tr!("Nothing found") } else { tr!("Nobody has written anything yet.") }))
                            .when(searching && self.found.len() >= FOUND, |d| {
                                d.child(div().text_color(rgb(p().muted)).child(tr!("Only the newest matching messages are shown.")))
                            })
                            .children(more.map(|i| {
                                div().flex().justify_center().child(chip("older", tr!("Show earlier messages"), false).on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_older(i);
                                    cx.notify();
                                })))
                            }))
                            .children(rows)
                            // Dragging people or sliders elsewhere never selects messages.
                            .contain_text_selection("log-text"),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.message)))
                    .child(self.round("send", "send", 38., false).on_click(cx.listener(|this, _, window, cx| this.send_message(window, cx)))),
            )
    }

    fn round(&self, id: &'static str, name: &'static str, size: f32, off: bool) -> Stateful<Div> {
        let (color, bg) = if off { (p().danger, p().danger_soft(0x33)) } else { (p().ink, hover()) };
        self.round_with(id, name, size, color, bg, p().over)
    }

    fn round_with(
        &self,
        id: impl Into<gpui::ElementId>,
        name: &'static str,
        size: f32,
        color: u32,
        bg: Rgba,
        over: Rgba,
    ) -> Stateful<Div> {
        look::drop(div())
            .id(id)
            .relative()
            .size(px(size))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(r(size / 2.))
            .cursor_pointer()
            .bg(bg)
            .hover(move |s| s.bg(over))
            .child(icon(name, rgb(color), 20.))
    }

    fn dock(&self, cx: &mut Cx) -> impl IntoElement {
        let (muted, deaf) = (self.core.muted(), self.core.deaf());
        let me = self.me();
        let name = me.map(|c| c.name.clone()).unwrap_or_default();
        let away = me.is_some_and(|c| c.away.is_some());
        let talking = me.is_some_and(|c| self.talking.contains(&c.id));
        let state = match () {
            _ if self.state == State::Reconnecting => tr!("Reconnecting…"),
            _ if deaf => tr!("Sound muted"),
            _ if muted => tr!("Microphone muted"),
            _ if talking => tr!("Talking"),
            _ if away => tr!("Away"),
            _ => tr!("Listening"),
        };
        let act = |a: Action| cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, _: &mut Cx| this.core.act(a));
        let mic = if muted {
            self.round("mic", "mic", 52., true)
        } else {
            self.round_with("mic", "mic", 52., p().on_accent, rgb(p().accent), rgb(p().accent_over))
        };
        panel()
            .mx_6()
            .mb_5()
            .flex_none()
            .px_4()
            .py(px(10.))
            .flex()
            .items_center()
            .gap_5()
            .child(
                div().flex_1().min_w_0().flex().items_center().gap_3().child(
                    div()
                        .id("me")
                        .cursor_pointer()
                        .children(me.map(|c| self.face(c, 42., talking)))
                        .on_click(cx.listener(|this, _, w, cx| {
                            if let Some(id) = this.me().map(|c| c.id) {
                                this.open_profile(id, w, cx);
                            }
                        })),
                )
                .child(
                    div()
                        .min_w_0()
                        .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
                        .child(div().text_size(px(12.)).text_color(rgb(p().muted)).child(state)),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(mic.on_click(act(Action::Mute)))
                    .child(self.round("deaf", "ear", 42., deaf).on_click(act(Action::Deafen)))
                    .child(self.round("away", "moon", 42., away).on_click(act(Action::Away)))
                    .children(self.share_button(cx))
                    .child(
                        self.round_with("leave", "leave", 42., p().ink, hover(), rgb(p().danger_over))
                            .on_click(cx.listener(|this, _, _, _| this.core.send(Cmd::Disconnect))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_3()
                    .child(icon("vol", rgb(p().muted), 20.))
                    .child(div().w(px(130.)).child(slider::slider(&self.volume)))
                    .child(self.settings_button(cx)),
            )
    }

    fn settings_button(&self, cx: &mut Cx) -> impl IntoElement {
        self.round("settings", "gear", 42., false).on_click(cx.listener(|this, _, _, cx| this.open_settings(cx)))
    }

    fn apply_look(&mut self, window: &mut Window, cx: &mut Cx) {
        look::apply(&self.core.settings(), window, cx);
        self.settle = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update_in(cx, |this, window, _| {
                this.window_icon.update(window, this.core.dir());
                this.core.update_settings(true, |_| {});
            });
        }));
        cx.notify();
    }

    fn look_view(&self, s: &Settings, window: &Window, cx: &mut Cx) -> Div {
        let desktop = look::desktop(window);
        let chips = Look::ALL.into_iter().enumerate().map(|(i, (look, label))| {
            let c = look.palette(s, desktop);
            let dot = div()
                .size(px(16.))
                .flex_none()
                .rounded_full()
                .border_1()
                .border_color(p().over)
                .bg(rgb(c.top))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(8.)).rounded_full().bg(rgb(c.accent)));
            div()
                .id(("look", i))
                .px_3()
                .py(px(6.))
                .rounded(r(16.))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap_2()
                .text_color(rgb(if s.look == look { p().link } else { p().muted }))
                .when(s.look == look, |d| look::drop(d.bg(p().soft())))
                .hover(|s| s.bg(hover()))
                .child(dot)
                .child(crate::i18n::tr(label))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.core.update_settings(false, |s| s.look = look);
                    this.apply_look(window, cx);
                }))
        });
        let color = |label: &'static str, state: &Entity<ColorPickerState>, now: u32, cx: &Cx| {
            let state = state.read(cx);
            let part = |label: &'static str, slider: &Entity<SliderState>| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(div().w(px(80.)).flex_none().child(label))
                    .child(div().flex_1().child(slider::slider(slider)))
            };
            div()
                .p_3()
                .rounded(r(12.))
                .bg(p().inset)
                .text_color(rgb(p().muted))
                .flex()
                .flex_col()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(div().size(px(28.)).flex_none().rounded(r(8.)).border_1().border_color(line()).bg(rgb(now)))
                        .child(div().flex_1().text_color(rgb(p().ink)).child(label))
                        .child(div().w(px(120.)).child(Input::new(state.hex_input()))),
                )
                .child(part(tr!("Hue"), state.sliders().hue()))
                .child(part(tr!("Saturation"), state.sliders().saturation()))
                .child(part(tr!("Lightness"), state.sliders().lightness()))
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().flex().flex_wrap().gap_1().children(chips))
            .when(s.look == Look::Custom, |d| {
                d.child(color(tr!("Accent"), &self.accent, s.accent, cx))
                    .child(color(tr!("Background"), &self.background, s.background, cx))
                    .child(div().text_color(rgb(p().muted)).child(
                        tr!("If text would be hard to read, Talkwisp slightly lightens or darkens the chosen colors."),
                    ))
            })
    }

    fn device_picker(&self, which: Picker, s: &Settings, cx: &mut Cx) -> impl IntoElement {
        let (label, current, names) = match which {
            Picker::Input => (tr!("Microphone"), &s.input_device, &self.devices.0),
            Picker::Output => (tr!("Speakers"), &s.output_device, &self.devices.1),
        };
        let open = self.picker == Some(which);
        let default = tr!("Default device");
        let options = std::iter::once(None).chain(names.iter().cloned().map(Some));
        field(
            label,
            div()
                .rounded(r(12.))
                .border_1()
                .border_color(line())
                .bg(p().inset)
                .text_color(rgb(p().ink))
                .child(
                    div()
                        .id(label)
                        .px_3()
                        .py_2()
                        .truncate()
                        .cursor_pointer()
                        .child(current.clone().unwrap_or(default.into()))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.picker = if open { None } else { Some(which) };
                            cx.notify();
                        })),
                )
                .when(open, |d| {
                    d.children(options.enumerate().map(|(i, name)| {
                        let on = *current == name;
                        chip((label, i), name.clone().unwrap_or(default.into()), on).truncate().on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.core.update_settings(true, |s| match which {
                                    Picker::Input => s.input_device = name.clone(),
                                    Picker::Output => s.output_device = name.clone(),
                                });
                                this.picker = None;
                                cx.notify();
                            },
                        ))
                    }))
                }),
        )
    }

    fn language_view(&self, s: &Settings, cx: &mut Cx) -> impl IntoElement {
        let system = std::iter::once(("", tr!("System")));
        let languages = system.chain(crate::i18n::LANGUAGES.iter().map(|l| (l.code, l.name)));
        div().flex().flex_wrap().gap_1().children(languages.enumerate().map(|(i, (code, name))| {
            chip(("language", i), name, s.language == code)
                .on_click(cx.listener(move |this, _, window, cx| this.set_language(code, window, cx)))
        }))
    }

    fn about_view(&self, cx: &mut Cx) -> impl IntoElement {
        let row = |label: &'static str| {
            div().flex().items_center().gap_3().child(div().w(px(110.)).flex_none().text_color(rgb(p().muted)).child(label))
        };
        let link = |id: &'static str, text: &'static str, url: &'static str| {
            div()
                .id(id)
                .text_color(rgb(p().link))
                .cursor_pointer()
                .hover(|s| s.underline())
                .child(text)
                .on_click(move |_, _, cx| open_link(url, cx))
        };
        let state = match &self.update {
            Update::Unknown => String::new(),
            Update::Checking => tr!("Checking…").into(),
            Update::Latest => tr!("You have the latest version.").into(),
            Update::Found(r) => trf!("Version {version} is available.", version = r.version),
            Update::Loading(percent) => trf!("Downloading: {percent}%", percent),
            Update::Failed(error) => trf!("Update failed: {error}", error),
        };
        let action = match &self.update {
            Update::Checking | Update::Loading(_) => None,
            Update::Found(r) if r.installable() => {
                let r = r.clone();
                Some(primary("update", tr!("Update now")).on_click(cx.listener(move |this, _, _, _| this.core.install_update(r.clone()))))
            }
            Update::Found(r) => {
                let page = r.page.clone();
                Some(primary("update", tr!("Open the download page")).on_click(move |_, _, cx| open_link(&page, cx)))
            }
            _ => Some(
                chip("update", tr!("Check for updates"), true)
                    .flex()
                    .justify_center()
                    .on_click(cx.listener(|this, _, _, _| this.core.check_update())),
            ),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(row(tr!("Version")).child(format!("Talkwisp {VERSION}")))
            .child(row(tr!("Author")).child(link("author", "Kwiasek", "https://github.com/Kwiasek")))
            .child(row(tr!("Source code")).child(link("repository", REPOSITORY.trim_start_matches("https://"), REPOSITORY)))
            .child(row(tr!("License")).child(link("license", "MIT / Apache-2.0", concat!(env!("CARGO_PKG_REPOSITORY"), "#license"))))
            .when(!state.is_empty(), |d| d.child(div().pt_1().text_color(rgb(p().muted)).child(state)))
            .children(action)
    }

    fn settings_view(&self, window: &Window, cx: &mut Cx) -> impl IntoElement {
        let s = self.core.settings();
        let db = self.core.audio.level_db();
        let level = if db == 0. { 0. } else { ((db + 80.) / 80.).clamp(0., 1.) };
        let heading = |t: &'static str| div().pt_2().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(t);
        let slider = |label: String, state: &Entity<SliderState>| {
            div().flex().flex_col().gap_2().text_color(rgb(p().muted)).child(label).child(slider::slider(state))
        };
        let modes = [
            (VoiceMode::Activation, tr!("Voice activation")),
            (VoiceMode::PushToTalk, tr!("Push to talk")),
            (VoiceMode::Always, tr!("Always on")),
        ];
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(tr!("Settings")))
            .child(heading(tr!("Language")))
            .child(self.language_view(&s, cx))
            .child(heading(tr!("Theme")))
            .child(self.look_view(&s, window, cx))
            .child(div().flex().gap_1().children([(true, tr!("Animations on")), (false, tr!("Animations off"))].map(|(on, label)| {
                chip(label, label, s.animations == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.animations = on);
                    motion::set(on, cx);
                    cx.notify();
                }))
            })))
            .child(heading(tr!("Audio")))
            .child(self.device_picker(Picker::Input, &s, cx))
            .child(self.device_picker(Picker::Output, &s, cx))
            .child(div().flex().gap_1().children(modes.into_iter().enumerate().map(|(i, (m, label))| {
                chip(("mode", i), label, s.mode == m).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.mode = m);
                    cx.notify();
                }))
            })))
            .child(
                div().h(px(6.)).rounded_full().bg(p().inset).child(
                    div()
                        .h_full()
                        .rounded_full()
                        .w(relative(level))
                        .bg(rgb(if s.mode == VoiceMode::Activation && db < s.threshold_db { p().faint } else { p().accent })),
                ),
            )
            .when(s.mode == VoiceMode::Activation, |d| {
                d.child(slider(trf!("Activation threshold: {value} dB", value = s.threshold_db.round()), &self.threshold))
            })
            .child(slider(trf!("Microphone gain: {value}%", value = (s.mic_gain * 100.).round()), &self.gain))
            .child(div().flex().gap_1().children([(true, tr!("Echo cancellation on")), (false, tr!("Echo cancellation off"))].map(|(on, label)| {
                chip(label, label, s.echo_cancel == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.echo_cancel = on);
                    cx.notify();
                }))
            })))
            .child(div().flex().flex_wrap().gap_1().children([(true, tr!("Noise suppression on")), (false, tr!("Noise suppression off"))].map(|(on, label)| {
                chip(label, label, s.noise == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.noise = on);
                    cx.notify();
                }))
            })))
            .child(div().flex().flex_wrap().gap_1().children([(true, tr!("Boost quiet speech")), (false, tr!("Do not boost speech"))].map(|(on, label)| {
                chip(label, label, s.level == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.level = on);
                    cx.notify();
                }))
            })))
            .child(div().flex().gap_1().children([(true, tr!("Hear whispers")), (false, tr!("Ignore whispers"))].map(|(on, label)| {
                chip(label, label, s.whispers == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.whispers = on);
                    cx.notify();
                }))
            })))
            .child(heading(tr!("Hotkeys")))
            .child(div().text_color(rgb(p().muted)).child(
                tr!("They also work outside the program's window. Click a field and press a key, a combination or a side mouse button (Esc cancels)."),
            ))
            .children(Action::ALL.into_iter().enumerate().map(|(i, a)| {
                let key = s.hotkeys.get(a);
                let capturing = self.capturing == Some(a);
                let text = match key {
                    _ if capturing => tr!("Press a key…").into(),
                    Some(k) => k.label.clone(),
                    None => tr!("Not set").into(),
                };
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(a.label()))
                    .child(
                        div()
                            .id(("hotkey", i))
                            .w(px(180.))
                            .py(px(6.))
                            .flex()
                            .justify_center()
                            .rounded(r(10.))
                            .border_1()
                            .border_color(if capturing { rgb(p().accent) } else { line() })
                            .text_color(rgb(if key.is_some() || capturing { p().ink } else { p().muted }))
                            .cursor_pointer()
                            .hover(|s| s.bg(hover()))
                            .child(text)
                            .on_click(cx.listener(move |this, _, _, cx| this.capture(a, cx))),
                    )
                    .child(
                        div()
                            .id(("clear", i))
                            .size(px(28.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover()))
                            .child(icon("x", rgb(p().muted), 16.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.core.update_settings(true, |s| s.hotkeys.set(a, None));
                                cx.notify();
                            })),
                    )
            }))
            .child(heading(tr!("Event sounds")))
            .child(div().flex().gap_1().children([(true, tr!("On")), (false, tr!("Off"))].map(|(on, label)| {
                chip(label, label, s.sounds == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.sounds = on);
                    cx.notify();
                }))
            })))
            .when(s.sounds, |d| {
                d.child(slider(trf!("Sound volume: {value}%", value = (s.sounds_volume * 100.).round()), &self.sounds_volume)).child(
                    chip("try", tr!("Play a sample"), false)
                        .on_click(cx.listener(|this, _, _, _| this.core.audio.effect(crate::sounds::Sound::Joined))),
                )
            })
            .child(heading(tr!("Chat history")))
            .child(div().flex().flex_wrap().gap_1().children([(true, tr!("Keep messages")), (false, tr!("Do not keep messages"))].map(|(on, label)| {
                chip(label, label, s.keep_history == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.keep_history = on);
                    cx.notify();
                }))
            })))
            .child(div().text_color(rgb(p().muted)).child(tr!("Messages are saved only on this computer, without encryption.")))
            .child(div().flex().child(
                chip("wipe", if self.wipe { tr!("Click again to delete everything") } else { tr!("Delete the history") }, self.wipe)
                    .on_click(cx.listener(|this, _, _, cx| this.wipe_history(cx))),
            ))
            .when(cfg!(windows), |d| d.child(heading(tr!("Game overlay"))).child(self.overlay_settings(cx)))
            .child(heading(tr!("Starting")))
            .child(div().flex().flex_wrap().gap_1().children([(true, tr!("Start with the system")), (false, tr!("Start only by hand"))].map(|(on, label)| {
                chip(label, label, self.autostart == on).on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(e) = crate::autostart::set(on) {
                        this.toast(trf!("This could not be changed: {error}", error = e), cx);
                    }
                    this.autostart = crate::autostart::is_on();
                    cx.notify();
                }))
            })))
            .child(heading(tr!("Actions")))
            .child(div().flex().gap_1().children([(false, tr!("Only what I am allowed to do")), (true, tr!("Show everything"))].map(|(on, label)| {
                chip(label, label, s.show_all == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.show_all = on;
                    this.core.update_settings(true, |s| s.show_all = on);
                    cx.notify();
                }))
            })))
            .when(!s.silenced.is_empty(), |d| {
                d.child(heading(tr!("Muted people"))).children(s.silenced.iter().enumerate().map(|(i, (uid, name))| {
                    let uid = uid.clone();
                    div().flex().items_center().gap_2().child(div().flex_1().min_w_0().truncate().child(name.clone())).child(
                        chip(("unsilence", i), tr!("Unmute"), false).on_click(cx.listener(move |this, _, _, cx| {
                            this.core.update_settings(true, |s| drop(s.silenced.remove(&uid)));
                            cx.notify();
                        })),
                    )
                }))
            })
            .child(heading(tr!("Experimental")))
            .child(div().flex().flex_wrap().gap_1().children([(true, tr!("Screen sharing on")), (false, tr!("Screen sharing off"))].map(|(on, label)| {
                chip(label, label, s.screen_sharing == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.core.update_settings(true, |s| s.screen_sharing = on);
                    this.core.send(Cmd::Share(crate::share::ShareCmd::Switched));
                    cx.notify();
                }))
            })))
            .child(div().text_color(rgb(p().muted)).child(
                tr!("Does not work in every network yet. Both people need it switched on, and they can see each other's IP address."),
            ))
            .child(heading(tr!("Identity")))
            .child(div().flex().child(chip("identity", tr!("Show or import from TeamSpeak…"), false).on_click(cx.listener(|this, _, _, cx| this.open_identity(cx)))))
            .child(heading(tr!("About")))
            .child(self.about_view(cx))
            .child(primary("done", tr!("Done")).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))))
    }

    fn modal_view(&self, window: &Window, cx: &mut Cx) -> Option<impl IntoElement> {
        let title = |t: String| div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).truncate().child(t);
        let body = match &self.modal {
            Modal::None => return None,
            Modal::Settings => self.settings_view(window, cx).into_any_element(),
            Modal::Password { name, wrong, .. } => div()
                .flex()
                .flex_col()
                .gap_4()
                .child(title(name.clone()))
                .when(*wrong, |d| d.child(div().text_color(rgb(p().danger)).child(tr!("The password is wrong. Enter the current one."))))
                .child(field(tr!("This channel needs a password"), Input::new(&self.channel_password)))
                .child(primary("enter", tr!("Join")).on_click(cx.listener(|this, _, w, cx| this.join_with_password(w, cx))))
                .into_any_element(),
            _ => self.panel_view(cx)?,
        };
        Some(
            div()
                .id("backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(if p().flat { 0x00000099 } else if p().dark { 0x00000038 } else { 0x0000001c }))
                .flex()
                .items_center()
                .justify_center()
                .py_8()
                .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx)))
                .child(
                    look::sheet(div(), 28., p().solid, look::DIALOG)
                        .id("modal")
                        .occlude()
                        .w(px(480.))
                        .max_h_full()
                        .overflow_y_scroll()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().p_6().child(body).contain_text_selection("modal-text"))
                        .relative()
                        .map(|d| motion::appear("modal-in", 18., d)),
                ),
        )
    }
}

impl Render for Talkwisp {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        if window.focused(cx).is_none() {
            let idle = self.idle.clone();
            window.defer(cx, move |window, cx| {
                if window.focused(cx).is_none() {
                    idle.focus(window, cx);
                }
            });
        }
        let connected = matches!(self.state, State::Online | State::Reconnecting);
        let snap = if connected { self.snap.clone() } else { None };
        let behind = if p().flat || matches!(self.modal, Modal::None) { 1. } else { look::BEHIND };
        div()
            .size_full()
            .relative()
            .overflow_hidden()
            .bg(linear_gradient(
                160.,
                linear_color_stop(rgb(p().top), 0.),
                linear_color_stop(rgb(p().bottom), 1.),
            ))
            .text_color(rgb(p().ink))
            .text_size(px(14.))
            .font_family(FONT)
            .capture_key_down(cx.listener(Self::on_key))
            .child(div().absolute().size_0().track_focus(&self.idle))
            .when(!p().flat, |d| {
                let [(a, x), (b, y), (c, z)] = p().glow;
                d.child(glow(a, x).top(px(-40.)).right(px(180.)))
                    .child(glow(b, y).bottom(px(-30.)).left(px(40.)))
                    .child(glow(c, z).top(relative(0.55)).right(px(-40.)))
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(behind)
                    .flex()
                    .flex_col()
                    .map(|d| if Self::own_titlebar(window) { d.child(self.titlebar()) } else { d.child(div().h(px(16.)).flex_none()) })
                    .map(|d| match &snap {
                        Some(snap) => {
                            let here = self.me().and_then(|me| snap.channels.iter().find(|c| c.id == me.channel));
                            let topic = here.map(|c| richtext::parse(&c.topic).text).unwrap_or_default();
                            d.child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .flex()
                                    .gap_6()
                                    .px_6()
                                    .pb_4()
                                    .child(self.sidebar(snap, cx))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .gap_4()
                                            .child(
                                                div()
                                                    .flex_none()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_3()
                                                            .child(
                                                                div()
                                                                    .min_w_0()
                                                                    .text_size(px(25.))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .truncate()
                                                                    .child(here.map(|c| c.name.clone()).unwrap_or_default()),
                                                            )
                                                            .children(here.map(|c| c.id).map(|id| {
                                                                self.round("about-channel", "info", 30., false)
                                                                    .on_click(cx.listener(move |this, _, _, cx| this.open_channel(id, cx)))
                                                            })),
                                                    )
                                                    .when(!topic.is_empty(), |d| {
                                                        d.child(div().text_color(rgb(p().muted)).truncate().child(topic))
                                                    }),
                                            )
                                            .map(|d| match self.screen_view(cx).filter(|_| !self.share.wide) {
                                                Some(s) => d.child(s),
                                                None => d.child(self.people(snap, cx)),
                                            })
                                            .child(self.chat(cx)),
                                    ),
                            )
                            .children(self.sharing_note(cx))
                            .children(self.strip(cx))
                            .child(self.dock(cx))
                        }
                        None => d
                            .child(self.home(cx))
                            .child(div().flex_none().pb_5().flex().justify_center().child(self.settings_button(cx))),
                    }),
            )
            .children(self.screen_view(cx).filter(|_| self.share.wide).map(|s| div().absolute().inset_0().opacity(behind).child(s)))
            .children(self.modal_view(window, cx))
            .children(self.menu_view(cx))
            .child(
                div().absolute().top(px(48.)).right(px(24.)).w(px(340.)).flex().flex_col().gap_2().children(
                    self.toasts.iter().map(|(id, t)| {
                        let toast = look::sheet(div(), 18., p().toast, look::POPUP)
                            .relative()
                            .px_4()
                            .py_3()
                            .border_color(p().danger_soft(0x66))
                            .child(t.clone());
                        motion::appear(("toast", *id), -14., toast)
                    }),
                ),
            )
    }
}
