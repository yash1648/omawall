# Third-Party Licenses & Corresponding Source Notices

Omawall itself is licensed under the [MIT License](LICENSE).

Prebuilt Windows and macOS distribution packages bundle dynamically linked **FFmpeg** runtime libraries (and their transitive codec dependencies) built with GPL-licensed components (GPLv3 / LGPLv2.1+).

## Bundled FFmpeg Builds & Corresponding Source

- **Windows (`omawall-windows-x86_64-setup.exe`, `omawall-windows-x86_64.zip`)**:
  - Bundles shared DLLs from [BtbN/FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) (`ffmpeg-master-latest-win64-gpl-shared.zip`, GPLv3).
  - Corresponding source code and build scripts are published at <https://github.com/BtbN/FFmpeg-Builds> and <https://git.ffmpeg.org/ffmpeg.git>.
- **macOS ARM64 (`omawall-macos-arm64.dmg` / `Omawall.app/Contents/Frameworks/`)**:
  - Bundles shared `.dylib` libraries from the [Homebrew `ffmpeg` formula](https://formulae.brew.sh/formula/ffmpeg) and its transitive dependencies.
  - Corresponding source code for FFmpeg and all Homebrew-packaged dependencies is available via `brew info --json=v2 ffmpeg` / <https://github.com/Homebrew/homebrew-core> and <https://git.ffmpeg.org/ffmpeg.git>.
- **Linux (`omawall-linux-x86_64.tar.gz`)**:
  - Dynamically links against the host distribution's system FFmpeg, Wayland, Mesa/EGL, and PulseAudio libraries; no third-party binaries are bundled in the Linux archive.

Under the GNU General Public License (GPLv3), you may inspect, modify, and replace the bundled FFmpeg shared libraries with compatible builds of your choice.
