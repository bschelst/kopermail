// kopermail project - Schelstraete Bart
// https://github.com/bschelst/kopermail
// SPDX-License-Identifier: GPL-3.0-only

//! The own title bar: the top bar of the main window is also the title bar of the
//! window (client side decorations). The setting "Use the system title bar" brings the
//! bar of the desktop back, for a desktop where this does not work well (after a
//! restart).
//!
//! - linux: client decorations, own minimize/maximize/close, drag and double click
//!   on the empty bar, the edges resize through the window border of the root
//! - windows: hidden caption, the own buttons are marked as caption buttons so the
//!   snap layouts on maximize work, the empty bar is the caption
//! - macos: the traffic lights stay, moved into our bar; no own buttons

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, IntoElement, ParentElement, Pixels, Point, SharedString,
    Styled, TitlebarOptions, Window, WindowOptions, div, prelude::*, px,
};
use gpui_kit::component::{Icon, IconName, h_flex};

use crate::theme::Palette;

/// one caption button, the width of the windows 11 ones
const BUTTON_W: f32 = 46.;
const CLOSE_RED: gpui::Rgba = gpui::Rgba {
    r: 0.769,
    g: 0.169,
    b: 0.11,
    a: 1.,
};
/// room for the macos traffic lights at the left of the bar
#[cfg(target_os = "macos")]
const TRAFFIC_LIGHTS_W: f32 = 78.;

/// What the close button does, the main window goes to the tray maybe.
pub(crate) type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

/// The options of a window that draws its own title bar, or the normal ones when
/// the system bar is asked for.
pub(crate) fn window_options(
    base: WindowOptions,
    title: SharedString,
    system_bar: bool,
) -> WindowOptions {
    if system_bar {
        return WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(title),
                ..Default::default()
            }),
            ..base
        };
    }
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title),
            // windows and macos: no caption of the system, linux looks at the decorations
            appears_transparent: true,
            traffic_light_position: traffic_lights(),
        }),
        window_decorations: Some(gpui::WindowDecorations::Client),
        // macos: our bar moves the window, appkit must not do it a second time
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        ..base
    }
}

#[cfg(target_os = "macos")]
fn traffic_lights() -> Option<Point<Pixels>> {
    // in the middle of the 46 px high top bar
    Some(gpui::point(px(14.), px(16.)))
}

#[cfg(not(target_os = "macos"))]
fn traffic_lights() -> Option<Point<Pixels>> {
    None
}

/// The bar is our title bar right now: then it moves the window. On linux without a
/// compositor gpui falls back to the frame of the window manager, then it is not.
pub(crate) fn is_title_bar(window: &Window, system_bar: bool) -> bool {
    !system_bar && platform_title_bar(window)
}

