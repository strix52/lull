//! What `sundown.exe` and `sundown-settings.exe` say to each other. Both compile
//! this file.
//!
//! Commands go to the hidden control window as `WM_COMMAND` ids, or as
//! `WM_COPYDATA` when they carry text. The status comes back as that window's
//! title, which any process of this user can read without waking Sundown.

use std::path::PathBuf;

use windows::core::{PCWSTR, w};

pub const CONTROL_CLASS: PCWSTR = w!("SundownControl");
pub const SETTINGS_EXE: &str = "sundown-settings.exe";

/// `WM_COPYDATA` kinds. The data is UTF-16 text without a terminator.
pub const COPY_VIDEO: usize = 0x4c57_0001;
pub const COPY_PLAYLIST: usize = 0x4c57_0002;
/// An exe name. Adds it to the pause list, or removes it.
pub const COPY_TOGGLE_APP: usize = 0x4c57_0003;
pub const COPY_MAX_BYTES: usize = 64 * 1024;

pub const ID_PAUSE: u32 = 2;
pub const ID_AUTOSTART: u32 = 3;
pub const ID_EXIT: u32 = 4;
pub const ID_SAVER: u32 = 5;
pub const ID_NEXT: u32 = 6;
pub const ID_PLAYLIST_OFF: u32 = 8;
pub const ID_STILL: u32 = 9;
pub const ID_RESTORE: u32 = 10;
/// Unlike `ID_PAUSE`, these do not depend on the current state.
#[allow(dead_code, reason = "used by sundown.exe")]
pub const ID_PAUSE_ON: u32 = 13;
#[allow(dead_code, reason = "used by sundown.exe")]
pub const ID_RESUME: u32 = 14;
/// One id per entry of `INTERVALS`.
pub const ID_INTERVALS: u32 = 100;

/// Playlist intervals in minutes. 0 changes only by hand.
pub const INTERVALS: [(u32, &str); 5] = [
    (10, "Every 10 minutes"),
    (30, "Every 30 minutes"),
    (60, "Every hour"),
    (24 * 60, "Every day"),
    (0, "Only when I click Next"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    Playing,
    Paused,
    Failed,
    #[default]
    Idle,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            Self::Playing => "playing",
            Self::Paused => "paused",
            Self::Failed => "failed",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    /// Why playback is paused, for example `covered`. Empty otherwise.
    pub reason: String,
    /// The chosen video. It can be newer than the one in `config.ini`, which
    /// is saved only after the video opens.
    pub video: Option<PathBuf>,
    /// The program to offer for the pause list.
    pub last_app: Option<String>,
    /// True while the current frame can become the Windows wallpaper.
    pub can_capture: bool,
}

impl Status {
    /// One line per field. Windows paths and exe names cannot hold newlines.
    pub fn encode(&self) -> String {
        let state = self.state.name();
        let video = self.video.as_deref().map(|path| path.to_string_lossy());
        format!(
            "{state}\n{}\n{}\n{}\n{}",
            self.reason,
            video.unwrap_or_default(),
            self.last_app.as_deref().unwrap_or_default(),
            u8::from(self.can_capture),
        )
    }

    /// `None` for text this version does not know, such as the fixed title of
    /// Sundown 0.2 and older.
    pub fn decode(text: &str) -> Option<Self> {
        let mut lines = text.split('\n');
        let mut line = || lines.next();
        let filled = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        Some(Self {
            state: match line()? {
                "playing" => State::Playing,
                "paused" => State::Paused,
                "failed" => State::Failed,
                "idle" => State::Idle,
                _ => return None,
            },
            reason: line()?.to_owned(),
            video: filled(line()?).map(PathBuf::from),
            last_app: filled(line()?),
            can_capture: line()? == "1",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips() {
        let full = Status {
            state: State::Paused,
            reason: "covered".into(),
            video: Some(PathBuf::from(r"D:\Videos\a b.mp4")),
            last_app: Some("my editor.exe".into()),
            can_capture: true,
        };
        for status in [full, Status::default()] {
            assert_eq!(Status::decode(&status.encode()), Some(status));
        }
        assert_eq!(Status::decode("Sundown"), None);
        assert_eq!(Status::decode("playing\n"), None);
    }
}
