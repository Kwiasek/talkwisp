//! The notification area icon on Windows.
//!
//! It has its own thread and hidden window, so an open menu does not stop the interface.

use std::cell::OnceCell;
use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, Weak};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{choose, menu, status, Item, Pick};
use crate::core::Core;
use crate::session::{RoomId, Ui};
use crate::ui::make_icon;

const MOUSE: u32 = WM_APP + 1;
const COLORS: u32 = WM_APP + 2;
const POKE: u32 = WM_APP + 3;

struct Poke {
    /// The conversation to open after a click; a poke also flashes the taskbar button.
    room: Option<RoomId>,
    title: String,
    text: String,
}

/// The last poke; kept until the notification is clicked.
static LAST_POKE: Mutex<Option<Poke>> = Mutex::new(None);

/// Hidden window of the icon; 0 when there is no icon.
static TRAY: AtomicIsize = AtomicIsize::new(0);

struct Ctx {
    core: Weak<Core>,
    main: isize,
    /// Explorer's message that the taskbar was created again.
    restarted: u32,
    icon: AtomicIsize,
}

thread_local!(static CTX: OnceCell<Ctx> = const { OnceCell::new() });

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// An item's number is its place in `picks` plus 1; 0 means nothing was chosen.
unsafe fn build(items: &[Item], picks: &mut Vec<Pick>) -> HMENU {
    unsafe {
        let m = CreatePopupMenu();
        for item in items {
            match item {
                Item::Line => AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null()),
                Item::Entry { text, pick, checked, enabled } => {
                    picks.push(*pick);
                    let flags = MF_STRING
                        | if *checked { MF_CHECKED } else { 0 }
                        | if *enabled { 0 } else { MF_GRAYED };
                    AppendMenuW(m, flags, picks.len(), wide(text).as_ptr())
                }
                Item::Sub { text, items } => {
                    let sub = build(items, picks);
                    AppendMenuW(m, MF_POPUP, sub as usize, wide(text).as_ptr())
                }
            };
        }
        m
    }
}

fn shown(main: HWND) -> bool {
    // SAFETY: the functions also accept a handle of a window that is gone.
    unsafe { IsWindowVisible(main) != 0 && IsIconic(main) == 0 }
}

fn show(main: HWND) {
    // SAFETY: as above. The Async version does not wait for the interface thread.
    unsafe {
        ShowWindowAsync(main, if IsIconic(main) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(main);
    }
}

fn toggle(main: HWND) {
    if shown(main) {
        // SAFETY: as above.
        unsafe { ShowWindowAsync(main, SW_HIDE) };
    } else {
        show(main);
    }
}

fn open_menu(tray: HWND, core: &Arc<Core>, main: HWND) {
    let mut picks = Vec::new();
    // SAFETY: the menu lives until DestroyMenu, which also removes submenus.
    let chosen = unsafe {
        let m = build(&menu(&status(core, Some(shown(main)))), &mut picks);
        SetMenuDefaultItem(m, 1, 0);
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        // Without this the menu would not close after a click elsewhere.
        SetForegroundWindow(tray);
        let id = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, 0, tray, std::ptr::null());
        PostMessageW(tray, WM_NULL, 0, 0);
        DestroyMenu(m);
        id as usize
    };
    match chosen.checked_sub(1).and_then(|i| picks.get(i)) {
        Some(Pick::Toggle) => toggle(main),
        Some(Pick::Show) => show(main),
        Some(pick) => {
            if let Pick::Server(_) = pick {
                // The window shows the progress or the reason of a failure.
                show(main);
            }
            choose(core, *pick);
        }
        None => {}
    }
}

/// Copies text into a structure field, cut at whole characters and leaving a zero at the end.
fn fill(to: &mut [u16], text: &str) {
    let mut at = 0;
    for c in text.chars() {
        if at + c.len_utf16() >= to.len() {
            break;
        }
        at += c.encode_utf16(&mut to[at..]).len();
    }
}

fn announce(tray: HWND, main: HWND) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: tray,
        uID: 1,
        uFlags: NIF_INFO,
        // Talkwisp plays its own poke sound.
        dwInfoFlags: NIIF_USER | NIIF_NOSOUND,
        ..Default::default()
    };
    let mut urgent = false;
    if let Some(p) = &*LAST_POKE.lock().unwrap() {
        urgent = p.room.is_some();
        fill(&mut data.szInfoTitle, &p.title);
        fill(&mut data.szInfo, if p.text.is_empty() { tr!("Click to reply") } else { &p.text });
    }
    let flash = FLASHWINFO {
        cbSize: size_of::<FLASHWINFO>() as u32,
        hwnd: main,
        dwFlags: FLASHW_ALL | FLASHW_TIMERNOFG,
        uCount: 0,
        dwTimeout: 0,
    };
    // SAFETY: both structures are complete and live through the calls.
    unsafe {
        let shown = Shell_NotifyIconW(NIM_MODIFY, &data) != 0;
        if urgent {
            FlashWindowEx(&flash);
        }
        tracing::debug!(shown, "Poke notification");
    }
}

