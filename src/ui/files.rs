//! Channel files, and the strip above the bottom bar: whispering and running transfers.

use std::path::PathBuf;

use gpui::{ExternalPaths, PathPromptOptions};

use super::panels::{button, column, row, title};
use super::*;
use crate::transfers::{self, FileCmd, FileView, Stage, TransferView};

#[derive(Default)]
pub(super) struct Files {
    /// `None` while waiting for the server.
    pub list: Option<Result<Vec<FileView>, String>>,
    pub transfers: Vec<TransferView>,
    /// Chosen files whose names are already taken.
    pub replace: Vec<PathBuf>,
    /// The file whose removal waits for a second click.
    pub delete: Option<String>,
    /// The folder opened last: channel and path.
    pub last: Option<(u64, String)>,
}

fn small(t: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).text_color(rgb(p().muted)).child(t.into())
}

fn progress(t: &TransferView) -> f32 {
    if t.total == 0 { 0. } else { (t.done as f64 / t.total as f64) as f32 }
}

impl Talkwisp {
    pub(super) fn open_files(&mut self, channel: u64, folder: String, window: &mut Window, cx: &mut Cx) {
        self.f_name.update(cx, |i, cx| i.set_value("", window, cx));
        self.files.list = None;
        self.files.delete = None;
        self.files.replace.clear();
        self.files.last = Some((channel, folder.clone()));
        self.core.file(FileCmd::List { channel, folder: folder.clone() });
        self.modal = Modal::Files { channel, folder };
        cx.notify();
    }

