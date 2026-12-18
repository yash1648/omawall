# Measurements
Host: Omarchy, 1920×1080 eDP-1 at 144 Hz, XRGB8888 sRGB. Mesa 26.3.1 Renoir. Direct `vainfo --display drm --device /dev/dri/renderD129` confirmed H.264, HEVC Main/Main10, VP9 profiles 0/2 decode, not AV1. Capability is not playback verification.

## 2026-12-18 — private Sway Wayland session

Real AMD device, headless 1920×1080@144 output, release with `procedural`, synthetic three-second looping H.264 testsrc2, 1 s warmup then 5 s sample. Not a measurement of the live Hyprland desktop or panel. The 4K source is decoded at 3840×2160 and displayed at 1080p. No source quality reduction. Raw [samples](docs/measurements/wayland.txt) and [soak](docs/measurements/soak.txt).

CPU = process user + system tick deltas divided by elapsed wall time and ticks/sec; 100% means one logical core. Memory in KiB. PSS apportions shared mappings. GPU columns are AMD per-client DRM engine busy-time deltas, not total device utilization. VRAM is driver fdinfo accounting, not total buffer size or dedicated memory on this UMA GPU. Watts are a device-wide hwmon reading, **not** incremental application power.

| Workload | CPU % | RSS | PSS | VRAM | decode % | gfx % | W |
|---|---:|---:|---:|---:|---:|---:|---:|
| Idle | 0.00 | 30492 | 8759 | — | — | — | 10 |
| PNG | 0.00 | 96228 | 30991 | 2084 | 0 | 0 | 19 |
| 1080p30 VA | 3.20 | 113516 | 42451 | 2144 | 10.48 | 1.72 | 20 |
| 1080p60 VA | 6.80 | 113556 | 45712 | 2144 | 19.65 | 3.45 | 10 |
| 1080p120 VA | 10.60 | 112976 | 42273 | 2140 | 30.04 | 6.72 | 19 |
| 4K30 VA | 4.40 | 118972 | 51208 | 15404 | 33.41 | 2.50 | 10 |
| Paused | 0.00 | 113044 | 45302 | 17628 | 0 | 0 | 10 |
| DPMS off | 0.00 | 113044 | 45274 | 17628 | 0 | 0 | 10 |
| Ultra Saver, 30→15 | 2.20 | 113184 | 45406 | 17628 | 10.22 | 0.97 | 10 |
| 1080p30 software | 30.80 | 154344 | 86403 | 16752 | 0 | 2.48 | 24 |
| Two 1080p30 VA | 6.20 | 128776 | 59959 | 20096 | 21.03 | 3.64 | 33 |

The single daemon ran these scenarios sequentially, so caches, retained driver allocations and system load affect comparisons. `heap RSS` is resident `[heap]` mapping only, not live allocations. Context switches across threads were zero in the idle, static, paused and DPMS windows. 1080p30 VA recorded 787 voluntary and 3 involuntary switches in 5 s. Switches are not a wakeup counter. Hardware decode costs less CPU than software here, but **missed** the 2% CPU and 50 MiB RSS goals. Idle RSS also missed 15 MiB. The shared-library footprint exists even before EGL initialization; the largest increase occurs when Mesa/EGL and textures initialize. Video adds codec buffers, export/import and driver dispatch per frame. Cost attribution beyond these observations requires a profiler.

Quality: no profile skips, no render starts over 8 ms late and no `wp_presentation` discards reported in these short single-output VA tests. Frame counters bracketed the samples rather than being atomically captured with CPU ticks. 1080p30/60/120 counts advanced 150/300/602; 4K30 advanced 150. Mean submission time was 488/509/382/559 µs respectively, excluding decode, not GPU completion. Tests cannot establish absence of physical tearing or occasional stutter. DPMS stopped the counter and wake resumed it. Ultra Saver omits presentations by explicit request, not interdependent decode work.

Separate three-minute run before presentation telemetry: six 30 s intervals, 2.97–3.23% CPU, stable RSS 113824 KiB, `[heap]` 20512 KiB and 19 FDs at all six endpoints. Startup command returned in 82 ms once, not time to first displayed frame. No growth detected in this interval; not a leak proof. The daemon's open DRM descriptors pointed to renderD129. NVIDIA runtime status was already active before sampling and stayed active: no evidence of Omawall opening that GPU, but no suspended-to-active experiment.

### Verification scope

* Captured a static 1920×1080 PNG via grim and compared to source: normalized RMSE 0. Relative to mpv 0.42.0's offline `--vo=image --vo-image-format=png --frames=1` output, a 24 FPS BT.709 SMPTE HD bars H.264 capture had normalized RMSE **0.00942093**. Different conversion and sampling paths; not an identical physical display comparison. Not lossless. A 10-bit sample exercised P010 on the SDR path. No HDR claim.
* HEVC MKV and VP9 WebM at 640×360/24 used VA-API, AV1 WebM used software; each reached 49 submissions in the two-second smoke run. Two-frame GIF/WebP animations each reached 21. The preset waves shader also rendered. Animated and video loops ran across EOF.
* Fullscreen test uses a real Sway surface and simulated Hyprland socket events. Nested Hyprland could not start on this Sway version (`xdg_wm_base` v6 requested, v5 offered). The real Hyprland `doctor` confirmed a layer-shell output and `omarchy-background`. No live takeover, real fullscreen, battery transition, suspend, display colorimeter, 8K or multi-hour validation. `mpvpaper`, `swww`, and `hyprpaper` were absent; no comparative ranking. No `perf`, heaptrack, Valgrind or powertop data.
* Compiler experiment, identical 1080p30 VA stream for 10 s each: standard release 3776312 bytes, 3.10% CPU, 114552 KiB RSS; fat LTO, one codegen unit, abort and strip 2139792 bytes, 3.30%, 114328 KiB. Both submitted 300 frames during the interval. Not statistically significant. Kept default release with unwinding for cleanup.

### Reproduce

Requires Sway, swaymsg, Mesa, FFmpeg CLI for **fixture generation only**, a verified AMD node and no root. The script creates its own private display and retains results in `target/bench.*`.

```sh
cargo build --release --locked --all-features
AMD_NODE=/dev/dri/renderD129 SECONDS_PER_CASE=5 SOAK_SECONDS=15 bash benches/wayland.sh
# For extended observation increase SOAK_SECONDS, or repeat on an existing daemon:
for i in {1..6}; do target/release/omawall benchmark 30; done
```
