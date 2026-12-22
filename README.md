<div align="center">

<h1><img src="docs/images/banner.jpg" width="100%" alt="Sundown"></h1>

**Video wallpaper for Windows 11. Pauses when the desktop is covered.**

[![Release](https://img.shields.io/github/v/release/strix52/sundown?color=c9604a)](https://github.com/strix52/sundown/releases/latest)
![Windows 11](https://img.shields.io/badge/Windows-11-c9604a)
[![MIT license](https://img.shields.io/github/license/strix52/sundown?color=c9604a)](LICENSE)

[Install](#install) · [Features](#features) · [When it pauses](#when-it-pauses) · [How it works](#how-it-works) · [Build](#build-from-source) · [Limits](#limits)

<img src="docs/images/hero.jpg" width="100%" alt="The Sundown window floating over a desktop that plays a video of a pagoda by a lake">

</div>

Sundown plays a looping video behind your desktop icons. It pauses when windows cover the desktop, when you lock the PC and when the display turns off. If it stays paused for 20 seconds, it also closes the video decoder, and memory use drops from 179 MB to 70 MB. The last frame stays on the desktop, and the video resumes from there.

`sundown.exe` is a 0.5 MB Rust program that runs in the tray. Settings are in a separate program, `sundown-settings.exe`, which only runs while its window is open.

## Install

1. Download `sundown-…-windows-x64.zip` from the [latest release](https://github.com/strix52/sundown/releases/latest) and unzip it.
2. Open a terminal in that folder and run:

   ```powershell
   powershell -ExecutionPolicy Bypass -File install.ps1 -Autostart
   ```

3. Choose a video in the window that opens, or drag one onto it.

This installs to `%LOCALAPPDATA%\Programs\Sundown` and adds a Start menu shortcut. `-Autostart` makes Sundown start when you sign in, and you can change that later in the window or the tray menu. No admin rights are needed. To uninstall, run the script with `-Uninstall`; your settings are kept.

> [!NOTE]
> The exe files are not signed, so SmartScreen may warn you on the first run. Click **More info**, then **Run anyway**.

You can also run `sundown.exe` from any folder without installing it. Keep `sundown-settings.exe` in the same folder if you want the window. Without it, use the tray menu.

## Features

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/settings-dark.png">
  <img align="right" width="420" src="docs/images/settings-light.png" alt="The Sundown window: preview, playback controls, playlist and settings">
</picture>

- Pauses when windows together cover 95% of the desktop, including tiled layouts in komorebi
- Shows the reason for a pause in the window and in the tray tooltip, which reads for example `Paused (covered)`
- Plays a video or a folder that you drag onto the window
- Plays a folder of videos in turn, changing every 10 minutes, 30 minutes, hour or day, or only when you click **Next**
- Pauses while a program you pick is in front, at any window size
- Can set the current frame as your Windows wallpaper, so the desktop looks the same before Sundown starts, and can restore the old one
- Can pause while Energy Saver is on (off by default)
- Follows the Windows light or dark theme

<br clear="right">

### From the tray

Left-click the icon to pause or resume, and right-click it for the menu. The icon is orange when playing, blue when paused and gray when no video is set or the video can't be played.

### From a terminal

```powershell
sundown.exe D:\videos\loop.mp4   # play this video
sundown.exe                      # open the window of the running copy
sundown.exe --folder D:\videos   # play the videos of a folder in turn
sundown.exe --next               # next video of the folder
sundown.exe --every 60           # change every 10, 30, 60 or 1440 minutes; 0 = never
sundown.exe --pause              # pause until --resume
sundown.exe --resume
sundown.exe --status | Out-Host  # state, pause reason, video, folder and timer
sundown.exe --stop               # exit
```

### Video formats

H.264 MP4 files work on a standard Windows 11 install. HEVC, VP9 and AV1 need the codec extension from the Microsoft Store. GIFs are not supported, but ffmpeg can convert them:

```powershell
ffmpeg -i in.gif -pix_fmt yuv420p -vf "scale=trunc(iw/2)*2:trunc(ih/2)*2" out.mp4
```

From the Wallpaper Engine Workshop, **Video** items work because they are MP4 files. Scene and Web items don't.

## When it pauses

| Trigger | How Sundown detects it |
| --- | --- |
| Windows together hide 95% or more of the work area | Walks the window order every 250 ms, and skips cloaked, minimized and transparent windows |
| The session is locked or disconnected | `WTSRegisterSessionNotification` |
| The display is off | `GUID_CONSOLE_DISPLAY_STATE` |
| Energy Saver or Battery Saver is on (optional) | `GUID_ENERGY_SAVER_STATUS`, `GUID_POWER_SAVING_STATUS` |
| A program from your app rules is in front | The foreground window, in the same 250 ms check |
| You paused it | Tray icon or window |

### Memory and power

Measured on an i5-12450H laptop with a 1920x1080 display and a 1080p, 30 fps clip:

| State | Memory (working set) |
| --- | ---: |
| Playing | 179 MB |
| Paused for 20 s, decoder closed | 70 MB |

The memory figures are from version 0.1. Power was measured on the prototype that came before it. On battery, average processor package power was 6.53 W with the prototype playing and 6.72 W with a static wallpaper, over 100 seconds each. Background activity moved the readings by more than that, so any extra draw was too small for this test to measure. See the [method and raw data](docs/power-pacing-results.md).

## How it works

```mermaid
flowchart LR
    V[Video file] --> M["MediaPlayer<br>(GPU decode)"]
    M -->|each frame| S[D3D11 swap chain]
    S --> D[DirectComposition]
    D --> W["Window behind<br>the desktop icons"]
    P["Pause triggers"] -->|"pause, then close after 20 s"| M
    U[sundown-settings.exe] -->|window messages| L[sundown.exe]
    L --> P
```

Sundown runs the WinRT `MediaPlayer` in frame-server mode. It copies each decoded frame into a D3D11 swap chain, and DirectComposition shows that inside a child window of `Progman`, below the icon layer. The video is scaled to fill the display, and the edges are cropped if the aspect ratio differs.

After 20 seconds paused, Sundown closes the `MediaPlayer` and trims the D3D device but keeps the window and the swap chain, so the last frame remains visible. To resume, it opens a new player, seeks to the saved position and waits for the seek to finish before it shows new frames.

The settings window is built with [GPUI](https://www.gpui.rs), the UI framework from the Zed editor. It sends window messages to `sundown.exe`, which is the only process that writes the settings file.

More detail: [build notes and test log](app/README.md) · [design notes and benchmarks](docs/README.md)

## Build from source

You need the MSVC build tools and [rustup](https://rustup.rs). `sundown.exe` builds with Rust 1.88 or later. The window needs Rust 1.100.1, which rustup selects from `settings/rust-toolchain.toml`.

```powershell
git clone https://github.com/strix52/sundown
cd sundown\app
cargo build --release
cd ..\settings
cargo build --release
cd ..
powershell -ExecutionPolicy Bypass -File install.ps1
```

On the laptop above, a first build took 60 to 95 seconds for `sundown.exe` and 12 minutes for the settings window, most of it GPUI's dependencies.

| Folder | Content |
| --- | --- |
| [`app/`](app) | `sundown.exe`: playback, pause rules, tray icon |
| [`settings/`](settings) | `sundown-settings.exe`: the window |
| [`docs/`](docs/README.md) | Research, benchmarks and plans |
| [`trial/`](trial) | Measurement scripts and raw data |

## Limits

- Primary display only.
- No sound.
- No still images. Use the normal Windows wallpaper setting for those.
- Tested on one PC: Windows 11 build 26300, one 1920x1080 display, 100% and 125% scale.
- Resuming partway through a video uses about 90 MB more memory than playing from the start. That extra memory is freed the next time the decoder closes.
- Some Store apps show up in app rules as `applicationframehost.exe`, because Windows hosts them in that process.

Settings are in `%APPDATA%\Sundown\config.ini`, and the log is `wallpaper.log` in the same folder. Please attach it when you [open an issue](https://github.com/strix52/sundown/issues).

## Credits

The clips in the screenshots are from Pixabay, by Qika_Nugroho, MrBones03, tommyvideo and Iconikmg. They are not included in this repo.

## License

[MIT](LICENSE). The settings window contains GPUI and other open-source libraries, listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).
