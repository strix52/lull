#![windows_subsystem = "windows"]

//! Sundown: a resident tray app that plays a looping video under the
//! desktop icons and steps aside whenever nobody can see it.

mod app;
mod config;
mod desktop;
mod dialog;
mod frame_server;
mod log;
mod player;
mod playlist;
mod protocol;
mod still;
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
use protocol::*;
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
use windows::core::{GUID, HSTRING, PCWSTR, Result, w};

pub const WM_APP_TRAY: u32 = WM_APP + 1;
pub const WM_APP_MEDIA_FAILED: u32 = WM_APP + 2;
const WM_APP_DRAIN: u32 = WM_APP + 3;
pub const WM_APP_DEVICE_LOST: u32 = WM_APP + 4;

const INSTANCE_MUTEX: PCWSTR = w!("Local\\Sundown.Instance");

// Commands that only the tray menu uses. The rest are in `protocol`.
const ID_CHOOSE: u32 = 1;
const ID_PLAYLIST: u32 = 7;
const ID_ADD_APP: u32 = 11;
const ID_SETTINGS: u32 = 12;
/// One id per program in the pause list.
const ID_APPS: u32 = 200;
const MAX_APPS: usize = 50;

const USAGE: &str = "\
Usage: sundown [--media-engine | --frame-server] [video]
       sundown <command>

Commands for the running copy:
  --status         print the state, video, folder and timer
  --folder <path>  play the videos of a folder in turn
  --next           play the next video of the folder
  --every <min>    change video every 10, 30, 60 or 1440 minutes; 0 = never
  --pause          pause until --resume
  --resume         undo --pause
  --stop           exit

Exit codes: 0 done, 1 failed or not running, 2 wrong usage.";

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
    Control(Control),
    Stop,
    Help,
}

/// What a script can ask of the running instance.
#[derive(Debug, PartialEq, Eq)]
enum Control {
    Status,
    Folder(PathBuf),
    Next,
    /// A `WM_COMMAND` id of one entry of `INTERVALS`.
    Every(u32),
    Pause,
    Resume,
}