    fn save_file(&mut self, channel: u64, path: String, name: &str, cx: &mut Cx) {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        let downloads = Some(home.join("Downloads")).filter(|d| d.is_dir()).unwrap_or(home);
        let to = cx.prompt_for_new_path(&downloads, Some(&transfers::local_name(name)));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(to))) = to.await else { return };
            let _ = this.update(cx, |this, _| this.core.file(FileCmd::Download { channel, path, to }));
        })
        .detach();
    }

    fn pick_files(&mut self, cx: &mut Cx) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(tr!("Choose files to send").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let _ = this.update(cx, |this, cx| this.send_files(paths, cx));
        })
        .detach();
    }

    /// Files with a name that is already taken wait for the user's decision.
    fn send_files(&mut self, paths: Vec<PathBuf>, cx: &mut Cx) {
        let Modal::Files { channel, folder } = &self.modal else { return };
        if !self.channel_can(*channel).upload {
            return self.toast(tr!("You may not send files to this channel").into(), cx);
        }
        let taken = |p: &PathBuf| {
            let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase());
            matches!(&self.files.list, Some(Ok(l)) if l.iter().any(|f| Some(f.name.to_lowercase()) == name))
        };
        let (taken, free): (Vec<_>, Vec<_>) = paths.into_iter().partition(taken);
        for from in free {
            self.core.file(FileCmd::Upload { channel: *channel, folder: folder.clone(), from, replace: false });
        }
        self.files.replace = taken;
        cx.notify();
    }

    fn transfer_row(&self, t: &TransferView, cx: &mut Cx) -> impl IntoElement {
        let id = t.id;
        let state = match &t.stage {
            Stage::Waiting => tr!("Waiting…").to_string(),
            Stage::Running => trf!("{done} of {total}", done = transfers::size_text(t.done), total = transfers::size_text(t.total)),
            Stage::Done => if t.upload { tr!("Sent") } else { tr!("Downloaded") }.to_string(),
            Stage::Failed(e) => e.clone(),
        };
        let failed = matches!(t.stage, Stage::Failed(_));
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().child(format!("{} {}", if t.upload { "↑" } else { "↓" }, t.name)))
                    .child(small(state).when(failed, |d| d.text_color(rgb(p().danger))))
                    .when(t.stage == Stage::Running, |d| {
                        d.child(div().mt_1().h(px(4.)).rounded_full().bg(p().inset).child(
                            div().h_full().rounded_full().w(relative(progress(t))).bg(rgb(p().accent)),
                        ))
                    }),
            )
            .child(
                self.round_with(("drop", id as usize), "x", 26., p().muted, hover(), p().over)
                    .on_click(cx.listener(move |this, _, _, _| this.core.file(FileCmd::Drop(id)))),
            )
    }

    fn file_row(&self, i: usize, f: &FileView, channel: u64, folder: &str, cx: &mut Cx) -> impl IntoElement {
        let path = transfers::join(folder, &f.name);
        let sure = self.files.delete.as_ref() == Some(&f.name);
        let can = self.channel_can(channel);
        let opens = f.folder || can.download;
        let (name, dir) = (f.name.clone(), folder.to_string());
        let open = {
            let (path, name, is_folder) = (path, f.name.clone(), f.folder);
            cx.listener(move |this: &mut Self, _: &gpui::ClickEvent, w: &mut Window, cx: &mut Cx| {
                if is_folder {
                    this.open_files(channel, path.clone(), w, cx);
                } else {
                    this.save_file(channel, path.clone(), &name, cx);
                }
            })
        };
        let about = if f.folder { f.changed.clone() } else { format!("{}, {}", transfers::size_text(f.size), f.changed) };
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .id(("file", i))
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_2()
                    .py(px(5.))
                    .rounded(r(10.))
                    .when(opens, |d| d.cursor_pointer().hover(|s| s.bg(hover())).on_click(open))
                    .child(icon(if f.folder { "folder" } else { "file" }, rgb(if f.folder { p().accent } else { p().muted }), 20.))
                    .child(div().flex_1().min_w_0().child(div().truncate().child(f.name.clone())).child(small(about))),
            )
            .children(can.delete_file.then(|| {
                button(("delete-file", i), if sure { tr!("Are you sure?") } else { tr!("Delete") }, sure).flex_none().on_click(cx.listener(
                    move |this, _, _, cx| {
                        if this.files.delete.take().as_ref() == Some(&name) {
                            this.core.file(FileCmd::Delete { channel, folder: dir.clone(), name: name.clone() });
                        } else {
                            this.files.delete = Some(name.clone());
                        }
                        cx.notify();
                    },
                ))
            }))
    }

    pub(super) fn files_view(&self, channel: u64, folder: &str, cx: &mut Cx) -> AnyElement {
        let name = self.channel(channel).map(|c| c.name.clone()).unwrap_or_default();
        let can = self.channel_can(channel);
        let note = |t: String| div().text_color(rgb(p().muted)).child(t).into_any_element();
        let list = match &self.files.list {
            None => note(tr!("Waiting for the list from the server…").into()),
            Some(Err(e)) => note(e.clone()),
            Some(Ok(l)) if l.is_empty() && !can.upload => note(tr!("This folder is empty.").into()),
            Some(Ok(l)) if l.is_empty() => note(tr!("This folder is empty. Drop files here to send them.").into()),
            Some(Ok(l)) => div()
                .flex()
                .flex_col()
                .gap_1()
                .children(l.iter().enumerate().map(|(i, f)| self.file_row(i, f, channel, folder, cx)))
                .into_any_element(),
        };
        let up = transfers::parent(folder);
        let at = folder.to_string();
        let replace = &self.files.replace;
        let names = replace.iter().filter_map(|p| p.file_name()).map(|n| n.to_string_lossy()).collect::<Vec<_>>().join(", ");
        column()
            .id("files")
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| this.send_files(paths.paths().to_vec(), cx)))
            .child(title(trf!("Files: {name}", name)))
            .when(folder != "/", |d| {
                d.child(
                    row()
                        .items_center()
                        .child(button("folder-up", tr!("Up"), false).on_click(cx.listener(move |this, _, w, cx| {
                            this.open_files(channel, up.clone(), w, cx)
                        })))
                        .child(small(folder.to_string())),
                )
            })
            .child(list)
            .when(!replace.is_empty(), |d| {
                d.child(
                    div()
                        .p_3()
                        .rounded(r(12.))
                        .bg(p().inset)
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(trf!("Already on the server: {names}. Replace?", names))
                        .child(
                            row()
                                .child(button("replace", tr!("Replace"), true).on_click(cx.listener(|this, _, _, cx| {
                                    let Modal::Files { channel, folder } = &this.modal else { return };
                                    for from in std::mem::take(&mut this.files.replace) {
                                        this.core.file(FileCmd::Upload { channel: *channel, folder: folder.clone(), from, replace: true });
                                    }
                                    cx.notify();
                                })))
                                .child(button("keep", tr!("Cancel"), false).on_click(cx.listener(|this, _, _, cx| {
                                    this.files.replace.clear();
                                    cx.notify();
                                }))),
                        ),
                )
            })
            .children((!self.files.transfers.is_empty()).then(|| {
                div().flex().flex_col().gap_2().children(self.files.transfers.iter().map(|t| self.transfer_row(t, cx)))
            }))
            .children(can.new_folder.then(|| {
                row()
                    .items_center()
                    .child(div().flex_1().min_w(px(140.)).child(Input::new(&self.f_name)))
                    .child(button("new-folder", tr!("Create folder"), false).on_click(cx.listener(move |this, _, w, cx| {
                        let name = this.f_name.read(cx).value().trim().to_string();
                        if name.is_empty() || name.contains(['/', '\\']) {
                            return this.toast(tr!("Enter a folder name without slashes").into(), cx);
                        }
                        this.f_name.update(cx, |i, cx| i.set_value("", w, cx));
                        this.core.file(FileCmd::NewFolder { channel, folder: at.clone(), name });
                    })))
            }))
            .when(can.upload, |d| d.child(primary("send-files", tr!("Send files…")).on_click(cx.listener(|this, _, _, cx| this.pick_files(cx)))))
            .into_any_element()
    }

    // --- whispering ---

    pub(super) fn whispers_to(&self, target: menu::Target) -> bool {
        let to = self.core.audio.shared.whisper_to.lock().unwrap();
        match target {
            menu::Target::Client(id) => to.clients.contains(&id),
            menu::Target::Channel(id) => to.channels.contains(&id),
        }
    }

    pub(super) fn toggle_whisper(&mut self, target: menu::Target, cx: &mut Cx) {
        fn flip<T: PartialEq>(list: &mut Vec<T>, id: T) {
            match list.iter().position(|x| *x == id) {
                Some(i) => drop(list.remove(i)),
                None => list.push(id),
            }
        }
        let shared = &self.core.audio.shared;
        let mut to = shared.whisper_to.lock().unwrap();
        match target {
            menu::Target::Client(id) => flip(&mut to.clients, id),
            menu::Target::Channel(id) => flip(&mut to.channels, id),
        }
        drop(to);
        cx.notify();
    }

    /// Recipients of whispers, people whispering to us and running transfers.
    pub(super) fn strip(&self, cx: &mut Cx) -> Option<impl IntoElement> {
        let shared = &self.core.audio.shared;
        let to = shared.whisper_to.lock().unwrap().clone();
        let on = shared.whisper_on.load(Relaxed);
        let person = |id: &u16| self.client(*id).map(|c| c.name.clone());
        let chosen: Vec<String> =
            to.clients.iter().filter_map(person).chain(to.channels.iter().filter_map(|id| self.channel(*id)).map(|c| c.name.clone())).collect();
        let key = self.core.settings().hotkeys.whisper.map(|k| k.label);
        let whisper = if !chosen.is_empty() {
            Some(trf!("Whisper to: {names}", names = chosen.join(", ")))
        } else if on {
            Some(tr!("Nobody hears you: the recipient of your whisper is gone").into())
        } else {
            // Without a choice the hotkey answers the last person.
            self.reply_to.as_ref().and_then(person).zip(key.as_ref()).map(|(name, key)| trf!("Hold {key} to whisper back to {name}", key, name))
        };
        let from: Vec<String> = self.whispering.iter().filter_map(person).collect();
        let (active, percent) = transfers::total(&self.files.transfers);
        if whisper.is_none() && from.is_empty() && active == 0 {
            return None;
        }
        let selected = !chosen.is_empty() || on;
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
                .when(!from.is_empty(), |d| {
                    d.child(icon("whisper", rgb(p().info), 18.)).child(
                        div().text_color(rgb(p().info)).truncate().child(trf!("{names} whispers to you", names = from.join(", "))),
                    )
                })
                .children(whisper.map(|t| {
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(icon("whisper", rgb(if on { p().accent } else { p().muted }), 18.))
                        .child(div().min_w_0().truncate().child(t))
                }))
                .when(selected, |d| {
                    d.child(chip("whisper-on", if on { tr!("Whispering on") } else { tr!("Whispering off") }, on).flex_none().on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.core.audio.shared.whisper_on.store(!on, Relaxed);
                            cx.notify();
                        },
                    )))
                    .child(self.round_with("whisper-clear", "x", 26., p().muted, hover(), p().over).flex_none().on_click(cx.listener(
                        |this, _, _, cx| {
                            let shared = &this.core.audio.shared;
                            shared.whisper_on.store(false, Relaxed);
                            *shared.whisper_to.lock().unwrap() = Default::default();
                            cx.notify();
                        },
                    )))
                })
                .when(active > 0, |d| {
                    d.child(chip("transfers", trf!("Files: {number}, {percent}%", number = active, percent), false).flex_none().on_click(cx.listener(
                        |this, _, w, cx| {
                            if let Some((channel, folder)) = this.files.last.clone() {
                                this.open_files(channel, folder, w, cx);
                            }
                        },
                    )))
                }),
        )
    }
}
