//! A small window above the game that shows who is talking. Clicks go through it.
//!
//! It is an ordinary window: nothing is put into the game, so a game that takes the whole
//! screen for itself hides it.

use gpui::{Bounds, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions};

use super::*;
use crate::settings::Corner;

const WIDTH: f32 = 260.;
const HEIGHT: f32 = 420.;
/// More people than this would cover too much of the game.
const MOST: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Row {
    pub name: String,
    pub talking: bool,
    pub whispering: bool,
    pub muted: bool,
}

pub(super) struct Overlay {
    rows: Vec<Row>,
    more: usize,
    corner: Corner,
}

/// Who is shown: the talking people first, so that they are never the ones cut off.
pub(super) fn rows(snap: &Snapshot, talking: &HashSet<u16>, whispering: &[u16], everybody: bool) -> Vec<Row> {
    let here = snap.clients.iter().find(|c| c.id == snap.own).map(|c| c.channel);
    let mut rows: Vec<_> = snap
        .clients
        .iter()
        .map(|c| (c, talking.contains(&c.id), whispering.contains(&c.id)))
        .filter(|(c, talks, whispers)| *talks || *whispers || (everybody && Some(c.channel) == here))
        .map(|(c, talks, whispers)| Row { name: c.name.clone(), talking: talks || whispers, whispering: whispers, muted: c.mic_muted || c.deaf })
        .collect();
    rows.sort_by_key(|r| !r.talking);
    rows
}

impl Render for Overlay {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (right, bottom) = (self.corner.right(), self.corner.bottom());
        let tile = || div().max_w_full().flex().items_center().gap_2().px(px(10.)).py(px(4.)).rounded(px(12.)).bg(rgba(0x000000a6));
        div()
            .size_full()
            .p(px(14.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .font_family(FONT)
            .text_size(px(14.))
            .text_color(rgb(0xffffff))
            .when(right, |d| d.items_end())
            .when(!right, |d| d.items_start())
            .when(bottom, |d| d.justify_end())
            .children(self.rows.iter().map(|r| {
                let dot = if r.whispering { 0x74b4ff } else if r.talking { 0x7ee6c8 } else { 0x8a9096 };
                tile()
                    .when(!r.talking, |d| d.opacity(0.7))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(rgb(dot)))
                    .child(div().min_w_0().truncate().child(r.name.clone()))
                    .when(r.muted, |d| d.child(icon("hush", rgb(0xff8f8f), 14.)))
            }))
            .when(self.more > 0, |d| d.child(tile().opacity(0.7).child(format!("+{}", self.more))))
    }
}

/// The window and what it currently shows.
#[derive(Default)]
pub(super) struct Shown {
    window: Option<WindowHandle<Overlay>>,
    /// The window is being opened, which the library does in the background.
    opening: bool,
    rows: Vec<Row>,
    more: usize,
    corner: Corner,
    main: isize,
}

impl Shown {
    fn push(&mut self, cx: &mut App) {
        let Some(w) = self.window else { return };
        let Self { rows, more, corner, main, .. } = &*self;
        let show = !rows.is_empty();
        let alive = w.update(cx, |o, window, cx| {
            if show && (o.rows != *rows || o.more != *more || o.corner != *corner) {
                (o.rows, o.more, o.corner) = (rows.clone(), *more, *corner);
                cx.notify();
            }
            look::handle(window)
        });
        let Ok(hwnd) = alive else {
            self.window = None;
            return;
        };
        // The library misses changes of the size made while it is busy, as it is now.
        let (corner, main) = (*corner, *main);
        cx.spawn(async move |_| {
            // Going to a display with another scale also changes the size, hence twice.
            place(hwnd, corner, main, show);
            place(hwnd, corner, main, show);
        })
        .detach();
    }

    pub fn close(&mut self, cx: &mut App) {
        self.rows.clear();
        if let Some(w) = self.window.take() {
            let _ = w.update(cx, |_, window, _| window.remove_window());
        }
    }
}

/// Puts the window in the corner of the display with the game, or hides it.
#[cfg(windows)]
fn place(hwnd: isize, corner: Corner, main: isize, show: bool) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    let hwnd = hwnd as *mut core::ffi::c_void;
    if hwnd.is_null() {
        return;
    }
    // SAFETY: the calls only write into the local variables given to them, and fail when the
    // window is already closed.
    unsafe {
        if !show {
            ShowWindow(hwnd, SW_HIDE);
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let through = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize;
        if style & through != through {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | through);
            // A layered window stays invisible until it gets its opacity.
            SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
            // The system would draw a shadow around the whole window, also where it is empty.
            for (what, value) in [(DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED), (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND)] {
                DwmSetWindowAttribute(hwnd, what as u32, (&raw const value).cast(), size_of_val(&value) as u32);
            }
        }
        // The game may have moved to another display. Trial copies stay on the display of their main window.
        let game = if cfg!(feature = "demo") { main as _ } else { GetForegroundWindow() };
        let monitor = MonitorFromWindow(game, MONITOR_DEFAULTTOPRIMARY);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let (mut dpi, mut dpi_y) = (96, 96);
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let scale = dpi as f32 / 96.;
        let (w, h) = ((WIDTH * scale) as i32, (HEIGHT * scale) as i32);
        let area = info.rcMonitor;
        let x = if corner.right() { area.right - w } else { area.left };
        let y = if corner.bottom() { area.bottom - h } else { area.top };
        let mut now: RECT = std::mem::zeroed();
        GetWindowRect(hwnd, &mut now);
        if (now.left, now.top, now.right, now.bottom) != (x, y, x + w, y + h) || IsWindowVisible(hwnd) == 0 {
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        }
    }
}

