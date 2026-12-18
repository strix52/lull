# Build trials and benchmark plan

## First trial

1. Start with the target PC on AC. Record the Windows build, driver versions, real display mode, refresh rate, DPI, power plan, and adapter driving each display. Close unrelated workloads and keep Komorebi and YASB in their normal state.
2. Check Windows Personalization for an actual, usable local video option. If present, add it to the comparison. Check the static wallpaper, game and battery baselines before running any engine.
3. Run FeatherWall and Lively one at a time. Use the same clip, scaling, silent mode and monitor. Close settings and disable unused widgets, browser wallpapers and startup integration. Run Wallpaper Engine if already available. Test Muivly next if the other apps miss the resource goals or the Rust fork looks viable.
4. Inspect the Windows shell and compose a solid test color at the proposed host position in a narrowly scoped prototype. Confirm icons, context menus, input and wallpaper restore. Verify the raised topology first. Use modern screen capture or direct observation. A GDI screenshot can read the old wallpaper surface on this topology.
5. Run WinRT MediaPlayer frame-server and Media Foundation Media Engine on the same host with the same clip. Measure decoded frames, presented frames, state transitions and graphics allocation. Try the simpler backend first. Add a hand-controlled Source Reader only for a measured gap.
6. Repeat recovery and power checks with the best baseline and the prototype. Use the results to decide keep, fork or build. Record versions, failing rows and raw traces. Leave unrun rows empty.

Use upstream portable builds when available and record exact versions and hashes. The snapshots inspected for the dossier were FeatherWall v0.3.2 and source at `3c86faa`, Lively's source at `bbffe03` with GitHub release v2.2.1.0, and Muivly source at `9c26f7b`. Source and published release can differ. [FeatherWall releases](https://github.com/RitvikDayal/featherwall/releases) · [Lively releases](https://github.com/lively-community/lively/releases) · [Muivly releases](https://github.com/heraklessii/Muivly/releases)

## Comparable measurements

Use a self-made short SDR H.264 1080p30 MP4 with no audio and clean loop points as the common baseline. Add 4K30 and 4K60 only to expose scaling and throughput costs. Include portrait, an awkward aspect ratio, variable-frame-rate and unsupported-media cases as tests. Declare bitrate, profile, keyframe interval and frame rate with each result.

Run at least three 60-second intervals per state after warm-up. Repeat with order reversed. Capture the same quiet Windows desktop before and after each block. For gaming, run a repeatable scene and compare frame-time percentiles with stock wallpaper, playback active and playback stopped. Treat a difference inside run-to-run noise as unresolved. Use a longer battery test with matching brightness and power plan if wallpaper energy can be separated from baseline variation.

| State | What must be verified during the full sample |
|---|---|
| Stock Windows picture | Same brightness, refresh, overlays and monitor arrangement. No wallpaper daemon running. |
| Tray idle | Engine running without a clip. Track process count, threads, wakeups, private bytes and working set. |
| One 1080p30 loop visible | Correct pixels and pace. Confirm actual hardware video decode and the GPU doing it. |
| Covered, warm pause | No new wallpaper decode or presents after settling. Check unrelated DWM activity separately. |
| Covered, released | Large renderer allocations fall. Check that the decoder really closes and repeated resumes do not grow memory. |
| Battery, locked, display-off and sleep | Verify policy and recovery. Check whether wallpaper activity wakes the discrete GPU or holds a power request. |
| Second monitor and hybrid GPUs | Active and covered displays behave independently. Measure the cost of presenting or decoding across adapters. |
| Game and normal workload | Compare frame times, GPU clocks, audio/power behavior and DWM overhead with baseline. |

Record download and installed size separately from RAM. Measure total private bytes, private working set and process count for the full tree. Report graphics dedicated and shared usage by adapter separately because counters can overlap system memory accounting. Report CPU as both core-equivalent and percentage of machine capacity. Use ETW via WPR/WPA or GPUView for scheduling and engine attribution. Use PresentMon where it sees the presentation path and correlate with application frame counters and DWM activity. Log GPU engine activity by adapter and engine, plus clock/power state when available. Avoid summing utilization percentages across unlike engines.