fn parse_args(mut args: impl Iterator<Item = OsString>) -> std::result::Result<Command, String> {
    let (mut video, mut renderer, mut only) = (None, None, None);
    let mut count = 0;
    while let Some(arg) = args.next() {
        count += 1;
        match arg.to_str() {
            Some("--stop") => only = Some(Command::Stop),
            Some("--status") => only = Some(Command::Control(Control::Status)),
            Some("--next") => only = Some(Command::Control(Control::Next)),
            Some("--pause") => only = Some(Command::Control(Control::Pause)),
            Some("--resume") => only = Some(Command::Control(Control::Resume)),
            Some("--folder") => {
                let folder = args.next().ok_or("--folder needs a path")?;
                let folder = std::path::absolute(folder).map_err(|e| e.to_string())?;
                only = Some(Command::Control(Control::Folder(folder)));
            }
            Some("--every") => {
                let minutes = args.next().and_then(|text| text.to_str()?.parse().ok());
                let index = INTERVALS
                    .iter()
                    .position(|(each, _)| Some(*each) == minutes)
                    .ok_or("--every needs 10, 30, 60, 1440 or 0")?;
                only = Some(Command::Control(Control::Every(
                    ID_INTERVALS + index as u32,
                )));
            }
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
    match only {
        Some(_) if count > 1 => Err("Give one command at a time".into()),
        Some(command) => Ok(command),
        None => Ok(Command::Run { video, renderer }),
    }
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
    let command = match parse_args(std::env::args_os().skip(1)) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(command) => command,
        Err(message) => {
            eprintln!("sundown: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mutex = unsafe { CreateMutexW(None, false, INSTANCE_MUTEX) };
    let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    let _mutex = match mutex {
        Ok(handle) => Handle(handle),
        Err(error) => {
            eprintln!("sundown: {error}");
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
            eprintln!("sundown is not running");
            ExitCode::from(1)
        }
    }
}

/// Sends one message and waits for the running instance to handle it.
fn ask(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> usize {
    let mut reply = 0;
    unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            WPARAM(wparam),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            5_000,
            Some(&raw mut reply),
        )
    };
    reply
}

fn ask_with_path(hwnd: HWND, kind: usize, path: &Path) -> bool {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let data = COPYDATASTRUCT {
        dwData: kind,
        cbData: (wide.len() * 2) as u32,
        lpData: wide.as_ptr() as *mut _,
    };
    ask(hwnd, WM_COPYDATA, 0, &raw const data as isize) == 1
}

fn control(hwnd: HWND, control: Control) -> std::result::Result<(), String> {
    let id = match control {
        Control::Status => {
            print!("{}", status_text(hwnd)?);
            return Ok(());
        }
        Control::Folder(folder) => {
            if playlist::videos(&folder).is_empty() {
                return Err(format!("no videos in {}", folder.display()));
            }
            return ask_with_path(hwnd, COPY_PLAYLIST, &folder)
                .then_some(())
                .ok_or_else(|| "the running instance did not accept the folder".into());
        }
        Control::Next => {
            let folder = Config::load().playlist.ok_or("no folder is set")?;
            if playlist::videos(&folder).len() < 2 {
                return Err(format!("no other video in {}", folder.display()));
            }
            ID_NEXT
        }
        Control::Every(id) => id,
        Control::Pause => ID_PAUSE_ON,
        Control::Resume => ID_RESUME,
    };
    // 0 also means that its menu or file dialog is open.
    (ask(hwnd, WM_COMMAND, id as usize, 0) == 1)
        .then_some(())
        .ok_or_else(|| "the running instance is busy; close its menu and try again".into())
}

fn status_text(hwnd: HWND) -> std::result::Result<String, String> {
    let mut title = vec![0u16; 64 * 1024];
    let length = unsafe { GetWindowTextW(hwnd, &mut title) } as usize;
    let status = Status::decode(&String::from_utf16_lossy(&title[..length]))
        .ok_or("the running instance is another version")?;
    let config = Config::load();
    let path = |path: Option<PathBuf>| path.map(|p| p.display().to_string()).unwrap_or_default();
    Ok(format!(
        "state={}\nreason={}\nvideo={}\nfolder={}\nevery={}\n",
        status.state.name(),
        status.reason,
        path(status.video),
        path(config.playlist),
        config.playlist_minutes,
    ))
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
        eprintln!("sundown: the running instance has no window");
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
                eprintln!("sundown: could not reach the running instance");
                return ExitCode::FAILURE;
            }
            if let Some(process) = process
                && WaitForSingleObject(process.0, 10_000) != WAIT_OBJECT_0
            {
                eprintln!("sundown: the running instance did not exit in 10 s");
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        },
        Command::Run {
            video: Some(path), ..
        } => {
            if ask_with_path(hwnd, COPY_VIDEO, &path) {
                ExitCode::SUCCESS
            } else {
                eprintln!("sundown: the running instance did not accept the video");
                ExitCode::FAILURE
            }
        }
        Command::Control(command) => match control(hwnd, command) {
            Ok(()) => ExitCode::SUCCESS,
            Err(message) => {
                eprintln!("sundown: {message}");
                ExitCode::FAILURE
            }
        },
        // The Start menu shortcut of a running Sundown opens its window.
        Command::Run { video: None, .. } | Command::Help => {
            open_settings();
            ExitCode::SUCCESS
        }
    }
}

fn run(video: Option<PathBuf>, renderer: Option<Renderer>) -> Result<()> {
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if let Some(dir) = config::dir() {
        let _ = std::fs::create_dir_all(&dir);
        log::init(&dir.join("wallpaper.log"));
        if config::import_old() {
            log!("Imported the settings of Lull");
        }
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
            w!("Sundown"),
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
    if with_app(|app| app.current_video().is_none()).unwrap_or(false) && settings_exe().is_some() {
        open_settings();
    }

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

fn settings_exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.with_file_name(SETTINGS_EXE);
    exe.is_file().then_some(exe)
}

/// Starts the settings window. A second copy only brings the first forward.
fn open_settings() {
    let Some(exe) = settings_exe() else {
        eprintln!("sundown is already running");
        return;
    };
    if let Err(error) = std::process::Command::new(exe).spawn() {
        log!("Settings window failed: {error}");
    }
}

fn choose_video(hwnd: HWND) {
    let current = with_app(|app| app.current_video().map(Path::to_path_buf)).flatten();
    match dialog::choose_video(hwnd, current.as_deref()) {
        Ok(Some(path)) => dispatch(hwnd, Event::Video(path)),
        Ok(None) => {}
        Err(error) => log!("File dialog failed: {error}"),
    }
}

fn choose_playlist(hwnd: HWND) {
    let current = with_app(|app| {
        let folder = app
            .playlist()
            .or_else(|| app.current_video().and_then(Path::parent));
        folder.map(Path::to_path_buf)
    })
    .flatten();
    match dialog::choose_folder(hwnd, current.as_deref()) {
        Ok(Some(folder)) => dispatch(hwnd, Event::Playlist(Some(folder))),
        Ok(None) => {}
        Err(error) => log!("Folder dialog failed: {error}"),
    }
}

/// A popup menu under construction. Attached submenus are freed with it.
struct Menu(HMENU);

impl Menu {
    fn new() -> Result<Self> {
        unsafe { CreatePopupMenu() }.map(Self)
    }

    fn item(&self, id: u32, text: &str, flags: MENU_ITEM_FLAGS) {
        let text = HSTRING::from(text);
        let _ = unsafe { AppendMenuW(self.0, MF_STRING | flags, id as usize, &text) };
    }

    fn separator(&self) {
        let _ = unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, PCWSTR::null()) };
    }

    fn submenu(&self, menu: Self, text: &str) {
        let text = HSTRING::from(text);
        unsafe {
            if AppendMenuW(self.0, MF_POPUP, menu.0.0 as usize, &text).is_err() {
                let _ = DestroyMenu(menu.0);
            }
        }
    }
}

