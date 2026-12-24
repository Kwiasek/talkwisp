//! Dialogs: profile, channel, permissions, server and administrator actions.

use gpui::{img, ObjectFit, PathPromptOptions};
use gpui_component::input::Textarea;
use tsclientlib::ChannelType;

use super::*;
use crate::settings::BookmarkForm;
use crate::admin::{Admin, ChannelForm, Password, ServerForm};
use crate::model::{Badge, Group};
use crate::perms;
use crate::pictures::{self, Pic};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Act {
    Poke,
    KickChannel,
    KickServer,
    Ban,
    Describe,
}

impl Act {
    /// Title, field label and button.
    fn texts(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Act::Poke => (tr!("Poke"), tr!("Message"), tr!("Poke")),
            Act::KickChannel => (tr!("Kick from channel"), tr!("Reason (optional)"), tr!("Kick from channel")),
            Act::KickServer => (tr!("Kick from server"), tr!("Reason (optional)"), tr!("Kick from server")),
            Act::Ban => (tr!("Ban"), tr!("Reason (optional)"), tr!("Ban")),
            Act::Describe => (tr!("Profile description"), tr!("Description"), tr!("Save description")),
        }
    }
}

const BAN_TIMES: [(&str, Option<i64>); 5] = [
    (key!("10 minutes"), Some(600)),
    (key!("1 hour"), Some(3600)),
    (key!("1 day"), Some(86_400)),
    (key!("1 week"), Some(604_800)),
    (key!("Permanently"), None),
];

const KINDS: [(&str, ChannelType); 3] = [
    (key!("Temporary"), ChannelType::Temporary),
    (key!("Until restart"), ChannelType::SemiPermanent),
    (key!("Permanent"), ChannelType::Permanent),
];

fn kind_name(kind: ChannelType) -> &'static str {
    KINDS.iter().find(|k| k.1 == kind).map_or("", |k| crate::i18n::tr(k.0))
}

pub(super) fn title(t: impl Into<SharedString>) -> Div {
    div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).truncate().child(t.into())
}

fn heading(t: &'static str) -> Div {
    div().pt_2().font_weight(FontWeight::SEMIBOLD).child(t)
}

pub(super) fn column() -> Div {
    div().flex().flex_col().gap_4()
}

pub(super) fn row() -> Div {
    div().flex().flex_wrap().gap_2()
}

fn fact(label: &'static str, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .gap_3()
        .child(div().w(px(130.)).flex_none().text_color(rgb(p().muted)).child(label))
        .child(div().flex_1().min_w_0().child(text::selectable(label, value)))
}

pub(super) fn button(id: impl Into<gpui::ElementId>, label: impl Into<SharedString>, danger: bool) -> Stateful<Div> {
    super::look::drop(div())
        .id(id)
        .px_3()
        .py(px(7.))
        .rounded(r(17.))
        .cursor_pointer()
        .bg(if danger { p().danger_soft(0x26) } else { hover() })
        .text_color(rgb(if danger { p().danger } else { p().ink }))
        .hover(move |s| s.bg(if danger { p().danger_soft(0x44) } else { p().over }))
        .child(label.into())
}

/// An icon from the server or our own counterpart of a built-in one.
pub(super) fn server_icon(pictures: &HashMap<Pic, Arc<RenderImage>>, id: u32, size: f32) -> Option<AnyElement> {
    let own = |name, color| Some(icon(name, rgb(color), size).into_any_element());
    match id {
        0 => None,
        100 => own("shield", p().link),
        200 => own("wrench", p().info),
        300 => own("crown", p().warn),
        500 => own("shield", p().warn),
        600 => own("voice", p().link),
        id if pictures::builtin(id) => own("star", p().muted),
        id => pictures.get(&Pic::Icon(id)).map(|p| {
            img(p.clone()).size(px(size)).flex_none().object_fit(ObjectFit::Contain).into_any_element()
        }),
    }
}

impl Talkwisp {
    // --- pictures ---

    pub(super) fn icon_of(&self, id: u32, size: f32) -> Option<AnyElement> {
        server_icon(&self.pictures, id, size)
    }

    pub(super) fn face(&self, c: &ClientView, size: f32, talking: bool) -> AnyElement {
        let picture = Some(&c.avatar).filter(|a| !a.is_empty());
        match picture.and_then(|a| self.pictures.get(&Pic::Avatar(a.clone()))) {
            Some(p) => avatar_frame(size, talking)
                .child(img(p.clone()).size_full().rounded(r(size * 0.36 - 2.)).object_fit(ObjectFit::Cover))
                .into_any_element(),
            None => avatar(&c.name, size, talking).into_any_element(),
        }
    }

    pub(super) fn badges(&self, badges: &[Badge], size: f32) -> Div {
        div().flex().flex_none().gap_1().children(badges.iter().enumerate().filter_map(|(i, b)| {
            let title = SharedString::from(b.title.clone());
            Some(
                div()
                    .id(("badge", i))
                    .child(self.icon_of(b.icon, size)?)
                    .tooltip(move |w, cx| Tooltip::new(title.clone()).build(w, cx)),
            )
        }))
    }

    fn rich(&self, id: &'static str, text: &str) -> impl IntoElement {
        text::rich_text(id, &richtext::parse(text.trim()))
    }

    // --- opening ---

    pub(super) fn open_channel(&mut self, id: u64, cx: &mut Cx) {
        self.core.send(Cmd::Description(id));
        self.modal = Modal::Channel(id);
        cx.notify();
    }

    pub(super) fn open_profile(&mut self, id: u16, window: &mut Window, cx: &mut Cx) {
        let v = self.client(id).map_or(1., |c| self.core.user_volume(&c.uid));
        self.user_volume.update(cx, |s, cx| s.set_value(v, window, cx));
        self.core.send(Cmd::Profile(id));
        self.sub = Sub::None;
        self.modal = Modal::Profile(id);
        cx.notify();
    }

    /// A profile with one section already expanded.
    pub(super) fn open_section(&mut self, id: u16, sub: Sub, window: &mut Window, cx: &mut Cx) {
        self.open_profile(id, window, cx);
        self.sub = sub;
    }

