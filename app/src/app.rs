//! Playback policy. Every input becomes an [`Event`]; [`App::apply`] then
//! reconciles the renderer with the current pause reasons.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use windows::Foundation::TimeSpan;
use windows::Win32::Foundation::{HANDLE, HWND};
use windows::Win32::System::Power::{
    GetSystemPowerStatus, HPOWERNOTIFY, RegisterPowerSettingNotification, SYSTEM_POWER_STATUS,
    UnregisterPowerSettingNotification,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows::Win32::System::SystemServices::{
    GUID_CONSOLE_DISPLAY_STATE, GUID_POWER_SAVING_STATUS,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_WINDOW_HANDLE, KillTimer, SetTimer, SetWindowTextW,
};
use windows::core::{GUID, HSTRING, Result};

use crate::config::{self, Config, Renderer};
use crate::desktop::{self, Desktop, ForegroundApp};
use crate::log::log;
use crate::protocol::{SETTINGS_EXE, State, Status};
use crate::tray::{Glyph, Tray};
use crate::{frame_server, player, playlist, still};

pub const TIMER_POLL: usize = 1;
pub const TIMER_RELEASE: usize = 2;
const POLL_MS: u32 = 250;
const RELEASE_MS: u32 = 20_000;
/// How many polls in a row must see the desktop before a released decoder
/// opens again. A tiling manager uncovers it briefly between workspaces.
const REOPEN_POLLS: u32 = 3;
/// At most one automatic reopen after a lost graphics device per interval.
const DEVICE_REOPEN_INTERVAL: Duration = Duration::from_secs(60);

/// Windows 11 Energy Saver status (winnt.h). The `windows` crate does not
/// declare it. Values: 0 off, 1 standard, 2 high savings.
pub const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550e8400_e29b_41d4_a716_446655440000);

/// Pause reasons. Playback runs only while none is set.
pub mod reason {
    pub const COVERED: u8 = 1 << 0;
    pub const MANUAL: u8 = 1 << 1;
    pub const LOCKED: u8 = 1 << 2;
    pub const DISCONNECTED: u8 = 1 << 3;
    pub const DISPLAY_OFF: u8 = 1 << 4;
    /// Battery Saver (`GUID_POWER_SAVING_STATUS`).
    pub const SAVER: u8 = 1 << 5;
    /// Energy Saver (`GUID_ENERGY_SAVER_STATUS`). Kept apart from `SAVER` so
    /// one notification cannot clear the other.
    pub const ENERGY_SAVER: u8 = 1 << 6;
    /// A program from `pause_apps` is in front.
    pub const APP: u8 = 1 << 7;
    /// Found by the poll timer, so these must not stop it.
    pub const POLLED: u8 = COVERED | APP;
    /// Both saver flags. They pause only when the user turns that on.
    pub const SAVERS: u8 = SAVER | ENERGY_SAVER;
}

pub enum Event {
    Start,
    Tick,
    Release,
    Reason(u8, bool),
    Video(PathBuf),
    NextVideo,
    Playlist(Option<PathBuf>),
    PlaylistMinutes(u32),
    /// Adds the program to the pause list, or removes it.
    ToggleApp(String),
    UseStill,
    RestoreWallpaper,
    TogglePause,
    SetPaused(bool),
    ToggleSaverPause,
    MediaFailed(usize),
    DeviceLost(usize),
    TaskbarCreated,
    DisplayChanged,
}

enum Player {
    Engine(player::Player),
    FrameServer(frame_server::Player),
}

impl Player {
    fn set_paused(&self, paused: bool) -> Result<()> {
        match self {
            Self::Engine(player) => player.set_paused(paused),
            Self::FrameServer(player) => player.set_paused(paused),
        }
    }

    /// Where to start again. The Media Engine renderer always starts at 0.
    fn position(&self) -> Option<TimeSpan> {
        match self {
            Self::Engine(_) => None,
            Self::FrameServer(player) => player.position(),
        }
    }

    /// Resumes playback. A released frame-server player gets a new decoder.
    fn resume(&mut self, generation: usize) -> Result<()> {
        match self {
            Self::FrameServer(player) if player.is_released() => player.reopen(generation),
            _ => self.set_paused(false),
        }
    }
}

/// Field order matters: the player detaches from the host window before the
/// window is destroyed.
struct Active {
    player: Player,
    desktop: Desktop,
    /// True while paused, and while a frame-server player has no decoder.
    paused: bool,
}

