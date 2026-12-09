//! Native window policy for the standalone overlay: the Actions Ring and its
//! notices.

#[cfg(not(target_os = "windows"))]
mod placement;
// Keep Windows geometry tests runnable on the host; only native.rs needs Win32.
#[cfg(any(target_os = "windows", test))]
mod windows;

#[cfg(not(target_os = "windows"))]
pub(crate) use placement::{NoticePlacement, RingPlacement, panel_window};

/// The display the cursor is on, where the platform can tell; `None` means
/// the caller cannot tell displays apart and keeps its usual placement.
#[cfg(not(target_os = "windows"))]
pub(crate) fn cursor_display(cx: &gpui::App) -> Option<gpui::DisplayId> {
    placement::cursor_display(cx)
}

/// Windows places notices on the taskbar's display, so it cannot tell displays
/// apart here.
#[cfg(target_os = "windows")]
pub(crate) fn cursor_display(_cx: &gpui::App) -> Option<gpui::DisplayId> {
    None
}
#[cfg(target_os = "windows")]
pub(crate) use windows::{NoticePlacement, RingPlacement};

#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::{debug, warn};

/// Window alternatives for a non-focusing transient indicator.
pub(crate) fn indicator_windows(options: gpui::WindowOptions) -> Vec<gpui::WindowOptions> {
    #[cfg(not(target_os = "windows"))]
    {
        placement::indicator_windows(options)
    }
    #[cfg(target_os = "windows")]
    {
        vec![options]
    }
}

/// The window-system choice captured before opening a transient indicator.
#[derive(Clone, Copy)]
pub(crate) enum IndicatorBackend {
    #[cfg(target_os = "linux")]
    WaylandLayerShell,
    Plain,
}

impl IndicatorBackend {
    /// Prefer layer-shell only on Wayland and until the compositor refuses it.
    pub(crate) fn current() -> Self {
        #[cfg(target_os = "linux")]
        if placement::on_wayland() && !layer_shell_refused() {
            return Self::WaylandLayerShell;
        }
        Self::Plain
    }

    /// Window options in preference order, retaining the original as fallback.
    pub(crate) fn windows(self, plain: gpui::WindowOptions) -> Vec<gpui::WindowOptions> {
        match self {
            #[cfg(target_os = "linux")]
            Self::WaylandLayerShell => placement::indicator_windows(plain),
            Self::Plain => vec![plain],
        }
    }
}

/// Open the first of `alternatives` that shows a window, returning the first
/// window it opened.
///
/// Each alternative is a whole set of windows, best first. Within a set, one
/// window that fails to open must not sink the others; a set that opens none
/// gives way to the next. A refusal the compositor repeats for the rest of the
/// process ends its set at once.
pub(crate) fn open_first<W, H>(
    alternatives: Vec<Vec<W>>,
    open: impl FnMut(W) -> anyhow::Result<H>,
) -> Option<H> {
    open_first_with(alternatives, open, refused_for_good)
}

fn open_first_with<W, H>(
    alternatives: Vec<Vec<W>>,
    mut open: impl FnMut(W) -> anyhow::Result<H>,
    refused_for_good: impl Fn(&anyhow::Error) -> bool,
) -> Option<H> {
    let last = alternatives.len().saturating_sub(1);
    for (index, windows) in alternatives.into_iter().enumerate() {
        let mut first = None;
        for window in windows {
            match open(window) {
                Ok(handle) => {
                    first.get_or_insert(handle);
                }
                Err(error) if refused_for_good(&error) => {
                    debug!(%error, "the compositor refuses this kind of overlay window");
                    break;
                }
                Err(error) if index == last => warn!(%error, "could not open an overlay window"),
                Err(error) => debug!(%error, "could not open a preferred overlay window"),
            }
        }
        if first.is_some() {
            return first;
        }
    }
    None
}

/// Set once the compositor has refused a layer-shell surface.
///
/// GPUI binds the compositor's globals once, when it connects, so a refusal
/// holds for the life of the process. Asking again would only be refused
/// again, and each refused request leaves behind the `wl_surface` GPUI
/// created for it.
#[cfg(target_os = "linux")]
static LAYER_SHELL_REFUSED: AtomicBool = AtomicBool::new(false);

