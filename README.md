<img src="app/assets/lull.png" width="96" alt="Lull icon">

# Lull

A video wallpaper for Windows 11 that stops when you can't see it.

Lull plays one looping video behind your desktop icons. When a window covers the desktop, the screen locks or the display turns off, it pauses. After 20 seconds paused, it closes the decoder and keeps the last frame on screen, so nothing visibly changes and the memory goes back. Uncover the desktop and it picks up from the same frame.

It is a 360 KB Rust binary with a tray icon. No UI framework and no runtime to install.

## Install

1. Download `lull-0.1.1-windows-x64.zip` from [Releases](https://github.com/strix52/lull/releases) and unzip it.
2. In that folder, run:

   ```powershell
   powershell -ExecutionPolicy Bypass -File install.ps1 -Autostart
   ```

   This copies `lull.exe` to `%LOCALAPPDATA%\Programs\Lull`, adds a Start menu shortcut (so Windows Search finds it) and starts Lull at sign-in. Leave out `-Autostart` if you don't want that. `-Uninstall` removes all three.
3. Right-click the tray icon and pick **Choose video…**.

You can also skip the script and run `lull.exe` from anywhere. The exe is not signed, so SmartScreen will warn on first run: click **More info**, then **Run anyway**.

## Use

From the tray icon:

- **Left-click** pauses or resumes.
- **Choose video…** opens a file picker. MP4 with H.264 works out of the box. Other formats play if Windows has the codec (HEVC, VP9 and AV1 come from Microsoft Store extensions).
- **Pause on Energy Saver** is off by default. Turn it on to stop playback when Windows Energy Saver or Battery Saver is active.
- **Start with Windows** adds a per-user Run entry. No admin rights.
- **Exit** removes the wallpaper window. Your normal wallpaper comes back at once.

The icon is blue while playing, amber while paused and gray with no video. Hover it to see why it paused, for example `Paused (locked, covered)`.

From a terminal:

```powershell
lull.exe D:\videos\loop.mp4   # play this video (sent to the running copy if there is one)
lull.exe --stop               # exit the running copy
```

Settings live in `%APPDATA%\Lull\config.ini`. The log is next to it.

## When it pauses

| Trigger | How Lull detects it |
| --- | --- |
| A window hides 95% or more of the work area | `EnumWindows` walk of the Z-order every 250 ms, skipping cloaked, minimized and transparent windows |
| Session locked or disconnected | `WTSRegisterSessionNotification` |
| Display off | `GUID_CONSOLE_DISPLAY_STATE` |
| Energy Saver or Battery Saver (opt-in) | `GUID_ENERGY_SAVER_STATUS`, `GUID_POWER_SAVING_STATUS` |
| You clicked pause | Tray icon |

Measured on an i5-12450H laptop with a 1920x1080 display and a 1080p30 clip:

| State | Memory (working set) |
| --- | ---: |
| Playing | 179 MB |
| Paused 20 s, decoder released | 70 MB |

On battery, package power with Lull playing was 6.53 W against 6.72 W for a static desktop and 6.87 W for FeatherWall. That gap is inside the noise of a 6.5-minute run, so the honest reading is "no measurable cost" on this machine. Decoding runs on the GPU's video engine; the graphics plane added about 0.1 W. Method and raw data are in [docs/power-pacing-results.md](docs/power-pacing-results.md).

## How it works

Lull uses the WinRT `MediaPlayer` in frame-server mode. Each decoded frame is copied with `CopyFrameToVideoSurface` into a D3D11 swap chain, which DirectComposition shows inside a child window of `Progman`, below the icon layer. The video is scaled to cover the display and cropped, not letterboxed.

Release closes only the `MediaPlayer` and trims the D3D device. The window, composition tree and swap chain stay, which is why the paused frame survives. Resume opens a new player, seeks to the saved position and holds frames back until the seek lands (2 s at most).

Build notes, every behavior rule and the test log are in [app/README.md](app/README.md). Design notes and benchmarks against FeatherWall and Lively are in [docs/](docs/README.md).

## Build from source

Needs Rust 1.85 or later (edition 2024) and the MSVC toolchain.

```powershell
cd app
cargo build --release
# target\release\lull.exe
```

`cargo test` runs the unit tests. `cargo clippy --release -- -D warnings` is clean.

## Limits in 0.1.0

- Primary display only.
- Tested on one machine: Windows 11 build 26300, one 1920x1080 display at 100% scale.
- A display change or Explorer restart rebuilds the wallpaper and starts the video from 0.
- Resuming at a saved position costs about 90 MB more than starting from 0, until the next release.
- No audio, by design.
- Wallpaper Engine Scene and Web items are not supported. Workshop items of the Video type are plain MP4 files and play fine.

## License

[MIT](LICENSE)
