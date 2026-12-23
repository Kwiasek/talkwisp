//! Short animations. They stop when the system or the user turns animations off.

use std::time::Duration;

use gpui::prelude::*;
use gpui::{div, ease_out_quint, px, rgb, Animation, AnimationExt, App, Div, ElementId, Styled};

use super::look::{p, r};

/// How long something takes to appear.
pub const APPEAR: Duration = Duration::from_millis(220);

/// Whether the system asks programs not to animate.
fn system_off() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
        let mut on = 1i32;
        // SAFETY: the call writes one BOOL into a variable that lives through it.
        let ok = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut on).cast(), 0) };
        ok != 0 && on == 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub fn set(on: bool, cx: &mut App) {
    cx.set_reduce_motion(!on || system_off());
}

/// Fades an element in while it slides up into place. The element must be positioned relatively.
pub fn appear<E: IntoElement + Styled + 'static>(id: impl Into<ElementId>, distance: f32, element: E) -> impl IntoElement {
    element.with_animation(id, Animation::new(APPEAR).with_easing(ease_out_quint()), move |e, t| {
        e.opacity(t).top(px(distance * (1. - t)))
    })
}

/// A ring that spreads from the picture of a talking person.
pub fn ring(id: impl Into<ElementId>, size: f32) -> impl IntoElement {
    div().absolute().border_2().border_color(rgb(p().accent)).with_animation(
        id,
        Animation::new(Duration::from_millis(1400)).repeat().with_max_fps(24.),
        move |d, t| {
            let spread = 9. * t;
            d.inset(px(-spread)).rounded(r(size * 0.34 + spread)).opacity(0.7 * (1. - t))
        },
    )
}

/// The bars of the logo, moving like a voice while `busy`.
pub fn bars(busy: bool) -> impl IntoElement {
    let bar = |h: f32| div().w(px(3.)).h(px(h)).rounded_full().bg(rgb(p().accent));
    let row = || div().h(px(18.)).flex().items_center().gap(px(3.));
    let heights = [8., 15., 10.];
    if !busy {
        return row().children(heights.map(bar)).into_any_element();
    }
    row()
        .with_animation("bars", Animation::new(Duration::from_millis(1100)).repeat().with_max_fps(30.), move |d: Div, t| {
            let height = |i: usize| 6. + 10. * (0.5 + 0.5 * ((t + i as f32 * 0.22) * std::f32::consts::TAU).sin());
            d.children([0, 1, 2].map(|i| bar(height(i))))
        })
        .into_any_element()
}
