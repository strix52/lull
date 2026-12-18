# Native Rust prototype versus FeatherWall

18 December 2026 · Windows 11 Pro 26H2 build 26300.10248

The [same-host renderer trial](stack-decision.md) follows up by testing WinRT MediaPlayer against this prototype's Media Engine renderer.

The independent Rust prototype placed its own window directly below Explorer's icon view. Desktop Duplication captured moving video on the real desktop. Both players stopped decoding under the same full-screen foreground window. After 20 seconds of coverage the prototype released its player and graphics allocations. It recreated the player when the cover closed and continued looping.

## Matched run

The display ran at 1920×1080, 144 Hz and 125% scaling on AC power. Both apps played the same 12-second SDR H.264 1080p30 MP4 with no audio. Komorebi and YASB ran normally. Settings and FeatherWall widgets were closed or disabled. Each phase used two or four samples. Coverage remained with the test window throughout the covered phases. The first FeatherWall capture where focus changed was discarded as a visible-playback result.

| State and measurement | FeatherWall 0.3.2 | Rust prototype |
|---|---:|---:|
| Visible, app CPU as % of one logical core | 12.7% | 26.9% |
| Visible, app private bytes | 187.8 MiB | 155.9 MiB |
| Visible, app-attributed shared GPU memory | 119.1 MiB | 203.1 MiB |
| Visible, busiest Video Decode engine | 6.2% | 5.9% |
| Short cover, app private bytes | 188.9 MiB | 159.0 MiB |
| Long cover, app CPU as % of one logical core | 0.4% | 0.0% measured |
| Long cover, app private bytes | 188.6 MiB | 26.4 MiB |
| Long cover, app-attributed shared GPU memory | 116.8 MiB | 0.0 MiB |
| Resumed, busiest Video Decode engine | 5.9% | 6.0% |

CPU is elapsed app CPU time divided by wall time. Memory and engine numbers are means of the samples. Shared GPU usage is separate from process private bytes and should not be added to it. Both players decoded on the same adapter LUID in the Windows GPU counters. DWM CPU readings include unrelated desktop work and are diagnostic only. These tests do not measure battery draw, frame pacing, or exact resume latency. The app process had a 245 KiB release executable and used the Windows media stack already installed on the PC.

The visible state is the tradeoff. The prototype's Media Engine path used about 32 MiB less process private memory, but about twice the CPU and 84 MiB more app-attributed shared GPU memory. The covered state is its strongest result. FeatherWall retains buffers for quick resume. The prototype releases them and leaves the small controller active. Its long-cover release reduced process private bytes by about 130 MiB compared with its own visible state. A released resume currently restarts the loop from the beginning.

A second prototype run with the same harness confirmed the direction and showed variance. Visible app CPU was 39.8% of one core, private bytes were 165.3 MiB, and shared GPU memory was 210.9 MiB. Long-cover private bytes were 5.6 MiB with zero shared GPU memory reported. Treat the two-run range as a screening result. More repetitions are needed to explain the active CPU spread and the difference in retained process allocations.

The next renderer decision is to keep the desktop host and release policy, then test WinRT MediaPlayer frame-server playback through the same host. FeatherWall's path establishes a lower active CPU baseline on this machine. Our Media Engine path establishes that the small independent host and decoder release are viable. Use the same clip, adapter and cover with both paths to isolate media and composition costs before adding a tray UI or extra formats.

## Evidence

- FeatherWall [visible](../trial/FeatherWallNativeB-visible.json), [warm pause](../trial/FeatherWallNativeB-covered.json), [long cover](../trial/FeatherWallNativeB-long-cover.json), [resumed](../trial/FeatherWallNativeB-resumed.json)
- Rust [visible](../trial/PrototypeNativeA-visible.json), [warm pause](../trial/PrototypeNativeA-covered.json), [long cover](../trial/PrototypeNativeA-long-cover.json), [resumed](../trial/PrototypeNativeA-resumed.json), [engine log](../trial/PrototypeNativeA-engine.log)
- Rust repeat [visible](../trial/PrototypeNativeB-visible.json), [long cover](../trial/PrototypeNativeB-long-cover.json), [engine log](../trial/PrototypeNativeB-engine.log)
- [Harness](../trial/compare.ps1) and [native cover](../trial/cover.ps1)