/// Whether `error` is the compositor refusing a layer-shell surface, which
/// it then does for the rest of the process. A refusal is remembered.
#[cfg(target_os = "linux")]
fn refused_for_good(error: &anyhow::Error) -> bool {
    let refused = error
        .downcast_ref::<gpui::layer_shell::LayerShellNotSupportedError>()
        .is_some();
    if refused {
        LAYER_SHELL_REFUSED.store(true, Ordering::Relaxed);
    }
    refused
}

/// Only a Wayland compositor refuses a kind of window for good.
#[cfg(not(target_os = "linux"))]
const fn refused_for_good(_error: &anyhow::Error) -> bool {
    false
}

/// Whether the compositor has refused a layer-shell surface, so asking for
/// another is pointless.
#[cfg(target_os = "linux")]
pub(crate) fn layer_shell_refused() -> bool {
    LAYER_SHELL_REFUSED.load(Ordering::Relaxed)
}

/// Keep the overlay out of the Dock and app switcher.
#[cfg(target_os = "macos")]
pub fn configure_application() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};

    if let Some(marker) = MainThreadMarker::new() {
        NSApplication::sharedApplication(marker)
            .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    }
}

/// Whether macOS Reduce Motion accessibility display setting is active.
#[cfg(target_os = "macos")]
#[must_use]
pub(crate) fn reduce_motion_enabled() -> bool {
    objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Reduce Motion query fallback on platforms without AppKit.
#[cfg(not(target_os = "macos"))]
#[must_use]
pub(crate) const fn reduce_motion_enabled() -> bool {
    false
}

/// Make the transparent ring panel borderless, remove its native shadow, and
/// keep a click on it from making it the key window.
///
/// A panel becomes key when it is clicked unless it becomes key only if
/// needed, and a key non-activating panel takes the keyboard from the
/// frontmost app. The agent posts a slot's shortcut while the clicked ring is
/// still closing, so the keys reached the ring, which beeped, instead of the
/// app (#1625). The overlay reads no keyboard input, and GPUI's view does not
/// claim `needsPanelToBecomeKey`, so the panel never becomes key.
#[cfg(target_os = "macos")]
pub fn configure_windows() {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{
        NSApplication, NSPanel, NSUserInterfaceItemIdentification as _, NSWindowCollectionBehavior,
        NSWindowStyleMask,
    };

    if let Some(marker) = MainThreadMarker::new() {
        for window in NSApplication::sharedApplication(marker).windows() {
            if window
                .identifier()
                .is_some_and(|id| id.to_string() == KEYBOARD_PANEL_ID)
            {
                continue;
            }
            window.setStyleMask(NSWindowStyleMask::NonactivatingPanel);
            window.setHasShadow(false);
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            if let Some(panel) = window.downcast_ref::<NSPanel>() {
                panel.setBecomesKeyOnlyIfNeeded(true);
            }
        }
    }
}

/// No native application policy is required away from macOS.
#[cfg(not(target_os = "macos"))]
pub fn configure_application() {}

/// The identifier of a panel that may take the keyboard, so
/// [`configure_windows`] leaves it alone.
#[cfg(target_os = "macos")]
const KEYBOARD_PANEL_ID: &str = "org.openlogi.overlay.keyboard-panel";

/// What gives `window` the keyboard, to be called with no GPUI update running:
/// AppKit calls back into GPUI as the window becomes key. It does not activate
/// OpenLogi: the app in front
/// stays in front, and gets the keyboard back when the window closes.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "GPUI exposes its NSView only as a raw window handle"
)]
pub(crate) fn keyboard_taker(window: &gpui::Window) -> Option<impl FnOnce() + use<>> {
    use objc2_app_kit::{
        NSPanel, NSUserInterfaceItemIdentification as _, NSView, NSWindowCollectionBehavior,
        NSWindowStyleMask,
    };
    use objc2_foundation::NSString;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return None;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return None;
    };
    // SAFETY: GPUI keeps this NSView alive for as long as the window exists, and
    // the overlay only calls this from its main-thread App update.
    let view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
    let native = view.window()?;
    Some(move || {
        native.setIdentifier(Some(&NSString::from_str(KEYBOARD_PANEL_ID)));
        native.setStyleMask(NSWindowStyleMask::NonactivatingPanel);
        native.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        if let Some(panel) = native.downcast_ref::<NSPanel>() {
            panel.setBecomesKeyOnlyIfNeeded(false);
        }
        native.makeKeyAndOrderFront(None);
    })
}

