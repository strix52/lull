# Plan for 0.3: a small window

22 December 2026. Status: released as 0.3.0. 0.2.0 was never released on its own, so this release contains both.

## The window

**Why.** The tray menu is enough to use Lull, but not to see it. It cannot show the clips, and rules and playlists are hard to find in submenus.

**What it does.** One screen: a preview, the state in words, choose or drop a video, pause, playlist, app rules, Energy Saver, Start with Windows, and the still wallpaper. Nothing that the tray menu does not already do.

**A separate program.** The window is `lull-settings.exe`, in its own crate (`settings/`). `lull.exe` runs all day, so it stays small and has no UI framework. The memory of the window exists only while it is open. Lull also works without this file: the tray menu keeps every command.

**GPUI.** The window uses [GPUI](https://www.gpui.rs) through GPUI Kit, the UI framework of the Zed editor. It draws on the GPU and has ready-made controls with light and dark themes. The cost is a bigger file, many dependencies and a newer Rust compiler than `app` needs. egui, Slint, Iced and Microsoft's `windows-reactor` were the other options. Because the window is a separate program, it can be replaced without a change to the wallpaper.

**How the two talk.** No sockets and no new files.

| Direction | Way |
| --- | --- |
| Window to Lull, commands | `WM_COMMAND` to the hidden `LullControl` window: the ids of the tray menu |
| Window to Lull, paths and names | `WM_COPYDATA` to the same window |
| Lull to window, state | The title of the hidden window, read twice a second |
| Lull to window, settings | `config.ini`. Only Lull writes it. |

## Fixes in the same version

- **Tiled windows.** 0.1.1 paused only when one window covered 95% of the work area. 0.2.0 adds the visible areas of all windows. Checked on screen with komorebi: 1, 2, 3 and 4 tiled windows all paused playback. No further change is needed.
- **Workspace switches.** For a moment between two workspaces, the desktop can be visible. That started a new decoder for a fraction of a second. A released decoder now opens again only after about 750 ms uncovered. A decoder that is still open resumes at once, as before.

## Next, in this order

1. Restart Explorer once while 0.3 runs, and leave a timed playlist on for an evening. Both have code but no live test.
2. Sign the exe files, or publish to winget. Either one makes the SmartScreen warning less of a problem.
3. Build releases on GitHub Actions. The window makes a cold build much longer.

## Later

- Web wallpapers and Live2D: see [plan-0.2.md](plan-0.2.md#later-web-and-live2d).
- Shader wallpapers.
- More than one display.
