# Design notes and benchmarks

Sundown was called Lull until 0.3.0. These notes record how it was chosen and measured. They were written during development, so some describe the earlier prototype, not the shipped app.

| Note | What it covers |
| --- | --- |
| [research.md](research.md) | Existing Windows live wallpaper apps, how Windows hosts a desktop window, and the proposed product |
| [bench-results.md](bench-results.md) | FeatherWall and Lively measured side by side |
| [stack-decision.md](stack-decision.md) | Rust vs C++ vs C#, and the Media Engine vs `MediaPlayer` frame-server trial |
| [prototype-results.md](prototype-results.md) | Prototype active, paused and released states against FeatherWall |
| [power-pacing-results.md](power-pacing-results.md) | Package power (RAPL) and PresentMon frame pacing on battery |
| [content-formats.md](content-formats.md) | What Wallpaper Engine Workshop items contain, and which ones a video player can use |
| [scene-web-procedural-research.md](scene-web-procedural-research.md) | Shader, Scene and Web wallpapers: cost and options |
| [plan-0.2.md](plan-0.2.md) | Planned fixes and features, and later options for web and Live2D |
| [plan-0.3.md](plan-0.3.md) | The settings window: why it is a separate program, and how it talks to Sundown |
| [validation.md](validation.md) | The original experiment plan and acceptance gates |

The PowerShell harness used for the measurements is in [`../trial`](../trial). The result JSON and CSV files next to it are the raw data the notes cite. Binaries, screenshots and PresentMon captures are not in the repo.
