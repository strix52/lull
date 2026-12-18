//! Tiny state-change log: one file per run, plus stderr when it is redirected.

use std::fmt;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn init(path: &Path) {
    if let Ok(file) = File::create(path)
        && let Ok(mut slot) = FILE.lock()
    {
        *slot = Some(file);
    }
}

pub fn write(args: fmt::Arguments) {
    let time = unsafe { GetLocalTime() };
    let line = format!(
        "{:02}:{:02}:{:02}.{:03} {args}\r\n",
        time.wHour, time.wMinute, time.wSecond, time.wMilliseconds
    );
    let _ = std::io::stderr().write_all(line.as_bytes());
    if let Ok(mut slot) = FILE.lock()
        && let Some(file) = slot.as_mut()
    {
        let _ = file.write_all(line.as_bytes());
    }
}

macro_rules! log {
    ($($arg:tt)*) => { $crate::log::write(format_args!($($arg)*)) };
}
pub(crate) use log;