#[cfg(target_os = "linux")]
fn platform_title_bar(window: &Window) -> bool {
    matches!(window.window_decorations(), gpui::Decorations::Client { .. })
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn platform_title_bar(_: &Window) -> bool {
    true
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn platform_title_bar(_: &Window) -> bool {
    false
}

/// Own min/max/close buttons: linux and windows, macos keeps its traffic lights.
pub(crate) fn draws_buttons(window: &Window, system_bar: bool) -> bool {
    is_title_bar(window, system_bar) && !cfg!(target_os = "macos")
}

/// Space at the left for the traffic lights (macos), they hide in fullscreen.
pub(crate) fn left_inset(window: &Window, system_bar: bool) -> Pixels {
    #[cfg(target_os = "macos")]
    if !system_bar && !window.is_fullscreen() {
        return px(TRAFFIC_LIGHTS_W);
    }
    let _ = (window, system_bar);
    px(0.)
}

/// Wayland: ask for our own frame once more after the first frame. The main window
/// got it, a second window (mail, compose) still had the frame of kwin. Same request
/// as at creation, so the path is the same for every window.
pub(crate) fn ask_own_frame(window: &mut Window, cx: &mut App, system_bar: bool) {
    if system_bar || !cfg!(target_os = "linux") || std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    let asked = window.use_keyed_state("asked-own-frame", cx, |_, _| false);
    if *asked.read(cx) {
        return;
    }
    asked.update(cx, |a, _| *a = true);
    window.request_decorations(gpui::WindowDecorations::Client);
}

/// The setting as it was when this window was made. The decorations are fixed from
/// then on: windows and macos cannot change them later, and on x11 kwin does not
/// put its frame back on a window that is already shown (it stood there without any
/// title bar). So a switch takes effect after a restart, also on linux.
pub(crate) fn opened_with(window: &mut Window, cx: &mut App, system_bar: bool) -> bool {
    *window
        .use_keyed_state("opened-with-system-bar", cx, |_, _| system_bar)
        .read(cx)
}

/// Make the bar the title bar: drag on a empty part moves the window, a double
/// click maximizes. Interactive things in the bar must `occlude()`, then a click on
/// them never reaches the bar (nor the caption hit test of windows).
pub(crate) fn title_bar(bar: Div, window: &mut Window, cx: &mut App, active: bool) -> AnyElement {
    if !active {
        return bar.into_any_element();
    }
    let bar = bar.id("title-bar");
    #[cfg(target_os = "windows")]
    {
        // the system does the drag, double click and the menu of the caption
        let _ = (window, cx);
        bar.window_control_area(gpui::WindowControlArea::Drag)
            .into_any_element()
    }
    #[cfg(not(target_os = "windows"))]
    {
        use gpui_kit::component::InteractiveElementExt as _;
        // where the left button went down on the bar. The window moves only when that
        // button is still held and the mouse went a few px: a click with a small jitter
        // un-maximized the window, and a lost button up (after the double click zoom)
        // left the flag on so a plain hover over the bar grabbed the window
        let pressed = window.use_keyed_state("title-bar-move", cx, |_, _| None::<gpui::Point<gpui::Pixels>>);
        let (down, up, out, mv, dbl) =
            (pressed.clone(), pressed.clone(), pressed.clone(), pressed.clone(), pressed);
        bar.on_mouse_down(gpui::MouseButton::Left, move |ev, _, cx| {
            down.update(cx, |m, _| *m = Some(ev.position));
        })
        .on_mouse_up(gpui::MouseButton::Left, move |_, _, cx| {
            up.update(cx, |m, _| *m = None);
        })
        .on_mouse_down_out(move |_, _, cx| {
            out.update(cx, |m, _| *m = None);
        })
        .on_mouse_move(move |ev, window, cx| {
            let Some(at) = *mv.read(cx) else {
                return;
            };
            if ev.pressed_button != Some(gpui::MouseButton::Left) {
                // the button came up where we did not see it
                mv.update(cx, |m, _| *m = None);
                return;
            }
            if far_enough(at, ev.position) {
                mv.update(cx, |m, _| *m = None);
                window.start_window_move();
            }
        })
        .on_double_click(move |_, window, cx| {
            dbl.update(cx, |m, _| *m = None);
            double_click(window);
        })
        .on_mouse_down(gpui::MouseButton::Right, |ev, window, _| {
            // the menu of the window manager, like on its own title bar
            if cfg!(target_os = "linux") {
                window.show_window_menu(ev.position);
            }
        })
        .into_any_element()
    }
}

/// how far the mouse must go with the button down before the window moves
#[cfg(not(target_os = "windows"))]
const DRAG_START_PX: f32 = 4.;

#[cfg(not(target_os = "windows"))]
fn far_enough(from: gpui::Point<gpui::Pixels>, to: gpui::Point<gpui::Pixels>) -> bool {
    let (dx, dy) = (f32::from(to.x - from.x), f32::from(to.y - from.y));
    dx * dx + dy * dy >= DRAG_START_PX * DRAG_START_PX
}

#[cfg(target_os = "macos")]
fn double_click(window: &mut Window) {
    // follows the dock setting of the user (zoom or minimize)
    window.titlebar_double_click();
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn double_click(window: &mut Window) {
    window.zoom_window();
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Control {
    fn id(self) -> &'static str {
        match self {
            Self::Minimize => "window-minimize",
            Self::Maximize => "window-maximize",
            Self::Restore => "window-restore",
            Self::Close => "window-close",
        }
    }

    fn icon(self) -> IconName {
        match self {
            Self::Minimize => IconName::WindowMinimize,
            Self::Maximize => IconName::WindowMaximize,
            Self::Restore => IconName::WindowRestore,
            Self::Close => IconName::WindowClose,
        }
    }
}

/// Minimize, maximize or restore and close, at the right end of the bar, full height.
pub(crate) fn window_buttons(p: &Palette, window: &Window, on_close: OnClose) -> impl IntoElement {
    // a tiling window manager can say it has no minimize or maximize
    let can = window.window_controls();
    let max = if window.is_maximized() {
        Control::Restore
    } else {
        Control::Maximize
    };
    h_flex()
        .id("window-buttons")
        .flex_none()
        .h_full()
        .occlude()
        .when(can.minimize, |d| {
            d.child(button(Control::Minimize, p, on_close.clone()))
        })
        .when(can.maximize, |d| d.child(button(max, p, on_close.clone())))
        .child(button(Control::Close, p, on_close))
}

fn button(kind: Control, p: &Palette, on_close: OnClose) -> impl IntoElement {
    let (hover_bg, hover_fg) = if kind == Control::Close {
        // the red of the close button on windows, the danger of the theme is too pale
        // under a white cross
        (CLOSE_RED.into(), gpui::white())
    } else {
        (p.selected, p.text)
    };
    let d = div()
        .id(kind.id())
        .flex()
        .flex_none()
        .w(px(BUTTON_W))
        .h_full()
        .items_center()
        .justify_center()
        .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
        .active(move |s| s.bg(hover_bg.opacity(0.8)).text_color(hover_fg))
        // 17: at 15 the glyphs were 9-11 px, clearly smaller then the bell and gear
        // next to them (12-14 px)
        .child(Icon::new(kind.icon()).size(px(17.)));
    wire(d, kind, on_close)
}

#[cfg(target_os = "windows")]
fn wire(d: gpui::Stateful<Div>, kind: Control, _: OnClose) -> gpui::Stateful<Div> {
    use gpui::WindowControlArea as A;
    // the system does the click: then the snap layouts show on maximize, and a
    // close goes through the normal should-close of the window
    d.window_control_area(match kind {
        Control::Minimize => A::Min,
        Control::Maximize | Control::Restore => A::Max,
        Control::Close => A::Close,
    })
}

#[cfg(not(target_os = "windows"))]
fn wire(d: gpui::Stateful<Div>, kind: Control, on_close: OnClose) -> gpui::Stateful<Div> {
    d.on_mouse_down(gpui::MouseButton::Left, |_, window, cx| {
        // no window drag and no focus change from a press on a button
        window.prevent_default();
        cx.stop_propagation();
    })
    .on_click(move |_, window, cx| {
        cx.stop_propagation();
        match kind {
            Control::Minimize => window.minimize_window(),
            Control::Maximize | Control::Restore => window.zoom_window(),
            Control::Close => on_close(window, cx),
        }
    })
}

#[cfg(all(test, not(target_os = "windows")))]
mod tests {
    use super::far_enough;
    use gpui::{point, px};

    #[test]
    fn a_small_jitter_is_a_click_not_a_move() {
        let at = point(px(100.), px(10.));
        assert!(!far_enough(at, point(px(101.), px(11.))));
        assert!(!far_enough(at, point(px(102.), px(12.))));
        assert!(far_enough(at, point(px(104.), px(10.))));
        assert!(far_enough(at, point(px(97.), px(6.))));
    }
}
