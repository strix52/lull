//! Playback policy. Every input becomes an [`Event`]; [`App::apply`] then
//! reconciles the renderer with the current pause reasons.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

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
use windows::Win32::UI::WindowsAndMessaging::{DEVICE_NOTIFY_WINDOW_HANDLE, KillTimer, SetTimer};
use windows::core::{GUID, Result};

use crate::config::{self, Config, Renderer};
use crate::desktop::{self, Desktop};
use crate::log::log;
use crate::tray::{Glyph, Tray};
use crate::{frame_server, player};

pub const TIMER_POLL: usize = 1;
pub const TIMER_RELEASE: usize = 2;
const POLL_MS: u32 = 250;
const RELEASE_MS: u32 = 20_000;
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
    /// Both saver flags. They pause only when the user turns that on.
    pub const SAVERS: u8 = SAVER | ENERGY_SAVER;
}

pub enum Event {
    Start,
    Tick,
    Release,
    Reason(u8, bool),
    Video(PathBuf),
    TogglePause,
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
    generation: usize,
    polling: bool,
    release_armed: bool,
    attach_error_logged: bool,
    status: String,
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
            generation: 0,
            polling: false,
            release_armed: false,
            attach_error_logged: false,
            status: String::new(),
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

    pub fn current_video(&self) -> Option<&Path> {
        self.config.video.as_deref()
    }

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Start => self.started = true,
            Event::Tick => {
                if self.active.as_ref().is_some_and(|a| !a.desktop.is_alive()) {
                    self.active = None;
                    log!("Desktop host changed; reattaching");
                }
                self.refresh_cover();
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
                    .balloon("Lull", &format!("Video not found: {}", path.display()));
            }
            Event::Video(path) => {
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
                self.failed = false;
                self.reasons &= !reason::MANUAL;
                self.config.video = Some(path);
                self.config.paused = false;
                self.unsaved_video = true;
            }
            Event::TogglePause => {
                self.reasons ^= reason::MANUAL;
                self.config.paused = self.manually_paused();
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
                    self.fail("The video could not be played.");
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
                        self.active = None;
                    }
                }
            }
            Event::TaskbarCreated => {
                self.tray.add();
                if self.active.take().is_some() {
                    log!("Explorer restarted; reattaching");
                }
            }
            Event::DisplayChanged => {
                if self.active.take().is_some() {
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
        // Coverage only matters while nothing else holds playback.
        let eligible =
            self.config.video.is_some() && !self.failed && self.reasons & !reason::COVERED == 0;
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
                self.refresh_cover();
            }
        }
        if !eligible {
            self.reasons &= !reason::COVERED;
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
                self.active = None;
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
                    self.active = None;
                }
            }
        }
        self.update_status();
    }

    fn open(&mut self) {
        let Some(path) = self.config.video.clone() else {
            return;
        };
        if !path.is_file() {
            self.fail(&format!("Video not found: {}", path.display()));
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
                frame_server::Player::open(hwnd, width, height, &path, self.hwnd, self.generation)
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
                self.opened();
                self.active = Some(Active {
                    player,
                    desktop,
                    paused: false,
                });
            }
            Err(error) => self.fail(&format!("The video could not be opened ({error}).")),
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
        self.disarm_release();
        self.tray.balloon("Lull", message);
    }

    fn refresh_cover(&mut self) {
        if desktop::covered() {
            self.reasons |= reason::COVERED;
        } else {
            self.reasons &= !reason::COVERED;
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
                paused: self.config.paused,
                renderer: self.config.renderer,
                pause_on_energy_saver: self.config.pause_on_energy_saver,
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
        if status != self.status {
            log!("{status}");
            self.tray.update(glyph, &format!("Lull\n{status}"));
            self.status = status;
        }
    }

    fn reason_text(&self) -> &'static str {
        const ORDER: [(u8, &str); 7] = [
            (reason::MANUAL, "manual"),
            (reason::LOCKED, "locked"),
            (reason::DISCONNECTED, "disconnected"),
            (reason::DISPLAY_OFF, "display off"),
            (reason::SAVER, "energy saver"),
            (reason::ENERGY_SAVER, "energy saver"),
            (reason::COVERED, "covered"),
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