fn checked(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_CHECKED } else { MF_UNCHECKED }
}

fn enabled(on: bool) -> MENU_ITEM_FLAGS {
    if on { MF_ENABLED } else { MF_GRAYED }
}

fn build_menu(app: &App) -> Result<Menu> {
    let playlist = Menu::new()?;
    let on = app.playlist().is_some();
    playlist.item(ID_NEXT, "Next video", enabled(on));
    playlist.separator();
    for (index, (minutes, text)) in INTERVALS.iter().enumerate() {
        let flags = enabled(on) | checked(app.playlist_minutes() == *minutes);
        playlist.item(ID_INTERVALS + index as u32, text, flags);
    }
    playlist.separator();
    playlist.item(ID_PLAYLIST, "Choose folder…", MF_ENABLED);
    playlist.item(ID_PLAYLIST_OFF, "Turn off", enabled(on));

    let apps = Menu::new()?;
    // A click on a listed program removes it. `&` marks a shortcut key.
    for (index, name) in app.pause_apps().iter().take(MAX_APPS).enumerate() {
        apps.item(ID_APPS + index as u32, &name.replace('&', "&&"), MF_CHECKED);
    }
    match app.last_app() {
        Some(name) if !app.pause_apps().iter().any(|listed| listed == name) => {
            let text = format!("Add {}", name.replace('&', "&&"));
            apps.item(ID_ADD_APP, &text, MF_ENABLED);
        }
        None if app.pause_apps().is_empty() => {
            apps.item(0, "Use a program first, then open this menu", MF_GRAYED);
        }
        _ => {}
    }

    let menu = Menu::new()?;
    let pause = if app.manually_paused() {
        "Resume"
    } else {
        "Pause"
    };
    if settings_exe().is_some() {
        menu.item(ID_SETTINGS, "Open Sundown", MF_DEFAULT);
        menu.separator();
    }
    menu.item(ID_CHOOSE, "Choose video…", MF_ENABLED);
    menu.item(ID_PAUSE, pause, enabled(!app.needs_video()));
    menu.separator();
    menu.submenu(playlist, "Playlist");
    menu.submenu(apps, "Pause while using");
    menu.separator();
    menu.item(
        ID_STILL,
        "Use this frame as Windows wallpaper",
        enabled(app.can_capture()),
    );
    if app.has_original_wallpaper() {
        menu.item(ID_RESTORE, "Restore my wallpaper", MF_ENABLED);
    }
    menu.separator();
    menu.item(
        ID_SAVER,
        "Pause on Energy Saver",
        checked(app.pause_on_energy_saver()),
    );
    menu.item(
        ID_AUTOSTART,
        "Start with Windows",
        checked(config::autostart_enabled()),
    );
    menu.separator();
    menu.item(ID_EXIT, "Exit", MF_ENABLED);
    Ok(menu)
}

fn show_menu(hwnd: HWND, x: i32, y: i32) {
    let Some(Ok(menu)) = with_app(build_menu) else {
        return;
    };
    let command = unsafe {
        // Required so the menu closes when the user clicks elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenuEx(
            menu.0,
            (TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON).0,
            x,
            y,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu.0);
        command.0 as u32
    };
    run_command(hwnd, command);
}

