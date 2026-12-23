use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering},
};
use windows::Win32::{
    Foundation::*, Graphics::Dwm::*, UI::HiDpi::GetDpiForWindow, UI::WindowsAndMessaging::*,
};

static POPUP: AtomicUsize = AtomicUsize::new(0);
static KEEP: AtomicBool = AtomicBool::new(false);
static PROC: AtomicIsize = AtomicIsize::new(0);

/// Popup size in logical pixels and, for keep-open mode, its last screen position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub size: (u32, u32),
    pub position: Option<(i32, i32)>,
}
static GEOMETRY: Mutex<Geometry> = Mutex::new(Geometry {
    size: (480, 520),
    position: None,
});
pub fn set_geometry(geometry: Geometry) {
    *GEOMETRY.lock().unwrap() = geometry;
}
pub(super) fn geometry() -> Geometry {
    *GEOMETRY.lock().unwrap()
}
/// Keep-open mode: the popup survives focus loss and pastes, and its header drags it.
pub fn set_keep(keep: bool) {
    KEEP.store(keep, Ordering::SeqCst);
    let hwnd = HWND(POPUP.load(Ordering::SeqCst) as *mut _);
    if !hwnd.is_invalid() {
        unsafe {
            super::outside_click::watch_visible(IsWindowVisible(hwnd).as_bool());
            let _ = SetWindowPos(
                hwnd,
                Some(if keep { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}
pub fn keep() -> bool {
    KEEP.load(Ordering::SeqCst)
}

pub(super) fn hwnd(window: &gpui::Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// Resize hit-test for a frameless window: thin edges, larger corners.
fn edge_hit(rect: RECT, x: i32, y: i32, border: i32, corner: i32) -> Option<u32> {
    let left = x < rect.left + border;
    let right = x >= rect.right - border;
    let top = y < rect.top + border;
    let bottom = y >= rect.bottom - border;
    let near_left = x < rect.left + corner;
    let near_right = x >= rect.right - corner;
    let near_top = y < rect.top + corner;
    let near_bottom = y >= rect.bottom - corner;
    Some(if (bottom && near_right) || (right && near_bottom) {
        HTBOTTOMRIGHT
    } else if (bottom && near_left) || (left && near_bottom) {
        HTBOTTOMLEFT
    } else if (top && near_right) || (right && near_top) {
        HTTOPRIGHT
    } else if (top && near_left) || (left && near_top) {
        HTTOPLEFT
    } else if left {
        HTLEFT
    } else if right {
        HTRIGHT
    } else if top {
        HTTOP
    } else if bottom {
        HTBOTTOM
    } else {
        return None;
    })
}

// The same native window becomes a temporary preview dialog. Leave the
// persisted list geometry alone, including when the dialog is resized.
static RETURN_TO: Mutex<Option<RECT>> = Mutex::new(None);
fn centered(work: RECT) -> RECT {
    let dx = (work.right - work.left) / 20;
    let dy = (work.bottom - work.top) / 20;
    RECT {
        left: work.left + dx,
        right: work.right - dx,
        top: work.top + dy,
        bottom: work.bottom - dy,
    }
}
pub fn preview_dialog(window: &gpui::Window, open: bool) {
    use windows::Win32::Graphics::Gdi::*;
    let mut saved = RETURN_TO.lock().unwrap();
    if open == saved.is_some() {
        return;
    }
    let Some(h) = hwnd(window) else { return };
    if open {
        let Some(before) = rect(window) else { return };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info) }
            .as_bool()
        {
            *saved = Some(before);
            place(h, centered(info.rcWork));
        }
    } else if let Some(before) = saved.take() {
        place(h, before)
    }
}
pub(super) fn reset_preview() {
    RETURN_TO.lock().unwrap().take();
}
fn remember_bounds(h: HWND) {
    if RETURN_TO.lock().unwrap().is_some() {
        return;
    }
    let mut rect = RECT::default();
    unsafe {
        if GetWindowRect(h, &mut rect).is_err() {
            return;
        }
    }
    let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
    let width = ((rect.right - rect.left) * 96 / dpi) as u32;
    let height = ((rect.bottom - rect.top) * 96 / dpi) as u32;
    let geometry = Geometry {
        size: (width, height),
        position: Some((rect.left, rect.top)),
    };
    set_geometry(geometry);
    super::clipboard::send(super::Event::Geometry(geometry));
}

/// The popup's screen rectangle, to put back after GPUI's deferred first placement.
pub fn rect(window: &gpui::Window) -> Option<RECT> {
    let h = hwnd(window)?;
    let mut rect = RECT::default();
    unsafe { GetWindowRect(h, &mut rect) }.ok()?;
    Some(rect)
}
pub fn set_rect(window: &gpui::Window, rect: RECT) {
    if let Some(h) = hwnd(window) {
        place(h, rect);
    }
}

/// Records the current bounds, e.g. when keep-open mode starts at the popup's current spot.
pub fn save_bounds(window: &gpui::Window) {
    if let Some(h) = hwnd(window) {
        remember_bounds(h);
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let original = || unsafe {
        CallWindowProcW(
            std::mem::transmute::<isize, WNDPROC>(PROC.load(Ordering::SeqCst)),
            h,
            msg,
            wp,
            lp,
        )
    };
    match msg {
        // GPUI's frameless resize inset otherwise leaves transparent strips around the client.
        WM_NCCALCSIZE => LRESULT(0),
        WM_SHOWWINDOW => {
            super::outside_click::watch_visible(wp.0 != 0);
            original()
        }
        WM_DISMISS_OUTSIDE => {
            if !keep() {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_FOREGROUND_CHANGED => {
            let foreground = unsafe { GetForegroundWindow() };
            if !foreground.is_invalid()
                && dismiss_on_foreground(
                    keep(),
                    super::Target::from_hwnd(foreground).is_app(),
                    super::foreground::is_taskbar(foreground),
                )
            {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let mut rect = RECT::default();
            let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
            let (x, y) = (lp.0 as i16 as i32, (lp.0 >> 16) as i16 as i32);
            if unsafe { GetWindowRect(h, &mut rect) }.is_ok()
                && let Some(hit) = edge_hit(rect, x, y, 6 * dpi / 96, 16 * dpi / 96)
            {
                return LRESULT(hit as isize);
            }
            original()
        }
        // A caption double-click would maximize the popup.
        WM_NCLBUTTONDBLCLK if wp.0 == HTCAPTION as usize => LRESULT(0),
        WM_GETMINMAXINFO => {
            let result = original();
            let dpi = unsafe { GetDpiForWindow(h) }.max(96) as i32;
            let (w, h) = crate::config::MIN_SIZE;
            unsafe {
                let info = &mut *(lp.0 as *mut MINMAXINFO);
                info.ptMinTrackSize = POINT {
                    x: w as i32 * dpi / 96,
                    y: h as i32 * dpi / 96,
                };
            }
            result
        }
        WM_PLACE => {
            if let Some(r) = PENDING.lock().unwrap().take() {
                unsafe {
                    let _ = SetWindowPos(
                        h,
                        Some(if keep() { HWND_TOPMOST } else { HWND_NOTOPMOST }),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOACTIVATE | SWP_FRAMECHANGED,
                    );
                }
            }
            LRESULT(0)
        }
        super::drag::WM_DRAG => {
            super::drag::run(h);
            LRESULT(0)
        }
        WM_EXITSIZEMOVE => {
            let result = original();
            remember_bounds(h);
            result
        }
        _ => original(),
    }
}

fn subclass(h: HWND) {
    if POPUP.swap(h.0 as usize, Ordering::SeqCst) == 0 {
        unsafe {
            PROC.store(
                SetWindowLongPtrW(h, GWLP_WNDPROC, proc as *const () as isize),
                Ordering::SeqCst,
            );
        }
    }
}

const WM_PLACE: u32 = WM_APP + 0x31;
const WM_FOREGROUND_CHANGED: u32 = WM_APP + 0x33;
pub(super) const WM_DISMISS_OUTSIDE: u32 = WM_APP + 0x34;
static PENDING: Mutex<Option<RECT>> = Mutex::new(None);
/// Moves the popup from its own message loop. Called during a GPUI update, a direct
/// SetWindowPos would deliver WM_SIZE while the window is borrowed and GPUI would
/// keep laying out at the old size.
pub(super) fn place(h: HWND, rect: RECT) {
    subclass(h);
    *PENDING.lock().unwrap() = Some(rect);
    unsafe {
        let _ = PostMessageW(Some(h), WM_PLACE, WPARAM(0), LPARAM(0));
    }
}

pub fn show_popup(window: &gpui::Window) {
    let Some(h) = hwnd(window) else { return };
    unsafe {
        subclass(h);
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        SetWindowLongPtrW(h, GWL_EXSTYLE, style & !(WS_EX_NOACTIVATE.0 as isize));
        let _ = ShowWindow(h, SW_SHOW);
    }
}

pub fn popup_visible() -> bool {
    let h = HWND(POPUP.load(Ordering::SeqCst) as *mut _);
    !h.is_invalid() && unsafe { IsWindowVisible(h).as_bool() }
}

pub(super) fn foreground_changed() {
    let h = HWND(POPUP.load(Ordering::SeqCst) as *mut _);
    if popup_visible() && !keep() {
        unsafe {
            // Recheck on the popup thread after any pending row activation has finished.
            let _ = PostMessageW(Some(h), WM_FOREGROUND_CHANGED, WPARAM(0), LPARAM(0));
        }
    }
}

pub(super) fn dismissible_popup() -> Option<HWND> {
    let h = HWND(POPUP.load(Ordering::SeqCst) as *mut _);
    (!keep() && !h.is_invalid() && unsafe { IsWindowVisible(h).as_bool() }).then_some(h)
}

// The shell can activate on button-down, before the icon's button-up toggle.
// Outside-click hit testing handles taskbar clicks away from our own icon.
fn dismiss_on_foreground(keep: bool, own_window: bool, taskbar: bool) -> bool {
    !keep && !own_window && !taskbar
}

pub fn visible(window: &gpui::Window) -> bool {
    hwnd(window).is_some_and(|h| unsafe { IsWindowVisible(h).as_bool() })
}

// Return false on Windows 10 so the client draws the sole, square border.
pub fn native_border(window: &gpui::Window, color: u32) -> bool {
    let Some(h) = hwnd(window) else { return false };
    unsafe {
        let round = DWMWCP_ROUND;
        let supported = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &round as *const _ as _,
            4,
        )
        .is_ok();
        let color = COLORREF(((color & 255) << 16) | (color & 0xff00) | ((color >> 16) & 255));
        if supported {
            let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &color as *const _ as _, 4);
        }
        supported
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_press_hides_inactive_popup_without_a_foreground_event() {
        use crate::platform::outside_click;
        use windows::core::w;

        let popup = unsafe {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                -30_000,
                -30_000,
                64,
                64,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        subclass(popup);
        outside_click::bind(popup);
        unsafe {
            let _ = ShowWindow(popup, SW_SHOWNOACTIVATE);
            assert_ne!(GetForegroundWindow(), popup);
            assert!(IsWindowVisible(popup).as_bool());

            let mut message = MSG::default();
            let mut watch = None;
            assert!(
                PeekMessageW(&mut message, Some(popup), WM_APP, WM_APP + 0xff, PM_REMOVE).as_bool()
            );
            assert!(outside_click::handle(&message, None, &mut watch));
            assert!(watch.is_some());
            let outside = POINT {
                x: i32::MIN,
                y: i32::MIN,
            };
            outside_click::post_press(popup, outside).unwrap();
            assert!(
                PeekMessageW(&mut message, Some(popup), WM_APP, WM_APP + 0xff, PM_REMOVE).as_bool()
            );
            assert!(outside_click::handle(&message, None, &mut watch));
            assert!(
                PeekMessageW(
                    &mut message,
                    Some(popup),
                    WM_DISMISS_OUTSIDE,
                    WM_DISMISS_OUTSIDE,
                    PM_REMOVE
                )
                .as_bool()
            );
            KEEP.store(true, Ordering::SeqCst);
            DispatchMessageW(&message);
            assert!(IsWindowVisible(popup).as_bool());
            KEEP.store(false, Ordering::SeqCst);
            DispatchMessageW(&message);
            assert!(!IsWindowVisible(popup).as_bool());
            assert!(
                PeekMessageW(&mut message, Some(popup), WM_APP, WM_APP + 0xff, PM_REMOVE).as_bool()
            );
            assert!(outside_click::handle(&message, None, &mut watch));
            assert!(watch.is_none());

            outside_click::bind(HWND::default());
            DestroyWindow(popup).unwrap();
            POPUP.store(0, Ordering::SeqCst);
            PROC.store(0, Ordering::SeqCst);
        }
    }

    #[test]
    fn outside_focus_dismisses_unless_kept_or_own_dialog() {
        assert!(dismiss_on_foreground(false, false, false));
        assert!(!dismiss_on_foreground(false, false, true));
        assert!(!dismiss_on_foreground(false, true, false));
        assert!(!dismiss_on_foreground(true, false, false));
        assert!(!dismiss_on_foreground(true, true, false));
    }
    #[test]
    fn dialog_centers_in_secondary_work_area() {
        let r = centered(RECT {
            left: -1920,
            top: 40,
            right: 0,
            bottom: 1080,
        });
        assert_eq!((r.left, r.top, r.right, r.bottom), (-1824, 92, -96, 1028));
    }
    #[test]
    fn resize_edges_and_corners() {
        let r = RECT {
            left: -400,
            top: 100,
            right: 80,
            bottom: 620,
        };
        let hit = |x, y| edge_hit(r, x, y, 6, 16);
        assert_eq!(hit(-200, 300), None);
        assert_eq!(hit(-400, 300), Some(HTLEFT));
        assert_eq!(hit(79, 300), Some(HTRIGHT));
        assert_eq!(hit(-200, 100), Some(HTTOP));
        assert_eq!(hit(-200, 619), Some(HTBOTTOM));
        // The bottom-right grip is wider than the edge itself.
        assert_eq!(hit(70, 619), Some(HTBOTTOMRIGHT));
        assert_eq!(hit(79, 606), Some(HTBOTTOMRIGHT));
        assert_eq!(hit(-399, 101), Some(HTTOPLEFT));
        assert_eq!(hit(79, 105), Some(HTTOPRIGHT));
        assert_eq!(hit(-395, 615), Some(HTBOTTOMLEFT));
        assert_eq!(hit(73, 300), None);
    }
}
