#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// First, because the other modules use its macros.
#[macro_use]
mod i18n;

mod admin;
mod audio;
mod bans;
mod core;
#[cfg(feature = "demo")]
mod demo;
mod voice;
mod autostart;
mod find;
mod history;
mod rights;
mod share;
mod transfers;
mod hotkeys;
mod identity;
mod model;
mod notices;
mod perms;
mod pictures;
mod richtext;
mod secret;
mod session;
mod settings;
mod sounds;
mod status;
#[cfg(windows)]
mod taskbar;
mod tray;
mod ui;
mod update;

use std::borrow::Cow;
use std::sync::Arc;

use futures::channel::mpsc;
use gpui::{
    px, size, App, AppContext, TaskExt, AssetSource, Bounds, QuitMode, SharedString, WindowBounds,
    WindowDecorations, WindowOptions,
};
use gpui_component::{Root, TitleBar};

struct Assets;

macro_rules! icons {
    ($($name:literal),*) => {
        fn icon(path: &str) -> Option<&'static [u8]> {
            match path {
                $($name => Some(include_bytes!(concat!("../icons/ui/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}
icons!("mic", "ear", "moon", "leave", "gear", "lock", "send", "vol", "x", "min", "max", "info", "crown", "shield",
    "wrench", "voice", "star", "plus", "door", "ban", "full", "whisper", "file", "folder", "screen", "expand", "hush", "pen", "heart", "search");

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> anyhow::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

#[cfg(not(windows))]
fn window_icon() -> Option<Arc<image::RgbaImage>> {
    let mut pixels = ui::draw_icon(64, 0x16211f, 0x5fe0b5);
    pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
    image::RgbaImage::from_raw(64, 64, pixels).map(Arc::new)
}

/// Writes warnings and crashes to `talkwisp.log` next to the settings.
/// With `RUST_LOG` set they go to the terminal instead.
fn start_log() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env();
    let file = filter.is_err().then(|| core::data_dir().and_then(|dir| open_log(&dir)).ok()).flatten();
    let log = tracing_subscriber::fmt().with_env_filter(filter.unwrap_or_else(|_| "warn,talkwisp=info".into()));
    match file {
        Some(file) => log.with_ansi(false).with_writer(std::sync::Mutex::new(file)).init(),
        None => log.init(),
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("{info}");
        usual(info);
    }));
    tracing::info!("Talkwisp {} started", env!("CARGO_PKG_VERSION"));
}

fn open_log(dir: &std::path::Path) -> anyhow::Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("talkwisp.log");
    if path.metadata().is_ok_and(|m| m.len() > 512 << 10) {
        std::fs::rename(&path, dir.join("talkwisp.old.log"))?;
    }
    Ok(std::fs::OpenOptions::new().create(true).append(true).open(path)?)
}

fn main() {
    start_log();
    let (tx, rx) = mpsc::unbounded();
    let core = core::Core::new(Arc::new(move |event| {
        let _ = tx.unbounded_send(event);
    }))
    .expect("cannot start the program");

    let closing = core.clone();
    gpui_platform::application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            // Trial copies keep out of the way: on another display, without taking the focus.
            let demo = cfg!(feature = "demo");
            let main = cx.primary_display().map(|d| d.id());
            let display = cx.displays().iter().map(|d| d.id()).find(|d| demo && Some(*d) != main);
            let bounds = Bounds::centered(display, size(px(1180.), px(760.)), cx);
            let mut titlebar = TitleBar::title_bar_options();
            titlebar.title = Some("Talkwisp".into());
            let background = std::env::args().any(|a| a == autostart::BACKGROUND);
            let options = WindowOptions {
                display_id: display,
                focus: !demo && !background,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(860.), px(580.))),
                titlebar: Some(titlebar),
                app_id: Some("talkwisp".into()),
                window_decorations: Some(WindowDecorations::Server),
                #[cfg(not(windows))]
                icon: window_icon(),
                ..Default::default()
            };
            cx.open_window(options, move |window, cx| {
                if background {
                    window.minimize_window();
                }
                let view = cx.new(|cx| ui::Talkwisp::new(core, rx, window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            })
            .detach_and_log_err(cx);
            if !demo && !background {
                cx.activate(true);
            }
        });
    tray::stop();
    // The window is gone; the process stays a moment to say goodbye to the server and play the sound.
    #[cfg(feature = "demo")]
    {
        closing.audio.effect(sounds::Sound::Disconnected);
        let t = std::time::Instant::now();
        closing.audio.drain();
        println!("SOUND {} ms", t.elapsed().as_millis());
    }
    closing.shutdown();
}
