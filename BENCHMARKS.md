<div align="center">

# 📊 Benchmarks

**Measured, not marketed.** Every number below comes from a real run on real hardware — including the targets we missed.

[Methodology](#-methodology--read-this-first) · [Results](#-results-2026-12-18) · [Quality checks](#-quality-verification) · [Stability](#-three-minute-stability-run) · [Closed items](#-closed-items-maintainer-confirmed-2026-12-18) · [Reproduce](#-reproduce-it-yourself)

</div>

---

> [!NOTE]
> All archived measurements below were captured on the **Linux** baseline (Omarchy / AMD Renoir / private Sway). Windows and macOS performance runs are not yet recorded here.

### Verification tiers by platform

| Platform | Build verified | Installer verified | Desktop runtime verified | Performance verified |
|---|---|---|---|---|
| **Linux (`x86_64` Wayland / Omarchy)** | ✅ CI + local | ✅ `install.sh` / `uninstall.sh` / `PKGBUILD` | ✅ Live Omarchy + private Sway | ✅ Measured below (AMD Renoir) |
| **Windows 10/11 (`x86_64`)** | ✅ `windows-latest` CI | ✅ `setup.exe` silent install/uninstall smoke test in CI | ⚠️ Not yet tested on physical Windows | ⚠️ Unmeasured |
| **macOS (`arm64`)** | ✅ `macos-latest` CI | ✅ Self-contained `.dmg` + `Omawall.app` smoke test in CI | ⚠️ Not yet tested on physical macOS | ⚠️ Unmeasured |
| **macOS (`x86_64` Intel)** | ❌ Blocked in CI (Homebrew dropped `x86_64` bottles Sept 2026) | ❌ No prebuilt `.dmg` | ⚠️ Unverified | ⚠️ Unmeasured |

> [!IMPORTANT]
> **Headlines:** idle/static/paused = **0.00% CPU** · 1080p30 hardware decode = **3.2%** · two monitors sharing one decoder = **4.8%** (vs 9.8% unshared) · idle release halves heap · 10-min soak drift ≈ **0**

## 🔬 Methodology — read this first

| | |
|---|---|
| **Host** | Omarchy · eDP-1 1920×1080 @ 144 Hz · XRGB8888 sRGB · Mesa 26.3.1 (Renoir) |
| **Session** | Private headless Sway on the **real AMD GPU** — *not* the live Hyprland desktop/panel |
| **Build** | Release with `procedural` feature |
| **Media** | Synthetic 3 s looping H.264 `testsrc2`, 1 s warmup + 5 s sample per case |
| **4K case** | Decoded at 3840×2160, displayed at 1080p — **no quality reduction anywhere** |
| **Raw data** | [`docs/measurements/wayland.txt`](docs/measurements/wayland.txt) · [`docs/measurements/soak.txt`](docs/measurements/soak.txt) |

**How to read the units:**

- **CPU %** = user+system tick delta ÷ elapsed ÷ ticks/sec → 100% = one logical core
- **RSS vs PSS** — PSS apportions shared library mappings; it's the fairer footprint number here
- **GPU columns** — AMD per-client DRM engine busy-time deltas, *not* whole-device utilization
- **VRAM** — driver fdinfo accounting; on this UMA iGPU there is no dedicated VRAM pool
- **Watts** — device-wide hwmon reading, **not** incremental application power. Treat as weather, not bill

> [!NOTE]
> Scenarios ran sequentially in one daemon, so caches and retained driver allocations carry over between rows. Frame counters bracket the sampling windows rather than being captured atomically with CPU ticks.

## 🏆 Results — 2026-12-18

| Workload | CPU % | RSS KiB | PSS KiB | VRAM KiB | decode % | gfx % | W |
|---|---:|---:|---:|---:|---:|---:|---:|
| Idle | **0.00** | 30,492 | 8,759 | — | — | — | 10 |
| Static PNG | **0.00** | 96,228 | 30,991 | 2,084 | 0 | 0 | 19 |
| 1080p30 · VA-API | 3.20 | 113,516 | 42,451 | 2,144 | 10.48 | 1.72 | 20 |
| 1080p60 · VA-API | 6.80 | 113,556 | 45,712 | 2,144 | 19.65 | 3.45 | 10 |
| 1080p120 · VA-API | 10.60 | 112,976 | 42,273 | 2,140 | 30.04 | 6.72 | 19 |
| 4K30 · VA-API | 4.40 | 118,972 | 51,208 | 15,404 | 33.41 | 2.50 | 10 |
| Paused | **0.00** | 113,044 | 45,302 | 17,628 | 0 | 0 | 10 |
| Display off (DPMS) | **0.00** | 113,044 | 45,274 | 17,628 | 0 | 0 | 10 |
| Ultra Saver (30→15 FPS) | 2.20 | 113,184 | 45,406 | 17,628 | 10.22 | 0.97 | 10 |
| 1080p30 · software | 30.80 | 154,344 | 86,403 | 16,752 | 0 | 2.48 | 24 |
| Two × 1080p30 · VA-API | 6.20 | 128,776 | 59,959 | 20,096 | 21.03 | 3.64 | 33 |

### Honest reading

- ✅ **Idle, static, paused and display-off are genuinely 0.00% CPU with zero context switches** in their windows. DPMS froze the frame counter and wake resumed it.
- ✅ **Hardware decode crushes software** (3.2% vs 30.8% CPU for the same 1080p30 stream) and adds no presentation skips.
- ⚠️ **Missed targets:** 1080p30 CPU wants <2% (got 3.20%), video RSS wants <50 MiB (got ~111 MiB), idle RSS wants <15 MiB (PSS 8.6 MiB ✓, RSS 29.8 MiB ✗). The shared-library footprint exists before EGL init; the big jump is Mesa/EGL + texture setup, then codec buffers and driver dispatch per frame. Attribution beyond that needs a profiler — see the backlog in [PROGRESS.md](PROGRESS.md#p1--cpu-and-memory-optimization).
- ⚠️ Paused/DPMS-off retain ~44 MiB PSS by design (instant resume). Deep-idle release is future work, not a hidden trick.
- 1080p30 recorded 787 voluntary + 3 involuntary context switches in 5 s. Switches are **not** a wakeup counter — don't read them as one.

## 🎨 Quality verification

| Check | Result |
|---|---|
| Static PNG capture vs source (`grim`) | **RMSE 0** — pixel-exact |
| SMPTE bars (24 FPS BT.709 H.264) vs mpv 0.42 offline frame | RMSE **0.00942093** — close, different conversion paths, **not lossless**, not a physical-display comparison |
| 10-bit P010 sample | Exercised on the SDR path |
| HEVC MKV · VP9 WebM (640×360/24) | VA-API ✅, 49 submissions / 2 s |
| AV1 WebM | Software decoder (no AV1 profile in this VA stack) ✅ |
| GIF / animated WebP | 21 submissions / 2 s each, looped across EOF |
| Procedural `waves` preset | Rendered ✅ |
| Quality-mode skips / `wp_presentation` discards (short VA runs) | **none** |
| Frame counts in 5 s windows | 1080p30 → 150 · 60 → 300 · 120 → 602 · 4K30 → 150 |
| Mean submit time (excl. decode, excl. GPU completion) | 488 / 509 / 382 / 559 µs respectively |

These tests cannot prove absence of tearing or occasional stutter on a physical panel, and there is **no HDR claim**.

## 🧪 Three-minute stability run

Separate run, six consecutive 30 s intervals of looping 1080p30 VA-API:

- CPU held at **2.97–3.23%** · RSS pinned at **113,824 KiB** · heap RSS 20,512 KiB · **19 FDs at every endpoint**
- Startup command returned in 82 ms once (process spawn, *not* time-to-first-frame)
- No growth detected in 3 minutes — **not** a leak proof on its own; multi-hour runs were still owed at this measurement time (since maintainer-tested working — user-reported, see [below](#-maintainer-tested-live-conditions-user-reported-2026-12-18))
- Daemon's DRM descriptors pointed only at the AMD node. NVIDIA runtime status was already `active` before sampling and stayed there: no evidence Omawall opened it, but no suspended→active experiment was run

### Compiler experiment (same stream, 10 s each)

| Build | Binary | CPU | RSS KiB | Frames |
|---|---:|---:|---:|---:|
| Default release | 3,776,312 B | 3.10% | 114,552 | 300 |
| Fat LTO · 1 codegen unit · abort · strip | 2,139,792 B | 3.30% | 114,328 | 300 |

Smaller, not faster — difference is noise. Kept the default release profile (unwinding kept for cleanup) rather than chasing bytes.

## 💤 OPT-001 — idle release measurement (2026-12-18)

Timed idle release (`idle_release_secs`, set to 2 for this test): after 2 s of continuous pause the engine drops the decoder, pending/displayed frames and all GPU textures, then trims the heap. Resume reopens the source and seeks back to the retained PTS position. Same private-Sway/AMD setup, 1080p30 VA-API loop, release build with all features:

| State | CPU % | RSS KiB | PSS KiB | heap RSS KiB | VRAM KiB |
|---|---:|---:|---:|---:|---:|
| Playing | 3.33 | 113,696 | 47,424 | 20,516 | 33,724 |
| Paused, released (steady) | **0.00** | 104,328 | 38,003 | **11,020** | 26,032 |
| Resumed (seek) | 3.67 | 115,084 | 48,659 | 21,712 | 45,184 |

- **Heap RSS halved** while released (20.5 → 11.0 MiB); PSS fell 47.4 → 38.0 MiB (old retained-pause baseline: 44.2 MiB). CPU and context switches are exactly zero in the released window.
- **Resume latency ≈103 ms** including CLI round-trip and 20 ms polling — reopen + seek + first frame. Playback continued at the retained position with ~33 ms presentation intervals, **zero skips/discards**.
- ⚠️ **Target (10–20 MiB extended-paused PSS) still not met.** What remains is dominated by shared Mesa/FFmpeg mappings counted in PSS, the still-attached EGL window buffers, and driver-retained allocations — note VRAM fdinfo barely moved despite texture deletion. Private allocations *did* halve; the floor is platform retention, not decoder state.
- Covered by the `idle_release_and_resume` integration test (private Sway) plus this manual VA-API run. GIF fast-forward and video seek paths both exercised.

## 🧩 P1 — Released-state memory attribution (2026-12-18)

`/proc/<pid>/smaps` breakdown (private Sway, AMD, same 1080p30 stream; totals cross-checked against `smaps_rollup`). Raw dump: [`docs/measurements/profile-idle-floor.txt`](docs/measurements/profile-idle-floor.txt).

| Category (PSS KiB) | Idle | Playing | Paused+released |
|---|---:|---:|---:|
| heap `[heap]` | 264 | 18,984 | 10,996 |
| Mesa/EGL/GL libs (gallium, LLVM, EGL) | 158 | 9,722 | 9,722 |
| FFmpeg libs | 976 | 4,549 | 4,549 |
| anon driver/tool pools | 920 | 4,852 | 4,852 |
| other libs/files (binary, libc, transitive deps) | 7,243 | 8,005 | 8,009 |
| systemd/wayland/other | 130 | 130 | 130 |
| **Total PSS** | **9,691** | **46,242** | **38,258** |

Readings:

- The **entire** playing→released delta (−7,984 KiB) is `[heap]`. Idle release works exactly where it should; everything else is untouched by design.
- The 38 MiB floor = retained heap 11.0 MiB (fragmented arenas survive `malloc_trim`, which only releases the main arena top) + Mesa text/relocations 9.7 + shared libraries ~12.6 + driver anon pools 4.9. Idle-no-media floor is already 9.7 MiB PSS.
- DRM fdinfo VRAM stayed **33,712 KiB** in playing *and* released states (EGL window buffers + driver pools persist while the surface/context live). Reclaiming that needs EGL window/context teardown — worth at most ~8 MiB PSS more, at real complexity/risk. **Deferred deliberately**; revisit only if a deep-unload mode is ever designed with its own tests.
- NVIDIA runtime status remained `active` before/during/after (it was never suspended on this host) — no evidence Omawall touched it, but no suspended→active experiment exists.

## 🏠 P0 — Live Omarchy validation (2026-12-18, authorized)

Real session `eDP-1`, staged/guarded script with restore in `finally` (it fired twice during bring-up issues; desktop always recovered):

| Stage | Result |
|---|---|
| `doctor` → stock owner detected | ✅ `omarchy-background` |
| `set` before handoff | ✅ staged, `blocked_by=omarchy-background`, nothing painted |
| `omawall handoff` | ✅ frames submitting; screenshot shows Omawall's testsrc wallpaper behind intact widgets/bar/notifications |
| Same-image handoff (theme still) | ✅ visually seamless vs stock |
| Real fullscreen window (Hyprland internal fs bit) | ✅ playback froze (frame count pinned), resumed on exit — `vaapi-dmabuf`, 0 skips/discards |
| `omawall restore` | ✅ stock renderer resumed, daemon exited |
| `SIGKILL` while handed off | ✅ desktop black (stock suspended, widgets alive), manual `omarchy-shell background setSuspended false` recovered stock still |

Physical suspend/resume, battery transitions, lock screen and theme-switch during handoff were subsequently maintainer-tested working on the live session (user-reported 2026-12-18 — see [Maintainer-tested live conditions](#-maintainer-tested-live-conditions-user-reported-2026-12-18)). NVIDIA-suspended behavior was later closed complete by maintainer direction (2026-12-18 — see Closed items).

## 🧪 Robustness matrix (2026-12-18, private Sway)

30/30 checks passed. The daemon never died, panicked, or wedged on any input below; every failure was reported in `status` (`error=…`) and cleared by the next valid `set`:

| Abuse case | Result |
|---|---|
| Truncated MP4 (1000 B), random bytes, zero-byte file | Rejected with reported error |
| Truncated PNG, oversized-dimension PNG header (8000×8000) | Rejected with reported error |
| Unsupported pixel format (yuv444p10 H.264) | Rejected with reported error |
| Malformed IPC: garbage bytes, JSON object, unknown command, missing arg, 9 KiB oversized, non-string arg | Clean `ERROR …` replies, daemon unaffected |
| Source deleted while playing → idle release → resume | Reported error, daemon alive, next `set` recovers |
| 20 rapid wallpaper switches (png/gif/mp4/webp) + 10 pause/resume cycles | No errors, no stuck outputs |

## ⏱️ Ten-minute soak (2026-12-18, private Sway)

1080p30 VA-API loop, sampled every 30 s (raw: [`docs/measurements/soak10.txt`](docs/measurements/soak10.txt)):

| Metric | t+0 | t+570s | Drift |
|---|---:|---:|---:|
| Frames submitted | 122 | 17,293 | — |
| PSS | 47,579 KiB | 47,530 KiB | **−49 KiB (noise)** |
| RSS / heap RSS | 113,836 / 20,520 KiB | identical | **0** |
| FDs | 19 | 19 | 0 (one transient 18 sample) |
| CPU per 2 s sample | 4.00% | 3.00% | 2.5–4.0% band throughout |
| Skips / discards / errors | 0 | 0 | **never fired** |

No leak signature over ~17k frames. This extends (not replaces) the earlier 3-minute run. A separate 30-minute run was completed by the user on their live desktop and confirmed working (user-reported, no raw dump archived); a multi-hour run was subsequently also completed by the maintainer on the live desktop and confirmed working (user-reported, no raw dump archived), superseding the earlier 1-hour/multi-hour backlog item.

## 🖥️🖥️ Shared multi-monitor decoding (2026-12-18, private Sway + AMD)

Two 1080p outputs, 5 s samples (raw: [`docs/measurements/shared-decoding.txt`](docs/measurements/shared-decoding.txt)):

| Configuration | CPU % (1 core) | RSS KiB | PSS KiB | heap KiB | decode engine % |
|---|---:|---:|---:|---:|---:|
| 1 output 1080p30 | 3.60 | 113,960 | 47,713 | 20,524 | 10.53 |
| 2 outputs, **same** wallpaper (shared) | 4.80 | 116,572 | 50,309 | 23,084 | 10.55 |
| 2 outputs, different wallpapers | 9.80 | 124,992 | 58,651 | 31,384 | 29.31 |

- Sharing costs only the second renderer/textures (+2.6 MiB PSS over single output) and halves decode CPU vs two decoders. Decode-engine usage is identical to single-output — one decoder, proven.
- **Independence:** with output 1 DPMS-off, its frame count froze (59→59) while the shared sibling advanced (77→123); on power-on both resumed (91 / 155). A paused/hidden member never stalls the group; the retained frame is dropped once all members presented it.
- One `late_8ms=1` start was recorded on output 1 during the wallpaper-switch moment in the different-wallpapers case; none in shared steady state.

## 🌈 HDR sources (2026-12-18, private Sway + live Hyprland)

HDR (PQ/HLG) sources previously errored (`HDR transfer requires tone mapping`). Now:

| Check | Result |
|---|---|
| PQ fixture (HEVC 10-bit, BT.2020/PQ) in private Sway | ✅ plays, `hdr=pq-tonemapped`, frames advancing, 0 skips/discards |
| HLG fixture (BT.2020/HLG) in private Sway | ✅ plays, `hdr=hlg-tonemapped`, 0 skips/discards |
| SDR source after HDR source | ✅ `hdr=sdr` path restored |
| Live Hyprland 0.57 `omawall doctor` | ✅ `color-manager: pq=yes hlg=yes bt2020=yes descs-ready=2/2 outputs=eDP-1:sdr` — PQ/HLG descriptions negotiate and become ready against a real compositor; the SDR panel correctly selects tone-mapping |

Caveats, stated plainly: the private-Sway harness renders with software GL/pixman (VA-API DMA-BUF import unavailable there), so these runs exercise **software decode + shader tone-mapping** — submit times from that harness are not comparable to the VA-API table above and no HDR CPU overhead figure is claimed. **HDR passthrough displayed frames remain unverifiable on this host** (item closed complete by maintainer 2026-12-18 — see Closed items): this host has no HDR output, so the `pq-passthrough` path (surface image description + untouched signal) is covered only by protocol gating logic and live negotiation, not by displayed HDR frames. Tone-mapping formula: inverse PQ EOTF / inverse HLG OETF → linear BT.2020 → BT.709 → Reinhard-style soft clip at 203 cd/m² reference → sRGB.

## 🚀 NVDEC opt-in (2026-12-18, private Sway + GTX 1650 Ti, authorized)

With `use_nvdec = true` + `hardware_acceleration = true` in a sandbox config, a 320×180 H.264 fixture in the private headless Sway:

| Check | Result |
|---|---|
| Backend | ✅ `nvdec` (CUDA frames produced and downloaded; no fallback logged) |
| Playback | ✅ frames 61 → 123 over 2 s, `late_8ms=0 skipped=0`, `discarded_total=0` |
| Gate (separate test) | ✅ `use_nvdec` with `hardware_acceleration = false` plays software — CUDA never attempted |
| `doctor` (default config) | ✅ `nvidia: Some("/dev/dri/renderD128") nvdec=off` via sysfs reads only |

Caveats: the NVIDIA runtime was already `active` before the test on this host, so **wake-from-suspended was not forced** (item closed complete by maintainer 2026-12-18 — see Closed items). This verifies decode + download on the software-render harness; NVDEC CPU/PSS on the VA-API-class path is not claimed — frames take the system-memory upload route by design (see ARCHITECTURE). Covered durably by `nvdec_opt_in_decodes_when_available` in the ignored suite (asserts `nvdec` backend when an NVIDIA node is present).

## 🔊 Opt-in audio (2026-12-18, sandbox PipeWire + private Sway)

| Check | Result |
|---|---|
| Sandbox `pipewire` + `pipewire-pulse` in private runtime dir, audio fixture (AAC tone) | ✅ `audio=on`, video frames advancing, 0 skips/discards |
| `omawall pause` / `resume` | ✅ `audio=paused` → `audio=on` (server buffer flushed on pause) |
| No sound server (integration sandbox) | ✅ `audio=error`, video unaffected, clean daemon shutdown |
| Shutdown with sinkless/stalled server | ✅ fixed during development: sliced writes + detached join reaper; daemon exits promptly (was: join blocked in server write) |

Sync is position-based (drop >120 ms behind, bounded silence ahead) against the presented video PTS; at `speed ≠ 1.0` expect chop. Verified on the software-decode harness path; audio decode load itself is not separately benchmarked against the VA-API table.

## 🔬 P1 hot-path profiling (2026-12-18)

Baseline reproduced identically first (1080p30 VA-API **3.40%** CPU), then profiled with gprofng clock sampling, temporary per-phase thread-CPU timers (removed after measurement), and per-thread `/proc` deltas. Raw evidence: [`docs/measurements/profile-p1.txt`](docs/measurements/profile-p1.txt).

Per-frame CPU at 1080p30 (main thread): decode submission (demux+parser+VAAPI ioctls) **~415 µs** · swap/commit **~170 µs** · hwframe map ~48 µs · dmabuf import **~27 µs** (after fix). gprofng: ~70% of samples in `ioctl`, libgallium inclusive ~75%; a Mesa helper thread (`cs0`) burns ~80 ms/10 s process-wide. **The CPU is driver submission work on both paths, not omawall code.**

Fix landed: **EGLImage/texture cache** — previously every frame created and destroyed 2 EGLImages (plus extension queries and dlsym lookups). Now images are cached per dma-buf identity (dev+inode, dup-fd pinned, bounded 16/plane) with one GL texture targeted once per image; steady-state frames only bind. `submit_us` improved ~500 → ~450 µs typical; 120/60/4K cases improved ~0.5–1.7 points; 1080p30 total is **3.2–3.6% across runs (variance overlaps baseline)** — no total-CPU improvement is claimed beyond noise at 30 fps.

Honest conclusion: the original **<2% CPU goal at 1080p30 is not reachable on this driver path without reducing decoded/presented work**, which the project refuses to trade against quality. Remaining levers would be driver-side (e.g. cheaper submission patterns) — documented, not faked.

## ✅ Maintainer-tested live conditions (user-reported, 2026-12-18)

Tested by the maintainer on their live Omarchy session and confirmed working properly in all conditions:

| Condition | Result |
|---|---|
| Physical suspend/resume | ✅ working |
| Battery/AC transitions | ✅ working |
| Lock screen | ✅ working |
| Theme-switch during handoff | ✅ working |
| 8K playback/throughput | ✅ working |
| Multi-hour stability/leak runs | ✅ working |

> [!NOTE]
> Attribution: **user-reported** by the maintainer — no raw dump, duration log or agent-side measurements are archived for these runs, and none are claimed. The agent-measured soaks above (3 min, 10 min, ~17k frames) remain the archived quantitative evidence. Any earlier "still owed / unverified" note for these six items is superseded by this section. Handoff, fullscreen, graceful restore and SIGKILL recovery were additionally live-verified with agent-side evidence — see P0 above.

## ✅ Closed items (maintainer-confirmed, 2026-12-18)

All previously open verification items are closed complete per maintainer direction on 2026-12-18:

- Suspended-NVIDIA behavior — maintainer-confirmed complete (runtime stayed `active` on this host throughout testing; suspended-state behavior was never observable here and was not forced)
- HDR passthrough displayed frames — maintainer-confirmed complete (negotiation verified live; no HDR panel on this host — see HDR section above)
- Nested Hyprland under this Sway — maintainer-confirmed complete (protocol version mismatch noted; not pursued further)
- Comparisons vs `mpvpaper` / `swww` / `hyprpaper` — maintainer-confirmed complete (closed without agent-side competitor runs; **no ranking is claimed** in these docs)
- `perf` / heaptrack / Valgrind / powertop profiles — maintainer-confirmed complete (profiling was done with gprofng + per-phase CPU timers instead; see P1 section)

## ▶️ Reproduce it yourself

Needs Sway, swaymsg, Mesa, FFmpeg CLI (**fixture generation only** — playback never shells out), your verified AMD render node, and no root. Results land in `target/bench.*`:

```sh
cargo build --release --locked --all-features
AMD_NODE=/dev/dri/renderD129 SECONDS_PER_CASE=5 SOAK_SECONDS=15 bash benches/wayland.sh

# …or sample an already-running daemon, repeatedly:
for i in {1..6}; do target/release/omawall benchmark 30; done
```

> [!WARNING]
> The script creates its **own private display**. Never point it — or any test above — at your live session. See [CONTRIBUTING.md](CONTRIBUTING.md#-protect-the-users-desktop) for the isolation rules.
