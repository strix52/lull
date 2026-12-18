# Lull tray app: build notes and test log

Status 2026-12-18. First version of the resident tray app, plus fixes from a code review, plus a release that keeps the paused frame on screen. Builds clean, unit tests pass, and a short live smoke test passed on one 1920x1080 display.

This is the minimal product built from the native prototype ([results](../docs/prototype-results.md)). It plays one video as the desktop wallpaper, behind the desktop icons. It uses one process, a tray icon, and no UI framework. The only dependencies are the `windows` and `windows-core` crates.

## Build

```powershell
cd app
cargo build --release
```

The binary is `target\release\live-wallpaper.exe`. Checks:

```powershell
cargo fmt --check
cargo clippy --release -- -D warnings
cargo test
```

## Run

```powershell
live-wallpaper.exe                     # start with the saved video, or idle
live-wallpaper.exe D:\videos\loop.mp4  # start with this video; save it once it opens
live-wallpaper.exe --media-engine      # use the Media Engine renderer this run
live-wallpaper.exe --stop              # exit the running instance
```

Only one instance runs. A second launch with a video path sends the path to the running instance, which then plays it. If the file does not exist, the running instance shows a balloon and keeps its current video, and the second launch exits with code 1. A second launch with no path does nothing. `--stop` closes the running instance and waits up to 10 s for it to exit. It exits with code 1 when no instance runs.

The renderer flags apply only when the app starts. A running instance ignores them.

## Tray icon

- Left-click: pause or resume. With no video, or after a failure, left-click opens the file chooser.
- While the menu or the file chooser is open, more tray clicks are ignored. An exit request (`--stop`) that arrives then waits until the menu or chooser closes.
- Right-click menu: **Choose video…**, **Pause** / **Resume**, **Pause on Energy Saver**, **Start with Windows**, **Exit**.
- Icon colors: blue = playing, amber = paused, gray = idle (no video or failed).
- The tooltip shows the state and the pause reasons, for example `Paused (locked, covered)`.

**Pause on Energy Saver** is off by default. When it is off, Energy Saver and Battery Saver do not pause playback. The app still tracks both saver states, so turning the option on pauses at once if a saver is on. The choice is saved as `pause_on_energy_saver`.

**Start with Windows** writes the value `LiveWallpaper` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Clearing the checkbox deletes the value.

## Config

The app keeps its settings in `%APPDATA%\LiveWallpaper\config.ini`. It writes the file when you pause or resume, change **Pause on Energy Saver**, and when a new video opens. A new video is saved only after the player opens it, so a missing or broken path is never saved. A hand-written parser reads it. It ignores unknown keys and lines that start with `#`, `;` or `[`.

| Key | Values | Default |
| --- | --- | --- |
| `video` | Full path to a video file | none (idle) |
| `paused` | `true` / `false` (manual pause only) | `false` |
| `renderer` | `frame-server` / `media-engine` | `frame-server` |
| `pause_on_energy_saver` | `true` / `false` (`1` / `0` also read) | `false` |

The log is `%APPDATA%\LiveWallpaper\wallpaper.log`. The app clears it at each start. It also goes to stderr.

## Behavior