#[cfg(not(windows))]
fn place(_: isize, _: Corner, _: isize, _: bool) {}

impl Talkwisp {
    /// Shows, refreshes or hides the overlay after anything it depends on has changed.
    pub(super) fn sync_overlay(&mut self, window: &Window, cx: &mut Cx) {
        if !cfg!(windows) {
            return;
        }
        let s = self.core.overlay();
        if !s.on {
            return self.overlay.close(cx);
        }
        // The program's own window already shows who is talking.
        let rows = match &self.snap {
            Some(snap) if self.state == State::Online && !self.active => rows(snap, &self.talking, &self.whispering, s.everybody),
            _ => Vec::new(),
        };
        let shown = &mut self.overlay;
        shown.more = rows.len().saturating_sub(MOST);
        shown.rows = rows;
        shown.rows.truncate(MOST);
        shown.corner = s.corner;
        shown.main = look::handle(window);
        shown.push(cx);
        if shown.window.is_none() && !shown.opening && !shown.rows.is_empty() {
            self.open_overlay(cx);
        }
    }

    fn open_overlay(&mut self, cx: &mut Cx) {
        self.overlay.opening = true;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(gpui::point(px(0.), px(0.)), gpui::size(px(WIDTH), px(HEIGHT))))),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        let corner = self.overlay.corner;
        let opened = cx.open_window(options, move |_, cx| cx.new(|_| Overlay { rows: Vec::new(), more: 0, corner }));
        cx.spawn(async move |this, cx| {
            let window = match opened.await {
                Ok(w) => w,
                Err(error) => {
                    // `opening` stays set, so that it is not tried again with every word said.
                    return tracing::warn!(%error, "The overlay could not be opened");
                }
            };
            let kept = this.update(cx, |this, cx| {
                this.overlay.opening = false;
                this.overlay.window = Some(window);
                if this.core.overlay().on {
                    this.overlay.push(cx);
                } else {
                    this.overlay.close(cx);
                }
            });
            // The program's window was closed in the meantime.
            if kept.is_err() {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            }
        })
        .detach();
    }

    pub(super) fn overlay_settings(&self, cx: &mut Cx) -> Div {
        let s = self.core.overlay();
        let row = || div().flex().flex_wrap().gap_1();
        let change = |label: &'static str, on: bool, cx: &mut Cx, set: fn(&mut crate::settings::OverlaySettings)| {
            chip(label, label, on).on_click(cx.listener(move |this, _, window, cx| {
                this.core.update_settings(true, |s| set(&mut s.overlay));
                this.sync_overlay(window, cx);
                cx.notify();
            }))
        };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(row().child(change(tr!("Overlay on"), s.on, cx, |o| o.on = true)).child(change(tr!("Overlay off"), !s.on, cx, |o| o.on = false)))
            .when(s.on, |d| {
                d.child(
                    row()
                        .child(change(tr!("Only talking people"), !s.everybody, cx, |o| o.everybody = false))
                        .child(change(tr!("Everybody in the channel"), s.everybody, cx, |o| o.everybody = true)),
                )
                .child(
                    row()
                        .child(change(tr!("Top left"), s.corner == Corner::TopLeft, cx, |o| o.corner = Corner::TopLeft))
                        .child(change(tr!("Top right"), s.corner == Corner::TopRight, cx, |o| o.corner = Corner::TopRight))
                        .child(change(tr!("Bottom left"), s.corner == Corner::BottomLeft, cx, |o| o.corner = Corner::BottomLeft))
                        .child(change(tr!("Bottom right"), s.corner == Corner::BottomRight, cx, |o| o.corner = Corner::BottomRight)),
                )
            })
            .child(div().text_color(rgb(p().muted)).child(
                tr!("Shows who is talking above other windows while you use another program. In games choose the borderless or windowed mode."),
            ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn talking_people_come_first_and_others_only_from_the_same_channel() {
        let snap = crate::model::sample(&[(1, 0, "a"), (2, 0, "b")], &[(1, 1, "me"), (2, 1, "near"), (3, 2, "far"), (4, 2, "whisperer")]);
        let names = |everybody| rows(&snap, &HashSet::from([2]), &[4], everybody).into_iter().map(|r| r.name).collect::<Vec<_>>();
        assert_eq!(names(false), ["near", "whisperer"]);
        assert_eq!(names(true), ["near", "whisperer", "me"]);
    }
}
