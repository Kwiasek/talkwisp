//! A slider with a white pill that turns into a drop of glass while it is held.

use gpui_base::{spring, Slider as Base, SliderIndicator, SliderThumb, SliderTrack, Spring};
use gpui_component::slider::{Slider as Plain, SliderState};

use super::look::{mix, p};
use super::*;

/// Size of the pill at rest and while held.
const REST: (f32, f32) = (26., 17.);
const HELD: (f32, f32) = (36., 25.);

#[derive(IntoElement)]
pub(super) struct GlassSlider(Entity<SliderState>);

/// The classic themes keep the plain slider.
pub(super) fn slider(state: &Entity<SliderState>) -> AnyElement {
    if p().flat { Plain::new(state).into_any_element() } else { GlassSlider(state.clone()).into_any_element() }
}

/// Width and height of the pill: `held` goes from 0 to 1, `speed` narrows it on the move.
fn size_of(held: f32, speed: f32) -> (f32, f32) {
    let between = |a: f32, b: f32| a + (b - a) * held;
    let squeeze = speed.abs().min(1.) * held.clamp(0., 1.);
    (between(REST.0, HELD.0) * (1. - 0.14 * squeeze), between(REST.1, HELD.1) * (1. + 0.08 * squeeze))
}

impl RenderOnce for GlassSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = &self.0;
        let length = f32::from(state.read(cx).bounds().size.width);
        let id = state.entity_id();
        let at = state.read(cx).percentage().end;
        let pressed = window.use_keyed_state(("glass-held", id), cx, |_, _| false);
        let focus = window.use_keyed_state(("glass-focus", id), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let keyboard = focus.is_focused(window) && window.last_input_was_keyboard();

        let target = if *pressed.read(cx) { 1. } else { 0. };
        // Grows quickly and swings a little past its size, like something soft.
        let held = spring((("glass-grow", id), "held"), target, Spring::new(Duration::from_millis(260)).with_damping(0.72), window, cx);
        let follower = spring((("glass-grow", id), "follow"), at, Spring::new(Duration::from_millis(180)), window, cx);
        let (w, h) = size_of(held, (at - follower) * 7.);
        let glass = held.clamp(0., 1.);
        let hold = |on: bool| {
            let pressed = pressed.clone();
            move |cx: &mut App| {
                pressed.update(cx, |v, cx| {
                    if *v != on {
                        *v = on;
                        cx.notify();
                    }
                })
            }
        };
        let (down, up, out) = (hold(true), hold(false), hold(false));

        let c = p();
        let white = |a: f32| Hsla::from(rgb(0xffffff)).opacity(a);
        let black = |a: f32| Hsla::from(rgb(0x000000)).opacity(a);
        let edge = |x: f32, y: f32, blur: f32, color: Hsla| BoxShadow::new(px(x), px(y), color).blur_radius(px(blur)).inset();
        let layer = || div().absolute().inset_0().rounded_full();
        let (tint_top, tint_bottom) = if c.dark { (black(0.3), white(0.2)) } else { (white(0.5), black(0.03)) };
        let drop = layer()
            .opacity(glass)
            .bg(linear_gradient(180., linear_color_stop(tint_top, 0.), linear_color_stop(tint_bottom, 1.)))
            .border_1()
            .border_color(if c.dark { white(0.16) } else { black(0.18) })
            .shadow(vec![
                // Light gathers at the lower left edge, slightly cold; the upper one is warm.
                edge(1., -1.5, 1.5, Hsla::from(rgb(0xdcecff)).opacity(1.)),
                edge(1.2, 1., 1.5, Hsla::from(rgb(0xffb596)).opacity(0.4)),
                edge(-1., -1., 3., white(0.22)),
            ])
            // The filled part again, because the tint above it would make it dull.
            .child({
                let filled = (length * at).min(w / 2.);
                div().absolute().left(px(w / 2. - filled - 1.)).w(px(filled)).top(px(h / 2. - 3.5)).h(px(5.)).rounded_r_full().bg(rgb(c.accent))
            });
        let pill = layer().opacity(1. - glass).bg(rgb(if c.dark { mix(0xffffff, c.accent, 0.04) } else { 0xffffff })).when(!c.dark, |d| d.border_1().border_color(black(0.12)));
        let thumb = SliderThumb::new(state)
            .absolute()
            .left(relative(at))
            .ml(px(-w / 2.))
            .top(px(2.5 - h / 2.))
            .w(px(w))
            .h(px(h))
            .rounded_full()
            .shadow(vec![BoxShadow::new(px(0.), px(2.), black(if c.dark { 0.28 } else { 0.28 - 0.2 * glass })).blur_radius(px(6.))])
            .child(drop)
            .child(pill)
            .when(keyboard, |d| d.child(div().absolute().inset(px(-3.)).rounded_full().border_2().border_color(rgb(c.accent))));

        div()
            .id(("glass-slider", id))
            .w_full()
            .capture_any_mouse_down(move |e, _, cx| {
                if e.button == MouseButton::Left {
                    down(cx)
                }
            })
            .capture_any_mouse_up(move |_, _, cx| up(cx))
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| out(cx))
            .child(
                Base::new(state).track_focus(&focus.tab_stop(true)).flex().items_center().w_full().child(
                    // The padding keeps the pill inside at both ends.
                    SliderTrack::new(state).flex().items_center().w_full().h_6().px(px(REST.0 / 2.)).child(
                        SliderIndicator::new(state)
                            .relative()
                            .w_full()
                            .h(px(5.))
                            .rounded_full()
                            .bg(c.over)
                            .child(div().absolute().left_0().top_0().h_full().w(relative(at)).rounded_full().bg(rgb(c.accent)))
                            .child(thumb),
                    ),
                ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pill_grows_when_held_and_narrows_on_the_move() {
        assert_eq!(size_of(0., 1.), REST);
        assert_eq!(size_of(1., 0.), HELD);
        let (w, h) = size_of(1., -50.);
        assert!(w < HELD.0 && w > REST.0 && h > HELD.1 && h < 28.);
    }
}