/// Runs a menu command. `WM_COMMAND` from the settings window also comes here.
fn run_command(hwnd: HWND, command: u32) {
    match command {
        ID_SETTINGS => open_settings(),
        ID_CHOOSE => choose_video(hwnd),
        ID_PAUSE => dispatch(hwnd, Event::TogglePause),
        ID_PAUSE_ON => dispatch(hwnd, Event::SetPaused(true)),
        ID_RESUME => dispatch(hwnd, Event::SetPaused(false)),
        ID_SAVER => dispatch(hwnd, Event::ToggleSaverPause),
        ID_AUTOSTART => app::toggle_autostart(),
        ID_NEXT => dispatch(hwnd, Event::NextVideo),
        ID_PLAYLIST => choose_playlist(hwnd),
        ID_PLAYLIST_OFF => dispatch(hwnd, Event::Playlist(None)),
        ID_STILL => dispatch(hwnd, Event::UseStill),
        ID_RESTORE => dispatch(hwnd, Event::RestoreWallpaper),
        ID_ADD_APP => {
            if let Some(name) = with_app(|app| app.last_app().map(str::to_owned)).flatten() {
                dispatch(hwnd, Event::ToggleApp(name));
            }
        }
        ID_EXIT => {
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        _ => {
            if let Some((minutes, _)) = command
                .checked_sub(ID_INTERVALS)
                .and_then(|index| INTERVALS.get(index as usize))
            {
                dispatch(hwnd, Event::PlaylistMinutes(*minutes));
            } else if let Some(index) = command.checked_sub(ID_APPS)
                && let Some(name) =
                    with_app(|app| app.pause_apps().get(index as usize).cloned()).flatten()
            {
                dispatch(hwnd, Event::ToggleApp(name));
            }
        }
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

/// Copies the kind and the text out of a `WM_COPYDATA` message. Rejects empty,
/// oversized and multi-line text.
unsafe fn copied_text(lparam: LPARAM) -> Option<(usize, OsString)> {
    let data = lparam.0 as *const COPYDATASTRUCT;
    if data.is_null() {
        return None;
    }
    let data = unsafe { data.read_unaligned() };
    let bytes = data.cbData as usize;
    if data.lpData.is_null() || bytes == 0 || !bytes.is_multiple_of(2) || bytes > COPY_MAX_BYTES {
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
    Some((data.dwData, OsString::from_wide(&units)))
}

/// Runs a command that carries text. Returns false when it cannot work, so the
/// sender can report the failure too.
fn run_text_command(hwnd: HWND, kind: usize, text: OsString) -> bool {
    let path = PathBuf::from(&text);
    match kind {
        COPY_VIDEO if path.is_absolute() => {
            // A missing file is reported and ignored by the app.
            let exists = path.is_file();
            dispatch(hwnd, Event::Video(path));
            exists
        }
        COPY_PLAYLIST if path.is_absolute() => {
            let exists = path.is_dir();
            dispatch(hwnd, Event::Playlist(Some(path)));
            exists
        }
        COPY_TOGGLE_APP => match text.to_str().and_then(app::exe_name) {
            Some(name) => {
                dispatch(hwnd, Event::ToggleApp(name));
                true
            }
            None => false,
        },
        _ => false,
    }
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
        WM_COMMAND => {
            let modal = Modal::enter(hwnd);
            if modal.is_some() {
                run_command(hwnd, wparam.0 as u32 & 0xffff);
            }
            LRESULT(isize::from(modal.is_some()))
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
            let done = unsafe { copied_text(lparam) }
                .is_some_and(|(kind, text)| run_text_command(hwnd, kind, text));
            LRESULT(isize::from(done))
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

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> std::result::Result<Command, String> {
        parse_args(args.iter().map(OsString::from))
    }

    #[test]
    fn reads_commands() {
        let control = |args: &[&str]| match parse(args) {
            Ok(Command::Control(control)) => Some(control),
            _ => None,
        };
        assert_eq!(control(&["--next"]), Some(Control::Next));
        assert_eq!(
            control(&["--folder", r"D:\My Videos"]),
            Some(Control::Folder(PathBuf::from(r"D:\My Videos")))
        );
        assert_eq!(
            control(&["--every", "60"]),
            Some(Control::Every(ID_INTERVALS + 2))
        );
        assert!(matches!(parse(&["--stop"]), Ok(Command::Stop)));
        assert!(matches!(
            parse(&[r"D:\a.mp4"]),
            Ok(Command::Run { video: Some(_), .. })
        ));
    }

    #[test]
    fn rejects_wrong_usage() {
        for args in [
            &["--folder"][..],
            &["--every"],
            &["--every", "7"],
            &["--pause", "--next"],
            &["--next", r"D:\a.mp4"],
            &["--unknown"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }
}