/// Process memory for the log: working set and private bytes, in MB.
struct Memory;

impl std::fmt::Display for Memory {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX {
            cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
            ..Default::default()
        };
        let ok = unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
        }
        .is_ok();
        if !ok {
            return f.write_str("memory unknown");
        }
        const MB: f64 = 1024.0 * 1024.0;
        write!(
            f,
            "working set {:.1} MB, private {:.1} MB",
            counters.WorkingSetSize as f64 / MB,
            counters.PrivateUsage as f64 / MB
        )
    }
}

pub struct App {
    hwnd: HWND,
    config: Config,
    renderer: Renderer,
    reasons: u8,
    /// Saver state, tracked even while saver pausing is off.
    savers: u8,
    failed: bool,
    /// False until `Event::Start`: queued startup events only update state.
    started: bool,
    /// The chosen video is saved to the config only after it opens.
    unsaved_video: bool,
    device_reopened: Option<Instant>,
    active: Option<Active>,
    /// Where the next player starts after a rebuild of the desktop window.
    resume_at: Option<TimeSpan>,
    /// When the current playlist video was chosen.
    video_since: Instant,
    /// Playlist videos that failed since one was last chosen on purpose.
    playlist_failures: usize,
    foreground: ForegroundApp,
    /// The last program in front other than the shell and Sundown.
    last_app: Option<String>,
    generation: usize,
    polling: bool,
    release_armed: bool,
    attach_error_logged: bool,
    status: String,
    /// The last status given to the settings window.
    published: String,
    uncovered_polls: u32,
    power: Vec<HPOWERNOTIFY>,
    session: bool,
    tray: Tray,
}

