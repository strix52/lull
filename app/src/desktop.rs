use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{
    CloseHandle, E_FAIL, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, GetWindowRgnBox, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, PWSTR, Result, w};

use crate::log::log;

static NEXT_WINDOW_ID: AtomicIsize = AtomicIsize::new(1);

pub struct Desktop {
    pub hwnd: HWND,
    pub width: u32,
    pub height: u32,
    parent: HWND,
    icons: HWND,
    /// Explorer's wallpaper window, when it had one at attach time.
    worker: Option<HWND>,
    window_id: isize,
}

impl Desktop {
    pub fn attach() -> Result<Self> {
        unsafe {
            let parent = FindWindowW(w!("Progman"), None)?;
            // Ask Explorer to draw the stock wallpaper in its own WorkerW below the
            // icon view. Without this, a fresh Explorer session (after a reboot)
            // paints the wallpaper inside the icon view, which hides our window.
            // The message is undocumented; every live wallpaper app sends it.
            for (wparam, lparam) in [(0xD, 1), (0, 0)] {
                let _ = SendMessageTimeoutW(
                    parent,
                    0x052C,
                    WPARAM(wparam),
                    LPARAM(lparam),
                    SMTO_ABORTIFHUNG,
                    1000,
                    None,
                );
            }
            let icons = FindWindowExW(Some(parent), None, w!("SHELLDLL_DefView"), None)?;
            if !has_ex_style(parent, WS_EX_NOREDIRECTIONBITMAP)
                || !has_ex_style(icons, WS_EX_LAYERED)
            {
                return Err(Error::new(
                    E_FAIL,
                    "Explorer does not expose the raised desktop",
                ));
            }

            let worker = wallpaper_worker(parent);
            if worker.is_none() {
                log!("Explorer made no wallpaper window; it may paint over the video");
            }

            let monitor = primary_monitor()?;
            let bounds = monitor.rcMonitor;
            let width = bounds.right - bounds.left;
            let height = bounds.bottom - bounds.top;
            let mut origin = POINT { x: 0, y: 0 };
            if !ClientToScreen(parent, &mut origin).as_bool() {
                return Err(Error::from_thread());
            }

            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = w!("SundownDesktopHost");
            let atom = RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            });
            if atom == 0 {
                let error = Error::from_thread();
                if error.code() != ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
                    return Err(error);
                }
            }

            let hwnd = CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT,
                class,
                w!(""),
                WS_CHILD | WS_DISABLED,
                bounds.left - origin.x,
                bounds.top - origin.y,
                width,
                height,
                Some(parent),
                None,
                Some(instance),
                None,
            )?;
            let window_id = NEXT_WINDOW_ID.fetch_add(1, Ordering::Relaxed);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, window_id);
            let desktop = Self {
                hwnd,
                width: width as u32,
                height: height as u32,
                parent,
                icons,
                worker,
                window_id,
            };

            // Place our child directly below the icon view and above any existing WorkerW.
            SetWindowPos(
                hwnd,
                Some(icons),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
            )?;
            if !desktop.is_alive() {
                return Err(Error::new(
                    E_FAIL,
                    "Desktop host placement changed during attachment",
                ));
            }
            Ok(desktop)
        }
    }

    pub fn is_alive(&self) -> bool {
        unsafe {
            if !self.owns_window()
                || GetParent(self.hwnd).ok() != Some(self.parent)
                || GetParent(self.icons).ok() != Some(self.parent)
                || GetWindow(self.icons, GW_HWNDNEXT).ok() != Some(self.hwnd)
                || !IsWindowVisible(self.hwnd).as_bool()
                // Without it, Explorer paints the wallpaper over the video.
                || (self.worker.is_some() && wallpaper_worker(self.parent) != self.worker)
            {
                return false;
            }

            let mut bounds = RECT::default();
            if GetWindowRect(self.hwnd, &mut bounds).is_err() {
                return false;
            }
            primary_monitor().is_ok_and(|monitor| bounds == monitor.rcMonitor)
        }
    }

    fn owns_window(&self) -> bool {
        unsafe {
            IsWindow(Some(self.hwnd)).as_bool()
                && GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == self.window_id
        }
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if self.owns_window() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}