    pub(super) fn write_to(&mut self, id: u16, name: String, window: &mut Window, cx: &mut Cx) {
        self.close_modal(cx);
        let peer = self.client(id).map(|c| c.uid.clone()).unwrap_or_default();
        self.open_room(RoomId::Private(id), name, &peer);
        self.select_room(RoomId::Private(id), window, cx);
        self.message.update(cx, |i, cx| i.focus(window, cx));
    }

    pub(super) fn confirm_delete(&mut self, id: u64, cx: &mut Cx) {
        let Some(name) = self.channel(id).map(|c| c.name.clone()) else { return };
        let text = trf!(
            "Delete the channel {name} with its subchannels? People in it will be moved out. This cannot be undone.",
            name
        );
        self.confirm(text, tr!("Delete channel"), Admin::DeleteChannel(id), cx);
    }

    fn fill(&self, input: &Entity<InputState>, text: String, window: &mut Window, cx: &mut Cx) {
        input.update(cx, |i, cx| i.set_value(text, window, cx));
    }

    pub(super) fn open_act(&mut self, id: u16, name: String, act: Act, window: &mut Window, cx: &mut Cx) {
        let text = match (act, self.client(id)) {
            (Act::Describe, Some(c)) => c.description.clone(),
            _ => String::new(),
        };
        self.fill(&self.f_name.clone(), text, window, cx);
        self.f_name.update(cx, |i, cx| i.focus(window, cx));
        self.ban_time = Some(3600);
        self.modal = Modal::Act { id, name, act };
        cx.notify();
    }

    pub(super) fn open_edit(&mut self, id: Option<u64>, parent: u64, window: &mut Window, cx: &mut Cx) {
        let c = id.and_then(|id| self.channel(id)).cloned();
        let described = id.is_none() || c.as_ref().is_some_and(|c| c.description.is_some());
        if let (Some(id), false) = (id, described) {
            self.core.send(Cmd::Description(id));
        }
        let get = |f: fn(&ChannelView) -> String| c.as_ref().map(f).unwrap_or_default();
        self.fill(&self.f_name.clone(), get(|c| c.name.clone()), window, cx);
        self.fill(&self.f_topic.clone(), get(|c| c.topic.clone()), window, cx);
        self.fill(&self.f_password.clone(), String::new(), window, cx);
        self.fill(
            &self.f_max.clone(),
            get(|c| c.max_clients.map(|n| n.to_string()).unwrap_or_default()),
            window,
            cx,
        );
        self.fill(&self.f_value.clone(), get(|c| c.talk_power.to_string()), window, cx);
        let text = get(|c| c.description.clone().unwrap_or_default());
        self.f_text.update(cx, |i, cx| i.set_value(text, window, cx));
        let rights = self.rights();
        let first = KINDS.into_iter().map(|k| k.1).find(|k| rights.create(*k));
        self.kind = c.as_ref().map(|c| c.kind).or(first).unwrap_or(ChannelType::Temporary);
        self.drop_password = false;
        self.modal = Modal::EditChannel { id, parent, described };
        cx.notify();
    }

    pub(super) fn open_perms(&mut self, id: u64, window: &mut Window, cx: &mut Cx) {
        self.perms = None;
        self.fill(&self.f_name.clone(), String::new(), window, cx);
        self.fill(&self.f_value.clone(), String::new(), window, cx);
        self.core.send(Cmd::ChannelPerms(id));
        self.modal = Modal::Perms(id);
        cx.notify();
    }

    pub(super) fn open_server(&mut self, window: &mut Window, cx: &mut Cx) {
        let Some(s) = self.snap.clone() else { return };
        self.fill(&self.f_name.clone(), s.server.clone(), window, cx);
        self.fill(&self.f_password.clone(), String::new(), window, cx);
        self.fill(&self.f_max.clone(), s.max_clients.to_string(), window, cx);
        self.fill(&self.f_key.clone(), String::new(), window, cx);
        self.f_text.update(cx, |i, cx| i.set_value(s.welcome.clone(), window, cx));
        self.drop_password = false;
        self.modal = Modal::Server;
        cx.notify();
    }

    fn confirm(&mut self, text: String, button: &'static str, admin: Admin, cx: &mut Cx) {
        self.modal = Modal::Confirm { text, button, admin };
        cx.notify();
    }

    pub(super) fn admin(&self, a: Admin) {
        self.core.send(Cmd::Admin(a));
    }

    // --- submitting ---

    fn password(&self, cx: &Cx) -> Password {
        let p = self.f_password.read(cx).value().to_string();
        match (self.drop_password, p.is_empty()) {
            (true, _) => Password::Remove,
            (_, true) => Password::Keep,
            _ => Password::Set(p),
        }
    }

    pub(super) fn submit_act(&mut self, cx: &mut Cx) {
        let Modal::Act { id, act, .. } = self.modal else { return };
        let text = self.f_name.read(cx).value().trim().to_string();
        self.admin(match act {
            Act::Poke => Admin::Poke { id, text },
            Act::KickChannel => Admin::Kick { id, server: false, reason: text },
            Act::KickServer => Admin::Kick { id, server: true, reason: text },
            Act::Ban => Admin::Ban { id, seconds: self.ban_time, reason: text },
            Act::Describe => Admin::Describe { id, text },
        });
        self.close_modal(cx);
    }

    fn save_channel(&mut self, cx: &mut Cx) {
        let Modal::EditChannel { id, parent, described } = self.modal else { return };
        let read = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        let (name, max, power) = (read(&self.f_name), read(&self.f_max), read(&self.f_value));
        if name.is_empty() || name.chars().count() > 40 {
            return self.toast(tr!("The channel name must have 1 to 40 characters").into(), cx);
        }
        let max_clients = if max.is_empty() { None } else { max.parse().ok() };
        if max_clients.is_none() && !max.is_empty() {
            return self.toast(tr!("The user limit must be a number").into(), cx);
        }
        let Ok(talk_power) = (if power.is_empty() { Ok(0) } else { power.parse() }) else {
            return self.toast(tr!("The talk power must be a number").into(), cx);
        };
        let form = ChannelForm {
            name,
            topic: read(&self.f_topic),
            description: described.then(|| self.f_text.read(cx).value().to_string()),
            password: self.password(cx),
            kind: self.kind,
            max_clients,
            talk_power,
        };
        self.admin(Admin::SaveChannel { id, parent, form });
        self.close_modal(cx);
    }

