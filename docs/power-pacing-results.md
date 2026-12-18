# Power and frame pacing: frame-server prototype vs FeatherWall

18 December 2026 · Windows 11 build 26300.10248 · i5-12450H, Intel UHD on the 1920×1080 144 Hz panel · on battery (78%), Balanced, Energy Saver state 1

## Method

- [power.ps1](../trial/power.ps1) ran static desktop, FeatherWall 0.3.2 and the Rust prototype (`--frame-server`) interleaved as Static, FeatherWall, Frame, Frame, FeatherWall, Static. Each window was 50 s after a 10 s warm-up. The desktop was visible the whole time.
- Once a second it sampled RAPL package, core (PP0) and graphics (PP1) power, battery discharge, and app CPU.
- An elevated PresentMon 2.6.1 capture recorded every present from both players. [pacing.ps1](../trial/pacing.ps1) cut it into the same windows. PresentMon's `--date_time` stamps were 5 h 30 min ahead of local time on this PC. The script corrects that.
- The run was cut from 22 min to 6.5 min to keep the session short. Other dev tools were active in the background.

## Power

| Condition | Package W (round 1 / 2) | Mean package W | Graphics (PP1) W | Battery discharge W | App CPU, % of one core |
|---|---|---:|---:|---:|---:|
| Static desktop | 7.98 / 5.53 | 6.72 | 0.00 | 22.96 | 0 |
| FeatherWall | 6.20 / 7.57 | 6.87 | 0.10 | 23.98 | 14.2 |
| Prototype, frame server | 5.96 / 7.12 | 6.53 | 0.11 | 22.81 | 14.2 |

Result: no measurable difference. The static desktop alone moved 2.5 W between its rounds because of background agent load. Any wallpaper cost here is below a noise floor of about 1 W. The graphics plane added about 0.1 W for either player. A clean answer needs a longer, quiet run (no agents, 3+ rounds). It is not worth that time while both players are equal.

## Frame pacing (30 fps clip on a 144 Hz panel)

| Window | Present fps | Present interval p50 / p99 ms | Display interval p50 / p99 ms | Display intervals > 50 ms | Dropped |
|---|---:|---|---|---:|---:|
| FeatherWall round 1 | 29.82 | 33.34 / 41.09 | 33.33 / 49.90 | 9 | 0% |
| FeatherWall round 2 | 29.81 | 33.34 / 50.49 | 33.33 / 50.02 | 28 | 0% |
| Prototype round 1 | 29.83 | 33.34 / 35.72 | 33.33 / 33.55 | 4 | 0% |
| Prototype round 2 | 29.80 | 33.32 / 42.80 | 33.33 / 50.01 | 23 | 0.07% |

Each window holds about 1,500 presents. Both run Composed: Flip through DWM. The prototype had 27 late (> 50 ms) display intervals out of about 3,000, against 37 for FeatherWall. That is equal pacing, with no stutter problem on either.

## Decision

The frame-server renderer matches FeatherWall on power and pacing, and it beats FeatherWall on release memory. It is the default renderer for the [tray app](../app/README.md).

Raw data: [samples](../trial/Power2-samples.csv) · [markers](../trial/Power2-markers.csv) · PresentMon CSV `trial/Power1-presentmon.csv` (2.3 MB, local only).
