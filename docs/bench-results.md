# FeatherWall and Lively on the test PC

18 December 2026 · Windows 11 Pro 26H2, build 26300.10248

## Recommendation

Use **FeatherWall as the behavior and rendering reference**. Keep Lively as the broader product and compatibility reference. For our first prototype, write a small independent Rust/Win32 host using Windows' native media and composition APIs. FeatherWall earns the first look because of measured playback cost and demonstrated attachment and pause on this machine. A fork is available if a native prototype cannot match its desktop behavior with a modest amount of code.

## Setup

- FeatherWall v0.3.2 portable x64 and Lively v2.2.1.0 standard x86 GitHub release. Downloads matched the published hashes.
- Intel i5-12450H, Intel UHD driving the single 1920×1080 display at 144 Hz and 125% scaling. RTX 3050 Laptop GPU also present. AC power. Komorebi and YASB running normally.
- Generated a 12-second 1920×1080 H.264 MP4 at 30 fps, 8-bit 4:2:0 and no audio. Used it in both apps with their settings windows closed and FeatherWall widgets off. Lively logged D3D11VA hardware decode for mpv. The FeatherWall process showed GPU Video Decode activity. Desktop Duplication captured successive frames from both.

| Visible playback | FeatherWall | Lively |
|---|---:|---:|
| Engine processes | 1 | 3 |
| App CPU, % of one logical core | 13.7% | 24.5% |
| Process private bytes, mean | 186.6 MiB | 534.2 MiB |
| App-attributed shared GPU usage, mean | 112.7 MiB | 363.6 MiB |
| Unpacked / installed application files | 26.9 MiB | 396.4 MiB |

These are process-tree measurements from short visible intervals. They exclude unavailable DWM CPU data, system energy, and decoder or compositor allocations charged elsewhere. GPU shared usage and process private bytes are separate counters and should not be added. The disk numbers omit already installed runtimes. Lively ran its core, watchdog and mpv, with no active settings UI in the sampled process list. See the [FeatherWall sample](../trial/FeatherWall3-visible.json) and [Lively sample](../trial/Lively3-visible.json).

FeatherWall completed two verified visible intervals with about 12–14% of one core and about 185–188 MiB private bytes. Lively completed two verified visible intervals with about 24% of one core and about 521–534 MiB private bytes. The initial Lively interval with no decode was rejected as a visible measurement. The first cover experiments were also rejected for game-pause comparisons because the focused WinForms window occupied only a small part of the display. This is enough to choose a reference for local video. It says little about high-resolution loops, multi-monitor use, game frame times, power, or other hardware.

## Pause and resume

| Fully covered | FeatherWall | Lively |
|---|---:|---:|
| Video Decode activity in app counters | 0% | 0% |
| App CPU, % of one logical core | 1.2% | 2.3% |
| Process private bytes, mean | 186.7 MiB | 516.6 MiB |

The native cover matched the desktop's full logical bounds. FeatherWall paused and resumed according to its log. Lively stopped decoding once the cover was flagged as a regular app window. Successive captures confirmed that the clip moved again after the cover closed. Its first full-screen cover used the Win32 tool-window style, which Lively excludes when evaluating coverage. That separate run continued decoding as its policy would predict. Both apps held their process memory during the sampled pause. [FeatherWall pause sample](../trial/FeatherWall3-covered.json) · [Lively pause sample](../trial/Lively4-covered.json) · [Lively window filter](https://github.com/lively-community/lively/blob/v2.2.1.0/src/Lively/Lively.Common/Helpers/WindowUtil.cs)

## What to carry forward

1. Keep the raised-desktop placement in an isolated Win32 module and test the same desktop integrity cases on this build. FeatherWall confirmed placement and logged a fallback from the `IDesktopWallpaper` COM path to SPI. Its logs show it snapshots per-desktop wallpaper settings. For ours, prove that we can leave Windows wallpaper settings untouched.
2. Benchmark the same MP4 with the smallest in-box renderer we can implement. Aim to beat FeatherWall's roughly 187 MiB visible private bytes, 14% of one core, and one resident process while retaining correct pause and resume. A smaller binary alone would not meet that bar.
3. Distinguish pause from release. FeatherWall stopped hardware decode under the native cover and resumed after it closed. The paused sample still used about 187 MiB private bytes and 113 MiB app-attributed shared graphics memory. Stop submitting work immediately and test releasing the expensive surfaces after a quiet period. Measure resume latency before making release the default.
4. Build a diagnostic that reports why an output is playing or paused, which window counted as coverage, which adapter does decode, and whether the decoder is warm or released. This trial needed that information to distinguish a small focused window from true coverage.
5. Keep Workshop and web playback out of the core trial. Add a renderer on demand only for a concrete wallpaper that local video cannot represent. [Content formats and scope](content-formats.md)

## Evidence files

The [comparison script](../trial/compare.ps1) measures the six- or four-sample windows, tracks foreground geometry and captures moving output. The [native cover helper](../trial/cover.ps1) creates a temporary opaque window. Benchmark files are local workspace scratch artifacts.

Both engines exited, the temporary Lively install and startup entry were removed, and Windows reported the same current desktop wallpaper that FeatherWall had saved on launch. FeatherWall's portable download and both trial profiles are in the local trial folder. Komorebi and YASB stayed running.
