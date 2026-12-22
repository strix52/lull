//! The connection to `sundown.exe`: what it reports, and the commands it takes.
//! Every call here can block, so the window runs them in the background.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetWindowTextLengthW, GetWindowTextW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    WM_COMMAND, WM_COPYDATA,
};

use crate::config::{self, Config};
use crate::playlist;
use crate::protocol::{CONTROL_CLASS, Status};

const TIMEOUT_MS: u32 = 5_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Link {
    #[default]
    NotRunning,
    /// Sundown 0.2 or older: it takes no commands from this window.
    TooOld,
    Ready,
}

/// Everything the window shows, read in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub link: Link,
    pub status: Status,
    pub config: Config,
    pub autostart: bool,
    /// The playlist folder, or the folder of the current video.
    pub folder: Option<PathBuf>,
    pub videos: Vec<PathBuf>,
}

impl Snapshot {
    pub fn read() -> Self {
        let config = Config::load();
        let (link, status) = match control_window() {
            None => (Link::NotRunning, None),
            Some(hwnd) => match Status::decode(&title(hwnd)) {
                Some(status) => (Link::Ready, Some(status)),
                None => (Link::TooOld, None),
            },
        };
        let status = status.unwrap_or_else(|| Status {
            video: config.video.clone(),
            ..Status::default()
        });
        let folder = config
            .playlist
            .clone()
            .or_else(|| Some(status.video.as_deref()?.parent()?.to_path_buf()));
        Self {
            videos: folder.as_deref().map(playlist::videos).unwrap_or_default(),
            autostart: config::autostart_enabled(),
            link,
            status,
            config,
            folder,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    /// A `WM_COMMAND` id from `protocol`.
    Id(u32),
    /// A `WM_COPYDATA` kind from `protocol`, with its text.
    Text(usize, std::ffi::OsString),
    /// Starts `sundown.exe` from this program's folder.
    Start,
}

impl Command {
    pub fn path(kind: usize, path: &Path) -> Self {
        Self::Text(kind, path.as_os_str().to_owned())
    }

    /// Returns after Sundown has handled the command.
    pub fn run(self) -> Result<(), String> {
        if let Self::Start = self {
            return start();
        }
        let hwnd = control_window().ok_or("Sundown is not running.")?;
        match self {
            Self::Id(id) => match send(hwnd, WM_COMMAND, id as usize, 0) {
                Some(_) => Ok(()),
                None => Err("Sundown did not answer.".into()),
            },
            Self::Text(kind, text) => match send_text(hwnd, kind, &text) {
                Some(1) => Ok(()),
                Some(_) => Err(format!("Sundown cannot use {}.", text.to_string_lossy())),
                None => Err("Sundown did not answer.".into()),
            },
            Self::Start => Ok(()),
        }
    }
}

fn start() -> Result<(), String> {
    let exe = std::env::current_exe()
        .map_err(|error| error.to_string())?
        .with_file_name("sundown.exe");
    std::process::Command::new(&exe)
        .spawn()
        .map_err(|error| format!("Could not start {}: {error}", exe.display()))?;
    // Its window appears a moment later.
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(100));
        if control_window().is_some_and(|hwnd| Status::decode(&title(hwnd)).is_some()) {
            return Ok(());
        }
    }
    Err("Sundown did not start.".into())
}

fn control_window() -> Option<HWND> {
    unsafe { FindWindowW(CONTROL_CLASS, None) }.ok()
}

/// For a window of another process, Windows returns the stored title and sends
/// that process no message.
fn title(hwnd: HWND) -> String {
    let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
    let mut text = vec![0; length + 1];
    let copied = unsafe { GetWindowTextW(hwnd, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..copied])
}

fn send(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> Option<usize> {
    let mut reply = 0;
    let sent = unsafe {
        SendMessageTimeoutW(
            hwnd,
            message,
            WPARAM(wparam),
            LPARAM(lparam),
            SMTO_ABORTIFHUNG,
            TIMEOUT_MS,
            Some(&raw mut reply),
        )
    };
    (sent.0 != 0).then_some(reply)
}

fn send_text(hwnd: HWND, kind: usize, text: &OsStr) -> Option<usize> {
    let wide: Vec<u16> = text.encode_wide().collect();
    let data = COPYDATASTRUCT {
        dwData: kind,
        cbData: (wide.len() * 2) as u32,
        lpData: wide.as_ptr() as *mut _,
    };
    send(hwnd, WM_COPYDATA, 0, &raw const data as isize)
}
