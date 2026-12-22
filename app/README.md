# Sundown tray app: build notes and test log

Status 2026-12-22: 0.4.0 is the current release. It renames the app from Lull to Sundown and adds the commands for scripts. 0.3.0 added the settings window ([../settings](../settings), [plan](../docs/plan-0.3.md)) and a short delay before a released decoder opens again. 0.2.0 added the reboot fix, the kept clip position, the playlist, app rules, the still wallpaper and coverage by tiled windows. 0.2.0 was never released on its own, so 0.3.0 contains both. For what was tested, and what was not, see [Tested](#tested).

This is the minimal product built from the native prototype ([results](../docs/prototype-results.md)). It plays one video as the desktop wallpaper, behind the desktop icons. It uses one process, a tray icon, and no UI framework. The settings window is a separate program. The only dependencies are the `windows` and `windows-core` crates.

## Build

```powershell
cd app
cargo build --release
```

The binary is `target\release\sundown.exe`. On the owner's PC, follow the `rust-builds` skill: keep `target` warm, run one Cargo build at a time, and add `--locked -j 4`. Checks:

```powershell
cargo fmt --check
cargo clippy --release -- -D warnings
cargo test
```

First build on the owner's i5-12450H laptop: 60-95 s for `sundown.exe`, and 12 min 16 s for `sundown-settings.exe`, including the GPUI dependencies.

## Run

```powershell
sundown.exe                     # start with the saved video, or idle
sundown.exe D:\videos\loop.mp4  # start with this video; save it once it opens
sundown.exe --media-engine      # use the Media Engine renderer this run
sundown.exe --folder D:\videos    # play the videos of a folder in turn
sundown.exe --next               # next video of the folder
sundown.exe --every 60           # change every 10, 30, 60 or 1440 minutes; 0 = never
sundown.exe --pause              # pause until --resume
sundown.exe --resume
sundown.exe --status | Out-Host  # state, pause reason, video, folder and timer
sundown.exe --stop              # exit the running instance
```

Scripts and agents should use these commands instead of the window. They control the running instance and need one: without it they exit with code 1. Exit codes: 0 done, 1 failed or not running, 2 wrong usage. Errors go to stderr. `--status` prints `state`, `reason`, `video`, `folder` and `every` as `key=value` lines. `state=paused` with `reason=covered` is normal while windows hide the desktop. PowerShell does not wait for `sundown.exe`, because it is a windowed program: pipe it (`| Out-Host`) to get the text and `$LASTEXITCODE`.

Only one instance runs. A second launch with a video path sends the path to the running instance, which then plays it. If the file does not exist, the running instance shows a balloon and keeps its current video, and the second launch exits with code 1. A second launch with no path opens the settings window if `sundown-settings.exe` is next to `sundown.exe`. A first start with no saved video opens it too. `--stop` closes the running instance and waits up to 10 s for it to exit. It exits with code 1 when no instance runs.

The renderer flags apply only when the app starts. A running instance ignores them.

## Tray icon

- Left-click: pause or resume. With no video, or after a failure, left-click opens the file chooser.
- While the menu or the file chooser is open, more tray clicks are ignored. An exit request (`--stop`) that arrives then waits until the menu or chooser closes.
- Right-click menu: **Open Sundown** (only with `sundown-settings.exe` next to the app), **Choose video…**, **Pause** / **Resume**, **Playlist**, **Pause while using**, **Use this frame as Windows wallpaper**, **Restore my wallpaper** (only while there is one to restore), **Pause on Energy Saver**, **Start with Windows**, **Exit**.
- The menu commands also arrive as `WM_COMMAND` on the `SundownControl` window. The live tests post them there. The ids are the `ID_*` constants in `src/protocol.rs`. The settings window uses the same way.
- Icon colors: orange = playing, blue = paused, gray = idle (no video or failed).
- The tooltip shows the state and one pause reason, for example `Paused (covered)`.

**Pause on Energy Saver** is off by default. When it is off, Energy Saver and Battery Saver do not pause playback. The app still tracks both saver states, so turning the option on pauses at once if a saver is on. The choice is saved as `pause_on_energy_saver`.

**Start with Windows** writes the value `Sundown` under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. Clearing the checkbox deletes the value.

## Config

The app keeps its settings in `%APPDATA%\Sundown\config.ini`. It writes the file when you change a setting from the menu and when a new video opens. A new video is saved only after the player opens it, so a missing or broken path is never saved. While windows cover the desktop, nothing opens: a video chosen then is saved when the desktop shows again, and is lost if Sundown stops before that. A hand-written parser reads it. It ignores unknown keys and lines that start with `#`, `;` or `[`.

| Key | Values | Default |
| --- | --- | --- |
| `video` | Full path to a video file | none (idle) |
| `paused` | `true` / `false` (manual pause only) | `false` |
| `renderer` | `frame-server` / `media-engine` | `frame-server` |
| `pause_on_energy_saver` | `true` / `false` (`1` / `0` also read) | `false` |
| `pause_apps` | Exe names separated by `;`, any case | none |
| `playlist` | Full path to a folder | none (off) |
| `playlist_minutes` | Minutes between videos; `0` = only by hand | `30` |
| `original_wallpaper`, `original_position` | Written by **Use this frame as Windows wallpaper**, for the restore | none, `4` (fill) |

The log is `%APPDATA%\Sundown\wallpaper.log`. The app clears it at each start. It also goes to stderr.

## Behavior

- **Renderer.** The default renderer is the WinRT `MediaPlayer` in frame-server mode. It copies each frame into a DXGI swap chain and shows it through DirectComposition. The video always fills the display (cover fit): the app keeps the aspect ratio and crops the overflow. The swap chain is never larger than the video, so a 4K video on a 1080p display is scaled down before the copy. The Media Engine renderer is kept for comparison benchmarks. It does not cover-fit.
- **Desktop host.** Before it attaches, the app sends `0x052C` to `Progman`. Explorer then draws the stock wallpaper in its own `WorkerW`, below the app's window. Without it, after a reboot, Explorer can paint over the video while the log says "Playing". If that `WorkerW` goes away later, the app attaches again. The wallpaper is a child window of `Progman`, below the desktop icons. Until the first frame is shown, the window is transparent. So the stock wallpaper shows instead of black.
- **Pause reasons.** The app pauses when any of these is true: manual pause, session locked, session disconnected, display off, Battery Saver or Energy Saver on (only with **Pause on Energy Saver** checked), the desktop covered by windows, or a program from `pause_apps` in front. Session and power changes arrive as window messages (`WTSRegisterSessionNotification`, `GUID_CONSOLE_DISPLAY_STATE`, `GUID_POWER_SAVING_STATUS`, `GUID_ENERGY_SAVER_STATUS`). With the option on, any Energy Saver status other than 0 (off) pauses. Both savers show as `energy saver` in the tooltip. Notifications that arrive during startup are applied before the first open.
- **Coverage.** Every 250 ms, one `EnumWindows` pass walks the top-level windows from the top of the Z-order down to `Progman` / `WorkerW`. The desktop counts as covered when the windows together hide at least 95% of the primary work area, so tiled windows count. Overlaps count once. The pass skips hidden, minimized, cloaked, tool, no-activate and click-through windows, the taskbar, and windows with a custom region. A layered window counts only when it is opaque: per-pixel alpha, color-key and partly transparent windows do not count. So a maximized window still pauses playback when the taskbar or the desktop has focus. The app rule is checked in the same pass. The check runs only while nothing else pauses the video.
- **Release.** After 20 s paused, for any reason, the app closes the decoder (the `MediaPlayer`) and trims the graphics device. The wallpaper window, the DirectComposition tree and the swap chain stay, so the paused frame stays on screen. The log shows the position and the process memory. On resume, a new decoder starts at the saved position and presents into the same swap chain. It holds back frames until the seek completes (at most 2 s), so resume looks like a plain unpause. A released decoder opens again only after about 750 ms uncovered, so a switch between two full workspaces does not start it. If the new decoder reports a different video size, the app builds a new swap chain and shows it after its first frame.
- **New video.** With the frame-server renderer, the current frame stays on screen until the new video presents its first frame. The wallpaper window is kept.
- **Full teardown.** The window is cleared (stock wallpaper) only on Exit, failure, a lost graphics device, Explorer restart, a desktop host change, and a display change. The next open continues at the saved position. A new video, and an open after a failure, start at 0.
- **Playlist.** The folder is read again at each change. The videos play in name order. A timed change happens only during playback, and it does not clear a manual pause. **Next video** and a new choice do. A file that fails is skipped; when every file fails in a row, the app shows the failure. A video from another folder turns the playlist off.
- **Still wallpaper.** The frame is copied to its own texture, because a flip-discard swap chain cannot be read back. It is saved as `%APPDATA%\Sundown\still-<ms>.png` and set through `IDesktopWallpaper`. The command is gray while the decoder is released. **Restore my wallpaper** does nothing to a wallpaper you chose yourself since then.
- **GIF.** The app refuses `.gif` with a balloon. `MediaPlayer` fails to open them.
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
| `src/playlist.rs` | Videos in a folder, and the next one |
| `src/still.rs` | Set and restore the Windows wallpaper, PNG writer |
| `src/tray.rs` | Tray icon, drawn icons, balloon |
| `src/dialog.rs` | File, folder and program chooser. The settings window uses it too. |
| `src/protocol.rs` | Commands and status text shared with the settings window |
| `src/config.rs` | Config file and Start with Windows |
| `src/log.rs` | Log file |
| `../settings/src/main.rs` | Settings window: single instance, size, theme |
| `../settings/src/view.rs` | Everything on the screen |
| `../settings/src/link.rs` | Reads the status and sends commands |
| `../settings/src/thumbnail.rs` | Video thumbnails from Windows |

## Tested

### 0.4.0, 2026-12-22

Same PC and display. `cargo fmt --check` and clippy are clean in both crates, and all 21 unit tests of `app` pass. The commands ran against the installed release build while windows covered the desktop.

| Check | Result |
| --- | --- |
| `install.ps1` over a running Lull 0.3.0 | Lull stopped. Its folder, Start menu shortcut and Run value were removed. Sundown started with the same settings and kept the sign-in choice. `%APPDATA%\Lull` stayed. |
| `--folder`, `--next`, `--every 10`, a video path | Exit code 0. `--status` showed the change. |
| `--pause`, `--resume` | `reason=manual`, then `reason=covered`. |
| `--every 7`, `--bogus` | Exit code 2, with the usage text. |
| A folder or video that does not exist | Exit code 1. The current video stayed. |
| `--stop`, then `--status` | Exit code 0, then 1. |

Not tested: a real sign-in with the new Run value, an Explorer restart, a timed playlist change.

### 0.3.0, 2026-12-22

One 1920x1080 display at 125%, with komorebi. `cargo fmt --check` and clippy are clean in both crates. All 19 unit tests of `app` pass. The settings window has no unit tests; most of its controls were operated through the GPUI Kit driver in a dev build.

| Check | Result |
| --- | --- |
| Open the window from the installed copy | It floats. komorebi does not tile it. |
| Open time and memory | 0.2-0.3 s warm, 1.8 s the first time. 108 MB working set, 74 MB private. |
| Close | The process ended 3 of 3 times. |
| Maximize | The client area is exactly the work area (1920x1035). The whole page fits, in two columns. |
| Small window | A scrollbar shows that there is more below. |
| Playlist interval | "Every hour" saved `playlist_minutes=60`. |
| App rule, add and remove | `pause_apps` changed in `config.ini` both times. |
| Sundown not running | The window says so and shows a Start button. The button was not pressed. |
| 1, 2, 3 and 4 tiled windows | All paused playback. |
| Drag a video onto the window | It plays (tested by hand by the owner). |
| Drag a folder onto the window | The playlist starts (tested by hand by the owner). |

Released without a recorded test: the file and folder choosers from the window, "Use this frame" from the window, keyboard focus, a timed playlist change, an Explorer restart.

### 0.2.0, 2026-12-22

One 1920x1080 display at 125%, on an empty komorebi workspace, about 1.5 minutes in total. Menu commands were posted as `WM_COMMAND`. `cargo fmt --check` and clippy are clean, and all 17 unit tests pass. The binary is 427,520 bytes.

| Check | Result |
| --- | --- |
| Before: 0.1.1, running since a reboot | `Progman` had no `WorkerW` child. This is the state in which Explorer paints over the video. |
| 0.2.0 attached | `WorkerW` sits below `SundownDesktopHost`. Two screenshots 1 s apart show the clip moving. |
| Two `WM_DISPLAYCHANGE` messages in a row | The clip continued at 1.68 s of a 5.33 s loop, not at 0. |
| Use this frame, then restore | A 1920x1080 PNG that matches the screen. The original wallpaper and its position came back. |
| Next video, with a broken file next in the list | Skipped; the next good file played 1.8 s after the click. |
| App rule for a program in front that covers little | `Paused (app rule)`, and playback again when it closed. |
| `.gif` | Without the check, `MediaPlayer` failed to open it. With it, the app refused it and kept its video. |
| Exit from the menu | The stock wallpaper came back. |
| Real reboot, started from the Run key | The clip plays on screen (confirmed by the owner). `WorkerW` sits below `SundownDesktopHost`. |

Not tested: an Explorer restart with 0.2.0, a timed playlist change, the new menus and folder chooser on screen.

### 0.1.x, 2026-12-18

Release binary: 361,472 bytes (0.1.1, with the icon and version resource). `cargo fmt --check` and `cargo clippy --release -- -D warnings` are clean. `cargo test` runs 13 unit tests (config parsing, cover-fit math, coverage area math, seek target, time conversion, swap-chain rebuild check). All pass.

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
- The app assumes the session is unlocked when it starts.
- A resume at a saved position costs about 90 MB more while playing (see Tested).
- With the Media Engine renderer, a full teardown starts the video at 0.
- App rules compare exe names. Store apps that run in a shared frame all show as `applicationframehost.exe`.
