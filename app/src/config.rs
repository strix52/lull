//! `%APPDATA%\Sundown\config.ini` and the per-user Run entry.

use std::fs;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{PCWSTR, Result, w};

pub const APP_DIR: &str = "Sundown";
/// `DWPOS_FILL`: fill the screen and crop, as Sundown shows videos.
const FILL: i32 = 4;
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Sundown");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Renderer {
    FrameServer,
    MediaEngine,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    pub video: Option<PathBuf>,
    pub paused: bool,
    pub renderer: Renderer,
    /// Pause while Energy Saver or Battery Saver is on. Off by default.
    pub pause_on_energy_saver: bool,
    /// Pause while one of these programs is in front. Lower-case exe names.
    pub pause_apps: Vec<String>,
    /// Folder whose videos play in turn.
    pub playlist: Option<PathBuf>,
    /// Minutes between playlist videos. 0 changes only by hand.
    pub playlist_minutes: u32,
    /// The Windows wallpaper from before Sundown set a still, and its position
    /// (`DESKTOP_WALLPAPER_POSITION`).
    pub original_wallpaper: Option<PathBuf>,
    pub original_position: i32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            video: None,
            paused: false,
            renderer: Renderer::FrameServer,
            pause_on_energy_saver: false,
            pause_apps: Vec::new(),
            playlist: None,
            playlist_minutes: 30,
            original_wallpaper: None,
            original_position: FILL,
        }
    }
}

pub fn dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join(APP_DIR))
}

/// The folder from before the app was renamed.
#[allow(dead_code, reason = "used by sundown.exe")]
pub fn old_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("Lull"))
}

/// Copies the settings of Lull on the first start of Sundown.
#[allow(dead_code, reason = "used by sundown.exe")]
pub fn import_old() -> bool {
    let (Some(old), Some(new)) = (old_dir(), dir()) else {
        return false;
    };
    let new = new.join("config.ini");
    !new.exists() && fs::copy(old.join("config.ini"), new).is_ok()
}

impl Config {
    pub fn load() -> Self {
        dir()
            .and_then(|dir| fs::read_to_string(dir.join("config.ini")).ok())
            .map(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    pub fn parse(text: &str) -> Self {
        let mut config = Self::default();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with(['#', ';', '[']) {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim();
            match key.trim().to_ascii_lowercase().as_str() {
                "video" => config.video = path(value),
                "pause_apps" => {
                    config.pause_apps = value
                        .split(';')
                        .map(|name| name.trim().to_lowercase())
                        .filter(|name| !name.is_empty())
                        .collect();
                }
                "playlist" => config.playlist = path(value),
                "playlist_minutes" => {
                    config.playlist_minutes = value.parse().unwrap_or(config.playlist_minutes);
                }
                "original_wallpaper" => config.original_wallpaper = path(value),
                "original_position" => {
                    config.original_position = value.parse().unwrap_or(FILL);
                }
                "paused" => config.paused = is_true(value),
                "pause_on_energy_saver" => config.pause_on_energy_saver = is_true(value),
                "renderer" => {
                    config.renderer = match value.to_ascii_lowercase().as_str() {
                        "media-engine" | "mediaengine" | "engine" => Renderer::MediaEngine,
                        _ => Renderer::FrameServer,
                    }
                }
                _ => {}
            }
        }
        config
    }

    pub fn to_text(&self) -> String {
        let text = |path: &Option<PathBuf>| {
            path.as_deref()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        let renderer = match self.renderer {
            Renderer::FrameServer => "frame-server",
            Renderer::MediaEngine => "media-engine",
        };
        format!(
            "# Sundown settings\r\nvideo={}\r\npaused={}\r\nrenderer={renderer}\r\n\
             pause_on_energy_saver={}\r\npause_apps={}\r\nplaylist={}\r\n\
             playlist_minutes={}\r\noriginal_wallpaper={}\r\noriginal_position={}\r\n",
            text(&self.video),
            self.paused,
            self.pause_on_energy_saver,
            self.pause_apps.join(";"),
            text(&self.playlist),
            self.playlist_minutes,
            text(&self.original_wallpaper),
            self.original_position,
        )
    }

    pub fn save(&self) -> io::Result<()> {
        let dir = dir().ok_or_else(|| io::Error::other("APPDATA is not set"))?;
        fs::create_dir_all(&dir)?;
        let temp = dir.join("config.ini.tmp");
        fs::write(&temp, self.to_text())?;
        fs::rename(temp, dir.join("config.ini"))
    }
}

fn path(value: &str) -> Option<PathBuf> {
    (!value.is_empty()).then(|| PathBuf::from(value))
}

fn is_true(value: &str) -> bool {
    matches!(value.to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

pub fn autostart_enabled() -> bool {
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            None,
        ) == ERROR_SUCCESS
    }
}

pub fn set_autostart(enabled: bool) -> Result<()> {
    unsafe {
        if !enabled {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE).ok();
        }
        let exe = std::env::current_exe()?;
        let mut command: Vec<u16> = "\"".encode_utf16().collect();
        command.extend(exe.as_os_str().encode_wide());
        command.extend("\"\0".encode_utf16());
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            (command.len() * 2) as u32,
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let config = Config {
            video: Some(PathBuf::from(r"D:\Videos\a b=c.mp4")),
            paused: true,
            renderer: Renderer::MediaEngine,
            pause_on_energy_saver: true,
            pause_apps: vec!["game.exe".into(), "my editor.exe".into()],
            playlist: Some(PathBuf::from(r"D:\Videos")),
            playlist_minutes: 0,
            original_wallpaper: Some(PathBuf::from(r"D:\Pictures\a.jpg")),
            original_position: 2,
        };
        assert_eq!(Config::parse(&config.to_text()), config);
    }

    #[test]
    fn tolerates_junk_and_defaults() {
        let config = Config::parse("[main]\n; note\n Video = x.mp4 \nrenderer=bogus\nnoise\n");
        assert_eq!(config.video, Some(PathBuf::from("x.mp4")));
        assert!(!config.paused);
        assert_eq!(config.renderer, Renderer::FrameServer);
        assert!(!config.pause_on_energy_saver);
        assert!(Config::parse("pause_on_energy_saver=1").pause_on_energy_saver);
        assert_eq!(Config::parse(""), Config::default());
        assert_eq!(
            Config::parse("pause_apps= Game.EXE ;; b.exe;").pause_apps,
            ["game.exe", "b.exe"]
        );
        assert_eq!(Config::parse("playlist_minutes=soon").playlist_minutes, 30);
    }
}
