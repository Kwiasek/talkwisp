//! Text that can be selected with the mouse, with links that open on a click.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    Bounds, CursorStyle, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId,
    MouseDownEvent, MouseUpEvent, Pixels, Point, StyledText, TextLayout,
};
use gpui_base::{TextSelection, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};

use super::*;

/// The library's `SelectableText` has no links, so this is its counterpart with them.
pub(super) struct Selectable {
    id: ElementId,
    text: SharedString,
    styled: StyledText,
    links: Rc<Vec<(Range<usize>, String)>>,
}

/// Kept between frames.
struct Kept {
    handle: TextSelectionHandle,
    /// The link under the mouse when the button went down.
    pressed: Rc<Cell<Option<usize>>>,
    _refresh: Subscription,
}

pub(super) fn selectable(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Selectable {
    let text = text.into();
    Selectable { id: id.into(), styled: StyledText::new(text.clone()), text, links: Rc::default() }
}

/// Text with clickable links.
pub(super) fn rich_text(id: impl Into<ElementId>, body: &Rich) -> Selectable {
    let link = HighlightStyle {
        color: Some(rgb(p().link).into()),
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(rgb(p().link).into()), wavy: false }),
        ..Default::default()
    };
    let mut text = selectable(id, body.text.clone());
    text.styled = text.styled.with_highlights(body.links.iter().map(|(r, _)| (r.clone(), link)));
    text.links = Rc::new(body.links.clone());
    text
}

fn link_at(links: &[(Range<usize>, String)], index: Option<usize>) -> Option<usize> {
    links.iter().position(|(r, _)| index.is_some_and(|i| r.contains(&i)))
}

fn link_under(links: &[(Range<usize>, String)], layout: &TextLayout, at: Point<Pixels>) -> Option<usize> {
    link_at(links, layout.index_for_position(at).ok())
}

/// The selected text of the window, if there is any.
pub(super) fn selected(window: &mut Window, cx: &mut App) -> Option<String> {
    Some(TextSelection::selected_text(window, cx)).filter(|t| !t.is_empty())
}

pub(super) fn copy(text: String, cx: &mut App) {
    if cfg!(feature = "demo") {
        println!("COPY {text:?}");
    } else {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}


impl Element for Selectable {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        self.styled.request_layout(id, inspector, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.styled.prepaint(id, inspector, bounds, &mut (), window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (handle, pressed) = window.with_element_state(id.expect("has an id"), |kept: Option<Kept>, window| {
            let kept = kept.unwrap_or_else(|| {
                let handle = TextSelectionHandle::new("", cx);
                let _refresh = handle.refresh_window_on_change(window, cx);
                Kept { handle, pressed: Rc::default(), _refresh }
            });
            ((kept.handle.clone(), kept.pressed.clone()), kept)
        });
        let layout = self.styled.layout().clone();
        let registration = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&handle, window, cx)
            .in_paint_order();
        handle.register(registration, window, cx);
        let marked = handle.update_runs(&[TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)], cx);
        let color = Hsla::from(rgb(p().accent)).opacity(0.35);
        for range in marked.ranges().iter().flatten() {
            let ends = (layout.position_for_index(range.start), layout.position_for_index(range.end));
            if let (Some(start), Some(end)) = ends {
                for part in marked_parts(start, end, bounds, layout.line_height()) {
                    window.paint_quad(gpui::fill(part, color));
                }
            }
        }
        self.styled.paint(id, inspector, bounds, &mut (), &mut (), window, cx);

        let over_link = hitbox.is_hovered(window) && link_under(&self.links, &layout, window.mouse_position()).is_some();
        window.set_cursor_style(if over_link { CursorStyle::PointingHand } else { CursorStyle::IBeam }, hitbox);
        if self.links.is_empty() {
            return;
        }
        window.on_mouse_event({
            let (links, layout, hitbox, pressed) = (self.links.clone(), layout.clone(), hitbox.clone(), pressed.clone());
            move |e: &MouseDownEvent, phase, window, _| {
                if phase.bubble() && e.button == MouseButton::Left {
                    pressed.set(link_under(&links, &layout, e.position).filter(|_| hitbox.is_hovered(window)));
                }
            }
        });
        window.on_mouse_event({
            let (links, layout, hitbox) = (self.links.clone(), layout.clone(), hitbox.clone());
            move |e: &MouseUpEvent, phase, window, cx| {
                if !phase.bubble() || e.button != MouseButton::Left {
                    return;
                }
                let Some(n) = pressed.take() else { return };
                // Dragging across a link selects it instead of opening it.
                let same = hitbox.is_hovered(window) && link_under(&links, &layout, e.position) == Some(n);
                if same && selected(window, cx).is_none() {
                    open_link(&links[n].1, cx);
                }
            }
        });
        // The cursor changes between the text and its links.
        window.on_mouse_event({
            let (links, hitbox) = (self.links.clone(), hitbox.clone());
            move |e: &gpui::MouseMoveEvent, phase, window, _| {
                if phase.bubble() && (hitbox.is_hovered(window) && link_under(&links, &layout, e.position).is_some()) != over_link {
                    window.refresh();
                }
            }
        });
    }
}

/// The rectangles covering the text between two positions, line by line.
fn marked_parts(start: Point<Pixels>, end: Point<Pixels>, all: Bounds<Pixels>, line: Pixels) -> Vec<Bounds<Pixels>> {
    let part = |x1, y1, x2, y2| Bounds::from_corners(gpui::point(x1, y1), gpui::point(x2, y2));
    if start.y == end.y {
        return vec![part(start.x, start.y, end.x, end.y + line)];
    }
    let mut parts = vec![part(start.x, start.y, all.right(), start.y + line)];
    if end.y > start.y + line {
        parts.push(part(all.left(), start.y + line, all.right(), end.y));
    }
    parts.push(part(all.left(), end.y, end.x, end.y + line));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_by_position() {
        let links = [(4..8, "a".to_string()), (10..12, "b".to_string())];
        assert_eq!(link_at(&links, Some(3)), None);
        assert_eq!(link_at(&links, Some(4)), Some(0));
        assert_eq!(link_at(&links, Some(8)), None);
        assert_eq!(link_at(&links, Some(11)), Some(1));
        assert_eq!(link_at(&links, None), None);
    }

    #[test]
    fn selection_covers_every_line() {
        let at = |x: f32, y: f32| gpui::point(px(x), px(y));
        let all = Bounds::from_corners(at(0., 0.), at(100., 80.));
        assert_eq!(marked_parts(at(10., 0.), at(30., 0.), all, px(20.)).len(), 1);
        assert_eq!(marked_parts(at(10., 0.), at(30., 20.), all, px(20.)).len(), 2);
        let three = marked_parts(at(10., 0.), at(30., 60.), all, px(20.));
        assert_eq!(three[1], Bounds::from_corners(at(0., 20.), at(100., 60.)));
    }
}