For each interval also record playlist state, clip dimensions, current monitor geometry, adapter LUID, selected decode path, decoded/presented/dropped frame counts and reason for pause. Refuse to count intervals where expected state changed during sampling. Start the sample without a terminal window covering the desktop. Use a DWM-backed capture or direct viewing for correctness. [PresentMon](https://github.com/GameTechDev/PresentMon) · [GPUView](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/using-gpuview) · [FeatherWall benchmark protocol](https://github.com/RitvikDayal/featherwall/blob/main/docs/benchmark.md)

## Proposed gates

These are design targets. The first comparable test can revise them.

| Check | Proposed pass condition |
|---|---|
| Desktop integrity | Desktop icons click, drag, rename and refresh. Marquee selection and desktop context menu work. Taskbar, Win+D, Win+Tab, Komorebi and YASB keep their usual behavior. |
| First frame and warm resume | First frame within 1.5 s of accepting a local 1080p30 clip on an attached desktop. Warm resume within 250 ms. Track cold resume separately with a 1 s initial target. |
| Loop | No black flash or stalls on the reference clip across at least 20 boundaries. Check cadence at the seam in the trace. Source clips can still have a visible editing seam. |
| Playing resources | Hardware decode on the appropriate adapter, no CPU frame readback, no discrete GPU wake on an integrated-driven display unless required. Start with a goal below 0.15 core-equivalent for app playback at 1080p30, then compare whole-system and DWM cost. |
| Hidden resources | Stop wallpaper decode and presents within 500 ms of stable coverage. Release decoder and large surfaces after about 20 s of continuous coverage. No continuous render timer after release. |
| Tray and shutdown | Initial idle target under 25 MiB private bytes before starting a media session. After release, report both private bytes and graphics memory and investigate retained media state. On exit, the ordinary Windows background returns. |
| Battery and game | Static by default on battery. No process-held sleep request attributable to the player. Covered game frame-time percentiles stay within measured baseline variation. |
| Reliability | No stuck desktop, persistent black rectangle, orphan process or ongoing memory growth in a 2 h soak. Run 100 pause/resume transitions and 30 wallpaper changes. Measure after returning to the same state. |

Prefer eliminating unused work in this order. First pause when no one can see the desktop. Then avoid waking the wrong GPU. Then reduce source resolution or frame rate. Finally optimize copies, surfaces and resume latency. A presentation FPS cap can reduce composition work while decoding the full source cadence. Verify decode counters or use a genuinely lower-frame-rate source to reduce decode work.

## Recovery cases to run

| Case | Expected result |
|---|---|
| Explorer restarts or swaps the desktop layer | Reacquire handles, restore the tray icon, attach once and resume only if policy allows. |
| Lock/unlock, display off/on, sleep/resume and RDP | Release or pause during the transition. Revalidate session, display, shell and device on return. |
| Windows theme, slideshow and virtual desktop switching | Windows change survives. Desktop access stays normal, and any live surface returns only where the shell can support it. |
| Resolution, DPI, monitor removal/reorder, primary swap, portrait, negative X/Y | Re-map monitor assignments and bounds. No off-screen windows, stale surfaces or wrong DPI. |
| Device loss and GPU routing | Drop the invalid device and recreate once resources settle. Repeated failures back off to the Windows wallpaper. |
| Fullscreen on one screen and focus moves to another | Covered monitor stays paused. Test borderless games, maximized windows, overlapping tiled windows, cloaked windows and taskbar overlays. |
| Bad media, read access revoked, long/Unicode paths and mapped drive unplugged | User sees a clear error. Current working wallpaper or stock Windows wallpaper stays visible. |
| Stop, forced process exit and uninstall | Desktop remains interactive. Compare the underlying wallpaper and theme before and after. Check an Explorer restart after forced exit. |
| Another wallpaper app is active | Keep one engine active during validation. Treat overlapping desktop hosts as unsupported until tested. |

Use Windows events for session, power and display changes. Use out-of-context WinEvent notifications as debounced hints for coverage and shell lifecycle. Hooks need a message loop and callbacks can reenter. Keep callbacks short and reconcile current state on one controller. Start coverage with maximized or fullscreen opaque windows per display. Add combined window coverage only if real tiled use leaves measurable idle work. Filter cloaked, minimized and shell windows. Use a low-rate reconciliation only where tests show missed events. A foreground-only rule is inadequate when a covered monitor loses focus. [SetWinEventHook](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook) · [Lively playback policy source](https://github.com/lively-community/lively/blob/bbffe033a85e5b4b6f65e127bd01efef72ffa703/src/Lively/Lively/Core/Suspend/Playback.cs)

## Build order if the trial justifies an app

1. **Host and restore.** Prove placement and recovery with a static color, one monitor and the existing shell. Make unexpected topology a normal fallback.
2. **Video and resources.** Play the supported reference file. Instrument the state changes. Measure active, paused and released modes. Choose the backend.
3. **Daily workflow.** Add the tray, file picker, persistence, scale choice, startup option and bounded diagnostics. Verify clean exit and rollback after failed apply.
4. **Release gate.** Run the recovery matrix on the target PC and a stable Windows 11 build. Package the Win32 app with checksums and document its measured support. Expand to a second display or ARM64 only after a real configuration needs it.