/// Other platforms focus the window as they open it.
#[cfg(not(target_os = "macos"))]
pub(crate) fn keyboard_taker(window: &gpui::Window) -> Option<fn()> {
    window.activate_window();
    None
}

/// Linux needs no additional native window configuration here.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn configure_windows() {}

/// Owner of the native click-away event monitor; dropping it removes the
/// monitor. Create and drop on the main thread.
#[cfg(target_os = "macos")]
pub struct ClickAwayMonitor(objc2::rc::Retained<objc2::runtime::AnyObject>);

#[cfg(target_os = "macos")]
impl Drop for ClickAwayMonitor {
    #[expect(
        unsafe_code,
        reason = "NSEvent::removeMonitor is plain AppKit FFI; the token is exactly what addGlobalMonitor returned"
    )]
    fn drop(&mut self) {
        // SAFETY: `self.0` is the monitor token returned by
        // `addGlobalMonitorForEventsMatchingMask_handler`, removed only once.
        unsafe { objc2_app_kit::NSEvent::removeMonitor(&self.0) };
    }
}

/// Invoke `on_mouse_down` for every mouse-down that macOS delivers to *other*
/// applications, for as long as the returned monitor is held.
///
/// Global `NSEvent` monitors never see events routed to this process's own
/// windows and cannot consume the events they observe — together exactly the
/// ring's click-away contract: clicks on the ring keep hitting the GPUI
/// handlers they always did, while a click anywhere else can dismiss the ring
/// without being swallowed. Must be called on the main thread (returns `None`
/// off it); the handler runs on the main run loop.
#[cfg(target_os = "macos")]
pub fn watch_clicks_outside(on_mouse_down: impl Fn() + 'static) -> Option<ClickAwayMonitor> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSEvent, NSEventMask};

    MainThreadMarker::new()?;
    let handler: block2::RcBlock<dyn Fn(std::ptr::NonNull<NSEvent>)> =
        block2::RcBlock::new(move |_event| on_mouse_down());
    NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
        NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown,
        &handler,
    )
    .map(ClickAwayMonitor)
}

/// Away from macOS no global click monitor is available; the ring keeps its
/// in-window dismissal paths (center ×, slot activation, timeout).
#[cfg(not(target_os = "macos"))]
pub struct ClickAwayMonitor(());

#[cfg(not(target_os = "macos"))]
pub fn watch_clicks_outside(_on_mouse_down: impl Fn() + 'static) -> Option<ClickAwayMonitor> {
    None
}

/// One display's global geometry, in the same top-left-origin global point
/// space that `openlogi_hook::cursor_position()` reports.
#[cfg(not(target_os = "windows"))]
pub struct CursorDisplay {
    /// Native display id; on macOS the `CGDirectDisplayID`, numerically equal
    /// to GPUI's `DisplayId` for the same display.
    pub id: u64,
    /// Global origin (top-left corner) of the display, in points.
    pub origin: (f64, f64),
    /// Display size in points.
    pub size: (f64, f64),
}

/// Find the display whose global bounds contain the point `(x, y)`.
///
/// GPUI's `PlatformDisplay::bounds()` zeroes every display's origin (window
/// bounds are display-relative), so mapping a global cursor position to its
/// display has to go through CoreGraphics.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "CGGetActiveDisplayList/CGDisplayBounds are plain C FFI; GPUI exposes no global display bounds"
)]
pub fn display_containing(x: f64, y: f64) -> Option<CursorDisplay> {
    use core_graphics::display::{CGDisplayBounds, CGGetActiveDisplayList};

    const MAX_DISPLAYS: u32 = 32;
    let mut ids = [0u32; MAX_DISPLAYS as usize];
    let mut count = 0u32;
    // SAFETY: the list write is bounded by the capacity we pass; `count`
    // reports how many entries were actually filled.
    let result = unsafe { CGGetActiveDisplayList(MAX_DISPLAYS, ids.as_mut_ptr(), &raw mut count) };
    if result != 0 {
        return None;
    }
    ids.iter().take(count as usize).find_map(|&id| {
        // SAFETY: side-effect-free C getter on an id from the active list.
        let bounds = unsafe { CGDisplayBounds(id) };
        let contains = x >= bounds.origin.x
            && x < bounds.origin.x + bounds.size.width
            && y >= bounds.origin.y
            && y < bounds.origin.y + bounds.size.height;
        contains.then(|| CursorDisplay {
            id: u64::from(id),
            origin: (bounds.origin.x, bounds.origin.y),
            size: (bounds.size.width, bounds.size.height),
        })
    })
}

