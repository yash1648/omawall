<div align="center">

# 🔒 Security Policy

</div>

---

## Supported versions

| Version | Supported |
|---|---|
| `0.3.x` (current) | ✅ Security fixes on `main` |
| Older | ❌ Please upgrade — the engine is pre-1.0 and fixes land on the latest release |

## 🚨 Reporting a vulnerability

Please report privately — **don't open a public issue** for exploitable bugs:

1. GitHub: use **Security → Report a vulnerability** (private security advisory) on [yash1648/omawall](https://github.com/yash1648/omawall/security/advisories/new), or
2. Contact the maintainer through their [GitHub profile](https://github.com/yash1648) if advisories are unavailable

Include: affected version/commit, exact trigger (media file, config, IPC input), impact, and a minimal repro if you have one. You'll get an acknowledgment within a few days; fixes ship on `main` with a patch release and a changelog entry. Please give maintainers a reasonable window to fix before public disclosure.

## 🛡️ Trust model

Omawall is a per-user desktop daemon running with your session privileges. Its security posture in one table:

| Surface | Posture |
|---|---|
| **IPC (Linux / macOS)** | Unix domain socket (`control`) in a runtime directory verified private (owner + `0700` mode: `$XDG_RUNTIME_DIR/omawall` on Linux; `$XDG_RUNTIME_DIR`, `$TMPDIR`, or `~/Library/Application Support` on macOS) · socket `0600` · advisory file lock (`control.lock`) single instance |
| **IPC (Windows)** | Per-user Named Pipe `\\.\pipe\omawall-<user>` created with `PIPE_REJECT_REMOTE_CLIENTS` · single-instance `Local\omawall-<user>-lock` mutex |
| **IPC framing** | Commands are argv arrays, capped at 8192 bytes (64 KiB max response) — never shell-evaluated |
| **Configuration** | TOML ≤ 64 KiB · unknown keys rejected · value ranges enforced · media paths must be absolute/`~/…` regular files |
| **Media files** | Local files only — no network protocols, no secondary demuxer opens · size (32 GiB video / 512 MiB images), pixel (8192×4320), and stream caps bound decoder work. Decoders are **native libraries running in-process**: a malicious media file targets the FFmpeg/image parser attack surface, so only open media you trust |
| **GPU/driver paths** | On Linux, DRM render node and VA-API are discovered from sysfs, never taken from config or IPC input. Sole exception: `use_nvdec` is an explicit local-config opt-in that asks FFmpeg to create a CUDA device context — it carries no device path from config/IPC, is never probed automatically, and `doctor` only reads sysfs vendor files to report NVIDIA presence |
| **Procedural shaders** | `.owshader` files must be regular UTF-8 files ≤ 1024 bytes (opened with `O_NONBLOCK \| O_NOFOLLOW \| O_NOCTTY` on Unix) containing bounded *data* (effect name, two 6-hex-digit colors, speed `0..=4`, scale `0.25..=4`) validated before reaching a fixed GLES 3.0 / OpenGL 3.3 Core program — no arbitrary code, loops, or includes |
| **Zero shell execution** | Omawall never invokes a shell (`sh`, `cmd`, `powershell`) for media, config, IPC, or shaders. On Linux/Omarchy, picker and handoff invoke only fixed, hard-coded helper paths with argument arrays; wallpaper paths are data, never commands |
| **Privileges** | No root/Administrator, no setuid, no polkit. Installation is per-user by default; the Arch package is the only system-wide path and it installs no running service by default |

### Out of scope

- A malicious local process running as your user (it already owns your session)
- Filesystem attacks against a runtime directory you made world-writable
- Vulnerabilities in upstream drivers/FFmpeg — please report those upstream too, and we'll bump/rebuild promptly

## 🔐 Hardening checklist for packagers

- Build with `--locked` and the distro FFmpeg 9; rebuild on FFmpeg ABI changes
- Keep `procedural` off unless you want the (bounded-data) shader surface
- Ship the systemd unit **disabled**; never auto-enable handoff at install time
