//! Test helpers shared by the window and component tests.

use gpui::{Bounds, Pixels, VisualTestContext, px};

/// Asserts every element tagged with one of `selectors` lies fully inside the
/// element tagged `parent`. Each selector is a `debug_selector` set on an
/// element that the test has drawn; a missing tag fails the assertion.
///
/// Built on GPUI's rendered-frame debug bounds, so the caller must draw the
/// window first (`window.draw(cx)`).
#[track_caller]
pub fn assert_inside(cx: &mut VisualTestContext, parent: &'static str, selectors: &[&'static str]) {
    let outer = cx
        .debug_bounds(parent)
        .unwrap_or_else(|| panic!("no element is tagged {parent:?}"));
    for &selector in selectors {
        let inner = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no element is tagged {selector:?}"));
        assert!(
            contains(outer, inner),
            "{selector:?} {inner:?} leaves {parent:?} {outer:?}"
        );
    }
}

/// Asserts every element tagged with one of `selectors` lies fully inside the
/// window's viewport. Like [`assert_inside`], the caller must draw first.
#[track_caller]
pub fn assert_in_window(cx: &mut VisualTestContext, selectors: &[&'static str]) {
    let viewport = cx.update(|window, _| window.viewport_size());
    let outer = Bounds::new(gpui::point(px(0.), px(0.)), viewport);
    for &selector in selectors {
        let inner = cx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("no element is tagged {selector:?}"));
        assert!(
            contains(outer, inner),
            "{selector:?} {inner:?} leaves the window {outer:?}"
        );
    }
}

/// Whether `inner` lies fully within `outer`, edges included.
fn contains(outer: Bounds<Pixels>, inner: Bounds<Pixels>) -> bool {
    inner.left() >= outer.left()
        && inner.top() >= outer.top()
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

#[cfg(test)]
mod tests {
    use gpui::{
        Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        Styled as _, TestAppContext, Window, div, px,
    };

    use super::*;

    /// A tagged parent and two tagged children, one inside and one spilling.
    struct Nested {
        child_width: f32,
    }

    impl Render for Nested {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .debug_selector(|| "parent".into())
                .w(px(200.))
                .h(px(100.))
                .child(
                    div()
                        .debug_selector(|| "inside".into())
                        .w(px(50.))
                        .h(px(20.)),
                )
                .child(
                    div()
                        .debug_selector(|| "spill".into())
                        .w(px(self.child_width))
                        .h(px(20.))
                        .mt(px(90.)),
                )
        }
    }

    fn drawn(child_width: f32, cx: &mut TestAppContext) -> gpui::VisualTestContext {
        let (_, cx) = cx.add_window_view(|_, _| Nested { child_width });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.clone()
    }

    #[gpui::test]
    fn a_child_inside_its_parent_passes(cx: &mut TestAppContext) {
        let mut cx = drawn(50., cx);
        assert_inside(&mut cx, "parent", &["inside"]);
    }

    #[gpui::test]
    #[should_panic(expected = "leaves \"parent\"")]
    fn a_child_past_the_parent_edge_fails(cx: &mut TestAppContext) {
        let mut cx = drawn(250., cx);
        assert_inside(&mut cx, "parent", &["spill"]);
    }

    #[test]
    fn contains_counts_shared_edges_as_inside() {
        let outer = Bounds::new(
            gpui::point(px(0.), px(0.)),
            gpui::size(px(10.), px(10.)),
        );
        assert!(contains(outer, outer));
        let past = Bounds::new(
            gpui::point(px(5.), px(5.)),
            gpui::size(px(6.), px(1.)),
        );
        assert!(!contains(outer, past));
    }
}
