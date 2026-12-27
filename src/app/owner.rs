#[cfg(any(windows, test))]
#[derive(Default)]
struct MaximizeButton {
    bounds: [i32; 4],
    pressed: bool,
}

#[cfg(any(windows, test))]
impl MaximizeButton {
    fn contains(&self, x: i32, y: i32) -> bool {
        let [left, top, right, bottom] = self.bounds;
        (left..right).contains(&x) && (top..bottom).contains(&y)
    }

    fn release(&mut self, x: i32, y: i32) -> Option<bool> {
        std::mem::take(&mut self.pressed).then(|| self.contains(x, y))
    }
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWLP_HWNDPARENT, GetForegroundWindow, GetWindowRect, GetWindowTextW,
        GetWindowThreadProcessId, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
        WM_DPICHANGED, WM_ENTERSIZEMOVE, WM_EXITSIZEMOVE,
    };

    use super::MaximizeButton;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture, SetCapture};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HTMAXBUTTON, IsZoomed, PostMessageW, SC_MAXIMIZE, SC_RESTORE, WM_CANCELMODE,
        WM_CAPTURECHANGED, WM_LBUTTONUP, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN,
        WM_NCLBUTTONUP, WM_SYSCOMMAND,
    };

    static CAPTION: std::sync::Mutex<MaximizeButton> = std::sync::Mutex::new(MaximizeButton {
        bounds: [0; 4],
        pressed: false,
    });

    pub fn caption(area: [i32; 4]) {
        if let Ok(mut button) = CAPTION.lock() {
            button.bounds = area;
        }
    }

    fn point(data: LPARAM) -> POINT {
        POINT { x: i32::from(data as i16), y: i32::from((data >> 16) as i16) }
    }

    fn release_button(hwnd: HWND, p: POINT) -> bool {
        let Some(inside) = CAPTION.lock().ok().and_then(|mut b| b.release(p.x, p.y)) else {
            return false;
        };
        if unsafe { GetCapture() } == hwnd {
            unsafe { ReleaseCapture() };
            if inside {
                let cmd = if unsafe { IsZoomed(hwnd) } == 0 { SC_MAXIMIZE } else { SC_RESTORE };
                unsafe { PostMessageW(hwnd, WM_SYSCOMMAND, cmd as WPARAM, 0) };
            }
        }
        true
    }

    static MAIN: AtomicIsize = AtomicIsize::new(0);

    fn ours(hwnd: HWND) -> bool {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        pid == unsafe { GetCurrentProcessId() }
    }

    pub fn remember_main() {
        if MAIN.load(Ordering::Relaxed) != 0 {
            return;
        }
        let hwnd = unsafe { GetForegroundWindow() };
        if !hwnd.is_null() && ours(hwnd) {
            MAIN.store(hwnd as isize, Ordering::Relaxed);
            unsafe { SetWindowSubclass(hwnd, Some(steady_dpi), 1, 0) };
        }
    }

    static MOVING: AtomicBool = AtomicBool::new(false);
    static RECENT: std::sync::Mutex<Vec<std::time::Instant>> = std::sync::Mutex::new(Vec::new());

    fn rect(hwnd: HWND) -> RECT {
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe { GetWindowRect(hwnd, &mut r) };
        r
    }

    fn place(hwnd: HWND, r: &RECT) {
        unsafe {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            )
        };
    }

    fn storm() -> bool {
        let now = std::time::Instant::now();
        let Ok(mut recent) = RECENT.lock() else {
            return false;
        };
        recent.retain(|t| now.duration_since(*t).as_millis() < 1000);
        recent.push(now);
        recent.len() > 3
    }

    unsafe extern "system" fn steady_dpi(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _id: usize,
        _data: usize,
    ) -> LRESULT {
        match msg {
            WM_NCHITTEST => {
                let mut p = point(lparam);
                if unsafe { ScreenToClient(hwnd, &mut p) } != 0
                    && CAPTION.lock().is_ok_and(|b| b.contains(p.x, p.y))
                {
                    return HTMAXBUTTON as LRESULT;
                }
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wparam == HTMAXBUTTON as WPARAM => {
                unsafe { SetCapture(hwnd) };
                let captured = unsafe { GetCapture() } == hwnd;
                if let Ok(mut b) = CAPTION.lock() {
                    b.pressed = captured;
                }
                return 0;
            }
            WM_LBUTTONUP if release_button(hwnd, point(lparam)) => return 0,
            WM_NCLBUTTONUP if wparam == HTMAXBUTTON as WPARAM => {
                let mut p = point(lparam);
                if unsafe { ScreenToClient(hwnd, &mut p) } != 0 {
                    release_button(hwnd, p);
                }
                return 0;
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                if let Ok(mut b) = CAPTION.lock() {
                    b.pressed = false;
                }
            }
            WM_ENTERSIZEMOVE => MOVING.store(true, Ordering::Relaxed),
            WM_EXITSIZEMOVE => MOVING.store(false, Ordering::Relaxed),
            WM_DPICHANGED => {
                let before = rect(hwnd);
                let suggested = unsafe { *(lparam as *const RECT) };
                let moving = MOVING.load(Ordering::Relaxed);
                let storm = storm();
                let result = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                let keep = moving || storm;
                place(hwnd, if keep { &before } else { &suggested });
                crate::system::trace::line(
                    tf!(
                        "[DPI] {} dpi, {}: окно {}×{} в ({}, {})",
                        "[DPI] {} dpi, {}: window {}×{} at ({}, {})",
                        wparam & 0xFFFF,
                        if storm {
                            tr!("частая смена — геометрия сохранена")
                        } else if moving {
                            tr!("перетаскивание — геометрия сохранена")
                        } else {
                            tr!("прямоугольник Windows")
                        },
                        if keep {
                            before.right - before.left
                        } else {
                            suggested.right - suggested.left
                        },
                        if keep {
                            before.bottom - before.top
                        } else {
                            suggested.bottom - suggested.top
                        },
                        if keep { before.left } else { suggested.left },
                        if keep { before.top } else { suggested.top },
                    ),
                    false,
                );
                return result;
            }
            _ => {}
        }
        unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
    }

    pub fn cursor() -> Option<(f32, f32)> {
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let main = MAIN.load(Ordering::Relaxed);
        if main == 0 {
            return None;
        }
        let mut point = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut point) } == 0
            || unsafe { ScreenToClient(main as HWND, &mut point) } == 0
        {
            return None;
        }
        Some((point.x as f32, point.y as f32))
    }

    pub fn adopt(title: &str) -> bool {
        let main = MAIN.load(Ordering::Relaxed);
        if main == 0 {
            return false;
        }
        struct Search {
            title: Vec<u16>,
            main: isize,
            found: HWND,
        }
        unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> i32 {
            let search = unsafe { &mut *(data as *mut Search) };
            if hwnd as isize == search.main || !ours(hwnd) {
                return 1;
            }
            let mut buf = [0u16; 256];
            let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
            if len > 0 && buf[..len as usize] == search.title[..] {
                search.found = hwnd;
                return 0;
            }
            1
        }
        let mut search = Search {
            title: title.encode_utf16().collect(),
            main,
            found: std::ptr::null_mut(),
        };
        unsafe { EnumWindows(Some(each), &mut search as *mut Search as LPARAM) };
        if search.found.is_null() {
            return false;
        }
        unsafe { SetWindowLongPtrW(search.found, GWLP_HWNDPARENT, main) };
        true
    }

    #[test]
    fn native_maximize_posts_one_command_only_after_release_inside() {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, MSG, PM_REMOVE, PeekMessageW, SendMessageW, WS_POPUP,
        };
        let class: Vec<_> = "STATIC\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0, class.as_ptr(), null(), WS_POPUP, 0, 0, 400, 200,
                null_mut(), null_mut(), null_mut(), null(),
            )
        };
        assert!(!hwnd.is_null());
        assert_ne!(unsafe { SetWindowSubclass(hwnd, Some(steady_dpi), 1, 0) }, 0);
        caption([310, 5, 350, 31]);
        let mut p = POINT { x: 330, y: 17 };
        assert_ne!(unsafe { ClientToScreen(hwnd, &mut p) }, 0);
        let pack = |x: i32, y: i32| (x as u16 as LPARAM) | ((y as u16 as LPARAM) << 16);
        let screen = pack(p.x, p.y);
        let send = |msg, wp, lp| unsafe { SendMessageW(hwnd, msg, wp, lp) };
        let hit = send(WM_NCHITTEST, 0, screen);
        assert_eq!(hit, HTMAXBUTTON as LRESULT);
        let pending = || {
            let mut msg = MSG::default();
            let found = unsafe {
                PeekMessageW(&mut msg, hwnd, WM_SYSCOMMAND, WM_SYSCOMMAND, PM_REMOVE)
            };
            (found != 0).then_some(msg.wParam)
        };
        for (release, expected) in [(365, None), (330, Some(SC_MAXIMIZE as WPARAM))] {
            send(WM_NCLBUTTONDOWN, hit as WPARAM, screen);
            assert_eq!(unsafe { GetCapture() }, hwnd);
            assert_eq!(pending(), None);
            send(WM_LBUTTONUP, 0, pack(release, 17));
            assert_ne!(unsafe { GetCapture() }, hwnd);
            assert_eq!(pending(), expected);
            assert_eq!(pending(), None);
        }
        caption([0; 4]);
        unsafe { DestroyWindow(hwnd) };
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn remember_main() {}

    pub fn cursor() -> Option<(f32, f32)> {
        None
    }

    pub fn adopt(_title: &str) -> bool {
        true
    }
}

