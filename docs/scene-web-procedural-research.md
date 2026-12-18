# Scene, Web, and Procedural Wallpapers: Research and Fit

Status: 2026-12-18. Read-only research for the native Rust live-wallpaper app in [`app/`](../app/README.md).

Our current app is a 309 KB Rust binary using only `windows` and `windows-core`. It decodes video through WinRT `MediaPlayer` in frame-server mode, copies frames into a D3D11 DXGI swap chain, and presents them through DirectComposition. On an Intel UHD 1080p30 workload, the graphics plane adds about 0.11 W ([`power-pacing-results.md`](power-pacing-results.md)). This report evaluates Wallpaper Engine formats, open-source wallpaper apps, procedural shader techniques, and three candidate additions for our app.

---

## 1. Wallpaper Engine Wallpaper Types

Wallpaper Engine supports four wallpaper types ([Store page](https://store.steampowered.com/app/431960/Wallpaper_Engine/), [Designer docs](https://docs.wallpaperengine.io/en/)).

| Type | What ships | Runtime | Typical use |
| --- | --- | --- | --- |
| **Video** | Pre-rendered `.mp4` (or `.webm`) clip | GPU hardware video decoder | Loops, anime clips, filmed scenery |
| **Scene** | Packed `scene.pkg` + `project.json` | Custom 2D/3D engine (DX11 on Windows, OpenGL on Android) | Layered art with particles, shaders, parallax, audio reaction |
| **Web** | Local HTML, CSS, JS, assets + `project.json` | Chromium Embedded Framework (CEF) | Clocks, dashboards, WebGL/Three.js, interactive widgets |
| **Application** | Standalone compiled `.exe` | Direct OS process hosted behind desktop icons | Full Unity/Godot/Unreal scenes and mini-games |

### What a Scene wallpaper is

A Scene wallpaper is a real-time 2D or 3D project built in the Wallpaper Engine Editor ([Scene overview](https://docs.wallpaperengine.io/en/scene/overview.html)). When published to the Steam Workshop, the editor packs its runtime files into `scene.pkg` alongside `project.json` ([Editing downloaded wallpapers](https://help.wallpaperengine.io/en/functionality/editingwallpapers.html)). The package contains `scene.json` (the scene graph), compiled `.tex` textures, shaders, particle configs, and scripts. It omits editor-only project data.

Core Scene subsystems:

- **Layers:** Image layers, text layers, sound layers, particle layers, and 3D models arranged in a hierarchy with blend modes and masks ([Scene overview](https://docs.wallpaperengine.io/en/scene/overview.html)).
- **Effects and shaders:** Built-in and custom effect shaders run on layers. Authors write shaders in a custom GLSL-like dialect (`texSample2D`, `CAST2`/`CAST3`/`CAST4`, old `attribute`/`varying`/`gl_FragColor` syntax, and a custom preprocessor). Wallpaper Engine translates them to HLSL Shader Model 5.0 and compiles them with FXC on Windows ([Shader overview](https://docs.wallpaperengine.io/en/scene/shader/overview.html), [Shader syntax](https://docs.wallpaperengine.io/en/scene/shader/syntax.html)).
- **Particle systems:** Component-based sprites with General settings, Renderers, Emitters, Initializers, Operators, optional Child Particle Systems, and Control Points that can track the mouse cursor or react to audio ([Particle systems](https://docs.wallpaperengine.io/en/scene/particles/introduction.html)).
- **Puppet Warp:** 2D character rigging that cuts an image into a mesh, binds bones and weights, and drives motion with timelines, inverse kinematics, bone physics, and blendshapes ([Puppet Warp](https://docs.wallpaperengine.io/en/scene/puppet-warp/introduction.html)).
- **Mouse parallax and depth:** Layers shift with cursor position based on depth settings or a depth map ([Scene overview](https://docs.wallpaperengine.io/en/scene/overview.html)).
- **Audio reactivity and media info:** Layers, particles, and scripts can bind to system audio spectrum data and current media playback metadata.
- **SceneScript:** An ECMAScript-based JavaScript runtime attached to layer properties ([SceneScript intro](https://docs.wallpaperengine.io/en/scene/scenescript/introduction.html)). It has no DOM, no HTML/CSS, no internet access, and no filesystem access. It receives only cursor position and left-click input.

### What a Web wallpaper is

A Web wallpaper is a local web page running inside Wallpaper Engine's bundled CEF browser behind the desktop icons ([Web environment](https://docs.wallpaperengine.io/en/web/first/environment.html)).

- **Sandboxed environment:** Only files inside the project folder (plus user-selected File/Directory properties) can load via `file:///`. Symlinks, iframes, `window.open()`, URL/hash navigation, popups, downloads, and microphone/camera access are blocked. Keyboard events, right/middle clicks, and mouse wheel events do not fire.
- **Property API:** Pages define `window.wallpaperPropertyListener` with `applyUserProperties(properties)` for custom sliders/colors/toggles, `applyGeneralProperties(properties)` for app settings such as the user's `fps` limit, and `setPaused(isPaused)` for pause/resume hooks ([FPS limiter](https://docs.wallpaperengine.io/en/web/performance/fps.html)).
- **Audio API:** Pages call `window.wallpaperRegisterAudioListener(callback)` once to receive a 128-element stereo frequency array (64 left, 64 right) ([Audio visualizer](https://docs.wallpaperengine.io/en/web/audio/visualizer.html)).
- **Resolution scaling:** `window.devicePixelRatio` is normally `1`. In **High Performance** texture mode, Wallpaper Engine sets `devicePixelRatio` to `2` so CSS-sized canvases render at half resolution and upscale ([Web environment](https://docs.wallpaperengine.io/en/web/first/environment.html)).
- **FPS limiting:** Wallpaper Engine does not throttle `requestAnimationFrame` automatically. Web wallpapers must read `properties.fps` and skip frames themselves ([FPS limiter](https://docs.wallpaperengine.io/en/web/performance/fps.html)).

### Advantages and costs: Scene and Web vs. Video

| Dimension | Video | Scene | Web |
| --- | --- | --- | --- |
| **File size** | Large (tens to hundreds of MB for 4K loops) | Small to medium (KB to tens of MB of compressed textures) | Very small (KB to a few MB) |
| **Resolution / aspect ratio** | Fixed; upscaling softens, cropping loses edges | Scales cleanly across 16:9, 21:9, 4K (vector/particles/3D) | Adapts to any resolution and aspect ratio via CSS/JS |
| **Loop seam** | Needs careful seamless edit | Infinite procedural/particle motion, no seam | Infinite procedural/JS motion, no seam |
| **Interactivity** | None | Mouse parallax, clicks, audio, time of day, user properties | Full HTML/CSS/JS, mouse, audio, live web APIs |
| **GPU / CPU cost** | Very low and predictable on hardware video decode (~0.1 W PP1 in our test) | Highly variable: light 2D scenes are cheap; heavy particles/3D/bloom wake 3D GPU clocks | High baseline (Chromium processes); WebGL/Canvas can rival heavy 3D scenes |
| **RAM / VRAM cost** | Moderate (decoder buffers + swap chain) | Wallpaper Engine recommends <=300 MB VRAM (<=500 MB max) ([Texture optimization](https://docs.wallpaperengine.io/en/scene/performance/texture.html)) | High baseline (multi-process Chromium; often 80–200+ MB RAM) |

**Important measurement note:** Windows Task Manager GPU percentage ignores GPU clock speed. Wallpaper Engine's own documentation shows a card reporting "24% GPU" while idling at 202.5 MHz — only 2.6% of its 1823 MHz max clock ([High GPU usage misconception](https://help.wallpaperengine.io/en/performance/gpu.html)). Exact watt and RAM numbers for Scene and Web wallpapers vary widely by author and hardware; published controlled watt comparisons across all three types are scarce (**uncertain**).

---

## 2. Open-Source Projects: What They Render

| Project | Platform / Stack | Video | Web | Shaders / Scenes | Customization / API |
| --- | --- | --- | --- | --- | --- |
| [**Lively Wallpaper**](https://github.com/lively-community/lively) (GPL-3.0) | Windows · C# / WinUI 3, multi-process workers | `mpv` (default), `libVLC` (beta), `VLC`, `WMF` | `WebView2` (default), `CefSharp` plugin | WebGL / Shadertoy URLs inside web player; Unity/Godot apps | `LivelyProperties.json` + `livelyPropertyListener(name, val)`, system/audio APIs |
| [**FeatherWall**](https://github.com/RitvikDayal/featherwall) (MIT) | Windows · C# / .NET 10, single process | WinRT `MediaPlayer` frame-server -> D3D11 + DirectComposition | No (explicitly no browser engine) | No custom shaders; native D2D/GDI+ overlay widgets (clock, battery halo, record) | Built-in widget styles and tray/WinForms settings |
| [**linux-wallpaperengine**](https://github.com/Almamu/linux-wallpaperengine) (GPL-3.0) | Linux (X11/Wayland) · C++ / OpenGL 3.3 | `libmpv` (`--hwdec auto`) | No | Reimplements WE 2D/3D scenes, effects, basic particles, PulseAudio/FFTW3 audio | `--list-properties` / `--set-property` for WE `project.json` properties |
| [**Hidamari**](https://github.com/jeffshee/hidamari) (GPL-3.0) | Linux · Python | VLC (`yt-dlp` for stream URLs) | Webpage mode (WebKit) | WebGL via webpage mode | Basic tray/GUI settings |
| [**mpvpaper**](https://github.com/GhostNaN/mpvpaper) (GPL-3.0) | Wayland (`wlr-layer-shell`) · C | `libmpv` | No | Only mpv's own video shaders | mpv CLI flags + IPC socket |
| [**glpaper**](https://hg.sr.ht/~scoopta/glpaper) / [**ShaderBG**](https://github.com/hbatagelo/shaderbg) (GPL-3.0) | Wayland (`wlr-layer-shell`) · C (`glpaper`), Rust (`ShaderBG`) | No | No | Native GLSL fragment shaders; ShaderBG adds Shadertoy JSON import, hot-reload, render scale | TOML presets (ShaderBG) |
| [**KDE Shader Wallpaper**](https://github.com/y4my4my4m/kde-shader-wallpaper) (GPL-3.0) | KDE Plasma 6 · C++ / QML / OpenGL | No | No | 270+ GLSL shaders, Shadertoy import, multi-pass buffers A–D, PipeWire audio, window-reactive | Preset system + Plasma config UI + live GPU/power monitor |
| [**ShaderPaper**](https://github.com/WerWolv/ShaderPaper) / [**win-shader-wallpaper**](https://github.com/elizabwth/win-shader-wallpaper) | Windows · C#/C++ (`ShaderPaper`), Python (`win-shader-wallpaper`) | No | No | Shadertoy-style GLSL shaders (OpenGL) | Minimal; both are small, older repos |

### Closer look at key projects

- **Lively Wallpaper:** Isolates each wallpaper in a companion player process (`mpv`, `WebView2`, etc.) managed by a core daemon over gRPC ([Video Guide](https://github.com/rocksdanister/lively/wiki/Video-Guide), [Web Player](https://github.com/rocksdanister/lively/wiki/Web-Player)). Shaders are not a native D3D11 backend; Lively runs Shadertoy URLs and WebGL shaders inside WebView2/CefSharp. Its **Customise** menu reads `LivelyProperties.json` (sliders, colors, dropdowns, folder dropdowns, textboxes, buttons) and calls `livelyPropertyListener(name, val)` in JS — or sends commands to `mpv` for video filters ([Interaction Guide](https://github.com/rocksdanister/lively/wiki/Web-Guide-IV-:-Interaction)).
- **FeatherWall:** Stays strictly native: one process, raw Win32, D3D11, DirectComposition, and WinRT `MediaPlayer` ([Architecture](https://github.com/RitvikDayal/featherwall/blob/main/docs/architecture.md)). Its extra visual richness comes from DirectComposition overlay visuals (clock, battery halo, spinning album-art record at 15 fps) rather than a browser or scene engine.
- **linux-wallpaperengine (Almamu):** The most mature open-source reimplementation of Wallpaper Engine's scene format, with ~640+ commits in C++ and OpenGL 3.3 ([Repo](https://github.com/Almamu/linux-wallpaperengine)). It still requires the user to own and install Steam's Wallpaper Engine to supply the proprietary `assets` folder (built-in shaders and textures). It renders many 2D scenes, basic effects, parallax, and audio visualizers, but still struggles with:
  - **Puppet Warp:** Open issues with misplaced or broken rigged body parts ([#420](https://github.com/Almamu/linux-wallpaperengine/issues/420), [#509](https://github.com/Almamu/linux-wallpaperengine/issues/509)).
  - **SceneScript:** Uses QuickJS, but built-in modules (`WEColor`, `WEMath`, `WEVector`) and full API coverage remain incomplete ([#546](https://github.com/Almamu/linux-wallpaperengine/issues/546)).
  - **Complex particles & lighting:** Advanced particle operators and newer shader `#require` blocks (e.g., `LightingV1`) can fail.
  - **Web wallpapers:** Not supported in the core OpenGL engine.
- **macOS note ([NOOB-3301/LiveWallpaper](https://github.com/NOOB-3301/LiveWallpaper/)):** Worth noting for its power-saving design: a Rust + Metal renderer that supports FPS caps, render scale, skipping repeated frames, and sleeping when nothing moves.

---

## 3. Procedural and Shader Wallpapers: Good Engineering Practices

Good procedural shader wallpaper implementations treat the desktop as a background battery consumer, not a 3D game.

| Technique | Why it matters | How to implement cleanly |
| --- | --- | --- |
| **Reduced render resolution + upscale** | Fragment shader cost scales with pixel count. Rendering at 50% scale (e.g., 960×540 on 1080p) cuts ALU and bandwidth by 4×. | Render to a smaller offscreen texture (or smaller swap chain) and let DirectComposition's bilinear filter upscale it. Soft abstract/gradient shaders look nearly identical. |
| **Frame-rate cap** | Uncapped 144 Hz rendering keeps GPU clocks elevated and wastes battery. | Drive presents from a 15–30 fps timer (or waitable swap chain + timer). Skip frames if behind; never queue a backlog. |
| **Pause when covered or idle** | Zero work when the user cannot see the desktop. | Reuse our existing coverage, lock, display-off, and Energy Saver pause policy. Stop the render timer completely while paused. |
| **Shadertoy-compatible uniforms** | Lets authors port or adapt thousands of existing shaders with minimal friction. | Expose a constant buffer with `iResolution` (`float3`), `iTime` (`float`), `iTimeDelta` (`float`), `iFrame` (`int`), `iMouse` (`float4`), `iDate` (`float4`: year, month, day, seconds), plus optional `iChannel0..3` textures. |
| **Time-of-day uniforms** | Enables subtle slow-moving daylight/sunset/night wallpapers that barely need 1–5 fps. | Pass normalized local time of day (`0.0..1.0`) or use `iDate.w` (seconds since midnight). |
| **Hot-reload** | Essential for authoring and tweaking shaders live. | Watch the `.hlsl` / `.glsl` file (`ReadDirectoryChangesW`). Recompile in memory; on error, log the compiler diagnostic and keep the last valid pixel shader active. |
| **Dithering to prevent banding** | Smooth dark gradients on 8-bit `B8G8R8A8_UNORM` surfaces show visible color bands. | Add cheap triangular or Interleaved Gradient Noise (IGN) dithering (`±0.5 / 255.0`) at the end of the pixel shader, or use a 10-bit/16-bit surface if HDR/wide-gamut is ever needed. |
| **Seamless motion & float precision** | Passing raw elapsed seconds in `float32` loses precision after hours or days, causing jittery noise. | Use periodic math (phase angles wrapped to `[0, 2π)` or `fmod(t, period)`) and pass wrapped phase uniforms or reset cleanly on long pauses. |

### Avoiding GPU wakefulness and power drain

- **Why shaders differ from video:** Hardware video decode runs on the GPU's dedicated fixed-function media engine, leaving the 3D execution units mostly idle (about 0.11 W PP1 on our Intel UHD test PC). A pixel shader runs on the 3D shader array. If the shader is heavy (deep raymarching, many noise octaves) or runs at 60–144 fps, it prevents the iGPU from entering deep sleep (RC6) and pushes clocks up.
- **How to keep shader power low:** Cap at 20–30 fps (or 1–5 fps for slow ambient gradients), render at 0.5×–0.75× scale, replace expensive procedural noise with a small precomputed noise texture, and stop presenting entirely when the desktop is covered.
- **Measured power numbers (shader vs. video on laptops/iGPUs):** Public, controlled RAPL/watt benchmarks directly comparing a native D3D11/Metal pixel shader against hardware-decoded video on laptop iGPUs are scarce (**uncertain**). Lively's performance docs note that video decode has a fixed, predictable hardware cost, while procedural/web shaders vary from near-zero (simple 2D gradient) to heavy 3D load (complex raymarching) ([Lively Performance](https://github.com/lively-community/lively/wiki/Performance/6a59732a69d0a8121984890e172872fae5c2abd2)). We should measure our own simple HLSL shader against our 0.11 W video baseline with `trial/power.ps1` once prototyped.

---

## 4. Options for Our App (`app/`)

Our baseline (`app/`) is 309 KB, single-process, zero UI frameworks, with D3D11 + DXGI flip-model swap chain + DirectComposition already wired in [`src/frame_server.rs`](../app/src/frame_server.rs).

| Option | Rough complexity | Binary bloat | RAM overhead (active / idle) | Legal & security risk |
| --- | --- | --- | --- | --- |
| **(a) D3D11 pixel-shader mode (HLSL)** | Low (~250–400 LOC) | ~20–50 KB (uses OS `d3dcompiler_47.dll`; zero new crates) | Very low (~15–30 MB active; near zero when released) | Very low; user-supplied local shader files, no network, no OS APIs |
| **(a+) Optional Shadertoy GLSL -> HLSL (`naga`)** | Medium (~200 LOC + Shadertoy shim) | Moderate (~1–2 MB stripped, **uncertain** exact size) | Negligible beyond (a) | Low (MIT/Apache-2.0 `naga` crate; respect individual Shadertoy shader licenses) |
| **(b) Web mode via WebView2** | Medium (~500–800 LOC + sandbox + suspension) | ~150–250 KB loader + `webview2-com` crate (runtime shared with OS Edge) | High: 5+ `msedgewebview2.exe` processes; typically ~80–150+ MB active (**uncertain** exact idle after `TrySuspend`) | Medium: untrusted JS/HTML; must block popups, downloads, permissions, iframes, and arbitrary `file:///` |
| **(c) Subset of WE Scene format** | Very high (5,000–20,000+ LOC for a usable subset) | High (LZ4, JSON, texture/mesh decoders, shader translator, QuickJS/V8) | Medium–high (50–300+ MB VRAM/RAM depending on scene textures) | High: Workshop assets are copyrighted; WE's built-in `assets` folder cannot be bundled; WE EULA/Workshop Addendum is for WE, not third-party Windows players |

### Detailed breakdown

#### (a) D3D11 pixel-shader mode
- **How it fits:** Reuse the existing `FrameSink` (D3D11 device, `IDXGISwapChain1`, DirectComposition visual with linear scaling). A fullscreen triangle (`SV_VertexID`, no vertex buffer) runs a user pixel shader into the backbuffer (or a half-res render target).
- **Compilation:** Windows 10 and 11 ship `d3dcompiler_47.dll` in-box. Calling `D3DCompile` via the `windows` crate (`Win32_Graphics_Direct3D_Fxc`) compiles HLSL at runtime with zero external dependencies.
- **Shadertoy GLSL translation:** Rust's [`naga`](https://crates.io/crates/naga) crate (`glsl-in` + `hlsl-out`) translates GLSL to HLSL SM 5.0+. Caveat: `naga`'s `glsl-in` targets GLSL 440+ with Vulkan semantics, not Shadertoy's WebGL/GLSL ES 1.0–3.0 wrapper (`mainImage(out vec4, in vec2)`). Supporting raw Shadertoy shaders requires a small preprocessor shim that wraps `mainImage`, injects uniform blocks, and maps `texture()` calls.

#### (b) Web mode via WebView2
- **Process and RAM model:** Microsoft's docs confirm that every WebView2 environment spawns a process group: one browser process, a GPU process, one or more renderer processes, and helper/network/audio services ([Process model](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/process-model), [Performance best practices](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/performance)). Developers report 5+ external `msedgewebview2.exe` processes on first creation, and base helper processes stay alive until the controller/environment is torn down ([WebView2Feedback #799](https://github.com/MicrosoftEdge/WebView2Feedback/issues/799)).
- **Suspension:** `ICoreWebView2_3::TrySuspend` pauses scripts and timers and lets Windows reclaim renderer memory, and `MemoryUsageTargetLevel = Low` hints cache trimming ([WebView2Feedback / docs](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_3?view=webview2-1.0.2470.35)). To truly hit zero overhead when paused for 20 s (matching our video release policy), we would need to close the WebView2 controller and recreate it on resume.
- **Security:** Start with local folders only, a dedicated user-data profile, muted audio by default, and disabled dialogs, downloads, permissions, and external navigation (as already noted in [`content-formats.md`](content-formats.md)).

#### (c) Subset of Wallpaper Engine Scene format
- **Engineering scope:** Even a "basic" subset needs `.pkg` unpacking, `.tex` decoding (DXT/BC + LZ4), `scene.json` parsing, WE's custom GLSL-to-HLSL preprocessor/translator, multi-pass render targets, particle simulation, and eventually puppet warp and SceneScript (QuickJS/V8). `linux-wallpaperengine` proves this is a multi-year engine project that still breaks on many Workshop items.
- **Legal issues:**
  1. **Workshop content copyright:** Almost all Workshop scene assets (artwork, music, models) are copyrighted by their creators. Users cannot legally redistribute them, and an app should never download Workshop items without Steam authorization.
  2. **Wallpaper Engine assets & EULA:** Scene wallpapers depend on Wallpaper Engine's own `assets` directory (stock effects, particle shaders, fonts). You cannot bundle those files. Furthermore, the [Wallpaper Engine Workshop Addendum](https://store.steampowered.com/workshopeula/431960/?eulaLang=) grants rights for Wallpaper Engine and its mobile export, not for competing Windows players. Even if a user owns Wallpaper Engine on Steam, building a Windows reimplementation invites maintenance and EULA friction.

---

## 5. Recommendation

**Build (a) native D3D11 HLSL pixel-shader mode first.**

1. **Matches the app's identity:** It keeps our single-process, ~350 KB, zero-browser-engine footprint and reuses the D3D11 + DirectComposition pipeline we already wrote and tested.
2. **High value per line of code:** A few hundred lines of Rust give us resolution-independent, seamless, zero-file-size, time-of-day and mouse-reactive procedural wallpapers with hot-reload, render scaling, 30 fps pacing, and dithering.
3. **Defer `naga` GLSL translation until needed:** Start with native HLSL (using Shadertoy-style constant-buffer names like `iTime`, `iResolution`, `iMouse`, `iDate`). Add `naga` behind an optional Cargo feature only if we find ourselves wanting to paste Shadertoy GLSL directly without porting.
4. **Keep (b) WebView2 opt-in and deferred:** Only add it if a concrete HTML/CSS/JS wallpaper cannot be expressed as a video or shader, and lazy-load it so video/shader users never pay the ~100 MB Chromium process tax.
5. **Skip (c) Wallpaper Engine Scene support:** It turns a 300 KB utility into a multi-year game-engine clone with persistent compatibility bugs and legal/asset-licensing baggage.
