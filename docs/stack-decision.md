# Windows wallpaper stack decision

## Choose the media path before the language

The first Rust prototype proved shell placement and renderer release. Its Media Engine backend used more active CPU than FeatherWall, a C# app built around WinRT MediaPlayer. Those trials changed both language and media backend. The next comparison keeps the Rust desktop host, rendering adapter, input clip, and pause policy fixed and swaps the renderer.

| Option | Fit for this app | Cost to account for |
|---|---|---|
| Rust with Win32 and WinRT | A compiled desktop process with direct access to Explorer window management, COM, Direct3D, and Windows media APIs. Ownership and drop help keep window, renderer, and callback lifetimes explicit. | Graphics and shell calls still cross unsafe boundaries. Complex COM or graphics work may need more interop code and diagnostics than C++. [Microsoft windows-rs](https://github.com/microsoft/windows-rs) |
| C++17 or C++20 with Win32 and C++/WinRT | A credible first choice for an independent Windows-only engine. Windows SDK headers and Microsoft DirectX and Media Foundation examples map directly to the code. C++/WinRT supplies projected WinRT types and RAII. | We have to enforce resource, thread and pointer safety at raw boundaries. A rewrite pays off if it substantially simplifies the Windows integration or enables a measured gain. [C++/WinRT](https://learn.microsoft.com/en-us/windows/apps/develop/cpp-winrt/intro-to-using-cpp-with-winrt) · [Media Engine sample](https://github.com/microsoft/media-foundation/tree/master/samples/MediaEngineDCompWin32Sample) |
| C# with .NET and C#/WinRT | Strong option for a settings-heavy Windows app. FeatherWall shows that managed code can front the same hardware decode and composition stack at a low active CPU cost. C# offers a straightforward path to settings and diagnostics UI. | The existing FeatherWall portable build depends on installed .NET. Self-contained or Native AOT changes deployment and requires checking compatibility with the chosen UI and interop libraries. [C#/WinRT](https://learn.microsoft.com/en-us/windows/apps/develop/platform/csharp-winrt/) · [Native AOT deployment](https://learn.microsoft.com/en-us/dotnet/core/deploying/native-aot/) |

I chose Rust because the planned resident app was a small native host with explicit resource lifetimes and a small distribution. Prior familiarity made implementation easier. It was secondary to those constraints. For this scope I would still choose Win32 and the in-box media stack. I would keep the Rust host while the experiments show that the bindings can express the required Windows behavior cleanly. If the scope grows into a full management and authoring UI, re-evaluate C#. If graphics interop becomes the dominant source of defects or code, build a small equivalent C++ path and compare the engineering cost before switching.

The frame-server experiment uses a WinRT MediaPlayer event and copies frames to a Direct3D-backed surface for DirectComposition. The application retains control of pause and release. This changes frame transfer and presentation as well as the player API, so it compares two complete renderer paths. It does not isolate one individual Windows call. [Frame server mode](https://learn.microsoft.com/en-us/uwp/api/windows.media.playback.mediaplayer.isvideoframeserverenabled) · [Frame transfer](https://learn.microsoft.com/en-us/uwp/api/windows.media.playback.mediaplayer.copyframetovideosurface)

## Local renderer comparison

Both paths ran from the same Rust binary and used the same raised-desktop host. The input was the same silent 1080p30 clip used in the FeatherWall trial. The PC ran on AC with one 1920×1080 display at 144 Hz and 125% scale. YASB and Komorebi remained running. The active app counters exclude unrelated processes. These are short samples on one PC. GPU engine utilization depends on scheduling and clock state and cannot establish battery draw by itself.

| Visible metric | Media Engine, fresh run | WinRT frame server, first run | FeatherWall, prior run |
|---|---:|---:|---:|
| App CPU, share of one logical core | 17.1% | 12.8% | 12.7% |
| Process private bytes | 162.6 MiB | 179.1 MiB | 187.8 MiB |
| Shared GPU memory attributed to the app | 209.3 MiB | 119.9 MiB | 119.1 MiB |
| Busiest app Video Decode engine | 8.9% | 14.9% | 6.2% |

The higher frame-server decode counter appeared on the same adapter LUID as the other paths. The CPU reduction and lower graphics allocation make frame-server the lead candidate for this PC. The decode counter is an open performance question. The useful next check is comparable power and presentation cadence with a longer workload. Switching host languages would answer a different question.

The frame-server repeat measured 11.9% of one logical core, 179.5 MiB private bytes, 119.6 MiB shared GPU memory, and 14.0% on the busiest decode engine. After release it held 5.9 MiB private bytes and zero shared GPU memory in all four samples. The repeated readings support the same direction. One intervening attempt was discarded when Windows invalidated a performance-counter sample. The harness now retains valid counters and records unavailable GPU memory as missing. [Repeat visible sample](../trial/PrototypeFrameC-visible.json) · [Repeat long cover](../trial/PrototypeFrameC-long-cover.json)

The first frame-server run stopped decode under full cover and recorded 6.5 MiB of process private bytes and zero shared GPU memory after release. The resumed capture showed a moving clip, and the resumed samples showed decode activity again. Release and resume worked with the same policy and host as Media Engine.

The raw samples and playback logs record the states used in the table. [Frame-server visible](../trial/PrototypeFrameA-visible.json) · [Long cover](../trial/PrototypeFrameA-long-cover.json) · [Resumed](../trial/PrototypeFrameA-resumed.json) · [Log](../trial/PrototypeFrameA-engine.log) · [Media Engine visible](../trial/PrototypeEngineC-visible.json) · [FeatherWall visible](../trial/FeatherWallNativeB-visible.json)