fn wallpaper_worker(parent: HWND) -> Option<HWND> {
    unsafe { FindWindowExW(Some(parent), None, w!("WorkerW"), None) }.ok()
}

/// True when the visible top-level windows above the desktop together hide at
/// least 95% of the primary work area, so tiled windows count too. Walks the
/// Z-order from the top once and stops at the desktop windows.
pub fn covered() -> bool {
    let Ok(monitor) = primary_monitor() else {
        return false;
    };
    let mut search = Cover {
        shell: unsafe { GetShellWindow() },
        uncovered: Uncovered::new(monitor.rcWork),
    };
    if search.uncovered.total == 0 {
        return false;
    }
    // EnumWindows reports an error when the callback stops early; that is expected.
    let _ = unsafe { EnumWindows(Some(cover_proc), LPARAM(&raw mut search as isize)) };
    search.uncovered.mostly_hidden()
}

struct Cover {
    shell: HWND,
    uncovered: Uncovered,
}

/// The parts of the work area that no window hides, as disjoint rectangles.
struct Uncovered {
    total: i64,
    parts: Vec<RECT>,
}

impl Uncovered {
    fn new(work: RECT) -> Self {
        Self {
            total: rectangle_area(work),
            parts: vec![work],
        }
    }

    fn touches(&self, window: RECT) -> bool {
        self.parts
            .iter()
            .any(|&part| rectangle_area(intersection(part, window)) > 0)
    }

    fn hide(&mut self, window: RECT) {
        let mut left = Vec::with_capacity(self.parts.len() + 3);
        for part in self.parts.drain(..) {
            let hit = intersection(part, window);
            if rectangle_area(hit) == 0 {
                left.push(part);
                continue;
            }
            // Full-width strips above and below, then the two sides.
            left.extend(
                [
                    RECT {
                        bottom: hit.top,
                        ..part
                    },
                    RECT {
                        top: hit.bottom,
                        ..part
                    },
                    RECT {
                        right: hit.left,
                        top: hit.top,
                        bottom: hit.bottom,
                        ..part
                    },
                    RECT {
                        left: hit.right,
                        top: hit.top,
                        bottom: hit.bottom,
                        ..part
                    },
                ]
                .into_iter()
                .filter(|&rect| rectangle_area(rect) > 0),
            );
        }
        self.parts = left;
    }

    /// True when at most 5% is still uncovered.
    fn mostly_hidden(&self) -> bool {
        let left: i64 = self.parts.iter().copied().map(rectangle_area).sum();
        left * 100 <= self.total * 5
    }
}

unsafe extern "system" fn cover_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = unsafe { &mut *(lparam.0 as *mut Cover) };
    if hwnd == search.shell || is_desktop_class(hwnd) {
        return false.into();
    }
    if let Some(bounds) = unsafe { opaque_bounds(hwnd, &search.uncovered) } {
        search.uncovered.hide(bounds);
    }
    (!search.uncovered.mostly_hidden()).into()
}

fn class_name(hwnd: HWND) -> String {
    let mut class = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, &mut class) };
    String::from_utf16_lossy(&class[..length.max(0) as usize])
}

fn is_desktop_class(hwnd: HWND) -> bool {
    matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW")
}

/// The area an opaque window hides. Cheap tests first; the DWM queries run only
/// for visible windows over a part that is still uncovered.
unsafe fn opaque_bounds(hwnd: HWND, uncovered: &Uncovered) -> Option<RECT> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || has_ex_style(
                hwnd,
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            )
        {
            return None;
        }
        let mut rough = RECT::default();
        if GetWindowRect(hwnd, &mut rough).is_err() || !uncovered.touches(rough) {
            return None;
        }
        // A layered window counts only when it is opaque. Per-pixel alpha
        // windows (no attributes), color keys and partial alpha do not.
        if has_ex_style(hwnd, WS_EX_LAYERED) {
            let (mut alpha, mut flags) = (0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_err()
                || flags.contains(LWA_COLORKEY)
                || (flags.contains(LWA_ALPHA) && alpha < 255)
            {
                return None;
            }
        }
        if matches!(
            class_name(hwnd).as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "SHELLDLL_DefView"
                | "MultitaskingViewFrame"
                | "XamlExplorerHostIslandWindow"
        ) {
            return None;
        }
        // A custom window region can leave parts of its frame uncovered.
        if GetWindowRgnBox(hwnd, &mut RECT::default()).0 != 0 {
            return None;
        }
        let mut cloaked = 0u32;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
        .is_err()
            || cloaked != 0
        {
            return None;
        }
        let mut bounds = RECT::default();
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
        .then_some(bounds)
    }
}