pub(crate) use imp::adopt;
pub(crate) use imp::{cursor, remember_main};
#[cfg(windows)]
pub(crate) use imp::caption;

pub(crate) const OWNED: bool = cfg!(windows);

pub(crate) const NATIVE_ALPHA: bool = cfg!(any(windows, target_os = "macos"));

#[cfg(windows)]
pub(crate) fn set_alpha(title: &str, alpha: u8) -> bool {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId,
        LWA_ALPHA, SetLayeredWindowAttributes, SetWindowLongPtrW, WS_EX_LAYERED,
    };
    struct Search {
        title: Vec<u16>,
        pid: u32,
        found: HWND,
    }
    unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> i32 {
        let search = unsafe { &mut *(data as *mut Search) };
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != search.pid {
            return 1;
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len > 0 && buf[..len as usize] == search.title[..] {
            search.found = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search {
        title: title.encode_utf16().collect(),
        pid: unsafe { GetCurrentProcessId() },
        found: std::ptr::null_mut(),
    };
    unsafe { EnumWindows(Some(each), &mut search as *mut Search as LPARAM) };
    if search.found.is_null() {
        return false;
    }
    unsafe {
        let style = GetWindowLongPtrW(search.found, GWL_EXSTYLE);
        SetWindowLongPtrW(search.found, GWL_EXSTYLE, style | WS_EX_LAYERED as isize);
        SetLayeredWindowAttributes(search.found, 0, alpha, LWA_ALPHA) != 0
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn set_alpha(title: &str, alpha: u8) -> bool {
    use objc2::MainThreadMarker;
    use objc2_app_kit::NSApplication;
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let app = NSApplication::sharedApplication(mtm);
    let mut found = false;
    for window in app.windows().iter() {
        if window.title().to_string() == title {
            window.setAlphaValue(alpha as f64 / 255.0);
            found = true;
        }
    }
    found
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn set_alpha(_title: &str, _alpha: u8) -> bool {
    true
}

#[cfg(any(windows, test))]
fn fit_search(pos: eframe::egui::Pos2, size: eframe::egui::Vec2, work: eframe::egui::Rect) -> eframe::egui::Pos2 {
    let bounds = work.shrink(8.0);
    pos.min(bounds.max - size).max(bounds.min)
}

#[cfg(any(windows, test))]
fn search_space(pos: eframe::egui::Pos2, size: eframe::egui::Vec2, work: eframe::egui::Rect, moved: bool) -> (eframe::egui::Pos2, f32) {
    let origin = if moved { pos } else { fit_search(pos, size, work) };
    (origin, (work.bottom() - 8.0 - origin.y).max(size.y))
}

#[cfg(windows)]
pub(super) fn search_position(pos: eframe::egui::Pos2, size: eframe::egui::Vec2, scale: f32, moved: bool) -> (eframe::egui::Pos2, f32) {
    use eframe::egui::{Rect, pos2};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
    };
    let rect = RECT {
        left: (pos.x * scale).round() as i32,
        top: (pos.y * scale).round() as i32,
        right: ((pos.x + size.x) * scale).round() as i32,
        bottom: ((pos.y + size.y) * scale).round() as i32,
    };
    let monitor = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return (pos, 1400.0);
    }
    let r = info.rcWork;
    let work = Rect::from_min_max(
        pos2(r.left as f32, r.top as f32) / scale,
        pos2(r.right as f32, r.bottom as f32) / scale,
    );
    search_space(pos, size, work, moved)
}

#[test]
fn search_stays_on_target_monitor() {
    use eframe::egui::{Rect, pos2, vec2};
    let work = Rect::from_min_max(pos2(-1024.0, 0.0), pos2(0.0, 728.0));
    let size = vec2(540.0, 98.0);
    let fitted = fit_search(pos2(-440.0, 70.0), size, work);
    assert_eq!(fitted, pos2(-548.0, 70.0));
    assert_eq!(fit_search(fitted, vec2(540.0, 56.0), work), fitted);
    assert_eq!(fit_search(pos2(-1050.0, 705.0), size, work), pos2(-1016.0, 622.0));
}


#[test]
fn resizing_results_keeps_the_search_header_fixed() {
    use eframe::egui::{Rect, pos2, vec2};
    let work = Rect::from_min_max(pos2(-1280.0, 0.0), pos2(0.0, 768.0));
    let anchor = pos2(-680.0, 72.0);
    let minimum = vec2(600.0, 340.0);
    let (pos, room) = search_space(anchor, minimum, work, false);
    for height in [470.0_f32, 690.0, 810.0, 1400.0, 380.0] {
        assert_eq!(pos, anchor);
        assert!(pos.y + height.min(room) <= work.bottom() - 8.0);
    }
    assert_eq!(search_space(pos2(-690.0, 200.0), minimum, work, true).1, 560.0);
}

#[test]
fn maximize_click_is_consumed_once_and_stays_inside_the_button() {
    let mut button = MaximizeButton { bounds: [1210, 4, 1250, 30], pressed: false };
    assert_eq!(button.release(1230, 16), None);
    button.pressed = true;
    assert_eq!(button.release(1230, 16), Some(true));
    assert_eq!(button.release(1230, 16), None);
    for (x, y) in [(1209, 15), (1250, 15), (1230, 3), (1230, 30)] {
        button.pressed = true;
        assert_eq!(button.release(x, y), Some(false));
        assert_eq!(button.release(1230, 16), None);
    }
    button.pressed = true;
    button.bounds = [1550, 6, 1610, 45];
    assert_eq!(button.release(1230, 16), Some(false));
    assert!(button.contains(1550, 6));
    assert!(button.contains(1609, 44));
}
