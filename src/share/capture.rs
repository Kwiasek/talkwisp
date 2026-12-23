//! Pictures of a screen or a window, taken by Windows itself.

use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Result};
use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
use windows_capture::frame::Frame;
use windows_capture::graphics_capture_api::InternalCaptureControl;
use windows_capture::monitor::Monitor;
use windows_capture::settings::{
    ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
    SecondaryWindowSettings, Settings,
};
use windows_capture::window::Window;

use super::{Item, Source};

/// Screens first, then windows that have a title. Talkwisp's own window is left out.
pub fn list() -> Vec<Item> {
    let screens = Monitor::enumerate().unwrap_or_default().into_iter().enumerate().map(|(i, m)| {
        let size = m.width().and_then(|w| m.height().map(|h| format!("{w}×{h}"))).unwrap_or_default();
        Item { source: Source::Screen(i + 1), name: size, process: None }
    });
    let windows = Window::enumerate().unwrap_or_default().into_iter().filter_map(|w| {
        let name = w.title().ok().filter(|t| !t.trim().is_empty())?;
        let process = w.process_id().ok().filter(|p| *p != std::process::id())?;
        Some(Item { source: Source::Window(w.as_raw_hwnd() as isize), name, process: Some(process) })
    });
    screens.chain(windows).collect()
}

/// The newest picture in BGRA. Older ones that nobody took are dropped.
#[derive(Default)]
struct Slot {
    data: Vec<u8>,
    size: (u32, u32),
    fresh: bool,
    closed: bool,
}

type Shared = Arc<(Mutex<Slot>, Condvar)>;

struct Handler(Shared);

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Shared;
    type Error = anyhow::Error;

    fn new(ctx: Context<Shared>) -> Result<Self> {
        Ok(Self(ctx.flags))
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _: InternalCaptureControl) -> Result<()> {
        let mut frame = frame.buffer().map_err(|e| anyhow!("{e}"))?;
        let (w, h, pitch) = (frame.width() as usize, frame.height() as usize, frame.row_pitch() as usize);
        let raw = frame.as_raw_buffer();
        let mut slot = self.0 .0.lock().unwrap();
        slot.data.resize(w * h * 4, 0);
        for (to, from) in slot.data.chunks_exact_mut(w * 4).zip(raw.chunks(pitch)) {
            to.copy_from_slice(&from[..w * 4]);
        }
        slot.size = (w as u32, h as u32);
        slot.fresh = true;
        self.0 .1.notify_one();
        Ok(())
    }

    fn on_closed(&mut self) -> Result<()> {
        self.0 .0.lock().unwrap().closed = true;
        self.0 .1.notify_one();
        Ok(())
    }
}

pub struct Capture {
    shared: Shared,
    control: Option<CaptureControl<Handler, anyhow::Error>>,
}

pub enum Next {
    Picture(u32, u32),
    /// Nothing changed on the screen.
    Same,
    Closed,
}

impl Capture {
    pub fn start(source: Source, fps: u32) -> Result<Self> {
        let shared = Shared::default();
        let interval = MinimumUpdateIntervalSettings::Custom(Duration::from_millis(900 / fps as u64));
        let control = match source {
            Source::Screen(i) => {
                let m = Monitor::from_index(i).map_err(|e| anyhow!("{e}"))?;
                Self::run(m, interval, shared.clone())?
            }
            Source::Window(h) => {
                let w = Window::from_raw_hwnd(h as _);
                if !w.is_valid() {
                    return Err(anyhow!(tr!("This window is already closed")));
                }
                Self::run(w, interval, shared.clone())?
            }
        };
        Ok(Self { shared, control: Some(control) })
    }

    fn run<T>(item: T, interval: MinimumUpdateIntervalSettings, shared: Shared) -> Result<CaptureControl<Handler, anyhow::Error>>
    where
        T: TryInto<windows_capture::settings::GraphicsCaptureItemType> + Send + 'static,
    {
        let settings = Settings::new(
            item,
            CursorCaptureSettings::WithCursor,
            DrawBorderSettings::Default,
            SecondaryWindowSettings::Default,
            interval,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            shared,
        );
        Handler::start_free_threaded(settings).map_err(|e| anyhow!("{e}"))
    }

    /// Waits for a change and copies the picture to `to`.
    pub fn next(&self, to: &mut Vec<u8>, limit: Duration) -> Next {
        let guard = self.shared.0.lock().unwrap();
        let (mut slot, _) = self.shared.1.wait_timeout_while(guard, limit, |s| !s.fresh && !s.closed).unwrap();
        if slot.closed {
            return Next::Closed;
        }
        if !slot.fresh {
            return Next::Same;
        }
        slot.fresh = false;
        std::mem::swap(to, &mut slot.data);
        Next::Picture(slot.size.0, slot.size.1)
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(c) = self.control.take() {
            let _ = c.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore]
    fn real_screen() {
        let items = list();
        println!("{} screens and windows", items.len());
        assert!(items.iter().any(|i| matches!(i.source, Source::Screen(_))));
        let c = Capture::start(Source::Screen(1), 30).unwrap();
        let mut data = Vec::new();
        match c.next(&mut data, Duration::from_secs(3)) {
            Next::Picture(w, h) => {
                println!("{w}x{h}");
                assert_eq!(data.len(), (w * h * 4) as usize);
            }
            _ => panic!("no picture"),
        }
    }
}