/// Lets the menu look dark when the system does.
fn allow_dark_menu() {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    // SAFETY: function 135 (SetPreferredAppMode) is undocumented, but since Windows 10 1903 it has
    // had a fixed shape; it is not called on older systems, which did not accept these values.
    unsafe {
        let lib = LoadLibraryW(wide("uxtheme.dll").as_ptr());
        if lib.is_null() {
            return;
        }
        // Number 132 (ShouldAppsUseDarkMode) exists in the same versions.
        if let (Some(_), Some(set)) = (GetProcAddress(lib, 132 as _), GetProcAddress(lib, 135 as _)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            set(1);
        }
    }
}

fn notify(tray: HWND, what: u32, icon: isize) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: tray,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: MOUSE,
        hIcon: icon as _,
        ..Default::default()
    };
    fill(&mut data.szTip, "Talkwisp");
    // SAFETY: the structure is complete and lives through the call.
    unsafe { Shell_NotifyIconW(what, &data) != 0 }
}

fn put(tray: HWND, icon: isize) {
    if !notify(tray, NIM_MODIFY, icon) && !notify(tray, NIM_ADD, icon) {
        tracing::warn!("The tray icon could not be added");
    }
}

unsafe extern "system" fn on_message(tray: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = CTX.with(|c| {
        let Some(c) = c.get() else { return false };
        match msg {
            MOUSE => match (l as u32, c.core.upgrade()) {
                (WM_LBUTTONUP, _) => toggle(c.main as _),
                (NIN_BALLOONUSERCLICK, Some(core)) => {
                    show(c.main as _);
                    if let Some(p) = LAST_POKE.lock().unwrap().take() {
                        p.room.into_iter().for_each(|r| core.notify(Ui::OpenRoom(r)));
                    }
                }
                (WM_RBUTTONUP, Some(core)) => open_menu(tray, &core, c.main as _),
                _ => {}
            },
            POKE => announce(tray, c.main as _),
            COLORS => {
                // SAFETY: the function has no preconditions.
                let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
                let icon = make_icon(size, w as u32, l as u32);
                if icon != 0 {
                    put(tray, icon);
                    let old = c.icon.swap(icon, Relaxed);
                    // SAFETY: the taskbar already has the new icon.
                    unsafe { DestroyIcon(old as _) };
                }
            }
            WM_DESTROY => {
                TRAY.store(0, Relaxed);
                notify(tray, NIM_DELETE, 0);
                // SAFETY: ends this thread's loop.
                unsafe { PostQuitMessage(0) };
            }
            _ if msg == c.restarted => put(tray, c.icon.load(Relaxed)),
            _ => return false,
        }
        true
    });
    // SAFETY: we pass on what we received.
    if handled { 0 } else { unsafe { DefWindowProcW(tray, msg, w, l) } }
}

pub fn start(core: &Arc<Core>, main: isize) {
    let core = Arc::downgrade(core);
    let (tx, rx) = std::sync::mpsc::channel();
    let run = move || {
        allow_dark_menu();
        let class = wide("TalkwispTray");
        // SAFETY: the class and window belong to this thread, whose loop lives as long as the window.
        unsafe {
            let restarted = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            CTX.with(|c| c.set(Ctx { core, main, restarted, icon: AtomicIsize::new(0) }).ok());
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(on_message), lpszClassName: class.as_ptr(), ..Default::default() });
            let none = std::ptr::null_mut();
            let tray = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, none, none, none, std::ptr::null());
            TRAY.store(tray as isize, Relaxed);
            let _ = tx.send(());
            if tray.is_null() {
                return tracing::warn!("The tray icon window could not be created");
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, none, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    };
    if std::thread::Builder::new().name("tray".into()).spawn(run).is_ok() {
        let _ = rx.recv();
    }
}

/// Draws the icon in the given colors; the first call also shows it.
pub fn recolor(tile: u32, bars: u32) {
    let tray = TRAY.load(Relaxed);
    if tray != 0 {
        // SAFETY: the window lives as long as its handle is stored.
        unsafe { PostMessageW(tray as _, COLORS, tile as usize, bars as isize) };
    }
}

/// A Windows notification. With a conversation to open, the taskbar button also flashes until the
/// window is in front again.
pub fn tell(room: Option<RoomId>, title: String, text: &str) {
    *LAST_POKE.lock().unwrap() = Some(Poke { room, title, text: text.into() });
    let tray = TRAY.load(Relaxed);
    if tray != 0 {
        // SAFETY: as above.
        unsafe { PostMessageW(tray as _, POKE, 0, 0) };
    }
}

/// The menu is built when it opens, so there is nothing to refresh.
pub fn refresh() {}

/// Removes the icon. Otherwise it would stay until the mouse moves over it.
pub fn stop() {
    let tray = TRAY.load(Relaxed);
    if tray != 0 {
        // SAFETY: as above.
        unsafe { SendMessageW(tray as _, WM_CLOSE, 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_is_cut_between_characters() {
        let mut to = [9u16, 0, 0, 0];
        fill(&mut to, "ab😀");
        assert_eq!(to, ['a' as u16, 'b' as u16, 0, 0]);
    }
}
