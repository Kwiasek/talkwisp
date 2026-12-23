//! Choosing what to share, and the screen of someone who shares.

use gpui::{img, ImageSource, ObjectFit};

use super::panels::{button, column, row, title};
use super::*;
use crate::share::{self, Item, ShareCmd, ShareView, Source, QUALITIES};

pub(super) struct Sharing {
    pub view: ShareView,
    /// Screens and windows to choose from.
    pub items: Vec<Item>,
    pub chosen: Option<Source>,
    quality: usize,
    sound: bool,
    pub picture: Option<Arc<RenderImage>>,
    /// The watched screen covers the whole window.
    pub wide: bool,
}

impl Default for Sharing {
    fn default() -> Self {
        Self { view: ShareView::default(), items: Vec::new(), chosen: None, quality: 1, sound: true, picture: None, wide: false }
    }
}

impl Talkwisp {
    pub(super) fn on_shares(&mut self, view: ShareView, window: &mut Window, cx: &mut Cx) {
        let new = view.live.iter().filter(|id| !self.share.view.live.contains(id));
        let names: Vec<String> = new.filter_map(|id| self.client(*id)).map(|c| c.name.clone()).collect();
        for name in names {
            self.toast(trf!("{name} is sharing their screen", name), cx);
        }
        if view.watching != self.share.view.watching {
            self.show_picture(None, window, cx);
        }
        if view.watching.is_none() && self.share.wide {
            self.widen(false, window, cx);
        }
        self.share.view = view;
    }

    pub(super) fn show_picture(&mut self, picture: Option<share::Picture>, window: &mut Window, cx: &mut Cx) {
        let new = picture
            .and_then(|p| image::RgbaImage::from_raw(p.width, p.height, p.data))
            .map(|i| Arc::new(RenderImage::new(vec![image::Frame::new(i)])));
        if let Some(old) = std::mem::replace(&mut self.share.picture, new) {
            cx.drop_image(old, Some(window));
        }
    }

    pub(super) fn widen(&mut self, on: bool, window: &mut Window, cx: &mut Cx) {
        self.share.wide = on;
        if window.is_fullscreen() != on {
            window.toggle_fullscreen();
        }
        cx.notify();
    }

    /// The button in the bottom bar: starts choosing, or ends the sharing.
    pub(super) fn share_button(&self, cx: &mut Cx) -> Option<impl IntoElement> {
        if !share::SUPPORTED || !self.core.settings().screen_sharing {
            return None;
        }
        let on = self.share.view.viewers.is_some();
        let b = if on {
            self.round_with("share", "screen", 42., p().on_accent, rgb(p().accent), rgb(p().accent_over))
        } else {
            self.round("share", "screen", 42., false)
        };
        let hint = if on { tr!("Stop sharing") } else { tr!("Share your screen") };
        Some(b.tooltip(move |w, cx| Tooltip::new(hint).build(w, cx)).on_click(cx.listener(move |this, _, _, cx| {
            if this.share.view.viewers.is_some() {
                this.core.send(Cmd::Share(ShareCmd::Stop));
            } else {
                this.share.items = share::list();
                this.share.chosen = this.share.items.first().map(|i| i.source);
                this.modal = Modal::Share;
                cx.notify();
            }
        })))
    }

