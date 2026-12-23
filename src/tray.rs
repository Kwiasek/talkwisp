//! The tray icon: its menu, shared by all systems.

#[cfg(windows)]
#[path = "tray/windows.rs"]
mod imp;
#[cfg(not(windows))]
#[path = "tray/linux.rs"]
mod imp;

pub use imp::*;

use std::sync::Arc;

use crate::core::Core;
use crate::hotkeys::Action;
use crate::session::{Cmd, Ui};

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Toggle,
    Show,
    Server(usize),
    Disconnect,
    Act(Action),
    Exit,
}

#[derive(Debug, PartialEq)]
enum Item {
    Line,
    Entry { text: String, pick: Pick, checked: bool, enabled: bool },
    Sub { text: String, items: Vec<Item> },
}

struct Status {
    visible: Option<bool>,
    connected: bool,
    muted: bool,
    deaf: bool,
    away: bool,
    servers: Vec<String>,
    keys: [Option<String>; 3],
}

fn menu(s: &Status) -> Vec<Item> {
    let entry = |text: &str, pick| Item::Entry { text: text.into(), pick, checked: false, enabled: true };
    let mut out = vec![entry(
        match s.visible {
            Some(true) => tr!("Hide"),
            Some(false) => tr!("Show"),
            None => tr!("Show or hide"),
        },
        Pick::Toggle,
    ), Item::Line];
    if s.connected {
        out.push(entry(tr!("Disconnect"), Pick::Disconnect));
    } else if s.servers.is_empty() {
        out.push(entry(tr!("Connect…"), Pick::Show));
    } else {
        let mut items: Vec<_> =
            s.servers.iter().enumerate().map(|(i, n)| entry(&escape(n), Pick::Server(i))).collect();
        items.extend([Item::Line, entry(tr!("Other server…"), Pick::Show)]);
        out.push(Item::Sub { text: tr!("Connect").into(), items });
    }
    out.push(Item::Line);
    let switches = [(Action::Mute, s.muted), (Action::Deafen, s.deaf), (Action::Away, s.away)];
    for ((action, checked), key) in switches.into_iter().zip(&s.keys) {
        let key = key.as_ref().map(|k| format!("\t{k}")).unwrap_or_default();
        out.push(Item::Entry {
            text: format!("{}{key}", action.label()),
            pick: Pick::Act(action),
            checked,
            // The status exists only on a server.
            enabled: s.connected || action != Action::Away,
        });
    }
    out.extend([Item::Line, entry(tr!("Exit"), Pick::Exit)]);
    out
}

/// In Windows menus & underlines the next letter.
fn escape(name: &str) -> String {
    if cfg!(windows) { name.replace('&', "&&") } else { name.into() }
}

/// `visible` is `None` when the system cannot tell whether the window is shown.
fn status(core: &Core, visible: Option<bool>) -> Status {
    let s = core.settings();
    Status {
        visible,
        connected: core.connected(),
        muted: core.muted(),
        deaf: core.deaf(),
        away: core.away(),
        servers: s.bookmarks.iter().take(6).map(|b| b.name.clone()).collect(),
        keys: [Action::Mute, Action::Deafen, Action::Away]
            .map(|a| s.hotkeys.get(a).as_ref().map(|k| k.label.clone())),
    }
}

fn choose(core: &Arc<Core>, pick: Pick) {
    match pick {
        Pick::Toggle => core.notify(Ui::Toggle),
        Pick::Show => core.notify(Ui::Show),
        Pick::Server(i) => {
            if let Some(b) = core.settings().bookmarks.get(i) {
                if cfg!(not(windows)) {
                    core.notify(Ui::Show);
                }
                core.notify(Ui::Connect(b.address.clone()));
            }
        }
        Pick::Disconnect => core.send(Cmd::Disconnect),
        Pick::Act(a) => core.act(a),
        Pick::Exit => core.notify(Ui::Quit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(connected: bool, servers: &[&str]) -> Status {
        Status {
            visible: Some(true),
            connected,
            muted: true,
            deaf: false,
            away: false,
            servers: servers.iter().map(|s| s.to_string()).collect(),
            keys: [Some("Ctrl+M".into()), None, None],
        }
    }

    fn find(items: &[Item], wanted: Pick) -> Option<(String, bool, bool)> {
        items.iter().find_map(|i| match i {
            Item::Entry { text, pick, checked, enabled } if *pick == wanted => Some((text.clone(), *checked, *enabled)),
            Item::Sub { items, .. } => find(items, wanted),
            _ => None,
        })
    }

    #[test]
    fn menu_follows_the_state() {
        let on = menu(&status(true, &["A"]));
        assert_eq!(find(&on, Pick::Act(Action::Mute)), Some(("Mute microphone\tCtrl+M".into(), true, true)));
        assert!(find(&on, Pick::Disconnect).is_some() && find(&on, Pick::Server(0)).is_none());
        let off = menu(&status(false, &["Games & co"]));
        let name = if cfg!(windows) { "Games && co" } else { "Games & co" };
        assert_eq!(find(&off, Pick::Server(0)).unwrap().0, name);
        assert!(find(&off, Pick::Disconnect).is_none());
        assert!(!find(&off, Pick::Act(Action::Away)).unwrap().2);
        assert!(find(&menu(&status(false, &[])), Pick::Show).is_some());
    }
}
