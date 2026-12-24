//! Themes: a palette computed from the background and accent, and a window icon to match.

use std::cell::Cell;

use gpui::{
    linear_color_stop, linear_gradient, px, rgb, rgba, App, BoxShadow, Hsla, Pixels, Rgba, Styled, Window, WindowAppearance,
};
use gpui_component::{Theme, ThemeMode};
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    #[default]
    System,
    Light,
    Dark,
    Green,
    Blue,
    Violet,
    LegacyLight,
    LegacyDark,
    Custom,
}

impl Look {
    pub const ALL: [(Self, &'static str); 9] = [
        (Self::System, key!("System")),
        (Self::Light, key!("Light")),
        (Self::Dark, key!("Dark")),
        (Self::Green, key!("Green")),
        (Self::Blue, key!("Blue")),
        (Self::Violet, key!("Violet")),
        (Self::LegacyLight, key!("Legacy light")),
        (Self::LegacyDark, key!("Legacy dark")),
        (Self::Custom, key!("Custom")),
    ];

    pub fn palette(self, s: &Settings, desktop: Desktop) -> Palette {
        match self {
            Self::System => match desktop.colors {
                Some((background, accent)) => Palette::new(background, accent, false),
                None if desktop.dark => Self::Dark.palette(s, desktop),
                None => Self::Light.palette(s, desktop),
            },
            Self::Light => Palette::new(0xeef3f2, 0x0f8f74, false),
            Self::Dark => Palette::new(0x16181b, 0x7ee6c8, false),
            Self::Green => Palette::new(0x0b1a18, 0x7ee6c8, false),
            Self::Blue => Palette::new(0x0b1526, 0x74b4ff, false),
            Self::Violet => Palette::new(0x170f26, 0xc0a0ff, false),
            Self::LegacyLight => Palette::new(0xe9ebee, 0x2b6cb0, true),
            Self::LegacyDark => Palette::new(0x26282c, 0x6ba3e0, true),
            Self::Custom => Palette::new(s.background, s.accent, false),
        }
    }
}

/// What the desktop asks for: dark or light, and on Omarchy the colors of its theme.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Desktop {
    pub dark: bool,
    /// Background and accent.
    pub colors: Option<(u32, u32)>,
}

/// `u32` colors are 0xRRGGBB, `Rgba` ones have transparency.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// Classic look: no glow, transparency or large rounding.
    pub flat: bool,
    pub top: u32,
    pub bottom: u32,
    /// Dialogs and menus.
    pub solid: u32,
    pub popup: u32,
    pub ink: u32,
    pub muted: u32,
    pub faint: u32,
    pub accent: u32,
    pub accent_over: u32,
    pub on_accent: u32,
    /// The accent used for text, always readable.
    pub link: u32,
    pub danger: u32,
    pub warn: u32,
    pub info: u32,
    pub danger_over: u32,
    pub toast: u32,
    pub glow: [(u32, f32); 3],
    /// Glass panels: the upper and lower end of the fill, the bright rim and the shadow below.
    pub glass: Rgba,
    pub glass_low: Rgba,
    pub rim: Rgba,
    pub shade: Rgba,
    pub line: Rgba,
    pub hover: Rgba,
    pub over: Rgba,
    pub inset: Rgba,
}

fn channels(c: u32) -> [f32; 3] {
    [c >> 16, c >> 8, c].map(|v| (v & 255) as f32)
}

pub fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (channels(a), channels(b));
    (0..3).fold(0, |c, i| (c << 8) | (a[i] + (b[i] - a[i]) * t).round() as u32)
}