    pub(super) fn open_bookmark(&mut self, address: Option<String>, window: &mut Window, cx: &mut Cx) {
        let b = self.core.settings().bookmarks.into_iter().find(|b| Some(&b.address) == address.as_ref());
        let name = b.as_ref().filter(|b| b.name != b.address).map(|b| b.name.clone()).unwrap_or_default();
        self.auto = b.as_ref().is_some_and(|b| b.auto);
        let (nickname, channel) = b.map(|b| (b.nickname, b.channel)).unwrap_or_default();
        self.fill(&self.f_name.clone(), name, window, cx);
        self.fill(&self.f_topic.clone(), address.clone().unwrap_or_default(), window, cx);
        self.fill(&self.f_value.clone(), nickname, window, cx);
        self.fill(&self.f_max.clone(), channel, window, cx);
        self.fill(&self.f_password.clone(), String::new(), window, cx);
        self.drop_password = false;
        self.modal = Modal::Bookmark(address);
        cx.notify();
    }

    pub(super) fn save_bookmark(&mut self, cx: &mut Cx) {
        let Modal::Bookmark(old) = &self.modal else { return };
        let read = |i: &Entity<InputState>| i.read(cx).value().to_string();
        let typed = read(&self.f_password);
        let form = BookmarkForm {
            address: read(&self.f_topic),
            name: read(&self.f_name),
            nickname: read(&self.f_value),
            channel: read(&self.f_max),
            auto: self.auto,
            password: if self.drop_password { Some(String::new()) } else { Some(typed).filter(|t| !t.is_empty()) },
        };
        match self.core.save_bookmark(old.as_deref(), form) {
            Ok(()) => self.close_modal(cx),
            Err(e) => self.toast(e.into(), cx),
        }
    }