/// The overlap. Its area is 0 when the rectangles do not meet.
fn intersection(a: RECT, b: RECT) -> RECT {
    RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    }
}

/// The exe name, in lower case, of the window in front.
pub fn foreground_app(cache: &mut ForegroundApp) -> Option<&str> {
    let hwnd = unsafe { GetForegroundWindow() };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&raw mut pid)) };
    if pid == 0 {
        return None;
    }
    if cache.key != (hwnd.0 as isize, pid) {
        cache.key = (hwnd.0 as isize, pid);
        cache.name = process_name(pid);
    }
    cache.name.as_deref()
}

/// Keeps the last name, so the poll opens a process only when focus moves.
#[derive(Default)]
pub struct ForegroundApp {
    key: (isize, u32),
    name: Option<String>,
}

fn process_name(pid: u32) -> Option<String> {
    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(process);
        result.ok()?;
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    Some(path.rsplit('\\').next()?.to_lowercase())
}

fn primary_monitor() -> Result<MONITORINFO> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if !GetMonitorInfoW(monitor, &mut info).as_bool() {
            return Err(Error::from_thread());
        }
    }
    Ok(info)
}

fn has_ex_style(hwnd: HWND, style: WINDOW_EX_STYLE) -> bool {
    unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & style.0 != 0 }
}

fn rectangle_area(rect: RECT) -> i64 {
    (i64::from(rect.right) - i64::from(rect.left)).max(0)
        * (i64::from(rect.bottom) - i64::from(rect.top)).max(0)
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: RECT = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
    };

    fn hidden_by(windows: &[(i32, i32, i32, i32)]) -> bool {
        let mut uncovered = Uncovered::new(WORK);
        for &(left, top, right, bottom) in windows {
            uncovered.hide(RECT {
                left,
                top,
                right,
                bottom,
            });
        }
        uncovered.mostly_hidden()
    }

    #[test]
    fn maximized_window_covers() {
        assert!(hidden_by(&[(0, 0, 1920, 1032)]));
        assert!(hidden_by(&[(-8, -8, 1928, 1040)]));
    }

    #[test]
    fn partial_windows_do_not_cover() {
        assert!(!hidden_by(&[]));
        assert!(!hidden_by(&[(0, 0, 960, 1032)]));
        // Two windows in the same place still hide only that place.
        assert!(!hidden_by(&[(0, 0, 960, 1032), (0, 0, 960, 1032)]));
        // Another monitor.
        assert!(!hidden_by(&[(1920, 0, 3840, 1080)]));
    }

    #[test]
    fn tiled_windows_cover_together() {
        assert!(hidden_by(&[(3, 3, 958, 1029), (962, 3, 1917, 1029)]));
        assert!(hidden_by(&[
            (3, 3, 958, 1029),
            (962, 3, 1917, 514),
            (962, 518, 1917, 1029),
        ]));
        // One tile of three is missing.
        assert!(!hidden_by(&[(3, 3, 958, 1029), (962, 3, 1917, 514)]));
    }

    #[test]
    fn overlapping_windows_are_counted_once() {
        let mut uncovered = Uncovered::new(WORK);
        for (left, right) in [(0, 1000), (500, 1500)] {
            uncovered.hide(RECT {
                left,
                right,
                ..WORK
            });
        }
        let left: i64 = uncovered.parts.iter().copied().map(rectangle_area).sum();
        assert_eq!(left, 420 * 1032);
    }
}
