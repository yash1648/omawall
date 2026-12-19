<div align="center">

# 🌈 Procedural wallpapers

**GPU effects with zero decode cost — and zero executable shader input.**

</div>

---

Procedural sources are compiled in only with the optional feature — a default build contains none of this code and pays nothing for it:

```sh
cargo build --release --locked --features procedural
```

## 🎬 Effects

Pass a preset name as the wallpaper source:

```sh
omawall set gradient      # rotating color ramp
omawall set particles     # two layers of drifting lights
omawall set waves         # moving wave contours
omawall set noise         # scrolling smooth noise
```

All presets use colors `061526 → 61DBC0`, speed `1`, scale `1`. Or persist one in config:

```toml
wallpaper = "waves"
```

## 🎛️ Custom parameters — `.owshader`

An absolute path to a `.owshader` file carries **data, not code** — exactly five whitespace-separated fields:

| # | Field | Values |
|---|---|---|
| 1 | Effect | `gradient` · `particles` · `waves` · `noise` |
| 2 | Low color | 6 hex RGB digits, no `#` |
| 3 | High color | 6 hex RGB digits, no `#` |
| 4 | Speed | `0` (still) – `4` |
| 5 | Scale | `0.25` – `4` (higher = more detail on screen) |

```text
waves 091A28 FFA76C 0.6 1.25
```

```sh
omawall set /absolute/path/to/tide.owshader
```

## 🔒 Rules & limits

| Rule | Detail |
|---|---|
| Regular UTF-8 file | ≤ 1024 bytes, **not** a symlink |
| Strict parsing | All five fields required; extra fields and comments are rejected |
| Read once | Parsed and validated at initialization; only numbers reach the shader |
| Fixed program | Effects render through a built-in shader program targeting **GLES 3.0 (`#version 300 es`) on Linux** and **OpenGL 3.3 Core (`#version 330 core`) on Windows and macOS** — files cannot inject GLSL, loops, or includes |

> [!NOTE]
> Procedural sources animate on the configured profile's clock like any other source — Quality mode presents them at their built-in rate without caps or skips.

See also: [SECURITY.md](../SECURITY.md) for the trust rationale.