/// On Linux the GPUI display list already carries global origins, so there is
/// nothing to resolve natively.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn display_containing(_x: f64, _y: f64) -> Option<CursorDisplay> {
    None
}

/// The part of `display` that windows may use — without the menu bar and the
/// Dock — in the display's own top-left-origin points.
///
/// AppKit reports this per `NSScreen`, in its own bottom-left-origin global
/// space; [`placement::usable_in_display`] finds the screen that is `display`
/// and translates.
#[cfg(target_os = "macos")]
pub fn usable_area(display: &CursorDisplay) -> Option<gpui::Bounds<gpui::Pixels>> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSScreen;

    let screens = NSScreen::screens(MainThreadMarker::new()?);
    let primary_height = screens.firstObject()?.frame().size.height;
    screens.to_vec().iter().find_map(|screen| {
        let (frame, visible) = (screen.frame(), screen.visibleFrame());
        placement::usable_in_display(
            placement::CocoaRect {
                x: frame.origin.x,
                y: frame.origin.y,
                width: frame.size.width,
                height: frame.size.height,
            },
            placement::CocoaRect {
                x: visible.origin.x,
                y: visible.origin.y,
                width: visible.size.width,
                height: visible.size.height,
            },
            primary_height,
            display.origin,
        )
    })
}

/// Linux resolves no native display, so there is no usable area to report.
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn usable_area(_display: &CursorDisplay) -> Option<gpui::Bounds<gpui::Pixels>> {
    None
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A window that opens as `name`, or fails to with `reason`.
    type Attempt = (&'static str, Result<(), &'static str>);

    /// Open `alternatives`, recording each window tried; `refusal` is the one
    /// failure the compositor repeats for good.
    fn open(
        alternatives: Vec<Vec<Attempt>>,
        refusal: &'static str,
    ) -> (Option<&'static str>, Vec<&'static str>) {
        let tried = RefCell::new(Vec::new());
        let opened = open_first_with(
            alternatives,
            |(name, outcome)| {
                tried.borrow_mut().push(name);
                outcome.map(|()| name).map_err(anyhow::Error::msg)
            },
            |error| error.to_string() == refusal,
        );
        (opened, tried.into_inner())
    }

    #[test]
    fn the_first_set_that_opens_a_window_is_the_only_one_opened() {
        let (opened, tried) = open(
            vec![
                vec![("left", Ok(())), ("right", Ok(()))],
                vec![("fallback", Ok(()))],
            ],
            "refused",
        );
        assert_eq!(opened, Some("left"));
        assert_eq!(tried, ["left", "right"]);
    }

    #[test]
    fn one_window_that_fails_does_not_sink_the_rest_of_its_set() {
        let (opened, tried) = open(
            vec![
                vec![("left", Err("lost its output")), ("right", Ok(()))],
                vec![("fallback", Ok(()))],
            ],
            "refused",
        );
        assert_eq!(opened, Some("right"));
        assert_eq!(tried, ["left", "right"]);
    }

    #[test]
    fn a_set_that_opens_nothing_gives_way_to_the_next() {
        let (opened, tried) = open(
            vec![
                vec![("left", Err("failed")), ("right", Err("failed"))],
                vec![("fallback", Ok(()))],
            ],
            "refused",
        );
        assert_eq!(opened, Some("fallback"));
        assert_eq!(tried, ["left", "right", "fallback"]);
    }

    #[test]
    fn a_refusal_for_good_ends_its_set_at_once() {
        let (opened, tried) = open(
            vec![
                vec![("left", Err("refused")), ("right", Ok(()))],
                vec![("fallback", Ok(()))],
            ],
            "refused",
        );
        assert_eq!(opened, Some("fallback"));
        assert_eq!(
            tried,
            ["left", "fallback"],
            "the rest of the set is not asked for"
        );
    }

    #[test]
    fn nothing_opens_when_every_set_fails() {
        let (opened, tried) = open(
            vec![
                vec![("left", Err("refused"))],
                vec![("fallback", Err("failed"))],
            ],
            "refused",
        );
        assert_eq!(opened, None);
        assert_eq!(tried, ["left", "fallback"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_layer_shell_refusal_ends_its_set_and_is_remembered() {
        assert!(!refused_for_good(&anyhow::anyhow!("lost its output")));
        let mut tried = Vec::new();
        let opened = open_first(vec![vec!["left", "right"], vec!["fallback"]], |name| {
            tried.push(name);
            if name == "fallback" {
                Ok(name)
            } else {
                Err(anyhow::Error::from(
                    gpui::layer_shell::LayerShellNotSupportedError,
                ))
            }
        });
        assert_eq!(opened, Some("fallback"));
        assert_eq!(tried, ["left", "fallback"]);
        assert!(layer_shell_refused());
    }
}

/// Order a window's native `NSWindow` out (`visible = false`) or back in, so a
/// window can stay alive between switches instead of being closed and rebuilt.
/// Returns whether the window was reached; other platforms return `false`, and
/// their callers close the window instead.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "GPUI exposes no hide/show for a window; the NSView it hands out is the window's own"
)]
pub(crate) fn set_window_visible(window: &gpui::Window, visible: bool) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    // GPUI's inherent `window_handle` returns its own handle type, so the trait is named.
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return false;
    };
    // SAFETY: GPUI keeps this NSView alive for as long as the window exists, and
    // the overlay only calls this from its main-thread App update.
    let view: &objc2_app_kit::NSView = unsafe { appkit.ns_view.cast().as_ref() };
    let Some(ns_window) = view.window() else {
        return false;
    };
    if visible {
        ns_window.orderFront(None);
    } else {
        ns_window.orderOut(None);
    }
    true
}

