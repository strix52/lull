# Plan for the next versions

22 December 2026. Status: everything down to "Later" is built as 0.2.0 and shipped as part of 0.3.0. The reboot check passed. Results are in [app/README.md](../app/README.md#tested). Web and Live2D are not started.

The ideas come from a review of [frame-rust](https://github.com/aliumutidiz/frame-rust) at commit `9cf70d3` (v2.4.0). No code is copied from it. Per-monitor support is out of scope: the target PC has one display.

## 0.1.2: fix the reboot failure

**Problem.** After a reboot, Explorer can paint the stock wallpaper over Lull. The log still says "Playing".

**Change.** `Desktop::attach()` sends the undocumented `0x052C` message to `Progman` before it creates the window. This is already written in `app/src/desktop.rs`.

**Check before release**

1. Build, run the tests and run clippy.
2. Reboot. Confirm on screen that the clip moves. Do not trust the log for this.
3. Restart Explorer and check again.
4. Exit Lull. Confirm that the stock wallpaper comes back.

**Known gap.** `is_alive()` checks the parent, z-order, visibility and bounds. It cannot see the stock wallpaper painted on top. If the fix does not hold, find a window-tree difference between the good and bad states and test for that.

## 0.2: keep the clip position

**Problem.** An Explorer restart, display change or lost graphics device drops the player, so the clip starts again at 0. The README lists this as a limit.

**Change**

1. `frame_server::Player`: add `position()`. It returns the live session position, or `resume_at` when the decoder is released.
2. `frame_server::Player::open()`: take a start position and store it in `resume_at` before the first `reopen()`. The existing seek and frame-hold code does the rest.
3. `App`: add `resume_at: Option<TimeSpan>`. Add one helper that saves the position and then drops `active`. Use it for `Tick`, `TaskbarCreated`, `DisplayChanged`, `DeviceLost` and a failed resume.
4. Clear the saved position when a new video is chosen, and after a successful open.

**Limits.** The Media Engine renderer still starts at 0. A resumed clip uses about 90 MB more until the next release (see the README). On a lost device the session may not return a position; then start at 0.

**Check.** Restart Explorer while playing, while paused and after the decoder is released. Change the resolution. Choose a new video right after an Explorer restart; it must start at 0.

## 0.2: matching still wallpaper

**Why.** Windows shows its own wallpaper before Lull starts and after it exits. A still from the clip makes that change less visible.

**Change.** Add a tray command, "Use this frame as Windows wallpaper". It runs only when clicked.

1. Copy the current frame to a separate texture. Do not read the swap chain: its contents are undefined after a flip-discard present.
2. Save it as a PNG in `%APPDATA%\Lull` through WIC. This needs the `Win32_Graphics_Imaging` feature of the `windows` crate.
3. Save the current wallpaper path and position in `config.ini`, once, before the first change.
4. Set the still through `IDesktopWallpaper`. Add "Restore my wallpaper" to undo it.

**Risks**

- It replaces a slideshow or Windows Spotlight. Detect those and refuse, or warn first.
- It hides a failed attach, because a frozen still looks like a paused clip. Ship it only after 0.1.2 is proven.
- When the decoder is released, there is no live frame to copy. Disable the command in that state, or keep a copy.

The lock screen is not included.

## App rules

**Why.** Coverage already pauses for full-screen apps. Rules only help when an app is in use but does not cover the desktop.

**Change.** Add `pause_apps=game.exe;editor.exe` to `config.ini`. Compare the names with the foreground window's exe, ignoring case, in the existing 250 ms poll. Add a separate `APP` pause reason.

**Trap.** `apply()` stops the poll when any reason other than `COVERED` is set. `APP` needs the same exception, or the clip never resumes.

"Keep running" and "mute" rules are not needed. Lull has no audio.

## Playlist

**Change.** Add a folder and an interval to `config.ini`, and "Next video" to the tray menu. Reuse `Player::replace()`, which keeps the last frame until the new clip presents.

**Traps**

- `Event::Video` clears a manual pause and saves the config. A timed change needs its own event that does neither.
- Do not change clips while paused or covered. Skip a file that fails, and stop after one full pass of failures.

## Tiled windows

Built: `covered()` now adds up the areas that all windows hide. Under a tiling window manager, tiles with small gaps count as covered, and the clip freezes in the gaps.

## GIF and still pictures: no

GIF has 256 colours and no hardware decoding, and `MediaPlayer` does not open it. The same clip as MP4 is smaller and looks better. Windows already shows still pictures at no running cost, so Lull would only add a process.

## Later: web and Live2D

Do not start these until there is a specific wallpaper that needs them. The background is in [scene-web-procedural-research.md](scene-web-procedural-research.md); this section adds what was found on 22 December 2026.

### Web

| Question | Finding |
| --- | --- |
| Needs Wallpaper Engine? | No. WebView2 runs local HTML. Workshop web items also expect Wallpaper Engine's JavaScript API, which we would have to imitate. |
| Memory | One [unrelated app with two web views](https://github.com/shm11C3/HardwareVisualizer/issues/1962) measured 173.7 MiB private working set for the whole process tree. `MemoryUsageTargetLevel=Low` took it to 64.6 MiB and `TrySuspend` to 36.6 MiB. A heavy wallpaper can use far more. |
| Pausing | [`TrySuspend`](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_3) needs the view to be invisible first, so the last frame would disappear. frame-rust instead pauses the page by script and asks for low memory. |
| Best fit for Lull | On pause, stop the page by script. On release, take a still, show it in our swap chain, then close the web view. The page restarts on resume. |
| Safety | Local folders only, through a virtual host name. Block navigation, downloads, pop-ups and permissions. |

Run it in a separate process, so that video users never load it.

### Live2D

| Question | Finding |
| --- | --- |
| Needs Wallpaper Engine? | No. It needs a `.model3.json` model. |
| Official SDK | A poor fit. A player that loads any model looks like an ["Expandable Application"](https://www.live2d.com/en/sdk/license/expandable/). Those need approval and a contract even for individuals, and a fully free app is not normally approved. |
| Open alternative | [`mocari`](https://github.com/Eatgrapes/Mocari) 0.4.3, MIT, pure Rust. frame-rust uses it with about 2,350 lines of its own `wgpu` renderer. The crate dates from June 2026. |
| Second alternative | [Purism Core](https://github.com/SakuraMotion/PurismCore), MIT, a replacement for the Cubism Core library. |
| Open risk | Both say they are independent. We did not check how they were made, and this is not legal advice. The [SDK agreement](https://www.live2d.com/eula/live2d-proprietary-software-license-agreement_en.html) forbids reverse engineering by people who accept it. Models have their own licences too. |
| Work for Lull | `mocari` does the model maths. We would write a D3D11 renderer with masks and blend modes, or add `wgpu` and lose the small binary. |

### Order

1. Web, if a real wallpaper needs it. It can also be used to try a Live2D page before any native work.
2. Live2D through `mocari`, after a throwaway test with one model.
3. Wallpaper Engine scenes: still no. They need its installed asset files and a very large renderer.