    /// Marks a person who shares; clicking opens their screen.
    pub(super) fn live_mark(&self, id: u16, cx: &mut Cx) -> Option<impl IntoElement> {
        if !self.share.view.live.contains(&id) {
            return None;
        }
        let watching = self.share.view.watching == Some(id);
        Some(
            div()
                .id(("live", id as usize))
                .flex_none()
                .px(px(7.))
                .py(px(1.))
                .rounded(r(7.))
                .cursor_pointer()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(rgb(p().danger))
                .text_color(rgb(0xffffff))
                .child(tr!("Live"))
                .tooltip(move |w, cx| Tooltip::new(if watching { tr!("Stop watching") } else { tr!("Watch") }).build(w, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.watch(!watching, id);
                })),
        )
    }

    pub(super) fn watch(&mut self, on: bool, id: u16) {
        self.core.send(Cmd::Share(if on { ShareCmd::Watch(id) } else { ShareCmd::Unwatch }));
    }

    pub(super) fn share_view(&self, cx: &mut Cx) -> AnyElement {
        let screens = self.share.items.iter().filter(|i| matches!(i.source, Source::Screen(_))).count();
        let items = self.share.items.iter().enumerate().map(|(i, item)| {
            let source = item.source;
            let on = self.share.chosen == Some(source);
            let name = match source {
                Source::Screen(_) if screens == 1 => trf!("Whole screen ({size})", size = item.name),
                Source::Screen(n) => trf!("Screen {n} ({size})", n, size = item.name),
                Source::Window(_) => item.name.clone(),
            };
            div()
                .id(("source", i))
                .flex()
                .items_center()
                .gap_3()
                .px_3()
                .py(px(8.))
                .rounded(r(10.))
                .cursor_pointer()
                .hover(|s| s.bg(hover()))
                .when(on, |d| d.bg(p().soft()).text_color(rgb(p().link)))
                .child(icon(if matches!(source, Source::Screen(_)) { "screen" } else { "file" }, rgb(if on { p().link } else { p().muted }), 18.))
                .child(div().min_w_0().truncate().child(name))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.share.chosen = Some(source);
                    cx.notify();
                }))
        });
        let sound = [(true, tr!("With sound")), (false, tr!("Without sound"))].map(|(on, label)| {
            chip(label, label, self.share.sound == on).on_click(cx.listener(move |this, _, _, cx| {
                this.share.sound = on;
                cx.notify();
            }))
        });
        let quality = QUALITIES.iter().enumerate().map(|(i, (label, _))| {
            chip(*label, *label, self.share.quality == i).on_click(cx.listener(move |this, _, _, cx| {
                this.share.quality = i;
                cx.notify();
            }))
        });
        let megabits = QUALITIES[self.share.quality].1.bitrate as f32 / 1e6;
        let note = |t: String| div().text_size(px(12.)).text_color(rgb(p().muted)).child(t);
        column()
            .child(title(tr!("Share your screen").to_string()))
            .child(div().id("sources").max_h(px(250.)).overflow_y_scroll().flex().flex_col().gap_1().children(items))
            .child(row().gap_1().children(quality))
            .child(row().gap_1().children(sound))
            .child(note(trf!("Up to {speed} Mb/s of upload for each viewer. At most {count} people can watch.", speed = megabits, count = 5)))
            .child(note(tr!("Only Talkwisp users in your channel can watch. The connection is direct, so you and the viewers can learn each other's IP addresses.").into()))
            .child(primary("start-share", tr!("Share")).on_click(cx.listener(|this, _, _, cx| {
                let s = &this.share;
                if let Some(item) = s.items.iter().find(|i| Some(i.source) == s.chosen).cloned() {
                    let (quality, sound) = (QUALITIES[s.quality].1, s.sound);
                    this.core.send(Cmd::Share(ShareCmd::Start { item, quality, sound }));
                }
                this.close_modal(cx);
            })))
            .into_any_element()
    }

    /// The watched screen with its controls. It takes the place of the cards, or of everything.
    pub(super) fn screen_view(&self, cx: &mut Cx) -> Option<Stateful<Div>> {
        let id = self.share.view.watching?;
        let name = self.client(id).map(|c| c.name.clone()).unwrap_or_default();
        let wide = self.share.wide;
        let dragging = cx.has_active_drag();
        Some(
            div()
                .id("watched")
                .relative()
                .group("watched")
                .when(!wide, |mut d| {
                    // The picture gets most of the height, the chat keeps the rest.
                    d.style().flex_grow = Some(3.);
                    d.flex_basis(px(0.)).min_h(px(180.)).rounded(r(18.)).border_1().border_color(line())
                })
                .when(wide, |d| d.absolute().inset_0().occlude())
                .overflow_hidden()
                .bg(rgb(0x000000))
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(0xd0d0d0))
                .map(|d| match &self.share.picture {
                    Some(i) => d.child(img(ImageSource::Render(i.clone())).size_full().object_fit(ObjectFit::Contain)),
                    None => d.child(trf!("Connecting to {name}…", name)),
                })
                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, w, cx| {
                    if e.click_count() == 2 {
                        this.widen(!wide, w, cx);
                    }
                }))
                .child(
                    div()
                        .id("watched-bar")
                        // Quick clicks here are not a double click on the picture.
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .absolute()
                        .bottom_3()
                        .left_3()
                        .right_3()
                        // Nothing counts as hovered during a drag, and a hidden volume slider would stop following the mouse.
                        .when(!dragging, |d| d.invisible().group_hover("watched", |s| s.visible()))
                        .px_4()
                        .py_2()
                        .rounded(r(14.))
                        .bg(rgba(0x000000b8))
                        .text_color(rgb(0xffffff))
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                        .child(icon("vol", rgb(0xffffff), 18.))
                        .child(div().w(px(110.)).child(slider::slider(&self.stream_volume)))
                        .child(self.round_with("wide", if wide { "min" } else { "expand" }, 32., 0xffffff, rgba(0xffffff22), rgba(0xffffff44)).on_click(
                            cx.listener(move |this, _, w, cx| {
                                cx.stop_propagation();
                                this.widen(!wide, w, cx);
                            }),
                        ))
                        .child(self.round_with("unwatch", "x", 32., 0xffffff, rgba(0xffffff22), rgb(p().danger)).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.watch(false, id);
                        }))),
                ),
        )
    }

    /// Reminds that others can see the screen.
    pub(super) fn sharing_note(&self, cx: &mut Cx) -> Option<impl IntoElement> {
        let count = self.share.view.viewers?;
        Some(
            panel()
                .mx_6()
                .mb_2()
                .flex_none()
                .px_4()
                .py(px(8.))
                .flex()
                .items_center()
                .gap_3()
                .child(icon("screen", rgb(p().danger), 18.))
                .child(div().flex_1().min_w_0().truncate().child(trf!("You are sharing your screen. Watching: {count}", count)))
                .child(button("stop-share", tr!("Stop sharing"), true).on_click(cx.listener(|this, _, _, _| this.core.send(Cmd::Share(ShareCmd::Stop))))),
        )
    }
}
