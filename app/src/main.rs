#![windows_subsystem = "windows"]

//! Lull: a resident tray app that plays a looping video under the
//! desktop icons and steps aside whenever nobody can see it.

mod app;
mod config;
mod desktop;
mod dialog;
mod frame_server;
mod log;
mod player;
mod tray;

use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use app::{App, Event, TIMER_POLL, TIMER_RELEASE, reason};
use config::{Config, Renderer};
use log::log;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0,
    WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::POWERBROADCAST_SETTING;
use windows::Win32::System::SystemServices::{
    GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows::Win32::System::Threading::{
    CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::System::WinRT::{RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{GUID, PCWSTR, Result, w};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_MEDIA_FAILED: u32 = WM_APP + 2;
const WM_APP_DRAIN: u32 = WM_APP + 3;
pub const WM_APP_DEVICE_LOST: u32 = WM_APP + 4;

const CONTROL_CLASS: PCWSTR = w!("LullControl");
const INSTANCE_MUTEX: PCWSTR = w!("Local\\Lull.Instance");
const COPY_VIDEO: usize = 0x4c57_0001;
const COPY_MAX_BYTES: usize = 64 * 1024;

const ID_CHOOSE: u32 = 1;
const ID_PAUSE: u32 = 2;
const ID_AUTOSTART: u32 = 3;
const ID_EXIT: u32 = 4;
const ID_SAVER: u32 = 5;

const USAGE: &str = "Usage: lull [--media-engine | --frame-server] [video] | --stop";

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
    static PENDING: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
    static STOPPING: Cell<bool> = const { Cell::new(false) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// True while the tray menu or the file dialog runs its modal loop.
    static MODAL: Cell<bool> = const { Cell::new(false) };
    /// A close request that arrived during a modal loop.
    static CLOSE_DEFERRED: Cell<bool> = const { Cell::new(false) };
}

/// Marks a modal loop on this thread. On drop, it replays a deferred close.
struct Modal(HWND);

impl Modal {
    fn enter(hwnd: HWND) -> Option<Self> {
        (!MODAL.replace(true)).then_some(Self(hwnd))
    }
}

impl Drop for Modal {
    fn drop(&mut self) {
        MODAL.set(false);
        if CLOSE_DEFERRED.replace(false) {
            let _ = unsafe { PostMessageW(Some(self.0), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
    }
}

enum Command {
    Run {
        video: Option<PathBuf>,
        renderer: Option<Renderer>,
    },
    Stop,
    Help,
}

fn parse_args() -> std::result::Result<Command, String> {
    let (mut video, mut renderer, mut stop) = (None, None, false);
    for arg in std::env::args_os().skip(1) {
        match arg.to_str() {
            Some("--stop") => stop = true,
            Some("--media-engine") => renderer = Some(Renderer::MediaEngine),
            Some("--frame-server") => renderer = Some(Renderer::FrameServer),
            Some("--help" | "-h" | "/?") => return Ok(Command::Help),
            Some(flag) if flag.starts_with("--") => return Err(format!("Unknown option {flag}")),
            _ if video.is_some() => return Err("Give one video path".into()),
            _ => {
                let path = std::path::absolute(PathBuf::from(arg)).map_err(|e| e.to_string())?;
                video = Some(path);
            }
        }
    }
    Ok(if stop {
        Command::Stop
    } else {
        Command::Run { video, renderer }
    })
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Apartment;

impl Apartment {
    fn enter() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_SINGLETHREADED) }?;
        Ok(Self)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn main() -> ExitCode {
    let command = match parse_args() {
        Ok(Command::Help) => {
            eprintln!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(command) => command,
        Err(message) => {
            eprintln!("lull: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mutex = unsafe { CreateMutexW(None, false, INSTANCE_MUTEX) };
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let _mutex = match mutex {
        Ok(handle) => Handle(handle),
        Err(error) => {
            eprintln!("lull: {error}");
            return ExitCode::FAILURE;
        }
    };
    if existing {
        return forward(command);
    }
    match command {
        Command::Run { video, renderer } => match run(video, renderer) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                log!("Fatal: {error}");
                ExitCode::FAILURE
            }
        },
        _ => {
            eprintln!("lull is not running");
            ExitCode::from(1)
        }
    }
}

/// Hands a command to the running instance.
fn forward(command: Command) -> ExitCode {
    let mut target = None;
    // The first instance may still be creating its window.
    for _ in 0..50 {
        if let Ok(hwnd) = unsafe { FindWindowW(CONTROL_CLASS, None) } {
            target = Some(hwnd);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some(hwnd) = target else {
        eprintln!("lull: the running instance has no window");
        return ExitCode::FAILURE;
    };
    match command {
        Command::Stop => unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
            let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
                .ok()
                .map(Handle);
            if PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
                eprintln!("lull: could not reach the running instance");
                return ExitCode::FAILURE;
            }
            if let Some(process) = process
                && WaitForSingleObject(process.0, 10_000) != WAIT_OBJECT_0
            {
                eprintln!("lull: the running instance did not exit in 10 s");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        },
        Command::Run {
            video: Some(path), ..
        } => {
            let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            let data = COPYDATASTRUCT {
                dwData: COPY_VIDEO,
                cbData: (wide.len() * 2) as u32,
                lpData: wide.as_ptr() as *mut _,
            };
            let mut reply = 0;
            unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_COPYDATA,
                    WPARAM(0),
                    LPARAM(&data as *const _ as isize),
                    SMTO_ABORTIFHUNG,
                    5_000,
                    Some(&raw mut reply),
                )
            };
            if reply == 1 {
                ExitCode::SUCCESS
            } else {
                eprintln!("lull: the running instance did not accept the video");
                ExitCode::FAILURE
            }
        }
        Command::Run { video: None, .. } | Command::Help => {
            eprintln!("lull is already running");
            ExitCode::SUCCESS
        }
    }
}

fn run(video: Option<PathBuf>, renderer: Option<Renderer>) -> Result<()> {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Some(dir) = config::dir() {
        let _ = std::fs::create_dir_all(&dir);
        log::init(&dir.join("wallpaper.log"));
    }
    let _apartment = Apartment::enter()?;
    let config = Config::load();
    let renderer = renderer.unwrap_or(config.renderer);

    let hwnd = unsafe {
        TASKBAR_CREATED.set(RegisterWindowMessageW(w!("TaskbarCreated")));
        let instance = windows::Win32::Foundation::HINSTANCE(GetModuleHandleW(None)?.0);
        if RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            lpszClassName: CONTROL_CLASS,
            ..Default::default()
        }) == 0
        {
            return Err(windows::core::Error::from_thread());
        }
        // A hidden top-level window: it receives broadcasts such as
        // TaskbarCreated, which message-only windows do not.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CONTROL_CLASS,
            w!("Lull"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?
    };
    let app = App::new(hwnd, config, renderer)?;
    APP.with_borrow_mut(|slot| *slot = Some(app));
    // Before Start, events only update state. So the first open already sees
    // the power and session notifications that arrived during setup.
    if let Some(video) = video {
        dispatch(hwnd, Event::Video(video));
    }
    pump_pending();
    drain(hwnd);
    dispatch(hwnd, Event::Start);

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    shutdown();
    Ok(())
}

/// Delivers the messages already waiting for this thread.
fn pump_pending() {
    let mut message = MSG::default();
    for _ in 0..256 {
        if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        if message.message == WM_QUIT {
            unsafe { PostQuitMessage(message.wParam.0 as i32) };
            break;
        }
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Runs `event` now, or queues it if the app is busy further up this thread's
/// stack (COM calls and modal loops can dispatch messages re-entrantly).
fn dispatch(hwnd: HWND, event: Event) {
    let deferred = APP.with(|cell| match cell.try_borrow_mut() {
        Ok(mut slot) => match slot.as_mut() {
            Some(app) => {
                app.handle(event);
                None
            }
            None => Some(event),
        },
        Err(_) => Some(event),
    });
    if let Some(event) = deferred
        && !matches!(event, Event::Tick)
        && !STOPPING.get()
    {
        PENDING.with_borrow_mut(|pending| pending.push(event));
        let _ = unsafe { PostMessageW(Some(hwnd), WM_APP_DRAIN, WPARAM(0), LPARAM(0)) };
    }
}

fn drain(hwnd: HWND) {
    for event in PENDING.with_borrow_mut(std::mem::take) {
        dispatch(hwnd, event);
    }
}

fn with_app<R>(f: impl FnOnce(&App) -> R) -> Option<R> {
    APP.with(|cell| cell.try_borrow().ok().and_then(|slot| slot.as_ref().map(f)))
}

fn shutdown() {
    STOPPING.set(true);
    let app = APP.with(|cell| cell.try_borrow_mut().ok().and_then(|mut slot| slot.take()));
    drop(app);
}

fn choose_video(hwnd: HWND) {
    let current = with_app(|app| app.current_video().map(Path::to_path_buf)).flatten();
    match dialog::choose_video(hwnd, current.as_deref()) {
        Ok(Some(path)) => dispatch(hwnd, Event::Video(path)),
        Ok(None) => {}
        Err(error) => log!("File dialog failed: {error}"),
    }
}

fn show_menu(hwnd: HWND, x: i32, y: i32) {
    let Some((paused, needs_video, saver)) = with_app(|app| {
        (
            app.manually_paused(),
            app.needs_video(),
            app.pause_on_energy_saver(),
        )
    }) else {
        return;
    };
    let autostart = config::autostart_enabled();
    let command = unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let pause_flags = if needs_video { MF_GRAYED } else { MF_ENABLED };
        let autostart_flags = if autostart { MF_CHECKED } else { MF_UNCHECKED };
        let _ = AppendMenuW(menu, MF_STRING, ID_CHOOSE as usize, w!("Choose video…"));
        let _ = AppendMenuW(
            menu,
            MF_STRING | pause_flags,
            ID_PAUSE as usize,
            if paused { w!("Resume") } else { w!("Pause") },
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            menu,
            MF_STRING | if saver { MF_CHECKED } else { MF_UNCHECKED },
            ID_SAVER as usize,
            w!("Pause on Energy Saver"),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING | autostart_flags,
            ID_AUTOSTART as usize,
            w!("Start with Windows"),
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, ID_EXIT as usize, w!("Exit"));
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenuEx(
            menu,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON).0,
            x,
            y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        command.0 as u32
    };
    match command {
        ID_CHOOSE => choose_video(hwnd),
        ID_PAUSE => dispatch(hwnd, Event::TogglePause),
        ID_SAVER => dispatch(hwnd, Event::ToggleSaverPause),
        ID_AUTOSTART => app::toggle_autostart(),
        ID_EXIT => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        _ => {}
    }
}

fn on_tray(hwnd: HWND, event: u32, anchor: WPARAM) {
    if !matches!(event, NIN_SELECT | WM_CONTEXTMENU) {
        return;
    }
    // Ignore clicks while the menu or the file dialog is already open.
    let Some(_modal) = Modal::enter(hwnd) else {
        return;
    };
    match event {
        NIN_SELECT => {
            if with_app(App::needs_video).unwrap_or(false) {
                choose_video(hwnd);
            } else {
                dispatch(hwnd, Event::TogglePause);
            }
        }
        WM_CONTEXTMENU => {
            let x = i32::from(anchor.0 as u16 as i16);
            let y = i32::from((anchor.0 >> 16) as u16 as i16);
            show_menu(hwnd, x, y);
        }
        _ => {}
    }
}

/// Copies a video path out of a `WM_COPYDATA` message. Rejects anything that
/// is not a plausible absolute path.
unsafe fn copied_path(lparam: LPARAM) -> Option<PathBuf> {
    let data = lparam.0 as *const COPYDATASTRUCT;
    if data.is_null() {
        return None;
    }
    let data = unsafe { data.read_unaligned() };
    let bytes = data.cbData as usize;
    if data.dwData != COPY_VIDEO
        || data.lpData.is_null()
        || bytes == 0
        || !bytes.is_multiple_of(2)
        || bytes > COPY_MAX_BYTES
    {
        return None;
    }
    let mut units = vec![0u16; bytes / 2];
    // The sender's buffer may not be 2-byte aligned: copy bytes.
    unsafe {
        std::ptr::copy_nonoverlapping(
            data.lpData as *const u8,
            units.as_mut_ptr().cast::<u8>(),
            bytes,
        );
    }
    if units.iter().any(|&unit| matches!(unit, 0 | 0x0a | 0x0d)) {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(&units));
    path.is_absolute().then_some(path)
}

/// Reads one `POWERBROADCAST_SETTING` without reading past a 1-byte field.
unsafe fn power_setting(lparam: LPARAM) -> Option<(GUID, u32)> {
    let base = lparam.0 as *const u8;
    if base.is_null() {
        return None;
    }
    unsafe {
        let guid = base.cast::<GUID>().read_unaligned();
        let length = base
            .add(std::mem::offset_of!(POWERBROADCAST_SETTING, DataLength))
            .cast::<u32>()
            .read_unaligned();
        let data = base.add(std::mem::offset_of!(POWERBROADCAST_SETTING, Data));
        (length >= 4).then(|| (guid, data.cast::<u32>().read_unaligned()))
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_TIMER => {
            match wparam.0 {
                TIMER_POLL => dispatch(hwnd, Event::Tick),
                TIMER_RELEASE => dispatch(hwnd, Event::Release),
                _ => {}
            }
            LRESULT(0)
        }
        WM_APP_TRAY => {
            on_tray(hwnd, lparam.0 as u32 & 0xffff, wparam);
            LRESULT(0)
        }
        WM_APP_MEDIA_FAILED => {
            dispatch(hwnd, Event::MediaFailed(wparam.0));
            LRESULT(0)
        }
        WM_APP_DRAIN => {
            drain(hwnd);
            LRESULT(0)
        }
        WM_APP_DEVICE_LOST => {
            dispatch(hwnd, Event::DeviceLost(wparam.0));
            LRESULT(0)
        }
        WM_COPYDATA => {
            let Some(path) = (unsafe { copied_path(lparam) }) else {
                return LRESULT(0);
            };
            // A missing file is reported and ignored by the app; the sender
            // gets 0 so it can report the failure too.
            let exists = path.is_file();
            dispatch(hwnd, Event::Video(path));
            LRESULT(isize::from(exists))
        }
        WM_CLOSE => {
            // Never destroy the window under a modal loop (menu or dialog).
            if MODAL.get() {
                CLOSE_DEFERRED.set(true);
            } else {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            LRESULT(0)
        }
        WM_WTSSESSION_CHANGE => {
            let change = match wparam.0 as u32 {
                WTS_SESSION_LOCK => Some((reason::LOCKED, true)),
                WTS_SESSION_UNLOCK => Some((reason::LOCKED, false)),
                WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT => {
                    Some((reason::DISCONNECTED, true))
                }
                WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT => Some((reason::DISCONNECTED, false)),
                _ => None,
            };
            if let Some((flag, on)) = change {
                dispatch(hwnd, Event::Reason(flag, on));
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if wparam.0 as u32 == PBT_POWERSETTINGCHANGE
                && let Some((guid, value)) = unsafe { power_setting(lparam) }
            {
                if guid == GUID_CONSOLE_DISPLAY_STATE {
                    dispatch(hwnd, Event::Reason(reason::DISPLAY_OFF, value == 0));
                } else if guid == GUID_POWER_SAVING_STATUS {
                    dispatch(hwnd, Event::Reason(reason::SAVER, value != 0));
                } else if guid == app::GUID_ENERGY_SAVER_STATUS {
                    dispatch(hwnd, Event::Reason(reason::ENERGY_SAVER, value != 0));
                }
            }
            LRESULT(1)
        }
        WM_DISPLAYCHANGE => {
            dispatch(hwnd, Event::DisplayChanged);
            LRESULT(0)
        }
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                shutdown();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            shutdown();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ if message != 0 && message == TASKBAR_CREATED.get() => {
            dispatch(hwnd, Event::TaskbarCreated);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
