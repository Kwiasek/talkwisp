//! Right-click menu.

use gpui::{anchored, Pixels, Point};

use super::panels::Act;
use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Target {
    Client(u16),
    Channel(u64),
}

type Run = Box<dyn Fn(&mut Talkwisp, &mut Window, &mut Cx)>;

struct Item {
    label: &'static str,
    danger: bool,
    /// Line above the item.
    split: bool,
    run: Run,
}

fn item(label: &'static str, run: impl Fn(&mut Talkwisp, &mut Window, &mut Cx) + 'static) -> Item {
    Item { label, danger: false, split: false, run: Box::new(run) }
}

impl Item {
    fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    fn split(mut self) -> Self {
        self.split = true;
        self
    }
}

impl Talkwisp {
    pub(super) fn open_menu(&mut self, target: Target, at: Point<Pixels>, cx: &mut Cx) {
        self.menu = Some((target, at));
        cx.notify();
    }

    fn whisper_item(&self, target: Target) -> Item {
        let label = if self.whispers_to(target) { tr!("Stop whispering here") } else { tr!("Add to whisper") };
        item(label, move |this, _, cx| this.toggle_whisper(target, cx))
    }

    fn client_items(&self, id: u16) -> Vec<Item> {
        let Some(c) = self.client(id) else { return Vec::new() };
        let (can, rights) = (self.can(c), self.rights());
        let act = |label, act: Act| {
            let name = c.name.clone();
            item(label, move |this, w, cx| this.open_act(id, name.clone(), act, w, cx))
        };
        let mut items = vec![item(tr!("Profile"), move |this, w, cx| this.open_profile(id, w, cx))];
        let me = self.me();
        if me.is_some_and(|m| m.id == id) {
            if rights.avatar {
                items.push(item(tr!("Change avatar"), |this, _, cx| this.pick_avatar(cx)));
            }
            if rights.describe_self {
                items.push(act(tr!("Change description"), Act::Describe));
            }
            return items;
        }
        if self.share.view.live.contains(&id) {
            let watching = self.share.view.watching == Some(id);
            let label = if watching { tr!("Stop watching") } else { tr!("Watch the screen") };
            items.push(item(label, move |this, _, _| this.watch(!watching, id)));
        }
        if !c.uid.is_empty() {
            let friend = self.core.settings().friends.contains_key(&c.uid);
            let (uid, name) = (c.uid.clone(), c.name.clone());
            let label = if friend { tr!("Remove from friends") } else { tr!("Add to friends") };
            items.push(item(label, move |this, _, _| this.core.befriend(&uid, &name, !friend)));
            let silenced = self.core.settings().silenced.contains_key(&c.uid);
            let (uid, name) = (c.uid.clone(), c.name.clone());
            let label = if silenced { tr!("Unmute for me") } else { tr!("Mute for me") };
            items.push(item(label, move |this, _, _| this.core.silence(&uid, &name, !silenced)));
        }
        let name = c.name.clone();
        if can.write {
            items.push(item(tr!("Send a message"), move |this, w, cx| this.write_to(id, name.clone(), w, cx)));
        }
        if can.whisper {
            items.push(self.whisper_item(Target::Client(id)));
        }
        if can.poke {
            items.push(act(tr!("Poke"), Act::Poke));
        }
        let mut manage = Vec::new();
        if can.shift {
            if let Some(channel) = me.map(|m| m.channel).filter(|ch| *ch != c.channel) {
                manage.push(item(tr!("Move to my channel"), move |this, _, _| {
                    this.admin(Admin::MoveClient { id, channel })
                }));
            }
            manage.push(item(tr!("Move to channel…"), move |this, w, cx| this.open_section(id, Sub::Move, w, cx)));
        }
        if self.any_group(c) {
            manage.push(item(tr!("Groups…"), move |this, w, cx| this.open_section(id, Sub::Groups, w, cx)));
        }
        let mut remove = Vec::new();
        if can.kick_channel {
            remove.push(act(tr!("Kick from channel…"), Act::KickChannel).danger());
        }
        if can.kick_server {
            remove.push(act(tr!("Kick from server…"), Act::KickServer).danger());
        }
        if can.ban {
            remove.push(act(tr!("Ban…"), Act::Ban).danger());
        }
        for group in [manage, remove] {
            let mut group = group.into_iter();
            items.extend(group.next().map(Item::split));
            items.extend(group);
        }
        items
    }