fn luminance(c: u32) -> f32 {
    let [r, g, b] = channels(c).map(|v| {
        let v = v / 255.;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Moves a color towards `to` until it is readable on every background.
fn legible(color: u32, to: u32, on: &[u32], min: f32) -> u32 {
    (0..=20)
        .map(|i| mix(color, to, i as f32 / 20.))
        .find(|c| on.iter().all(|b| contrast(*c, *b) >= min))
        .unwrap_or(to)
}

/// What a transparent color looks like over an opaque one.
fn over(below: u32, c: Rgba) -> u32 {
    mix(below, hex(Rgba { a: 1., ..c }.into()), c.a)
}

fn alpha(c: u32, a: u32) -> Rgba {
    rgba(c << 8 | a)
}

impl Palette {
    pub fn new(background: u32, accent: u32, flat: bool) -> Self {
        let dark = contrast(0xffffff, background) >= contrast(0, background);
        let (front, back) = if dark { (0xffffff, 0) } else { (0, 0xffffff) };
        // No text is clear on a background of medium brightness.
        let top = legible(background, back, &[front], 11.);
        let tint = mix(top, accent, 0.06);
        let (bottom, solid, popup) = match (dark, flat) {
            (_, true) => (top, mix(top, 0xffffff, if dark { 0.05 } else { 0.7 }), mix(top, 0xffffff, if dark { 0.09 } else { 0.9 })),
            (true, _) => (mix(top, 0, 0.5), mix(tint, 0xffffff, 0.03), mix(tint, 0xffffff, 0.06)),
            (false, _) => (mix(top, accent, 0.05), mix(top, 0xffffff, 0.6), mix(top, 0xffffff, 0.85)),
        };
        let accent = legible(accent, front, &[top, solid], 3.);
        // The selection is the hardest background for accent-colored text.
        let chosen = mix(solid, accent, 0.14);
        let chosen_top = mix(mix(top, front, 0.08), accent, 0.14);
        let (glass, glass_low) = match (dark, flat) {
            (_, true) => (rgb(solid), rgb(solid)),
            (true, _) => (alpha(mix(accent, 0xffffff, 0.7), 0x1e), alpha(mix(accent, 0xffffff, 0.7), 0x0c)),
            (false, _) => (rgba(0xffffffb8), rgba(0xffffff8c)),
        };
        // Patches of color show through the glass, so they are only as strong as the text on them allows.
        let glow = match (dark, flat) {
            (_, true) => [(0, 0.); 3],
            (true, _) => [(mix(accent, 0, 0.45), 0.9), (mix(mix(accent, 0xff4a70, 0.75), 0, 0.45), 0.75), (mix(mix(accent, 0x3a50ff, 0.75), 0, 0.3), 0.85)],
            (false, _) => [(accent, 0.34), (mix(accent, 0xff7a60, 0.7), 0.24), (mix(accent, 0x6a7cff, 0.7), 0.26)],
        }
        .map(|(c, a)| {
            let strength = (0..=20).map(|i| a * (1. - i as f32 / 20.)).find(|a| contrast(front, over(mix(top, c, *a), glass)) >= if dark { 7.5 } else { 9. });
            (c, strength.unwrap_or(0.))
        });
        let lit = glow.map(|(c, a)| over(mix(top, c, a), glass));
        let on = [top, bottom, solid, popup, mix(solid, front, 0.08), chosen, chosen_top, lit[0], lit[1], lit[2]];
        // A bright accent also lightens the dialogs, so the background moves further if needed.
        if top != back && on.iter().any(|b| contrast(front, *b) < 7.) {
            let further = mix(top, back, 0.2);
            return Self::new(if further == top { back } else { further }, accent, flat);
        }
        let text = |c, min| legible(c, front, &on, min);
        // Black or white always gives at least 4.5; the others only look nicer.
        let on_accent = [0x0a1412, 0xffffff, 0].into_iter().find(|c| contrast(*c, accent) >= 4.5).unwrap_or(0);
        let danger = text(if dark { 0xff8f78 } else { 0xb8321e }, 4.5);
        Self {
            dark,
            flat,
            top,
            bottom,
            solid,
            popup,
            ink: text(mix(front, accent, 0.08), 7.),
            muted: text(mix(front, top, 0.38), 4.5),
            faint: mix(front, top, 0.65),
            accent,
            accent_over: mix(accent, if on_accent == 0xffffff { 0 } else { 0xffffff }, 0.2),
            on_accent,
            link: text(accent, 4.5),
            danger,
            warn: text(if dark { 0xf0cf8e } else { 0x8a5a00 }, 4.5),
            info: text(if dark { 0x8fb8ff } else { 0x2a5db0 }, 4.5),
            danger_over: if dark { 0xc8432f } else { 0xf2a899 },
            toast: mix(solid, danger, 0.16),
            glow,
            glass,
            glass_low,
            rim: rgba(if dark { 0xffffff66 } else { 0xffffffff }),
            shade: alpha(if dark { 0 } else { mix(accent, 0, 0.7) }, if dark { 0x52 } else { 0x26 }),
            line: alpha(front, if flat { 0x30 } else { 0x20 }),
            hover: alpha(front, if dark { 0x1c } else { 0x12 }),
            over: alpha(front, if dark { 0x33 } else { 0x20 }),
            inset: rgba(if dark { 0x00000040 } else { 0x0000000d }),
        }
    }

    pub fn soft(&self) -> Rgba {
        alpha(self.accent, 0x24)
    }

    pub fn danger_soft(&self, a: u32) -> Rgba {
        alpha(self.danger, a)
    }
}

thread_local! {
    static NOW: Cell<Option<Palette>> = const { Cell::new(None) };
    static OMARCHY: Cell<Option<(u32, u32)>> = const { Cell::new(None) };
}

/// The current palette. The whole interface runs on one thread.
pub fn p() -> Palette {
    NOW.get().unwrap_or_else(|| Look::Green.palette(&Settings::default(), Desktop::default()))
}

/// Corner rounding.
pub fn r(size: f32) -> Pixels {
    px(if p().flat { size.min(3.) } else { size })
}

fn shadow(y: f32, blur: f32, spread: f32, color: Rgba) -> BoxShadow {
    BoxShadow::new(px(0.), px(y), color.into()).blur_radius(px(blur)).spread_radius(px(spread))
}

fn faded(c: Rgba, by: f32) -> Rgba {
    Rgba { a: c.a * by, ..c }
}

/// The light on the edges of glass: bright above, weaker below, and a soft shine inside.
fn edges(size: f32) -> Vec<BoxShadow> {
    let rim = p().rim;
    vec![
        shadow(1., 0.5, 0., rim).inset(),
        shadow(-1., 0.5, 0., faded(rim, 0.35)).inset(),
        shadow(0., size, 0., faded(rim, if p().dark { 0.14 } else { 0.5 })).inset(),
    ]
}

/// Makes an element a sheet of glass lying above the background.
pub fn glass<E: Styled>(e: E, rounding: f32) -> E {
    let c = p();
    let e = e.border_1().border_color(c.line).rounded(r(rounding));
    if c.flat {
        return e.bg(c.glass);
    }
    // Small sheets lie closer to the background.
    let mut shadows = vec![if rounding > 24. { shadow(10., 28., -6., c.shade) } else { shadow(4., 12., -3., c.shade) }];
    shadows.extend(edges(16.));
    e.bg(linear_gradient(180., linear_color_stop(c.glass, 0.), linear_color_stop(c.glass_low, 1.))).shadow(shadows)
}

/// How much of a dialog's own color covers what is below. The content there is faded to `BEHIND`,
/// so mostly the background's colors show through and not its text.
pub const DIALOG: f32 = 0.66;
pub const BEHIND: f32 = 0.15;
/// Menus and messages lie on content that is not faded.
pub const POPUP: f32 = 0.86;

/// Glass for dialogs, menus and messages, `cover` says how much it hides what is below.
pub fn sheet<E: Styled>(e: E, rounding: f32, color: u32, cover: f32) -> E {
    let c = p();
    let e = e.border_1().border_color(c.line).rounded(r(rounding));
    if c.flat {
        return e.bg(rgb(color));
    }
    let mut shadows = vec![shadow(18., 50., -4., Rgba { a: (c.shade.a * 1.6).min(1.), ..c.shade })];
    shadows.extend(edges(30.));
    let (upper, lower) = (mix(color, 0xffffff, if c.dark { 0.05 } else { 0.4 }), color);
    let fill = |color, a| Rgba { a, ..rgb(color) };
    e.bg(linear_gradient(180., linear_color_stop(fill(upper, cover), 0.), linear_color_stop(fill(lower, cover), 1.))).shadow(shadows)
}

/// A drop of glass: buttons and switches.
pub fn drop<E: Styled>(e: E) -> E {
    if p().flat { e } else { e.shadow(edges(8.)) }
}

pub fn desktop(window: &Window) -> Desktop {
    Desktop {
        dark: matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
        colors: OMARCHY.get(),
    }
}

/// Reads the colors of Omarchy's theme again; true if they changed.
pub fn refresh_desktop() -> bool {
    let colors = omarchy_colors();
    OMARCHY.replace(colors) != colors
}

/// Background and accent of the theme Omarchy applied last, none without Omarchy.
fn omarchy_colors() -> Option<(u32, u32)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let home = std::env::var_os("HOME")?;
    let path = std::path::Path::new(&home).join(".local/state/omarchy/current/theme/colors.toml");
    theme_colors(&std::fs::read_to_string(path).ok()?)
}

/// `background` and `accent` of a colors.toml, written `key = "#rrggbb"`, quoted or bare, with or without a comment.
fn theme_colors(text: &str) -> Option<(u32, u32)> {
    let color = |key: &str| {
        text.lines().find_map(|line| {
            let (k, v) = line.split_once('=')?;
            let v = v.trim().trim_start_matches(['"', '\'']).strip_prefix('#')?;
            let (hex, rest) = v.split_at_checked(6)?;
            let ends = rest.is_empty() || rest.starts_with(['"', '\'', ' ', '\t', '#']);
            if k.trim() != key || !ends || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            u32::from_str_radix(hex, 16).ok()
        })
    };
    Some((color("background")?, color("accent")?))
}

/// Sets the palette everywhere, including the library's fields and sliders.
pub fn apply(s: &Settings, window: &mut Window, cx: &mut App) {
    let c = s.look.palette(s, desktop(window));
    NOW.set(Some(c));
    Theme::change(if c.dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    Theme::update(cx, |t| {
        t.radius = r(14.);
        t.colors.background = rgb(c.bottom).into();
        t.colors.foreground = rgb(c.ink).into();
        t.colors.muted_foreground = rgb(c.muted).into();
        t.colors.primary = rgb(c.accent).into();
        t.colors.primary_foreground = rgb(c.on_accent).into();
        t.colors.popover = rgb(c.popup).into();
        t.colors.popover_foreground = rgb(c.ink).into();
        t.colors.ring = rgb(c.accent).into();
        t.colors.caret = rgb(c.accent).into();
        t.colors.input = c.line.into();
        t.colors.border = c.line.into();
        t.colors.selection = alpha(c.accent, 0x55).into();
        t.colors.slider_bar = rgb(c.accent).into();
        t.colors.slider_thumb = rgb(if c.dark { c.ink } else { 0xffffff }).into();
    });
    window.refresh();
}

pub fn hex(c: Hsla) -> u32 {
    let c = Rgba::from(c);
    [c.r, c.g, c.b].iter().fold(0, |n, v| n << 8 | (v.clamp(0., 1.) * 255.).round() as u32)
}

/// The program's mark as BGRA pixels from the top left corner.
pub fn draw_icon(size: u32, tile: u32, bars: u32) -> Vec<u8> {
    let k = 256. / size as f32;
    // How much of a pixel a rounded rectangle covers.
    let cover = |x: f32, y: f32, [x0, y0, x1, y1]: [f32; 4], r: f32| {
        let dx = (x0 + r - x).max(x - x1 + r).max(0.);
        let dy = (y0 + r - y).max(y - y1 + r).max(0.);
        (0.5 - (dx.hypot(dy) - r) / k).clamp(0., 1.)
    };
    const BARS: [[f32; 4]; 5] =
        [[51., 94., 70., 163.], [85., 64., 104., 193.], [119., 44., 138., 213.], [153., 77., 172., 180.], [187., 101., 206., 156.]];
    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for i in 0..size * size {
        let (x, y) = (((i % size) as f32 + 0.5) * k, ((i / size) as f32 + 0.5) * k);
        let bar = BARS.iter().map(|b| cover(x, y, *b, 9.5)).fold(0., f32::max);
        let c = mix(tile, bars, bar);
        let a = (cover(x, y, [8., 8., 248., 248.], 56.) * 255.).round() as u8;
        out.extend([c as u8, (c >> 8) as u8, (c >> 16) as u8, a]);
    }
    out
}

/// Pixels as an icon image: bitmap header, pixels from the bottom up and an empty mask.
#[cfg(windows)]
fn icon_image(size: u32, tile: u32, bars: u32) -> Vec<u8> {
    let mut dib = Vec::new();
    for v in [40, size, size * 2, 32 << 16 | 1, 0, 0, 0, 0, 0, 0] {
        dib.extend(v.to_le_bytes());
    }
    for row in draw_icon(size, tile, bars).chunks((size * 4) as usize).rev() {
        dib.extend(row);
    }
    dib.resize(dib.len() + (size.div_ceil(32) * 4 * size) as usize, 0);
    dib
}

/// The content of an .ico file.
#[cfg(windows)]
fn icon_file(tile: u32, bars: u32) -> Vec<u8> {
    let sizes = [16u32, 20, 24, 32, 40, 48, 64];
    let images = sizes.map(|s| icon_image(s, tile, bars));
    let mut out = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut at = 6 + 16 * sizes.len();
    for (size, image) in sizes.iter().zip(&images) {
        out.extend([*size as u8, *size as u8, 0, 0, 1, 0, 32, 0]);
        out.extend((image.len() as u32).to_le_bytes());
        out.extend((at as u32).to_le_bytes());
        at += image.len();
    }
    out.extend(images.concat());
    out
}

/// Creates a Windows icon; returns its handle or 0.
#[cfg(windows)]
pub fn make_icon(size: u32, tile: u32, bars: u32) -> isize {
    use windows_sys::Win32::UI::WindowsAndMessaging::CreateIconFromResourceEx;
    let dib = icon_image(size, tile, bars);
    // SAFETY: the buffer has exactly the given length and lives through the call.
    unsafe { CreateIconFromResourceEx(dib.as_ptr(), dib.len() as u32, 1, 0x30000, size as i32, size as i32, 0) as isize }
}

/// Icon of the window and taskbar. Handles are freed once the window surely no longer uses them.
#[derive(Default)]
pub struct WindowIcon {
    colors: Option<(u32, u32)>,
    #[cfg(windows)]
    handles: std::collections::VecDeque<[isize; 2]>,
}

/// Windows handle of the window, or 0.
#[cfg(not(windows))]
pub fn handle(_: &Window) -> isize {
    0
}

/// Windows handle of the window, or 0.
#[cfg(windows)]
pub fn handle(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}

impl WindowIcon {
    pub fn update(&mut self, window: &Window, data: &std::path::Path) {
        let c = p();
        let colors = (if c.dark { mix(c.top, 0xffffff, 0.04) } else { c.solid }, c.accent);
        if self.colors == Some(colors) {
            return;
        }
        self.colors = Some(colors);
        crate::tray::recolor(colors.0, colors.1);
        #[cfg(windows)]
        self.set(window, data, colors);
        #[cfg(not(windows))]
        let _ = (window, data);
    }

    #[cfg(windows)]
    fn set(&mut self, window: &Window, data: &std::path::Path, colors: (u32, u32)) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;

        let hwnd = handle(window);
        if hwnd == 0 {
            return;
        }
        let name = format!("{:06x}-{:06x}.ico", colors.0, colors.1);
        if let Err(error) = crate::taskbar::set_icon(hwnd, &data.join("icons"), &name, &icon_file(colors.0, colors.1)) {
            tracing::warn!(%error, "The taskbar icon could not be changed");
        }
        let scale = window.scale_factor();
        let icons = [16., 32.].map(|size| make_icon((size * scale) as u32, colors.0, colors.1));
        if icons.contains(&0) {
            tracing::warn!("The window icon could not be changed");
            return;
        }
        for (kind, icon) in [ICON_SMALL, ICON_BIG].into_iter().zip(icons) {
            // SAFETY: the window is alive because we hold a reference, and the icon is valid.
            unsafe { PostMessageW(hwnd as _, WM_SETICON, kind as usize, icon) };
        }
        self.handles.push_back(icons);
        if self.handles.len() > 3 {
            for icon in self.handles.pop_front().into_iter().flatten() {
                // SAFETY: at least two newer icons have already replaced this one.
                unsafe { DestroyIcon(icon as _) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, c: Palette) {
        let chosen = mix(c.solid, c.accent, 0.14);
        let lit = c.glow.map(|(color, a)| over(mix(c.top, color, a), c.glass));
        for on in [c.top, c.bottom, c.solid, c.popup, chosen, lit[0], lit[1], lit[2]] {
            assert!(contrast(c.ink, on) >= 7., "{name}: tekst {:06x} na {on:06x}", c.ink);
            for color in [c.muted, c.link, c.danger, c.warn, c.info] {
                assert!(contrast(color, on) >= 4.5, "{name}: {color:06x} na {on:06x}");
            }
        }
        if !c.flat {
            // Text of the content below shows through dialogs and menus.
            let front = if c.dark { 0xffffff } else { 0 };
            for below in [c.top, c.bottom, lit[0], lit[1], lit[2]] {
                let dialog = mix(mix(below, front, BEHIND), c.solid, DIALOG);
                let menu = mix(mix(below, front, 1.), c.popup, POPUP);
                assert!(contrast(c.ink, dialog) >= 6. && contrast(c.muted, dialog) >= 3.5, "{name}: okno {dialog:06x}");
                assert!(contrast(c.ink, menu) >= 5. && contrast(c.danger, menu) >= 3., "{name}: menu {menu:06x}");
            }
        }
        assert!(contrast(c.on_accent, c.accent) >= 4.5, "{name}: przycisk {:06x}", c.accent);
        assert!(contrast(c.ink, c.toast) >= 4.5, "{name}: komunikat");
    }

    #[test]
    fn every_theme_is_readable() {
        let mut s = Settings::default();
        for (look, name) in Look::ALL {
            check(name, look.palette(&s, Desktop { dark: true, colors: None }));
            check(name, look.palette(&s, Desktop { dark: false, colors: None }));
        }
        // Custom colors can be anything, even identical or garish.
        let step = |i: u32| [0u32, 0x55, 0x80, 0xaa, 0xff][i as usize % 5];
        let all: Vec<u32> = (0..125).map(|i| step(i / 25) << 16 | step(i / 5) << 8 | step(i)).collect();
        for &background in &all {
            for &accent in &all {
                (s.background, s.accent) = (background, accent);
                check(&format!("{background:06x}/{accent:06x}"), Look::Custom.palette(&s, Desktop::default()));
            }
        }
    }

    #[test]
    fn omarchy_colors_are_read() {
        let text = "mode = \"dark\"\naccent = \"#5e83ad\" # blue\nbackground = #010911\ndark_background = \"#01070d\"\n";
        assert_eq!(theme_colors(text), Some((0x010911, 0x5e83ad)));
        assert_eq!(theme_colors("accent = \"#5e83ad\"\nbackground = \"#0109\"\n"), None);
        assert_eq!(theme_colors("accent = '#5e83ad'\n background='#ffffff'"), Some((0xffffff, 0x5e83ad)));
        let s = Settings::default();
        let desktop = Desktop { dark: false, colors: Some((0x010911, 0x5e83ad)) };
        assert!(Look::System.palette(&s, desktop).dark);
    }

    #[test]
    fn icon_has_tile_bars_and_clear_corners() {
        let px = draw_icon(32, 0x102030, 0xffffff);
        let at = |x: usize, y: usize| &px[(y * 32 + x) * 4..][..4];
        assert_eq!(at(0, 0)[3], 0);
        assert_eq!(at(16, 16), [255, 255, 255, 255]);
        assert_eq!(at(4, 16), [0x30, 0x20, 0x10, 255]);
    }

    #[test]
    fn colors_survive_the_picker() {
        for c in [0x7ee6c8, 0x000000, 0xffffff, 0x123456, 0xff0080] {
            assert_eq!(hex(rgb(c).into()), c);
        }
    }
}