/// Let clicks pass through a window to whatever lies beneath it. Other
/// platforms keep the window's input; a HUD there still shows, it just takes
/// clicks it cannot forward.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "GPUI exposes no click-through for a window; the NSView it hands out is the window's own"
)]
pub(crate) fn set_click_through(window: &gpui::Window) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI keeps this NSView alive for as long as the window exists, and
    // the overlay only calls this from its main-thread App update.
    let view: &objc2_app_kit::NSView = unsafe { appkit.ns_view.cast().as_ref() };
    if let Some(ns_window) = view.window() {
        ns_window.setIgnoresMouseEvents(true);
    }
}

/// No click-through off macOS; see the macOS helper.
#[cfg(not(target_os = "macos"))]
pub(crate) fn set_click_through(_window: &gpui::Window) {}

/// Other platforms have no hide that keeps the window, so this never parks.
#[cfg(not(target_os = "macos"))]
pub(crate) fn set_window_visible(_window: &gpui::Window, _visible: bool) -> bool {
    false
}

/// The usable size of the display under the cursor, for the app switcher's cap.
#[cfg(not(target_os = "windows"))]
pub(crate) use placement::cursor_usable;

/// Windows does not yet report a usable area here, so the switcher is not
/// capped on it.
#[cfg(target_os = "windows")]
pub(crate) fn cursor_usable(_cx: &gpui::App) -> Option<gpui::Size<gpui::Pixels>> {
    None
}

/// Where the system's glass sits in a window, in points from its top-left, and
/// how it looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glass {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    pub(crate) radius: f32,
    /// Whether the glass takes its light appearance.
    pub(crate) light: bool,
}

/// Put `glass` behind what GPUI draws in `window`, or take it away. macOS 26
/// and later give Liquid Glass; earlier ones give the older blur. Other systems
/// have neither, and the card's own translucent fill shows alone.
#[cfg(not(target_os = "macos"))]
pub(crate) fn set_glass(_window: &gpui::Window, _glass: Option<Glass>) {}

