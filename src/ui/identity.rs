//! The identity: who we are for the servers.

use gpui::PathPromptOptions;

use super::panels::{button, column, row, title};
use super::*;

impl Talkwisp {
    pub(super) fn open_identity(&mut self, cx: &mut Cx) {
        self.close_modal(cx);
        self.load_identity(cx);
        self.modal = Modal::Identity;
        cx.notify();
    }

    fn load_identity(&mut self, cx: &mut Cx) {
        self.own_identity = match self.core.identity_state() {
            Ok(s) => Some(s),
            Err(e) => {
                self.toast(format!("{e:#}"), cx);
                None
            }
        };
    }

    fn import_identity(&mut self, cx: &mut Cx) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr!("Import from TeamSpeak…").into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                let result = this.core.import_identity(&path);
                this.identity_changed(result, cx);
            });
        })
        .detach();
    }

    fn identity_changed(&mut self, result: anyhow::Result<()>, cx: &mut Cx) {
        match result {
            Ok(()) => self.toast(tr!("Identity changed. It will be used the next time you connect.").into(), cx),
            Err(e) => self.toast(format!("{e:#}"), cx),
        }
        self.load_identity(cx);
        cx.notify();
    }

    pub(super) fn identity_view(&self, cx: &mut Cx) -> AnyElement {
        let note = |t: &'static str| div().text_size(px(13.)).text_color(rgb(p().muted)).child(text::selectable(t, t));
        let (uid, previous) = self.own_identity.clone().unwrap_or_default();
        column()
            .child(title(tr!("Identity").to_string()))
            .child(note(tr!("Servers recognise you by it and tie your groups and permissions to it.")))
            .child(div().px_3().py(px(8.)).rounded(r(10.)).bg(p().inset).text_size(px(13.)).child(text::selectable("own-uid", uid)))
            .child(note(tr!("To keep your groups from TeamSpeak, open Tools → Identities there, right-click your identity, export it to a file and import that file here.")))
            .child(note(tr!("Your current identity is kept, so you can go back to it. Do not give the file to anyone: whoever has it can pretend to be you.")))
            .child(
                row()
                    .gap_2()
                    .child(button("import-identity", tr!("Import from TeamSpeak…"), false).on_click(cx.listener(|this, _, _, cx| this.import_identity(cx))))
                    .when(previous, |d| {
                        d.child(button("restore-identity", tr!("Restore the previous one"), false).on_click(cx.listener(|this, _, _, cx| {
                            let result = this.core.restore_identity();
                            this.identity_changed(result, cx);
                        })))
                    }),
            )
            .child(primary("close-identity", tr!("Done")).on_click(cx.listener(|this, _, _, cx| this.close_modal(cx))))
            .into_any_element()
    }
}
