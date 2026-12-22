#![windows_subsystem = "windows"]

//! The window of Lull. It holds no settings of its own: it shows what
//! `lull.exe` reports and sends it commands. Closing it frees all its memory.

#[path = "../../app/src/config.rs"]
#[allow(dead_code)]
mod config;
#[path = "../../app/src/dialog.rs"]
mod dialog;
mod icons;
mod link;
#[path = "../../app/src/playlist.rs"]
#[allow(dead_code)]
mod playlist;
#[path = "../../app/src/protocol.rs"]
#[allow(dead_code)]
mod protocol;
mod thumbnail;
mod view;

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::{Theme, TitleBar};
use gpui_kit::{
    App, AppContext as _, Bounds, SharedString, TitlebarOptions, Window, WindowBounds, WindowKind,
    WindowOptions, hsla, px, size,
};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};
use windows::core::w;

const TITLE: &str = "Lull settings";

fn main() {
    // The handle stays open until the process ends.
    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\Lull.Settings")) };
    if mutex.is_ok() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        show_existing();
        return;
    }
    gpui_kit::application().with_assets(icons::Icons).run(|cx| {
        gpui_kit::init(cx);
        // On a small or strongly scaled screen, leave room for the taskbar.
        let screen = cx
            .primary_display()
            .map_or(size(px(720.), px(640.)), |display| {
                display.visible_bounds().size
            });
        let bounds = Bounds::centered(
            None,
            size(
                px(720.).min(screen.width),
                px(640.).min(screen.height - px(24.)),
            ),
            cx,
        );
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(560.), px(400.))),
            // A dialog: tiling window managers let it float above the tiles.
            kind: WindowKind::Dialog,
            titlebar: Some(TitlebarOptions {
                title: Some(SharedString::from(TITLE)),
                ..TitleBar::title_bar_options()
            }),
            ..TitleBar::window_options()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            apply_theme(window, cx);
            window.observe_window_appearance(apply_theme).detach();
            cx.new(view::View::new)
        });
        // Without a window, the process would stay and block the next start.
        cx.spawn(async move |cx| {
            if opened.await.is_err() {
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    });
}

/// Follows the light or dark mode of Windows, with the blue of Lull's icon.
fn apply_theme(window: &mut Window, cx: &mut App) {
    Theme::sync_system_appearance(Some(window), cx);
    // For screenshots: `LULL_THEME=light` or `dark`, in driver builds only.
    #[cfg(feature = "driver")]
    match std::env::var("LULL_THEME").as_deref() {
        Ok("light") => Theme::change(gpui_kit::component::ThemeMode::Light, Some(window), cx),
        Ok("dark") => Theme::change(gpui_kit::component::ThemeMode::Dark, Some(window), cx),
        _ => {}
    }
    // Always, so that a small window shows that there is more below.
    Theme::set_scrollbar_mode(ScrollbarMode::Always, cx);
    Theme::update(cx, |theme| {
        let (accent, hover, active) = if theme.mode.is_dark() {
            (0.62, 0.68, 0.56)
        } else {
            (0.44, 0.39, 0.34)
        };
        let blue = |lightness| hsla(218. / 360., 0.55, lightness, 1.);
        let on_blue = if theme.mode.is_dark() {
            hsla(222. / 360., 0.45, 0.10, 1.)
        } else {
            hsla(0., 0., 1., 1.)
        };
        theme.primary = blue(accent);
        theme.primary_hover = blue(hover);
        theme.primary_active = blue(active);
        theme.primary_foreground = on_blue;
        theme.button_primary = blue(accent);
        theme.button_primary_hover = blue(hover);
        theme.button_primary_active = blue(active);
        theme.button_primary_foreground = on_blue;
        theme.ring = blue(accent);
    });
}

fn show_existing() {
    let title = windows::core::HSTRING::from(TITLE);
    unsafe {
        if let Ok(hwnd) = FindWindowW(w!("Zed::Window"), &title) {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}
