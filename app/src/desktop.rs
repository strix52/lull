use std::sync::atomic::{AtomicIsize, Ordering};

use windows::Win32::Foundation::{
    E_FAIL, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, GetWindowRgnBox, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, Result, w};

static NEXT_WINDOW_ID: AtomicIsize = AtomicIsize::new(1);

pub struct Desktop {
    pub hwnd: HWND,
    pub width: u32,
    pub height: u32,
    parent: HWND,
    icons: HWND,
    window_id: isize,
}

impl Desktop {
    pub fn attach() -> Result<Self> {
        unsafe {
            let parent = FindWindowW(w!("Progman"), None)?;
            let icons = FindWindowExW(Some(parent), None, w!("SHELLDLL_DefView"), None)?;
            if !has_ex_style(parent, WS_EX_NOREDIRECTIONBITMAP)
                || !has_ex_style(icons, WS_EX_LAYERED)
            {
                return Err(Error::new(
                    E_FAIL,
                    "Explorer does not expose the raised desktop",
                ));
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
            let class = w!("LullDesktopHost");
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

/// True when one visible top-level window above the desktop hides at least
/// 95% of the primary work area. Walks the Z-order from the top once and stops
/// at the desktop windows.
pub fn covered() -> bool {
    let Ok(monitor) = primary_monitor() else {
        return false;
    };
    let mut search = Cover {
        work: monitor.rcWork,
        shell: unsafe { GetShellWindow() },
        found: false,
    };
    if rectangle_area(search.work) == 0 {
        return false;
    }
    // EnumWindows reports an error when the callback stops early; that is expected.
    let _ = unsafe { EnumWindows(Some(cover_proc), LPARAM(&raw mut search as isize)) };
    search.found
}

struct Cover {
    work: RECT,
    shell: HWND,
    found: bool,
}

unsafe extern "system" fn cover_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = unsafe { &mut *(lparam.0 as *mut Cover) };
    if hwnd == search.shell || is_desktop_class(hwnd) {
        return false.into();
    }
    if unsafe { hides_work_area(hwnd, search.work) } {
        search.found = true;
        return false.into();
    }
    true.into()
}

fn class_name(hwnd: HWND) -> String {
    let mut class = [0u16; 256];
    let length = unsafe { GetClassNameW(hwnd, &mut class) };
    String::from_utf16_lossy(&class[..length.max(0) as usize])
}

fn is_desktop_class(hwnd: HWND) -> bool {
    matches!(class_name(hwnd).as_str(), "Progman" | "WorkerW")
}

/// Cheap tests first; the DWM queries run only for big, visible candidates.
unsafe fn hides_work_area(hwnd: HWND, work: RECT) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || IsIconic(hwnd).as_bool()
            || has_ex_style(
                hwnd,
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            )
        {
            return false;
        }
        let mut rough = RECT::default();
        if GetWindowRect(hwnd, &mut rough).is_err() || !mostly_covers(work, rough) {
            return false;
        }
        // A layered window counts only when it is opaque. Per-pixel alpha
        // windows (no attributes), color keys and partial alpha do not.
        if has_ex_style(hwnd, WS_EX_LAYERED) {
            let (mut alpha, mut flags) = (0u8, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
            if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_err()
                || flags.contains(LWA_COLORKEY)
                || (flags.contains(LWA_ALPHA) && alpha < 255)
            {
                return false;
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
            return false;
        }
        // A custom window region can leave parts of its frame uncovered.
        if GetWindowRgnBox(hwnd, &mut RECT::default()).0 != 0 {
            return false;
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
            return false;
        }
        let mut bounds = RECT::default();
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
        .is_ok()
            && mostly_covers(work, bounds)
    }
}

/// True when `window` covers at least 95% of `work`.
fn mostly_covers(work: RECT, window: RECT) -> bool {
    let area = rectangle_area(work);
    let intersection = RECT {
        left: work.left.max(window.left),
        top: work.top.max(window.top),
        right: work.right.min(window.right),
        bottom: work.bottom.min(window.bottom),
    };
    area > 0 && rectangle_area(intersection) * 100 >= area * 95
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

    #[test]
    fn maximized_window_covers() {
        let frame = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        assert!(mostly_covers(WORK, frame));
    }

    #[test]
    fn half_window_does_not_cover() {
        let frame = RECT {
            left: 0,
            top: 0,
            right: 960,
            bottom: 1032,
        };
        assert!(!mostly_covers(WORK, frame));
    }

    #[test]
    fn window_on_other_monitor_does_not_cover() {
        let frame = RECT {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        assert!(!mostly_covers(WORK, frame));
    }
}