- **Renderer.** The default renderer is the WinRT `MediaPlayer` in frame-server mode. It copies each frame into a DXGI swap chain and shows it through DirectComposition. The video always fills the display (cover fit): the app keeps the aspect ratio and crops the overflow. The swap chain is never larger than the video, so a 4K video on a 1080p display is scaled down before the copy. The Media Engine renderer is kept for comparison benchmarks. It does not cover-fit.
- **Desktop host.** The wallpaper is a child window of `Progman`, below the desktop icons. Until the first frame is shown, the window is transparent. So the stock wallpaper shows instead of black.
- **Pause reasons.** The app pauses when any of these is true: manual pause, session locked, session disconnected, display off, Battery Saver or Energy Saver on (only with **Pause on Energy Saver** checked), or the desktop covered by a window. Session and power changes arrive as window messages (`WTSRegisterSessionNotification`, `GUID_CONSOLE_DISPLAY_STATE`, `GUID_POWER_SAVING_STATUS`, `GUID_ENERGY_SAVER_STATUS`). With the option on, any Energy Saver status other than 0 (off) pauses. Both savers show as `energy saver` in the tooltip. Notifications that arrive during startup are applied before the first open.
- **Coverage.** Every 250 ms, one `EnumWindows` pass walks the top-level windows from the top of the Z-order down to `Progman` / `WorkerW`. The desktop counts as covered when one window hides at least 95% of the primary work area. The pass skips hidden, minimized, cloaked, tool, no-activate and click-through windows, the taskbar, and windows with a custom region. A layered window counts only when it is opaque: per-pixel alpha, color-key and partly transparent windows do not count. So a maximized window still pauses playback when the taskbar or the desktop has focus. The check runs only when coverage is the only thing that can pause the video.
- **Release.** After 20 s paused, for any reason, the app closes the decoder (the `MediaPlayer`) and trims the graphics device. The wallpaper window, the DirectComposition tree and the swap chain stay, so the paused frame stays on screen. The log shows the position and the process memory. On resume, a new decoder starts at the saved position and presents into the same swap chain. It holds back frames until the seek completes (at most 2 s), so resume looks like a plain unpause. If the new decoder reports a different video size, the app builds a new swap chain and shows it after its first frame.
- **New video.** With the frame-server renderer, the current frame stays on screen until the new video presents its first frame. The wallpaper window is kept.
- **Full teardown.** The window is cleared (stock wallpaper) only on Exit, failure, a lost graphics device, Explorer restart, a desktop host change, and a display change. The next open starts the video from the beginning.
- **Media Engine renderer.** It keeps the old behavior: release closes it and clears the window, and a new video also clears the window first.
- **Explorer restart.** On `TaskbarCreated`, the app adds the tray icon again and attaches a new wallpaper window.
- **Failure.** If the video is missing, does not open, or has no video track (audio only), the app shows one balloon, goes idle and leaves the stock wallpaper visible.
- **Lost graphics device.** If the frame server cannot build its swap chain, or a copy or present fails with `DXGI_ERROR_DEVICE_REMOVED`, `_RESET` or `_HUNG`, the app drops the player and opens it again on a new device. It does this at most once per minute. A second loss within a minute is a failure (see above). The Media Engine renderer does not have this recovery.
- **Exit.** Exit removes the wallpaper window. The stock wallpaper is back at once.

## Source

| File | Purpose |
| --- | --- |
| `src/main.rs` | Single instance, arguments, hidden control window, message loop |
| `src/app.rs` | State, pause reasons, open/pause/release policy |
| `src/frame_server.rs` | WinRT `MediaPlayer` frame server: long-lived display part (swap chain, DirectComposition) and a decoder that can be released; cover fit |
| `src/player.rs` | Media Engine renderer |
| `src/desktop.rs` | Desktop host window and coverage check |
| `src/tray.rs` | Tray icon, drawn icons, balloon |
| `src/dialog.rs` | File chooser |
| `src/config.rs` | Config file and Start with Windows |
| `src/log.rs` | Log file |

## Tested

Release binary: 317,440 bytes. `cargo fmt --check` and `cargo clippy --release -- -D warnings` are clean. `cargo test` runs 13 unit tests (config parsing, cover-fit math, coverage area math, seek target, time conversion, swap-chain rebuild check). All pass.

Live test of the kept-frame release, 2026-12-18, one 1920x1080 display, frame-server renderer, `clips\anime-lake-pagoda.mp4`. Other windows were minimized. A borderless opaque test window over the primary screen covered the desktop, and closing it uncovered the desktop. (After `UndoMinimizeALL()`, komorebi tiled the windows side by side, so no single window covered 95%.)

| Check | Result |
| --- | --- |
| Play | First frame 0.56 s after start. Working set 179 MB, private 181 MB. |
| Cover | `Paused (covered)` at once. |
| Release, 20 s later | `Released decoder at 5.77 s; last frame kept`. Working set 70 MB, private 44 MB. No `Frame server cleared the window` line. |
| Uncover | `Reopening decoder`, then `Frame server resumed at 5.77 s` 0.45 s later. No clear in between. |
| Two release cycles in a row | 70 MB / 44 MB, then 71 MB / 48 MB released. No growth. |
| Second launch with `clips\rain-cozy-cabin.mp4` while playing | Exit code 0. `new decoder presents into the kept swap chain`. No clear. Working set 187 MB. |
| `--stop` | `Frame server cleared the window` only here. No process left. |