impl App {
    pub fn new(hwnd: HWND, config: Config, renderer: Renderer) -> Result<Self> {
        let tray = Tray::new(hwnd)?;
        if !tray.add() {
            log!("Tray icon not added yet; waiting for TaskbarCreated");
        }
        let mut power = Vec::new();
        for guid in [
            GUID_CONSOLE_DISPLAY_STATE,
            GUID_POWER_SAVING_STATUS,
            GUID_ENERGY_SAVER_STATUS,
        ] {
            match unsafe {
                RegisterPowerSettingNotification(HANDLE(hwnd.0), &guid, DEVICE_NOTIFY_WINDOW_HANDLE)
            } {
                Ok(handle) => power.push(handle),
                Err(error) => log!("Power notification {guid:?} unavailable: {error}"),
            }
        }
        let session = unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) }
            .inspect_err(|error| log!("Session notifications unavailable: {error}"))
            .is_ok();

        let mut reasons = 0;
        if config.paused {
            reasons |= reason::MANUAL;
        }
        let mut savers = 0;
        let mut status = SYSTEM_POWER_STATUS::default();
        if unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.SystemStatusFlag == 1 {
            savers |= reason::SAVER;
        }
        if config.pause_on_energy_saver {
            reasons |= savers;
        }
        log!(
            "Started: renderer {renderer:?}, video {:?}",
            config.video.as_deref().map(Path::display)
        );
        Ok(Self {
            hwnd,
            config,
            renderer,
            reasons,
            savers,
            failed: false,
            started: false,
            unsaved_video: false,
            device_reopened: None,
            active: None,
            resume_at: None,
            video_since: Instant::now(),
            playlist_failures: 0,
            foreground: ForegroundApp::default(),
            last_app: None,
            generation: 0,
            polling: false,
            release_armed: false,
            attach_error_logged: false,
            status: String::new(),
            published: String::new(),
            uncovered_polls: 0,
            power,
            session,
            tray,
        })
    }

    pub fn pause_on_energy_saver(&self) -> bool {
        self.config.pause_on_energy_saver
    }

    pub fn manually_paused(&self) -> bool {
        self.reasons & reason::MANUAL != 0
    }

    /// True when the tray click should open the file chooser instead.
    pub fn needs_video(&self) -> bool {
        self.config.video.is_none() || self.failed
    }

    pub fn playlist(&self) -> Option<&Path> {
        self.config.playlist.as_deref()
    }

    pub fn playlist_minutes(&self) -> u32 {
        self.config.playlist_minutes
    }

    pub fn pause_apps(&self) -> &[String] {
        &self.config.pause_apps
    }

    /// The program to offer for the pause list.
    pub fn last_app(&self) -> Option<&str> {
        self.last_app.as_deref()
    }

    /// True while a decoder can give the current frame.
    pub fn can_capture(&self) -> bool {
        matches!(
            &self.active,
            Some(Active { player: Player::FrameServer(player), .. }) if !player.is_released()
        )
    }

    pub fn has_original_wallpaper(&self) -> bool {
        self.config.original_wallpaper.is_some()
    }

    pub fn current_video(&self) -> Option<&Path> {
        self.config.video.as_deref()
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Start => self.started = true,
            Event::Tick => {
                if self.active.as_ref().is_some_and(|a| !a.desktop.is_alive()) {
                    self.detach();
                    log!("Desktop host changed; reattaching");
                }
                self.refresh_polled();
                let minutes = u64::from(self.config.playlist_minutes);
                if minutes != 0
                    && self.config.playlist.is_some()
                    && self.reasons == 0
                    && self.video_since.elapsed() >= Duration::from_secs(minutes * 60)
                {
                    self.playlist_failures = 0;
                    self.play_next();
                }
            }
            Event::Release => {
                self.disarm_release();
                match self.active.as_mut() {
                    Some(Active {
                        player: Player::FrameServer(player),
                        paused: true,
                        ..
                    }) if !player.is_released() => {
                        // Keep the window and the last frame; free the decoder.
                        let at = player.release().unwrap_or_default();
                        self.generation = self.generation.wrapping_add(1);
                        log!(
                            "Released decoder at {:.2} s; last frame kept; {}",
                            at.as_secs_f64(),
                            Memory
                        );
                    }
                    Some(Active {
                        player: Player::Engine(_),
                        paused: true,
                        ..
                    }) => {
                        self.active = None;
                        log!("Released renderer; {}", Memory);
                    }
                    _ => {}
                }
            }
            Event::Reason(flag, on) => {
                let target = if flag & reason::SAVERS != 0 {
                    &mut self.savers
                } else {
                    &mut self.reasons
                };
                if on {
                    *target |= flag;
                } else {
                    *target &= !flag;
                }
            }
            Event::Video(path) if !path.is_file() => {
                // Keep the current video, playing or not, and the saved config.
                log!("Video not found, ignored: {}", path.display());
                self.tray
                    .balloon("Sundown", &format!("Video not found: {}", path.display()));
            }
            Event::Video(path)
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("gif")) =>
            {
                log!("GIF ignored: {}", path.display());
                self.tray.balloon(
                    "Sundown",
                    "Sundown does not play GIF files. Convert it to MP4 first.",
                );
            }
            Event::Video(path) => {
                if self.config.playlist.as_deref() != path.parent() {
                    self.config.playlist = None;
                }
                self.playlist_failures = 0;
                self.unpause();
                self.set_video(path);
                // The video is saved when it opens, which can be much later
                // while the desktop is covered. The rest is true now.
                self.save();
            }
            Event::NextVideo => {
                self.playlist_failures = 0;
                if self.play_next() {
                    self.unpause();
                } else {
                    self.tray
                        .balloon("Sundown", "The playlist folder has no other video.");
                }
            }
            Event::Playlist(Some(folder)) => {
                let videos = playlist::videos(&folder);
                if videos.is_empty() {
                    self.tray
                        .balloon("Sundown", &format!("No videos in {}", folder.display()));
                } else {
                    log!("Playlist: {} videos in {}", videos.len(), folder.display());
                    self.config.playlist = Some(folder);
                    self.playlist_failures = 0;
                    self.video_since = Instant::now();
                    let playing = self.config.video.as_ref();
                    if self.failed || !playing.is_some_and(|video| videos.contains(video)) {
                        self.play_next();
                    }
                    self.unpause();
                    self.save();
                }
            }
            Event::Playlist(None) => {
                log!("Playlist off");
                self.config.playlist = None;
                self.save();
            }
            Event::PlaylistMinutes(minutes) => {
                self.config.playlist_minutes = minutes;
                self.video_since = Instant::now();
                self.save();
            }
            Event::ToggleApp(name) => {
                let apps = &mut self.config.pause_apps;
                if let Some(at) = apps.iter().position(|app| *app == name) {
                    apps.remove(at);
                    log!("No longer pausing for {name}");
                } else {
                    log!("Pausing for {name}");
                    apps.push(name);
                }
                self.save();
            }
            Event::UseStill => self.use_still(),
            Event::RestoreWallpaper => self.restore_wallpaper(),
            Event::TogglePause => {
                self.reasons ^= reason::MANUAL;
                self.config.paused = self.manually_paused();
                self.save();
            }
            Event::SetPaused(paused) => {
                if paused {
                    self.reasons |= reason::MANUAL;
                    self.config.paused = true;
                } else {
                    self.unpause();
                }
                self.save();
            }
            Event::ToggleSaverPause => {
                self.config.pause_on_energy_saver ^= true;
                log!(
                    "Pause on Energy Saver: {}",
                    self.config.pause_on_energy_saver
                );
                self.save();
            }
            Event::MediaFailed(generation) => {
                if generation == self.generation && self.active.is_some() {
                    self.playback_failed("The video could not be played.");
                }
            }
            Event::DeviceLost(generation) => {
                if generation == self.generation && self.active.is_some() {
                    let now = Instant::now();
                    if self
                        .device_reopened
                        .is_some_and(|last| now.duration_since(last) < DEVICE_REOPEN_INTERVAL)
                    {
                        self.fail("The graphics device was lost again.");
                    } else {
                        // `apply` opens a new player, with a new device, when
                        // playback is allowed.
                        log!("Graphics device lost; reopening the player");
                        self.device_reopened = Some(now);
                        self.detach();
                    }
                }
            }
            Event::TaskbarCreated => {
                self.tray.add();
                if self.detach() {
                    log!("Explorer restarted; reattaching");
                }
            }
            Event::DisplayChanged => {
                if self.detach() {
                    log!("Display changed; reattaching");
                }
            }
        }
        self.reasons &= !reason::SAVERS;
        if self.config.pause_on_energy_saver {
            self.reasons |= self.savers;
        }
        if self.started {
            self.apply();
        }
    }

    fn apply(&mut self) {
        // Coverage and app rules only matter while nothing else holds playback.
        let eligible =
            self.config.video.is_some() && !self.failed && self.reasons & !reason::POLLED == 0;
        if eligible != self.polling {
            self.polling = eligible;
            unsafe {
                if eligible {
                    SetTimer(Some(self.hwnd), TIMER_POLL, POLL_MS, None);
                } else {
                    let _ = KillTimer(Some(self.hwnd), TIMER_POLL);
                }
            }
            if eligible {
                self.refresh_polled();
            }
        }
        if !eligible {
            self.reasons &= !reason::POLLED;
        }

        if eligible && self.reasons == 0 {
            self.disarm_release();
            let reopen = match self.active.as_mut() {
                None => true,
                Some(active) if active.paused => {
                    let released =
                        matches!(&active.player, Player::FrameServer(p) if p.is_released());
                    if released {
                        log!("Reopening decoder; {}", Memory);
                    }
                    match active.player.resume(self.generation) {
                        Ok(()) => {
                            active.paused = false;
                            if released {
                                self.opened();
                            }
                            false
                        }
                        Err(error) => {
                            log!("Resume failed: {error}");
                            true
                        }
                    }
                }
                Some(_) => false,
            };
            if reopen {
                self.detach();
                self.open();
            }
        } else if let Some(active) = self.active.as_mut()
            && !active.paused
        {
            match active.player.set_paused(true) {
                Ok(()) => {
                    active.paused = true;
                    if !self.release_armed {
                        self.release_armed = true;
                        unsafe { SetTimer(Some(self.hwnd), TIMER_RELEASE, RELEASE_MS, None) };
                    }
                }
                Err(error) => {
                    log!("Pause failed: {error}");
                    self.detach();
                }
            }
        }
        self.update_status();
    }

    /// Drops the player and its window, and remembers the position for the next
    /// one. Returns false when there was no player.
    fn detach(&mut self) -> bool {
        let Some(active) = self.active.take() else {
            return false;
        };
        self.resume_at = active.player.position();
        true
    }

    /// Switches to `path`. `apply` opens it when playback is allowed.
    fn set_video(&mut self, path: PathBuf) {
        log!("Video set: {}", path.display());
        match self.active.as_mut() {
            // Keep the current frame until the new video presents one.
            Some(Active {
                player: Player::FrameServer(player),
                paused,
                ..
            }) => {
                player.replace(&path);
                *paused = true;
                self.generation = self.generation.wrapping_add(1);
            }
            _ => self.active = None,
        }
        self.resume_at = None;
        self.failed = false;
        self.config.video = Some(path);
        self.unsaved_video = true;
        self.video_since = Instant::now();
    }

    fn unpause(&mut self) {
        self.reasons &= !reason::MANUAL;
        self.config.paused = false;
    }

    /// Moves to the next playlist video. Returns false when there is none.
    fn play_next(&mut self) -> bool {
        let Some(folder) = &self.config.playlist else {
            return false;
        };
        let videos = playlist::videos(folder);
        let next = playlist::next(&videos, self.config.video.as_deref()).cloned();
        // With no other video, look again after a full interval.
        self.video_since = Instant::now();
        let found = next.is_some();
        if let Some(path) = next {
            self.set_video(path);
        }
        found
    }

    /// Skips a playlist video that does not play. Fails when there is no
    /// playlist, or when every video in it has failed in a row.
    fn playback_failed(&mut self, message: &str) {
        self.playlist_failures += 1;
        let more = self
            .config
            .playlist
            .as_deref()
            .is_some_and(|folder| self.playlist_failures < playlist::videos(folder).len());
        if more {
            log!("Skipped: {message}");
        }
        if !(more && self.play_next()) {
            self.fail(message);
        }
    }

    fn use_still(&mut self) {
        let Some(Active {
            player: Player::FrameServer(player),
            ..
        }) = &self.active
        else {
            return;
        };
        match player.capture().and_then(|frame| still::set(&frame)) {
            Ok(original) => {
                log!("Windows wallpaper set to the current frame");
                if let Some(original) = original {
                    self.config.original_wallpaper = Some(original.path);
                    self.config.original_position = original.position;
                    self.save();
                }
            }
            Err(error) => {
                log!("Still wallpaper failed: {error}");
                self.tray.balloon("Sundown", &error.message());
            }
        }
    }

    fn restore_wallpaper(&mut self) {
        let Some(path) = self.config.original_wallpaper.clone() else {
            return;
        };
        let original = still::Original {
            path,
            position: self.config.original_position,
        };
        match still::restore(&original) {
            Ok(restored) => {
                log!("Windows wallpaper restored: {restored}");
                self.config.original_wallpaper = None;
                self.save();
            }
            Err(error) => {
                log!("Wallpaper restore failed: {error}");
                self.tray.balloon("Sundown", &error.message());
            }
        }
    }

    fn open(&mut self) {
        let Some(path) = self.config.video.clone() else {
            return;
        };
        if !path.is_file() {
            self.playback_failed(&format!("Video not found: {}", path.display()));
            return;
        }
        let desktop = match Desktop::attach() {
            Ok(desktop) => {
                self.attach_error_logged = false;
                desktop
            }
            Err(error) => {
                // Retried on the next poll tick, for example while Explorer starts.
                if !self.attach_error_logged {
                    self.attach_error_logged = true;
                    log!("Desktop attach failed: {error}");
                }
                return;
            }
        };
        self.generation = self.generation.wrapping_add(1);
        let (hwnd, width, height) = (desktop.hwnd, desktop.width, desktop.height);
        let opened = match self.renderer {
            Renderer::FrameServer => {
                let start = self.resume_at;
                let (notify, generation) = (self.hwnd, self.generation);
                frame_server::Player::open(hwnd, width, height, &path, start, notify, generation)
                    .map(Player::FrameServer)
            }
            Renderer::MediaEngine => {
                player::Player::open(hwnd, width, height, &path, self.hwnd, self.generation)
                    .map(Player::Engine)
            }
        };
        match opened {
            Ok(player) => {
                log!("Opened renderer on {width}x{height}");
                self.resume_at = None;
                self.opened();
                self.active = Some(Active {
                    player,
                    desktop,
                    paused: false,
                });
            }
            Err(error) => {
                self.playback_failed(&format!("The video could not be opened ({error})."));
            }
        }
    }

    /// Saves a newly chosen video once a player has opened it.
    fn opened(&mut self) {
        if self.unsaved_video {
            self.unsaved_video = false;
            self.save();
        }
    }

    /// Stops trying until a new video is chosen and tells the user once.
    fn fail(&mut self, message: &str) {
        log!("Failed: {message}");
        self.failed = true;
        self.active = None;
        self.resume_at = None;
        self.disarm_release();
        self.tray.balloon("Sundown", message);
    }

    fn refresh_polled(&mut self) {
        if desktop::covered() {
            self.uncovered_polls = 0;
            self.reasons |= reason::COVERED;
        } else {
            self.uncovered_polls = self.uncovered_polls.saturating_add(1);
            // The last frame is still on screen, so the wait does not show.
            let released = matches!(
                &self.active,
                Some(Active { player: Player::FrameServer(player), .. }) if player.is_released()
            );
            if !released || self.uncovered_polls >= REOPEN_POLLS {
                self.reasons &= !reason::COVERED;
            }
        }
        match desktop::foreground_app(&mut self.foreground) {
            // The tray menu is ours: keep the state from before it opened.
            Some("sundown.exe") => {}
            Some(app) => {
                self.reasons &= !reason::APP;
                if self.config.pause_apps.iter().any(|name| name == app) {
                    self.reasons |= reason::APP;
                }
                if app != "explorer.exe"
                    && app != SETTINGS_EXE
                    && self.last_app.as_deref() != Some(app)
                {
                    self.last_app = Some(app.to_owned());
                }
            }
            None => self.reasons &= !reason::APP,
        }
    }

    fn disarm_release(&mut self) {
        if self.release_armed {
            self.release_armed = false;
            let _ = unsafe { KillTimer(Some(self.hwnd), TIMER_RELEASE) };
        }
    }

    fn save(&self) {
        let result = if self.unsaved_video {
            // Keep the last saved video until the new one opens.
            Config {
                video: Config::load().video,
                ..self.config.clone()
            }
            .save()
        } else {
            self.config.save()
        };
        if let Err(error) = result {
            log!("Config save failed: {error}");
        }
    }

    fn update_status(&mut self) {
        let name = self
            .config
            .video
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let (glyph, status) = if self.config.video.is_none() {
            (
                Glyph::Idle,
                "No video. Right-click to choose one.".to_owned(),
            )
        } else if self.failed {
            (Glyph::Idle, format!("Cannot play {name}"))
        } else if self.reasons != 0 {
            (
                Glyph::Paused,
                format!("Paused ({}): {name}", self.reason_text()),
            )
        } else if self.active.is_some() {
            (Glyph::Playing, format!("Playing {name}"))
        } else {
            (Glyph::Idle, "Waiting for the desktop".to_owned())
        };
        let state = match glyph {
            Glyph::Playing => State::Playing,
            Glyph::Paused => State::Paused,
            Glyph::Idle if self.failed => State::Failed,
            Glyph::Idle => State::Idle,
        };
        let published = Status {
            state,
            reason: self.reason_text().to_owned(),
            video: self.config.video.clone(),
            last_app: self.last_app.clone(),
            can_capture: self.can_capture(),
        }
        .encode();
        if published != self.published {
            let _ = unsafe { SetWindowTextW(self.hwnd, &HSTRING::from(&published)) };
            self.published = published;
        }
        if status != self.status {
            log!("{status}");
            self.tray.update(glyph, &format!("Sundown\n{status}"));
            self.status = status;
        }
    }

    fn reason_text(&self) -> &'static str {
        const ORDER: [(u8, &str); 8] = [
            (reason::MANUAL, "manual"),
            (reason::LOCKED, "locked"),
            (reason::DISCONNECTED, "disconnected"),
            (reason::DISPLAY_OFF, "display off"),
            (reason::SAVER, "energy saver"),
            (reason::ENERGY_SAVER, "energy saver"),
            (reason::COVERED, "covered"),
            (reason::APP, "app rule"),
        ];
        ORDER
            .iter()
            .find(|(flag, _)| self.reasons & flag != 0)
            .map_or("", |(_, text)| text)
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.active = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_POLL);
            let _ = KillTimer(Some(self.hwnd), TIMER_RELEASE);
            for handle in self.power.drain(..) {
                let _ = UnregisterPowerSettingNotification(handle);
            }
            if self.session {
                let _ = WTSUnRegisterSessionNotification(self.hwnd);
            }
        }
        log!("Stopped; stock wallpaper restored");
    }
}

pub fn toggle_autostart() {
    let enable = !config::autostart_enabled();
    match config::set_autostart(enable) {
        Ok(()) => log!("Start with Windows: {enable}"),
        Err(error) => log!("Start with Windows change failed: {error}"),
    }
}

/// A lower-case exe name for the pause list, or `None` when `text` is not one.
/// `;` separates the names in `config.ini`.
pub fn exe_name(text: &str) -> Option<String> {
    let name = text.trim().to_lowercase();
    let stem = name.strip_suffix(".exe")?;
    (!stem.is_empty() && !name.contains(['\\', '/', ':', ';', '"'])).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::exe_name;

    #[test]
    fn only_bare_exe_names_count() {
        assert_eq!(exe_name(" My Game.EXE "), Some("my game.exe".into()));
        for bad in [".exe", "game", "a;b.exe", r"C:\game.exe", ""] {
            assert_eq!(exe_name(bad), None, "{bad}");
        }
    }
}
