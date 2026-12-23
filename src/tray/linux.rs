//! The tray icon on Linux (StatusNotifierItem) and desktop notifications.

use std::sync::{Arc, Mutex, Weak};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, StandardItem, SubMenu};
use ksni::MenuItem;

use super::{choose, menu, status, Item, Pick};
use crate::core::Core;
use crate::session::{RoomId, Ui};
use crate::ui::draw_icon;

struct Icon {
    core: Weak<Core>,
    colors: (u32, u32),
}

static TRAY: Mutex<Option<Handle<Icon>>> = Mutex::new(None);
static CORE: Mutex<Weak<Core>> = Mutex::new(Weak::new());

fn convert(items: Vec<Item>) -> Vec<MenuItem<Icon>> {
    items
        .into_iter()
        .map(|item| match item {
            Item::Line => MenuItem::Separator,
            Item::Sub { text, items } => SubMenu { label: text, submenu: convert(items), ..Default::default() }.into(),
            Item::Entry { text, pick, checked, enabled } => {
                let label = text.replace('\t', "   ").replace('_', "__");
                let run = move |t: &mut Icon| {
                    if let Some(core) = t.core.upgrade() {
                        choose(&core, pick);
                    }
                };
                match pick {
                    Pick::Act(_) => {
                        CheckmarkItem { label, checked, enabled, activate: Box::new(run), ..Default::default() }.into()
                    }
                    _ => StandardItem { label, enabled, activate: Box::new(run), ..Default::default() }.into(),
                }
            }
        })
        .collect()
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "talkwisp".into()
    }

    fn title(&self) -> String {
        "Talkwisp".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        [22, 32, 48]
            .map(|size| {
                let mut data = draw_icon(size, self.colors.0, self.colors.1);
                // BGRA to ARGB in network order.
                data.chunks_exact_mut(4).for_each(|p| p.reverse());
                ksni::Icon { width: size as i32, height: size as i32, data }
            })
            .into()
    }

    fn activate(&mut self, _: i32, _: i32) {
        if let Some(core) = self.core.upgrade() {
            core.notify(Ui::Toggle);
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        self.core.upgrade().map(|core| convert(menu(&status(&core, None)))).unwrap_or_default()
    }
}

pub fn start(core: &Arc<Core>, _: isize) {
    *CORE.lock().unwrap() = Arc::downgrade(core);
    let icon = Icon { core: Arc::downgrade(core), colors: (0x16211f, 0x5fe0b5) };
    // The desktop may be slow to answer or have no tray at all.
    std::thread::spawn(move || match icon.spawn() {
        Ok(handle) => *TRAY.lock().unwrap() = Some(handle),
        Err(error) => tracing::warn!(%error, "There is no system tray"),
    });
}

fn update(change: impl FnOnce(&mut Icon) + Send + 'static) {
    std::thread::spawn(move || {
        let handle = TRAY.lock().unwrap().clone();
        if let Some(h) = handle {
            h.update(change);
        }
    });
}

pub fn recolor(tile: u32, bars: u32) {
    // The first call comes while the icon is still being registered.
    std::thread::spawn(move || {
        for _ in 0..20 {
            if TRAY.lock().unwrap().is_some() {
                return update(move |t| t.colors = (tile, bars));
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    });
}

/// The menu is built ahead of time, so it has to follow changes of the state.
pub fn refresh() {
    update(|_| {});
}

pub fn poke(room: RoomId, from: &str, text: &str) {
    let title = trf!("{name} pokes you", name = from);
    let text = if text.is_empty() { tr!("Click to reply").to_string() } else { text.replace('<', "&lt;") };
    std::thread::spawn(move || {
        let shown = notify_rust::Notification::new()
            .appname("Talkwisp")
            .icon("talkwisp")
            .summary(&title)
            .body(&text)
            .action("default", tr!("Show"))
            .show();
        match shown {
            Ok(n) => n.wait_for_action(|action| {
                let core = CORE.lock().unwrap().upgrade();
                if let (true, Some(core)) = (action == "default", core) {
                    core.notify(Ui::Show);
                    core.notify(Ui::OpenRoom(room));
                }
            }),
            Err(error) => tracing::warn!(%error, "The notification could not be shown"),
        }
    });
}

pub fn stop() {
    if let Some(h) = TRAY.lock().unwrap().take() {
        h.shutdown();
    }
}