    fn channel_items(&self, id: u64) -> Vec<Item> {
        let Some(c) = self.channel(id) else { return Vec::new() };
        let (can, rights) = (self.channel_can(id), self.rights());
        let mut items = Vec::new();
        if c.spacer.is_none() && self.me().is_some_and(|m| m.channel != id) {
            let (name, locked) = (c.name.clone(), c.locked);
            items.push(item(tr!("Join"), move |this, w, cx| this.join(id, name.clone(), locked, w, cx)));
        }
        items.push(item(tr!("Details and description"), move |this, _, cx| this.open_channel(id, cx)));
        if c.spacer.is_none() {
            if can.browse {
                items.push(item(tr!("Files"), move |this, w, cx| this.open_files(id, "/".into(), w, cx)));
            }
            items.push(self.whisper_item(Target::Channel(id)));
        }
        if rights.see_perms {
            items.push(item(tr!("Permissions"), move |this, w, cx| this.open_perms(id, w, cx)));
        }
        if can.modify {
            items.push(item(tr!("Edit…"), move |this, w, cx| this.open_edit(Some(id), 0, w, cx)).split());
        }
        if rights.create_sub() {
            items.push(item(tr!("Add subchannel…"), move |this, w, cx| this.open_edit(None, id, w, cx)));
        }
        if rights.create_any() {
            items.push(item(tr!("New top-level channel…"), |this, w, cx| this.open_edit(None, 0, w, cx)));
        }
        if can.delete {
            items.push(item(tr!("Delete channel…"), move |this, _, cx| this.confirm_delete(id, cx)).danger().split());
        }
        items
    }

    pub(super) fn menu_view(&self, cx: &mut Cx) -> Option<impl IntoElement> {
        let (target, at) = self.menu?;
        let items = match target {
            Target::Client(id) => self.client_items(id),
            Target::Channel(id) => self.channel_items(id),
        };
        // The person may have just left, or the channel disappeared.
        if items.is_empty() {
            return None;
        }
        let rows: Vec<_> = items
            .into_iter()
            .enumerate()
            .map(|(i, x)| {
                let Item { label, danger, split, run } = x;
                div()
                    .when(split, |d| d.mt_1().pt_1().border_t_1().border_color(line()))
                    .child(
                        div()
                            .id(("item", i))
                            .px_3()
                            .py(px(6.))
                            .rounded(r(13.))
                            .cursor_pointer()
                            .text_color(rgb(if danger { p().danger } else { p().ink }))
                            .hover(move |s| s.bg(if danger { p().danger_soft(0x26) } else { hover() }))
                            .child(label)
                            .on_click(cx.listener(move |this, _, w, cx| {
                                this.menu = None;
                                run(this, w, cx);
                                cx.notify();
                            })),
                    )
            })
            .collect();
        let close = |this: &mut Self, cx: &mut Cx| {
            this.menu = None;
            cx.stop_propagation();
            cx.notify();
        };
        Some(
            div()
                .id("menu-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)))
                .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| close(this, cx)))
                .child(
                    anchored().position(at).snap_to_window_with_margin(px(8.)).child(
                        super::look::sheet(div(), 18., p().popup, super::look::POPUP)
                            .id("menu")
                            .occlude()
                            .w(px(220.))
                            .p_1()
                            .children(rows)
                            .relative()
                            .map(|d| super::motion::appear("menu-in", -6., d)),
                    ),
                ),
        )
    }
}
