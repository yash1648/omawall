# Omawall
1. Discovered Omarchy 4.6.1-1 / Hyprland 0.57.2 and verified Wayland globals, native libraries and VA profiles.
2. Selected wayland-client, EGL/GLES, FFmpeg and streaming image decoders. Build works using an isolated local libclang.
3. Layer-shell, fractional scale, callbacks and output power implemented. Headless Sway tested.
4. Static rendering: captured an exact match to a 1080p PNG.
5. H.264 AMD VA-API to DRM PRIME to GLES works at 1080p30/60/120 and 4K30. Software YUV fallback exercised.
6. Streaming GIF/WebP implemented. Optional GLES procedural feature built; waves shown on Sway.
7. Per-output state, hotplug, rotation and fractional scale implemented.
8. Socket2, logind, power events and callback gating implemented. Headless DPMS froze frame count and resumed successfully.
9. Local socket, CLI, validated TOML and scheduler tested. 19 default / 21 full unit tests passed before performance changes.
10. Shell suspension API identified and explicit handoff implemented. Live desktop handoff intentionally not activated.
11. First measurements taken in private Wayland session. See BENCHMARKS.md.
12. Removed a frame clone, repeated uniform lookups and the policy FD vector allocation. Trimmed free heap pages on source switches. Compared release profiles. RSS and 1080p30 CPU targets remain unmet.
13. Packaged a default-feature Arch package via `makepkg --nodeps --nocheck` in an isolated staging checkout with local Clang. No privileged install. User service, hook, keybinding examples, reversible installer and documentation supplied.

## Validation checkpoint

2026-12-18: `cargo fmt --check`, Clippy with warnings denied for both feature combinations, 19 default and 21 all-feature unit tests, both opt-in integration tests, default and all-feature release builds passed. Last release build includes procedural effects. `doctor` found one real Hyprland output and the stock shell owner. Hardware runs and resource measurements used private Sway with AMD GLES. Package contents verified; not installed.

**Pre-release, not complete against every target.** Live Omarchy takeover, physical suspend/wake, battery transitions, suspended NVIDIA behavior and extended leak profiling remain unverified. No HDR output, NVDEC, shared multi-monitor decoder, deep idle unload or arbitrary shader execution. See ARCHITECTURE.md and BENCHMARKS.md for evidence and limitations.