    fn friends_view(&self, cx: &mut Cx) -> AnyElement {
        let mut friends: Vec<_> = self
            .core
            .settings()
            .friends
            .into_iter()
            .map(|(uid, name)| {
                let person = self.snap.iter().flat_map(|s| &s.clients).find(|c| c.uid == uid).cloned();
                (uid, name, person)
            })
            .collect();
        friends.sort_by_key(|(_, name, person)| (person.is_none(), name.to_lowercase()));
        let rows: Vec<_> = friends
            .into_iter()
            .enumerate()
            .map(|(i, (uid, name, person))| {
                let place = person.as_ref().and_then(|c| self.channel(c.channel)).map(|c| c.name.clone());
                let place = place.map_or(tr!("Not on this server").to_string(), |channel| trf!("In {channel}", channel));
                let id = person.as_ref().map(|c| c.id);
                let face = match &person {
                    Some(c) => self.face(c, 36., false).into_any_element(),
                    None => avatar(&name, 36., false).opacity(0.5).into_any_element(),
                };
                div()
                    .id(("friend", i))
                    .p_3()
                    .rounded(r(12.))
                    .bg(p().inset)
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(face)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name))
                            .child(div().truncate().text_size(px(12.)).text_color(rgb(p().muted)).child(place)),
                    )
                    .when_some(id, |d, id| {
                        d.cursor_pointer()
                            .hover(|s| s.bg(hover()))
                            .on_click(cx.listener(move |this, _, w, cx| this.open_profile(id, w, cx)))
                    })
                    .child(
                        div()
                            .id("unfriend")
                            .p_1()
                            .rounded_full()
                            .cursor_pointer()
                            .hover(|s| s.bg(hover()))
                            .child(icon("x", rgb(p().muted), 16.))
                            .tooltip(|w, cx| Tooltip::new(tr!("Remove from friends")).build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.core.befriend(&uid, "", false);
                                cx.notify();
                            })),
                    )
            })
            .collect();
        column()
            .child(title(tr!("Friends")))
            .when(rows.is_empty(), |d| {
                d.child(div().text_color(rgb(p().muted)).child(tr!("Right-click a person and choose “Add to friends”. Talkwisp will tell you when they come to the server.")))
            })
            .child(div().flex().flex_col().gap_2().children(rows))
            .child(primary("close-friends", tr!("Done")).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))))
            .into_any_element()
    }

    fn bookmark_view(&self, address: Option<&str>, cx: &mut Cx) -> AnyElement {
        let locked = self.core.settings().bookmarks.iter().any(|b| Some(b.address.as_str()) == address && b.password.is_some());
        let label = if locked { tr!("New password (empty: no change)") } else { tr!("Password (optional)") };
        column()
            .child(title(if address.is_some() { tr!("Edit server") } else { tr!("Add a server") }))
            .child(field(tr!("Server address"), Input::new(&self.f_topic)))
            .child(field(tr!("Name on the list (optional)"), Input::new(&self.f_name)))
            .child(field(tr!("Nickname on this server (empty: the usual one)"), Input::new(&self.f_value)))
            .child(field(tr!("Start channel (optional)"), Input::new(&self.f_max)))
            .child(self.password_field(label, locked, cx))
            .child(row().children([(false, tr!("Connect when I click")), (true, tr!("Connect when Talkwisp starts"))].map(|(on, label)| {
                chip(label, label, self.auto == on).on_click(cx.listener(move |this, _, _, cx| {
                    this.auto = on;
                    cx.notify();
                }))
            })))
            .child(primary("save", tr!("Save")).on_click(cx.listener(|this, _, _, cx| this.save_bookmark(cx))))
            .into_any_element()
    }

    fn save_server(&mut self, cx: &mut Cx) {
        let name = self.f_name.read(cx).value().trim().to_string();
        let max = self.f_max.read(cx).value().trim().parse::<u16>();
        let (Ok(max_clients), false) = (max, name.is_empty()) else {
            return self.toast(tr!("Enter the server name and user limit").into(), cx);
        };
        let welcome = self.f_text.read(cx).value().to_string();
        let form = ServerForm { name, welcome, password: self.password(cx), max_clients };
        self.admin(Admin::SaveServer(form));
        self.close_modal(cx);
    }

    fn save_perm(&mut self, channel: u64, window: &mut Window, cx: &mut Cx) {
        let name = self.f_name.read(cx).value().trim().to_string();
        let value = self.f_value.read(cx).value().trim().parse::<i32>();
        let (Ok(v), false) = (value, name.is_empty()) else {
            return self.toast(tr!("Enter the permission name and a number").into(), cx);
        };
        self.admin(Admin::ChannelPerm { channel, name, value: Some(v) });
        self.fill(&self.f_name.clone(), String::new(), window, cx);
        self.fill(&self.f_value.clone(), String::new(), window, cx);
    }

    pub(super) fn pick_avatar(&mut self, cx: &mut Cx) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Choose an avatar").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let work = cx.background_executor().spawn(async move {
                pictures::prepare_avatar(&std::fs::read(path)?)
            });
            let result = work.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(bytes) => this.core.send(Cmd::Avatar(Some(bytes))),
                Err(e) => this.toast(format!("{e:#}"), cx),
            });
        })
        .detach();
    }

    // --- views ---

    fn group_line(&self, g: &Group) -> Div {
        div().flex().items_center().gap_2().children(self.icon_of(g.icon, 16.)).child(g.name.clone())
    }

    fn groups_editor(&self, c: &ClientView, own: bool, cx: &mut Cx) -> Div {
        let Some(s) = self.snap.clone() else { return div() };
        let id = c.id;
        let rights = self.rights();
        let has = |g: &Group| c.server_groups.iter().any(|x| x.id == g.id);
        let server: Vec<_> = s.server_groups.iter().filter(|g| rights.server_group(g, has(g), own)).enumerate().map(|(i, g)| {
            let on = has(g);
            let (group, name) = (g.id, g.name.clone());
            chip(("sgroup", i), g.name.clone(), on).on_click(cx.listener(move |this, _, _, cx| {
                let admin = Admin::ServerGroup { id, group, on: !on };
                if own && on {
                    // This way you could take away your own rights with no way back.
                    this.confirm(trf!("Take the group {name} away from yourself?", name), tr!("Take away"), admin, cx);
                } else {
                    this.admin(admin);
                }
            }))
        }).collect();
        let channel: Vec<_> = s.channel_groups.iter().filter(|g| rights.set_channel_group(g, own)).enumerate().map(|(i, g)| {
            let group = g.id;
            let on = c.channel_group.as_ref().is_some_and(|x| x.id == g.id);
            chip(("cgroup", i), g.name.clone(), on)
                .on_click(cx.listener(move |this, _, _, _| this.admin(Admin::ChannelGroup { id, group })))
        }).collect();
        column()
            .gap_2()
            .when(!server.is_empty(), |d| {
                d.child(div().text_color(rgb(p().muted)).child(tr!("Server groups (click to add or remove)"))).child(row().children(server))
            })
            .when(!channel.is_empty(), |d| {
                d.child(div().text_color(rgb(p().muted)).child(tr!("Group in this channel"))).child(row().children(channel))
            })
    }

    fn move_list(&self, id: u16, cx: &mut Cx) -> impl IntoElement {
        let channels = self.snap.iter().flat_map(|s| s.channels.iter().filter(|c| c.spacer.is_none()));
        let rows: Vec<_> = channels
            .map(|c| {
                let channel = c.id;
                chip(("to", c.id as usize), c.name.clone(), false)
                    .pl(px(12. + 14. * c.depth as f32))
                    .truncate()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.admin(Admin::MoveClient { id, channel });
                        this.sub = Sub::None;
                        cx.notify();
                    }))
            })
            .collect();
        div().id("move").max_h(px(190.)).overflow_y_scroll().rounded(r(12.)).bg(p().inset).children(rows)
    }

    fn profile_view(&self, id: u16, cx: &mut Cx) -> AnyElement {
        let Some(c) = self.client(id).cloned() else {
            return column()
                .child(title(tr!("This person is no longer on the server")))
                .child(primary("ok", tr!("Close")).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))))
                .into_any_element();
        };
        let own = self.snap.as_ref().is_some_and(|s| s.own == id);
        let (can, rights) = (self.can(&c), self.rights());
        let v = self.core.user_volume(&c.uid);
        let act = |key: &'static str, act: Act, danger: bool, cx: &mut Cx| {
            let name = c.name.clone();
            button(key, act.texts().0, danger)
                .on_click(cx.listener(move |this, _, w, cx| this.open_act(id, name.clone(), act, w, cx)))
        };
        let toggle = |key: &'static str, label: &'static str, sub: Sub, cx: &mut Cx| {
            button(key, label, false).on_click(cx.listener(move |this, _, _, cx| {
                this.sub = if this.sub == sub { Sub::None } else { sub };
                cx.notify();
            }))
        };
        let status = match &c.away {
            Some(m) if m.is_empty() => Some(tr!("Is away").to_string()),
            Some(m) => Some(trf!("Away: {message}", message = m)),
            None => None,
        };
        let groups: Vec<_> =
            c.server_groups.iter().chain(&c.channel_group).map(|g| self.group_line(g)).collect();
        let name = c.name.clone();
        let mut view = column()
            .child(
                div().flex().items_center().gap_4().child(self.face(&c, 72., false)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(title(c.name.clone()))
                        .children(status.map(|s| div().text_color(rgb(p().warn)).truncate().child(s)))
                        .child(self.badges(&c.badges, 18.)),
                ),
            )
            .when(!c.description.trim().is_empty(), |d| d.child(self.rich("about", &c.description)))
            .when(!groups.is_empty(), |d| {
                d.child(column().gap_1().child(heading(tr!("Permissions"))).children(groups))
            })
            .child(
                column()
                    .gap_1()
                    .when(!c.country.is_empty(), |d| d.child(fact(tr!("Country"), c.country.clone())))
                    .when_some(c.details.clone(), |d, x| {
                        d.child(fact(tr!("Client"), format!("{} ({})", x.version, x.platform)))
                            .child(fact(tr!("First visit"), x.first))
                            .child(fact(tr!("Last joined"), x.last))
                            .child(fact(tr!("Connections"), x.connections.to_string()))
                    })
                    .when(!c.uid.is_empty(), |d| d.child(fact(tr!("Unique ID"), c.uid.clone()))),
            );
        if own {
            view = view.child(
                row()
                    .when(rights.avatar, |d| {
                        d.child(button("pick", tr!("Change avatar"), false).on_click(cx.listener(|this, _, _, cx| this.pick_avatar(cx))))
                    })
                    .when(!c.avatar.is_empty(), |d| {
                        d.child(
                            button("unpick", tr!("Remove avatar"), false)
                                .on_click(cx.listener(|this, _, _, _| this.core.send(Cmd::Avatar(None)))),
                        )
                    })
                    .when(rights.describe_self, |d| d.child(act("describe", Act::Describe, false, cx)))
                    .when(self.any_group(&c), |d| d.child(toggle("groups", tr!("Groups"), Sub::Groups, cx))),
            );
        } else {
            let granted = c.talk_granted;
            view = view
                .child(field(tr!("Volume of this person"), slider::slider(&self.user_volume)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().flex_1().text_color(rgb(p().muted)).child(format!("{:.0}%", v * 100.)))
                        .when(!c.uid.is_empty(), |d| {
                            let silenced = self.core.settings().silenced.contains_key(&c.uid);
                            let (uid, name) = (c.uid.clone(), c.name.clone());
                            let label = if silenced { tr!("Unmute for me") } else { tr!("Mute for me") };
                            d.child(chip("silence", label, silenced).on_click(cx.listener(move |this, _, _, cx| {
                                this.core.silence(&uid, &name, !silenced);
                                cx.notify();
                            })))
                        }),
                )
                .child(
                    row()
                        .when(can.write, |d| {
                            d.child(primary("write", tr!("Send a message")).on_click(cx.listener(move |this, _, window, cx| {
                                this.write_to(id, name.clone(), window, cx)
                            })))
                        })
                        .when(can.poke, |d| d.child(act("poke", Act::Poke, false, cx)))
                        .when(!c.uid.is_empty(), |d| {
                            let friend = self.core.settings().friends.contains_key(&c.uid);
                            let (uid, name) = (c.uid.clone(), c.name.clone());
                            let label = if friend { tr!("Remove from friends") } else { tr!("Add to friends") };
                            d.child(button("friend", label, false).on_click(cx.listener(move |this, _, _, cx| {
                                this.core.befriend(&uid, &name, !friend);
                                cx.notify();
                            })))
                        }),
                )
                .when(
                    can.shift || can.kick_channel || can.kick_server || can.ban || rights.describe || rights.talker || self.any_group(&c),
                    |d| d.child(heading(tr!("Manage"))),
                )
                .child(
                    row()
                        .when(can.shift, |d| d.child(toggle("move-to", tr!("Move"), Sub::Move, cx)))
                        .when(self.any_group(&c), |d| d.child(toggle("groups", tr!("Groups"), Sub::Groups, cx)))
                        .when(rights.describe, |d| d.child(act("describe", Act::Describe, false, cx)))
                        .when(rights.talker, |d| {
                            d.child(
                                button("talk", if granted { tr!("Revoke talk power") } else { tr!("Grant talk power") }, false)
                                    .on_click(cx.listener(move |this, _, _, _| this.admin(Admin::TalkPower { id, on: !granted }))),
                            )
                        })
                        .when(can.kick_channel, |d| d.child(act("kick-c", Act::KickChannel, true, cx)))
                        .when(can.kick_server, |d| d.child(act("kick-s", Act::KickServer, true, cx)))
                        .when(can.ban, |d| d.child(act("ban", Act::Ban, true, cx))),
                );
        }
        match self.sub {
            Sub::None => view,
            Sub::Groups => view.child(self.groups_editor(&c, own, cx)),
            Sub::Move => view.child(self.move_list(id, cx)),
        }
        .into_any_element()
    }

    fn channel_view(&self, id: u64, cx: &mut Cx) -> AnyElement {
        let Some(c) = self.channel(id).cloned() else {
            return column()
                .child(title(tr!("This channel no longer exists")))
                .child(primary("ok", tr!("Close")).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))))
                .into_any_element();
        };
        let people = self.snap.iter().flat_map(|s| &s.clients).filter(|x| x.channel == id).count();
        let limit = c.max_clients.map_or(tr!("no limit").into(), |n| trf!("limit {number}", number = n));
        let (can, rights) = (self.channel_can(id), self.rights());
        let (name, locked) = (c.name.clone(), c.locked);
        let description = match &c.description {
            Some(d) if !d.trim().is_empty() => self.rich("description", d).into_any_element(),
            Some(_) => div().text_color(rgb(p().muted)).child(tr!("This channel has no description.")).into_any_element(),
            None => div()
                .text_color(rgb(p().muted))
                .child(tr!("The server did not share this channel's description."))
                .into_any_element(),
        };
        column()
            .child(div().flex().items_center().gap_2().children(self.icon_of(c.icon, 20.)).child(title(c.name.clone())))
            .when(!c.topic.trim().is_empty(), |d| d.child(div().text_color(rgb(p().muted)).child(richtext::parse(&c.topic).text)))
            .child(div().p_3().rounded(r(12.)).bg(p().inset).child(description))
            .child(
                column()
                    .gap_1()
                    .child(fact(tr!("People"), format!("{people}, {limit}")))
                    .child(fact(tr!("Access"), entry_look(c.entry).2))
                    .child(fact(tr!("Type"), kind_name(c.kind)))
                    .child(fact(tr!("Codec"), trf!("{codec}, quality {number}", codec = c.codec, number = c.quality)))
                    .child(fact(tr!("Password"), if c.locked { tr!("yes") } else { tr!("no") }))
                    .when(c.talk_power != 0, |d| d.child(fact(tr!("Talk power"), trf!("at least {number}", number = c.talk_power)))),
            )
            .child(
                row()
                    .child(primary("enter", tr!("Join")).on_click(cx.listener(move |this, _, w, cx| {
                        this.close_modal(cx);
                        this.join(id, name.clone(), locked, w, cx);
                    })))
                    .when(can.browse, |d| {
                        d.child(button("files", tr!("Files"), false).on_click(cx.listener(move |this, _, w, cx| this.open_files(id, "/".into(), w, cx))))
                    })
                    .when(rights.see_perms, |d| {
                        d.child(button("perms", tr!("Permissions"), false).on_click(cx.listener(move |this, _, w, cx| this.open_perms(id, w, cx))))
                    }),
            )
            .when(can.modify || can.delete || rights.create_sub(), |d| d.child(heading(tr!("Manage"))))
            .child(
                row()
                    .when(can.modify, |d| {
                        d.child(button("edit", tr!("Edit"), false).on_click(cx.listener(move |this, _, w, cx| this.open_edit(Some(id), 0, w, cx))))
                    })
                    .when(rights.create_sub(), |d| {
                        d.child(button("sub", tr!("Add subchannel"), false).on_click(cx.listener(move |this, _, w, cx| this.open_edit(None, id, w, cx))))
                    })
                    .when(can.delete, |d| {
                        d.child(button("delete", tr!("Delete channel"), true).on_click(cx.listener(move |this, _, _, cx| this.confirm_delete(id, cx))))
                    }),
            )
            .into_any_element()
    }

    fn password_field(&self, label: &'static str, locked: bool, cx: &mut Cx) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_2()
            .when(!self.drop_password, |d| d.child(field(label, Input::new(&self.f_password))))
            .when(locked, |d| {
                d.child(div().flex().child(chip("drop", tr!("Remove password"), self.drop_password).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.drop_password = !this.drop_password;
                        cx.notify();
                    },
                ))))
            })
    }

    fn edit_view(&self, id: Option<u64>, described: bool, cx: &mut Cx) -> AnyElement {
        let current = id.and_then(|id| self.channel(id));
        let locked = current.is_some_and(|c| c.locked);
        let (rights, kind) = (self.rights(), current.map(|c| c.kind));
        let allowed = move |k: ChannelType| match kind {
            Some(now) => k == now || rights.change_to(k),
            None => rights.create(k),
        };
        let can = if id.is_some() { rights.edit } else { rights.fill };
        let label = if id.is_some() { tr!("New password (empty: no change)") } else { tr!("Password (optional)") };
        column()
            .child(title(if id.is_some() { tr!("Edit channel") } else { tr!("New channel") }))
            .when(can.name, |d| d.child(field(tr!("Name"), Input::new(&self.f_name))))
            .when(can.topic, |d| d.child(field(tr!("Topic"), Input::new(&self.f_topic))))
            .children(can.description.then(|| if described {
                field(tr!("Description (BBCode works)"), Textarea::new(&self.f_text).h(px(120.)))
            } else {
                div().text_color(rgb(p().muted)).child(tr!("Waiting for the description from the server. If it does not arrive, it stays unchanged."))
            }))
            .child(row().children(KINDS.into_iter().enumerate().filter(|x| allowed(x.1 .1)).map(|(i, (label, k))| {
                let label = crate::i18n::tr(label);
                chip(("kind", i), label, self.kind == k).on_click(cx.listener(move |this, _, _, cx| {
                    this.kind = k;
                    cx.notify();
                }))
            })))
            .when(can.limit, |d| d.child(field(tr!("User limit (empty: no limit)"), Input::new(&self.f_max))))
            .when(can.talk_power, |d| d.child(field(tr!("Talk power needed to speak"), Input::new(&self.f_value))))
            .when(can.password, |d| d.child(self.password_field(label, locked, cx)))
            .child(
                primary("save", if id.is_some() { tr!("Save") } else { tr!("Create channel") })
                    .on_click(cx.listener(|this, _, _, cx| this.save_channel(cx))),
            )
            .into_any_element()
    }

    fn perms_view(&self, id: u64, cx: &mut Cx) -> AnyElement {
        let edit_allowed = self.channel_can(id).perms;
        let name = self.channel(id).map(|c| c.name.clone()).unwrap_or_default();
        let list = self.perms.as_ref().filter(|p| p.0 == id).map(|p| p.1.clone());
        let missing: Vec<_> = perms::COMMON
            .into_iter()
            .filter(|(n, _)| !list.iter().flatten().any(|p| p.name == *n))
            .enumerate()
            .map(|(i, (n, label))| {
                chip(("common", i), label, false).on_click(cx.listener(move |this, _, w, cx| {
                    this.fill(&this.f_name.clone(), n.into(), w, cx);
                    this.f_value.update(cx, |i, cx| i.focus(w, cx));
                }))
            })
            .collect();
        let rows = |list: Vec<perms::PermView>, cx: &mut Cx| -> Vec<AnyElement> {
            list.into_iter()
                .enumerate()
                .map(|(i, p)| {
                    let (edit, gone, value) = (p.name.clone(), p.name.clone(), p.value);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id(("perm", i))
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .py_1()
                                .rounded(r(8.))
                                .cursor_pointer()
                                .hover(|s| s.bg(hover()))
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .children(perms::label(&p.name).map(|l| div().truncate().child(l)))
                                        .child(div().truncate().text_size(px(12.)).text_color(rgb(look::p().muted)).child(p.name.clone())),
                                )
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(value.to_string()))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.fill(&this.f_name.clone(), edit.clone(), w, cx);
                                    this.fill(&this.f_value.clone(), value.to_string(), w, cx);
                                })),
                        )
                        .when(edit_allowed, |d| {
                            d.child(
                                div()
                                    .id(("unperm", i))
                                    .p_1()
                                    .rounded_full()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(hover()))
                                    .child(icon("x", rgb(look::p().muted), 16.))
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        this.admin(Admin::ChannelPerm { channel: id, name: gone.clone(), value: None })
                                    })),
                            )
                        })
                        .into_any_element()
                })
                .collect()
        };
        column()
            .child(title(trf!("Permissions: {name}", name)))
            .child(match list {
                None => div().text_color(rgb(p().muted)).child(tr!("Waiting for the list from the server…")),
                Some(l) if l.is_empty() => {
                    div().text_color(rgb(p().muted)).child(tr!("This channel has no permissions of its own; the defaults apply."))
                }
                Some(l) => div().flex().flex_col().children(rows(l, cx)),
            })
            .when(edit_allowed, |d| {
                d.child(heading(tr!("Add or change")))
                    .child(row().gap_1().children(missing))
                    .child(field(tr!("Permission name"), Input::new(&self.f_name)))
                    .child(field(tr!("Value"), Input::new(&self.f_value)))
            })
            .child(
                row()
                    .when(edit_allowed, |d| {
                        d.child(primary("save-perm", tr!("Save permission")).on_click(cx.listener(move |this, _, w, cx| this.save_perm(id, w, cx))))
                    })
                    .child(button("back", tr!("Back to the channel"), false).on_click(cx.listener(move |this, _, _, cx| this.open_channel(id, cx)))),
            )
            .into_any_element()
    }

    fn server_view(&self, cx: &mut Cx) -> AnyElement {
        let Some(s) = self.snap.clone() else { return div().into_any_element() };
        let rights = self.rights();
        column()
            .child(title(s.server.clone()))
            .child(
                column()
                    .gap_1()
                    .child(fact(tr!("People"), trf!("{done} of {total}", done = s.clients.len(), total = s.max_clients)))
                    .child(fact(tr!("Server version"), s.version.clone())),
            )
            .child(
                row()
                    .when(rights.create_any(), |d| {
                        d.child(button("new-channel", tr!("New channel"), false).on_click(cx.listener(|this, _, w, cx| this.open_edit(None, 0, w, cx))))
                    })
                    .when(rights.bans, |d| d.child(button("bans", tr!("Ban list"), false).on_click(cx.listener(|this, _, _, cx| this.open_bans(cx))))),
            )
            .child(heading(tr!("Privilege key")))
            .child(Input::new(&self.f_key))
            .child(row().child(button("use-key", tr!("Use key"), false).on_click(cx.listener(|this, _, w, cx| {
                let key = this.f_key.read(cx).value().trim().to_string();
                if !key.is_empty() {
                    this.admin(Admin::UseKey(key));
                    this.fill(&this.f_key.clone(), String::new(), w, cx);
                }
            }))))
            .when(rights.server(), |d| d.child(heading(tr!("Server settings"))))
            .when(rights.server_name, |d| d.child(field(tr!("Name"), Input::new(&self.f_name))))
            .when(rights.server_welcome, |d| d.child(field(tr!("Welcome message"), Textarea::new(&self.f_text).h(px(90.)))))
            .when(rights.server_limit, |d| d.child(field(tr!("User limit"), Input::new(&self.f_max))))
            .when(rights.server_password, |d| d.child(self.password_field(tr!("New password (empty: no change)"), true, cx)))
            .when(rights.server(), |d| d.child(primary("save-server", tr!("Save")).on_click(cx.listener(|this, _, _, cx| this.save_server(cx)))))
            .into_any_element()
    }

    fn open_bans(&mut self, cx: &mut Cx) {
        (self.bans, self.unban) = (None, None);
        self.core.send(Cmd::Bans);
        self.modal = Modal::Bans;
        cx.notify();
    }

    fn bans_view(&self, cx: &mut Cx) -> AnyElement {
        let note = |t: &'static str| div().text_color(rgb(p().muted)).child(t).into_any_element();
        let list = match self.bans.clone() {
            None => note(tr!("Waiting for the list from the server…")),
            Some(l) if l.is_empty() => note(tr!("Nobody is banned.")),
            Some(l) => div()
                .flex()
                .flex_col()
                .gap_2()
                .children(l.into_iter().enumerate().map(|(i, b)| {
                    let first = b.ids.first().copied();
                    let mine = self.me().is_some_and(|m| m.name == b.by);
                    let removable = self.rights().unban || (mine && self.rights().unban_own);
                    let sure = first.is_some() && self.unban == first;
                    let small = |id: &'static str, t: String| div().text_size(px(12.)).text_color(rgb(p().muted)).child(text::selectable((id, i), t));
                    let by = if b.by.is_empty() { String::new() } else { trf!(", set by {name}", name = b.by) };
                    let ids = b.ids.clone();
                    div()
                        .p_3()
                        .rounded(r(12.))
                        .bg(p().inset)
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(text::selectable(("ban-who", i), b.who.clone())))
                                .when(!b.reason.is_empty(), |d| d.child(text::selectable(("ban-reason", i), b.reason.clone())))
                                .child(small("ban-time", trf!("Ban: {time}{by}", time = b.until, by)))
                                .when(!b.ips.is_empty(), |d| d.child(small("ban-ip", format!("IP: {}", b.ips.join(", "))))),
                        )
                        .children(removable.then(|| {
                            button(("unban", i), if sure { tr!("Are you sure?") } else { tr!("Remove") }, sure).flex_none().on_click(
                                cx.listener(move |this, _, _, cx| {
                                    if sure {
                                        this.unban = None;
                                        this.core.send(Cmd::Unban(ids.clone()));
                                    } else {
                                        this.unban = first;
                                    }
                                    cx.notify();
                                }),
                            )
                        }))
                }))
                .into_any_element(),
        };
        column()
            .child(title(tr!("Ban list")))
            .child(list)
            .child(primary("close-bans", tr!("Done")).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))))
            .into_any_element()
    }

    fn act_view(&self, name: &str, act: Act, cx: &mut Cx) -> AnyElement {
        let (head, label, submit) = act.texts();
        column()
            .child(title(format!("{head}: {name}")))
            .child(field(label, Input::new(&self.f_name)))
            .when(act == Act::Ban, |d| {
                d.child(row().children(BAN_TIMES.into_iter().enumerate().map(|(i, (label, t))| {
                    let label = crate::i18n::tr(label);
                    chip(("time", i), label, self.ban_time == t).on_click(cx.listener(move |this, _, _, cx| {
                        this.ban_time = t;
                        cx.notify();
                    }))
                })))
            })
            .child(self.answer(submit, matches!(act, Act::Poke | Act::Describe), cx).0.on_click(
                cx.listener(|this, _, _, cx| this.submit_act(cx)),
            ))
            .child(self.answer(submit, true, cx).1)
            .into_any_element()
    }

    /// The action button and "Cancel".
    fn answer(&self, label: &'static str, safe: bool, cx: &mut Cx) -> (Stateful<Div>, Stateful<Div>) {
        let yes = if safe {
            primary("yes", label)
        } else {
            button("yes", label, true).flex().justify_center().py(px(10.)).font_weight(FontWeight::SEMIBOLD)
        };
        let no = button("no", tr!("Cancel"), false)
            .flex()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.close_modal(cx)));
        (yes, no)
    }

    fn confirm_view(&self, text: &str, label: &'static str, admin: &Admin, cx: &mut Cx) -> AnyElement {
        let admin = admin.clone();
        let (yes, no) = self.answer(label, false, cx);
        column()
            .child(title(tr!("Are you sure?")))
            .child(text.to_string())
            .child(yes.on_click(cx.listener(move |this, _, _, cx| {
                this.admin(admin.clone());
                this.close_modal(cx);
            })))
            .child(no)
            .into_any_element()
    }

    pub(super) fn panel_view(&self, cx: &mut Cx) -> Option<AnyElement> {
        Some(match &self.modal {
            Modal::Profile(id) => self.profile_view(*id, cx),
            Modal::Channel(id) => self.channel_view(*id, cx),
            Modal::EditChannel { id, described, .. } => self.edit_view(*id, *described, cx),
            Modal::Perms(id) => self.perms_view(*id, cx),
            Modal::Friends => self.friends_view(cx),
            Modal::Bookmark(address) => self.bookmark_view(address.as_deref(), cx),
            Modal::Server => self.server_view(cx),
            Modal::Bans => self.bans_view(cx),
            Modal::Files { channel, folder } => self.files_view(*channel, folder, cx),
            Modal::Share => self.share_view(cx),
            Modal::Identity => self.identity_view(cx),
            Modal::Act { name, act, .. } => self.act_view(name, *act, cx),
            Modal::Confirm { text, button, admin } => self.confirm_view(text, button, admin, cx),
            Modal::None | Modal::Settings | Modal::Password { .. } => return None,
        })
    }

    #[cfg(feature = "demo")]
    pub(super) fn demo_view(&mut self, view: &str, window: &mut Window, cx: &mut Cx) {
        // "guest-…" shows a view for a person without any rights.
        let view = match view.strip_prefix("guest-") {
            Some(rest) => {
                if let Some(s) = self.snap.as_mut().map(Arc::make_mut) {
                    s.rights = Rights::none();
                    // The server gives such hints when a channel needs no power.
                    s.channels.iter_mut().for_each(|c| c.can = ChannelCan::all(true));
                }
                rest
            }
            None => view,
        };
        match view {
            "settings" => self.open_settings(cx),
            "find" => {
                self.toggle_find(true, window, cx);
                self.toggle_find_text(true, window, cx);
                self.find.update(cx, |i, cx| i.set_value("a", window, cx));
                self.find_text.update(cx, |i, cx| i.set_value("e", window, cx));
                self.find_messages(cx);
            }
            "overlay" | "overlay-all" => {
                let everybody = view == "overlay-all";
                self.core.update_settings(false, |s| {
                    s.overlay = crate::settings::OverlaySettings { on: true, everybody, corner: crate::settings::Corner::TopRight };
                });
                self.active = false;
                self.sync_overlay(window, cx);
            }
            "identity" => {
                self.open_identity(cx);
                self.own_identity = Some(("dGVzdC1pZGVudGl0eS1vZi1kZW1v=".into(), true));
            }
            "me" => self.open_profile(1, window, cx),
            "profile" => {
                self.open_profile(2, window, cx);
                self.sub = Sub::Groups;
            }
            "channel" => self.open_channel(2, cx),
            "edit" => self.open_edit(Some(2), 0, window, cx),
            "perms" => {
                self.open_perms(2, window, cx);
                self.perms = Some((2, crate::demo::perms()));
            }
            "look" => {
                self.open_settings(cx);
                self.core.update_settings(false, |s| s.look = Look::Custom);
                self.apply_look(window, cx);
            }
            "poke" => {
                self.on_event(
                    Ui::Chat(crate::session::ChatMessage {
                        room: RoomId::Private(2),
                        room_name: "Alex".into(),
                        from: "Alex".into(),
                        own: false,
                        text: "Come to [b]Lobby[/b]".into(),
                        poke: true,
                        peer: String::new(),
                    }),
                    window,
                    cx,
                );
                self.select_room(RoomId::Private(2), window, cx);
                crate::tray::tell(Some(RoomId::Private(2)), "Alex".into(), "Come to Lobby (Talkwisp test)");
            }
            "share" => {
                let item = |source, name: &str| crate::share::Item { source, name: name.into(), process: None };
                use crate::share::Source::*;
                self.share.items = vec![item(Screen(1), "2560×1440"), item(Window(1), "Notes"), item(Window(2), "A game with quite a long window title that has to be cut somewhere near here")];
                self.share.chosen = Some(Window(1));
                self.modal = Modal::Share;
            }
            "watch" | "watch-wide" | "live" => {
                self.share.view = crate::share::ShareView { live: vec![2], viewers: Some(2), watching: (view != "live").then_some(2) };
                let (w, h) = (1280u32, 720u32);
                let data = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x / 5) as u8, 90, (y / 3) as u8, 255])).collect();
                if view != "live" {
                    self.show_picture(Some(crate::share::Picture { width: w, height: h, data }), window, cx);
                }
                self.share.wide = view == "watch-wide";
            }
            "friends" => self.modal = Modal::Friends,
            "history" => {
                let h = crate::history::History::new(self.core.dir(), "demo");
                let start = time::OffsetDateTime::now_utc().unix_timestamp() - 250 * 3600;
                for i in 0..250 {
                    let text = format!("Saved message number {i}, see https://example.com/{i}");
                    h.add(crate::history::CHANNEL, &crate::history::Saved { at: start + i * 3600, from: "Alex".into(), own: i % 3 == 0, poke: false, text });
                }
                self.history = Some(h);
                self.reset_rooms();
            }
            "home" => self.state = State::Offline,
            "bookmark" => {
                self.state = State::Offline;
                let address = self.core.settings().bookmarks.first().map(|b| b.address.clone());
                self.open_bookmark(address, window, cx);
            }
            "server" => self.open_server(window, cx),
            "password" => self.ask_password(3, "Quiet corner".into(), true, window, cx),
            "files" => {
                self.open_files(2, "/music".into(), window, cx);
                let (list, transfers) = crate::demo::files();
                self.files.list = Some(Ok(list));
                self.files.transfers = transfers;
                self.files.delete = Some("mix.mp3".into());
            }
            "whisper" => {
                self.files.transfers = crate::demo::files().1;
                self.toggle_whisper(menu::Target::Client(2), cx);
                self.toggle_whisper(menu::Target::Channel(1), cx);
            }
            "bans" => {
                self.open_bans(cx);
                self.bans = Some(crate::bans::demo());
                self.unban = Some(3);
            }
            "menu" => self.open_menu(menu::Target::Client(2), gpui::point(px(120.), px(235.)), cx),
            // Near the bottom edge the menu has to fit in the window.
            "menu-channel" => self.open_menu(menu::Target::Channel(3), gpui::point(px(150.), px(720.)), cx),
            "ban" => self.open_act(2, "Alex".into(), Act::Ban, window, cx),
            "confirm" => self.confirm("Delete the channel Chit-chat with its subchannels?".into(), tr!("Delete channel"), Admin::DeleteChannel(2), cx),
            _ => {}
        }
    }
}