/// The identifier of the view [`set_glass`] adds, to find it again.
#[cfg(target_os = "macos")]
const GLASS_ID: &str = "org.openlogi.overlay.glass";

/// See the other platforms' `set_glass`.
#[cfg(target_os = "macos")]
#[expect(
    unsafe_code,
    reason = "GPUI exposes no glass material; the view is a sibling under GPUI's own NSView"
)]
pub(crate) fn set_glass(window: &gpui::Window, glass: Option<Glass>) {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::{msg_send, sel};
    use objc2_app_kit::{NSView, NSWindowOrderingMode};
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
        return;
    };
    // SAFETY: GPUI keeps this NSView alive for as long as the window exists, and
    // the overlay only calls this from its main-thread App update.
    let view: &NSView = unsafe { appkit.ns_view.cast().as_ref() };
    // SAFETY: main thread, as above; the superview owns `view`.
    let Some(parent) = (unsafe { view.superview() }) else {
        return;
    };
    let id = NSString::from_str(GLASS_ID);
    let existing = parent.subviews().into_iter().find(|sub| {
        // SAFETY: `identifier` takes nothing and returns an NSString or nil.
        let found: Option<Retained<NSString>> = unsafe { msg_send![&**sub, identifier] };
        found.is_some_and(|found| found.to_string() == GLASS_ID)
    });
    let Some(glass) = glass else {
        if let Some(existing) = existing {
            existing.removeFromSuperview();
        }
        return;
    };
    let bounds = parent.bounds();
    let height = f64::from(glass.h);
    // AppKit counts from the bottom unless the view is flipped.
    let y = if parent.isFlipped() {
        f64::from(glass.y)
    } else {
        bounds.size.height - f64::from(glass.y) - height
    };
    let frame = NSRect::new(
        NSPoint::new(f64::from(glass.x), y),
        NSSize::new(f64::from(glass.w), height),
    );
    let view_for_glass = existing.or_else(|| {
        let class =
            AnyClass::get(c"NSGlassEffectView").or_else(|| AnyClass::get(c"NSVisualEffectView"))?;
        // SAFETY: both classes are NSView subclasses whose designated
        // initializer is `initWithFrame:`; the +1 result is adopted once.
        let made: Retained<NSView> = unsafe {
            let allocated: *mut AnyObject = msg_send![class, alloc];
            let made: *mut AnyObject = msg_send![allocated, initWithFrame: frame];
            Retained::from_raw(made.cast())?
        };
        // SAFETY: NSView adopts NSUserInterfaceItemIdentification.
        let _: () = unsafe { msg_send![&*made, setIdentifier: &*id] };
        parent.addSubview_positioned_relativeTo(&made, NSWindowOrderingMode::Below, Some(view));
        Some(made)
    });
    let Some(made) = view_for_glass else {
        return;
    };
    made.setFrame(frame);
    let radius = f64::from(glass.radius);
    let appearance_name = NSString::from_str(if glass.light {
        "NSAppearanceNameAqua"
    } else {
        "NSAppearanceNameDarkAqua"
    });
    // SAFETY: every selector below is checked or belongs to NSView/NSAppearance,
    // and its arguments have the documented types.
    unsafe {
        if let Some(class) = AnyClass::get(c"NSAppearance") {
            let appearance: *mut AnyObject = msg_send![class, appearanceNamed: &*appearance_name];
            let _: () = msg_send![&*made, setAppearance: appearance];
        }
        let has_radius: bool = msg_send![&*made, respondsToSelector: sel!(setCornerRadius:)];
        if has_radius {
            let _: () = msg_send![&*made, setCornerRadius: radius];
        } else {
            // NSVisualEffectView: blur what is behind the window, always active.
            let _: () = msg_send![&*made, setMaterial: 13_isize];
            let _: () = msg_send![&*made, setBlendingMode: 0_isize];
            let _: () = msg_send![&*made, setState: 1_isize];
            made.setWantsLayer(true);
            let layer: *mut AnyObject = msg_send![&*made, layer];
            if !layer.is_null() {
                let _: () = msg_send![layer, setCornerRadius: radius];
                let _: () = msg_send![layer, setMasksToBounds: true];
            }
        }
    }
}