Memory found during this test:

- Without `IDXGIDevice3::Trim` after closing the decoder, release kept 138 MB, because the kept D3D device held driver memory. With the trim it keeps 70 MB (the old full release reached about 40 MB, with the device gone too).
- After a resume at a saved position, playback uses about 271 MB, not 180 MB. Any start that is not at 0 costs about 90 MB more: `PlaybackSession.Position` set before or after open, after the first frame, with real-time playback off, and `MediaPlaybackItem.CreateWithStartTime` all gave the same result. The extra memory stays after the loop wraps to 0. It does not grow over more cycles, and CPU use is the same. A resume from 0 (no seek) uses 181 MB. The next release frees it again.

Live smoke test after the review fixes, 2026-12-18, one 1920x1080 display, frame-server renderer:

| Check | Result |
| --- | --- |
| Start with `trial\test-1080p30.mp4` (release build) | Paused at once with `energy saver`: the test PC had Energy Saver on (`GUID_ENERGY_SAVER_STATUS` nonzero, `EnergySaverState=1`). The video was not saved to the config, because it never opened. |
| Same start, with Energy Saver ignored (temporary test build) | Paused with `covered`: a komorebi-tiled window filled the work area. It was not a maximized foreground-only case, so this exercised the new Z-order walk. |
| Same start, with Energy Saver and coverage ignored (temporary test build) | Opened in 0.15 s. First frame presented 0.39 s after start. The config was saved after the open. |
| Second launch with a missing file | The running instance logged `Video not found, ignored`, kept playing, and did not change the config. The second launch exited with code 1. |
| `--stop` | Exit code 0. No process left. |

The two temporary builds changed one line each and were thrown away. The source was restored before the final build.

Then the **Pause on Energy Saver** option was added (default off). Live test with the release build, Energy Saver still on:

| Check | Result |
| --- | --- |
| Start with `trial\test-1080p30.mp4`, default config | Paused with `covered` (tiled window). After `Shell.Application.MinimizeAll()`, it opened and presented the first frame in 0.33 s. After `UndoMinimizeALL()`, it paused with `covered` again. The config was saved with `pause_on_energy_saver=false`. |
| `pause_on_energy_saver=true` set in the config, restart | Paused with `energy saver` at startup, with no new saver notification needed. |
| `--stop` (both runs) | Exit code 0. No process left. |

Earlier smoke test of the first version (same display): pause and resume, release after 20 s paused (working set from about 178 MB to 40 MB, when release still cleared the window), cover fit of a 1440x1080 clip, and a second `--stop` with exit code 1.

Not tested:

- The tray menu (including the **Pause on Energy Saver** checkbox toggle at run time), the file chooser, the balloon on screen, and the tray icon colors. The click guard during the menu or chooser, and the deferred `--stop`.
- **Start with Windows** (not turned on, per the test rules).
- Session lock, remote disconnect, display off, and Battery Saver. Energy Saver going off and on while running.
- The lost-device reopen (needs a GPU reset or driver update) and the audio-only failure.
- A new video of a different size (swap-chain rebuild while the old frame shows), and a size change on resume.
- The 2 s hold fallback when no seek completes.
- Coverage with a maximized window and the taskbar focused. The Z-order walk was seen to pause playback, but not in this exact case.
- Explorer restart (`TaskbarCreated`).
- The Media Engine renderer in this app.
- Multiple displays, DPI other than the test display, and long runs.
- Power use. The benchmark in `trial\` measures the prototype, not this app.

## Known limits

- A new video is saved when the player opens it. A file that opens but then fails later (for example a decode error) can still be saved.
- The app plays on the primary display only.
- The exe has no file icon. The tray icons are drawn in code.
- The app assumes the session is unlocked when it starts.
- A resume at a saved position costs about 90 MB more while playing (see Tested).
- A full teardown (display change, Explorer restart and so on) forgets the position. The next open starts at 0.
