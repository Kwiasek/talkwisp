//! Key state from the X server. On Wayland it only sees keys pressed in X11 windows,
//! because Wayland does not let programs watch the keyboard.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::xproto::ConnectionExt;
use x11rb::rust_connection::RustConnection;

/// Windows key code, X11 key symbol and name.
const KEYS: [(u16, u32, &str); 50] = [
    (0x08, 0xff08, "Backspace"), (0x09, 0xff09, "Tab"), (0x0d, 0xff0d, "Enter"), (0x13, 0xff13, "Pause"),
    (0x14, 0xffe5, "Caps Lock"), (0x1b, 0xff1b, "Esc"), (0x20, 0x20, "Space"), (0x21, 0xff55, "Page Up"),
    (0x22, 0xff56, "Page Down"), (0x23, 0xff57, "End"), (0x24, 0xff50, "Home"), (0x25, 0xff51, "Left"),
    (0x26, 0xff52, "Up"), (0x27, 0xff53, "Right"), (0x28, 0xff54, "Down"), (0x2c, 0xff61, "Print Screen"),
    (0x2d, 0xff63, "Insert"), (0x2e, 0xffff, "Delete"), (0x5b, 0xffeb, "Left Super"), (0x5c, 0xffec, "Right Super"),
    (0x6a, 0xffaa, "Num *"), (0x6b, 0xffab, "Num +"), (0x6d, 0xffad, "Num -"), (0x6f, 0xffaf, "Num /"),
    (0x90, 0xff7f, "Num Lock"), (0x91, 0xff14, "Scroll Lock"), (0xa0, 0xffe1, "Left Shift"),
    (0xa1, 0xffe2, "Right Shift"), (0xa2, 0xffe3, "Left Ctrl"), (0xa3, 0xffe4, "Right Ctrl"),
    (0xa4, 0xffe9, "Left Alt"), (0xa5, 0xffea, "Right Alt"), (0xba, 0x3b, ";"), (0xbb, 0x3d, "="),
    (0xbc, 0x2c, ","), (0xbd, 0x2d, "-"), (0xbe, 0x2e, "."), (0xbf, 0x2f, "/"), (0xc0, 0x60, "`"),
    (0xdb, 0x5b, "["), (0xdc, 0x5c, "\\"), (0xdd, 0x5d, "]"), (0xde, 0x27, "'"),
    (0xad, 0x1008ff12, "Mute"), (0xae, 0x1008ff11, "Volume Down"), (0xaf, 0x1008ff13, "Volume Up"),
    (0xb0, 0x1008ff17, "Next Track"), (0xb1, 0x1008ff16, "Previous Track"), (0xb2, 0x1008ff15, "Stop"),
    (0xb3, 0x1008ff14, "Play/Pause"),
];

/// The key symbol on the unshifted level turned into a Windows key code.
fn to_vk(sym: u32) -> Option<u16> {
    match sym {
        0x61..=0x7a => Some((sym - 0x20) as u16),
        0x30..=0x39 => Some(sym as u16),
        0xffbe..=0xffd5 => Some((sym - 0xffbe + 0x70) as u16),
        // The numeric keypad with Num Lock off and on.
        0xffb0..=0xffb9 => Some((sym - 0xffb0 + 0x60) as u16),
        0xff9e => Some(0x60),
        0xff9c => Some(0x61),
        0xff99 => Some(0x62),
        0xff9b => Some(0x63),
        0xff96 => Some(0x64),
        0xff9d => Some(0x65),
        0xff98 => Some(0x66),
        0xff95 => Some(0x67),
        0xff97 => Some(0x68),
        0xff9a => Some(0x69),
        // Right Alt is AltGr on many layouts.
        0xfe03 => Some(0xa5),
        _ => KEYS.iter().find(|k| k.1 == sym).map(|k| k.0),
    }
}

struct Keyboard {
    x: RustConnection,
    root: u32,
    codes: Vec<(u8, u16)>,
    down: Vec<u16>,
    read: Option<Instant>,
}

impl Keyboard {
    fn open() -> Option<Self> {
        let (x, screen) = x11rb::connect(None).ok()?;
        let root = x.setup().roots.get(screen)?.root;
        let (min, max) = (x.setup().min_keycode, x.setup().max_keycode);
        let map = x.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let codes = map
            .keysyms
            .chunks(map.keysyms_per_keycode.max(1) as usize)
            .enumerate()
            .filter_map(|(i, syms)| Some((min + i as u8, to_vk(*syms.first()?)?)))
            .collect();
        Some(Self { x, root, codes, down: Vec::new(), read: None })
    }

    fn refresh(&mut self) -> Option<()> {
        // One poll asks about many keys, so the answer is shared for a moment.
        if self.read.is_some_and(|t| t.elapsed() < Duration::from_millis(4)) {
            return Some(());
        }
        let keys = self.x.query_keymap().ok()?.reply().ok()?.keys;
        let pointer = self.x.query_pointer(self.root).ok()?.reply().ok()?;
        self.down.clear();
        for &(code, vk) in &self.codes {
            if keys[code as usize / 8] & (1 << (code % 8)) != 0 {
                self.down.push(vk);
                // Windows also reports the modifier without its side.
                match vk {
                    0xa0 | 0xa1 => self.down.push(0x10),
                    0xa2 | 0xa3 => self.down.push(0x11),
                    0xa4 | 0xa5 => self.down.push(0x12),
                    _ => {}
                }
            }
        }
        if u16::from(pointer.mask) & 0x200 != 0 {
            self.down.push(4);
        }
        self.read = Some(Instant::now());
        Some(())
    }
}

thread_local!(static KEYBOARD: RefCell<Option<Keyboard>> = RefCell::new(Keyboard::open()));

pub fn key_down(vk: u16) -> bool {
    KEYBOARD.with_borrow_mut(|k| {
        let Some(keyboard) = k else { return false };
        if keyboard.refresh().is_none() {
            // The X server is gone.
            *k = None;
            return false;
        }
        keyboard.down.contains(&vk)
    })
}

pub fn key_name(vk: u16) -> Option<String> {
    match vk {
        0x30..=0x39 | 0x41..=0x5a => Some((vk as u8 as char).to_string()),
        0x60..=0x69 => Some(format!("Num {}", vk - 0x60)),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6f)),
        _ => KEYS.iter().find(|k| k.0 == vk).map(|k| k.2.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_become_named_keys() {
        for (sym, name) in [(0x61, "A"), (0x39, "9"), (0xffbe, "F1"), (0xffe4, "Right Ctrl"), (0xff9c, "Num 1")] {
            assert_eq!(key_name(to_vk(sym).unwrap()).as_deref(), Some(name));
        }
        assert_eq!(to_vk(0x1), None);
    }
}
