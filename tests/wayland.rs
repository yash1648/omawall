#![cfg(target_os = "linux")]

use image::{Rgb, RgbImage};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, FileTypeExt},
    path::PathBuf,
    process::{Child, Command, Output},
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const BIN: &str = env!("CARGO_BIN_EXE_omawall");
const FIRST: &str = "HEADLESS-1";
const SECOND: &str = "HEADLESS-2";

struct Session {
    root: PathBuf,
    sway: Option<Child>,
    ipc: PathBuf,
    display: PathBuf,
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.root.join("omawall/control").exists() {
            let _ = self.command(BIN).arg("stop").output();
        }
        if let Some(sway) = &mut self.sway {
            let _ = sway.kill();
            let _ = sway.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn wait(reason: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !ready() {
        assert!(Instant::now() < deadline, "timeout: {reason}");
        sleep(Duration::from_millis(40));
    }
}

impl Session {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::current_dir()
            .unwrap()
            .join(format!(".ow-{nonce:x}"));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        let mut s = Self {
            ipc: root.join("sway.sock"),
            display: root.join("wayland-1"),
            root,
            sway: None,
        };
        let config = s.root.join("sway.conf");
        fs::write(
            &config,
            "xwayland disable\nswaybg_command -\noutput * mode 640x480\n",
        )
        .unwrap();
        s.sway = Some(
            s.command("sway")
                .arg("-c")
                .arg(config)
                .env("WLR_BACKENDS", "headless")
                .env("WLR_HEADLESS_OUTPUTS", "1")
                .env("WLR_RENDERER", "pixman")
                .spawn()
                .unwrap(),
        );
        // Only accept sockets created inside this test's fresh private directory.
        wait("Sway sockets", || {
            assert!(
                s.sway.as_mut().unwrap().try_wait().unwrap().is_none(),
                "Sway exited"
            );
            for entry in fs::read_dir(&s.root).unwrap().flatten() {
                if entry.file_type().unwrap().is_socket() {
                    let name = entry.file_name();
                    let name = name.to_string_lossy();
                    if name.starts_with("wayland-") {
                        s.display = entry.path();
                    } else if name.starts_with("sway-ipc.") {
                        s.ipc = entry.path();
                    }
                }
            }
            s.display.exists() && s.ipc.exists()
        });
        s
    }

    fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        cmd.env_clear()
            .current_dir(&self.root)
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.root)
            .env("XDG_RUNTIME_DIR", &self.root)
            .env("WAYLAND_DISPLAY", &self.display)
            .env("SWAYSOCK", &self.ipc)
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env(
                "__EGL_VENDOR_LIBRARY_FILENAMES",
                "/usr/share/glvnd/egl_vendor.d/50_mesa.json",
            );
        cmd
    }

    fn cli(&self, args: &[&str]) -> Output {
        self.command(BIN).args(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.cli(args);
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn sway(&self, command: &str) {
        let out = self
            .command("swaymsg")
            .arg("-s")
            .arg(&self.ipc)
            .arg(command)
            .output()
            .unwrap();
        assert!(out.status.success(), "{command}: {out:?}");
    }

    fn rendered(&self, output: &str, width: u32, color: Rgb<u8>) {
        wait(output, || {
            self.ok(&["status"]).lines().any(|line| {
                line.starts_with(output)
                    && line.contains("power=true")
                    && line.contains("paused=false")
                    && line.contains(&format!("source={width}x32 frames="))
                    && !line.contains("frames=0 ")
            })
        });
        if std::path::Path::new("/usr/bin/grim").is_file() {
            wait("wallpaper pixels", || {
                let out = self
                    .command("grim")
                    .args(["-o", output, "-"])
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                let frame = image::load_from_memory(&out.stdout).unwrap().into_rgb8();
                frame.pixels().all(|p| *p == color)
            });
        }
    }
}

#[test]
#[ignore = "requires Sway, swaymsg and Mesa software EGL; grim enables pixel assertions"]
fn headless_wallpaper() {
    let s = Session::new();
    let red = Rgb([255, 0, 0]);
    let blue = Rgb([0, 0, 255]);
    for (name, width, color) in [("red.png", 32, red), ("blue.png", 64, blue)] {
        RgbImage::from_pixel(width, 32, color)
            .save(s.root.join(name))
            .unwrap();
    }
    let config = s.root.join(".config/omawall/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "wallpaper = '~/red.png'\n").unwrap();
    s.ok(&["start"]);
    let pid = s.ok(&["pid"]);
    assert!(
        s.ok(&["status"])
            .starts_with(&format!("pid={} profile=Quality ", pid.trim()))
    );
    let duplicate = s.cli(&["start"]);
    assert!(
        !duplicate.status.success()
            && String::from_utf8_lossy(&duplicate.stderr).contains("already running")
    );
    s.rendered(FIRST, 32, red);

    fs::write(&config, "speed = -1\n").unwrap();
    let reload = s.cli(&["reload"]);
    assert!(!reload.status.success() && String::from_utf8_lossy(&reload.stderr).contains("speed"));
    s.rendered(FIRST, 32, red);
    fs::write(&config, "").unwrap();
    s.ok(&["reload"]);
    wait("unmapped", || s.ok(&["status"]).contains("idle"));
    s.ok(&["set", "blue.png"]);
    s.rendered(FIRST, 64, blue);

    s.sway("output HEADLESS-1 power off");
    wait("DPMS off", || {
        s.ok(&["status"]).lines().any(|line| {
            line.starts_with(FIRST) && line.contains("power=false") && line.contains("paused=true")
        })
    });
    s.sway("output HEADLESS-1 power on");
    s.rendered(FIRST, 64, blue);
    s.sway("create_output");
    s.rendered(SECOND, 64, blue);
    s.sway("output HEADLESS-2 disable");
    wait("output removed", || !s.ok(&["status"]).contains(SECOND));
    s.rendered(FIRST, 64, blue);
    assert_eq!(s.ok(&["pid"]), pid);
    s.ok(&["stop"]);
    wait("daemon shutdown", || {
        !s.root.join("omawall/control").exists()
    });
    assert!(!s.cli(&["status"]).status.success());
}

#[test]
#[ignore = "requires private headless Sway; simulates only Hyprland IPC"]
fn fullscreen_stops_and_resumes_animation() {
    use std::{
        io::{Read, Write},
        os::unix::net::UnixListener,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };
    let s = Session::new();
    let root = s.root.join("hypr/test");
    fs::create_dir_all(&root).unwrap();
    let events = UnixListener::bind(root.join(".socket2.sock")).unwrap();
    let control = UnixListener::bind(root.join(".socket.sock")).unwrap();
    let covered = Arc::new(AtomicBool::new(false));
    let state = Arc::clone(&covered);
    let worker = std::thread::spawn(move || {
        for _ in 0..7 {
            let (mut peer, _) = control.accept().unwrap();
            let mut bytes = [0; 32];
            let n = peer.read(&mut bytes).unwrap();
            let reply = match &bytes[..n] {
                b"j/monitors" => r#"[{"id":1,"name":"HEADLESS-1","activeWorkspace":{"id":1}}]"#,
                b"j/clients" if state.load(Ordering::SeqCst) => {
                    r#"[{"mapped":true,"monitor":1,"workspace":{"id":1},"hidden":false,"fullscreen":2}]"#
                }
                b"j/clients" => "[]",
                b"j/layers" => "{}",
                _ => panic!("unexpected command"),
            };
            peer.write_all(reply.as_bytes()).unwrap();
        }
    });
    assert!(
        s.command(BIN)
            .env("HYPRLAND_INSTANCE_SIGNATURE", "test")
            .arg("start")
            .status()
            .unwrap()
            .success()
    );
    let (mut socket, _) = events.accept().unwrap();
    fs::write(s.root.join("broken.mp4"), b"not media").unwrap();
    s.ok(&["set", "broken.mp4"]);
    wait("error reported", || s.ok(&["status"]).contains("error="));
    {
        let file = fs::File::create(s.root.join("s.gif")).unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(file);
        for c in [100, 200] {
            let img = image::RgbaImage::from_pixel(20, 20, image::Rgba([c, c, c, 255]));
            encoder
                .encode_frame(image::Frame::from_parts(
                    img,
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(50, 1),
                ))
                .unwrap();
        }
    }
    s.ok(&["set", "s.gif"]);
    let frames = || {
        s.ok(&["status"])
            .split("frames=")
            .nth(1)
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default()
    };
    wait("loop playing", || frames() > 3);
    covered.store(true, Ordering::SeqCst);
    socket.write_all(b"fullscreen>>1\n").unwrap();
    wait("covered", || s.ok(&["status"]).contains("paused=true"));
    let stopped = frames();
    sleep(Duration::from_millis(200));
    assert_eq!(frames(), stopped);
    covered.store(false, Ordering::SeqCst);
    socket.write_all(b"fullscreen>>0\n").unwrap();
    wait("resumed", || frames() > stopped);
    worker.join().unwrap();
    s.ok(&["stop"]);
}

#[test]
#[ignore = "requires Sway, swaymsg and Mesa software EGL"]
fn idle_release_and_resume() {
    let s = Session::new();
    {
        let file = fs::File::create(s.root.join("a.gif")).unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(file);
        for c in [80, 160] {
            let img = image::RgbaImage::from_pixel(20, 20, image::Rgba([c, c, c, 255]));
            encoder
                .encode_frame(image::Frame::from_parts(
                    img,
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(50, 1),
                ))
                .unwrap();
        }
    }
    let config = s.root.join(".config/omawall/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, "idle_release_secs = 1\nwallpaper = '~/a.gif'\n").unwrap();
    s.ok(&["start"]);
    let frames = || {
        s.ok(&["status"])
            .split("frames=")
            .nth(1)
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default()
    };
    wait("playing", || frames() > 3);
    s.ok(&["pause"]);
    wait("idle released", || {
        s.ok(&["status"]).contains("released=true")
    });
    let stopped = frames();
    sleep(Duration::from_millis(300));
    assert_eq!(frames(), stopped);
    s.ok(&["resume"]);
    wait("resumed after release", || {
        frames() > stopped && !s.ok(&["status"]).contains("released=true")
    });
    s.ok(&["stop"]);
}

#[test]
#[ignore = "requires Sway, swaymsg and Mesa software EGL"]
fn setup_command_sets_wallpaper_and_default() {
    let s = Session::new();
    let img = s.root.join("setup-red.png");
    RgbImage::from_pixel(32, 32, Rgb([255, 0, 0]))
        .save(&img)
        .unwrap();
    let out = s
        .command(BIN)
        .args([
            "setup",
            "--non-interactive",
            "--wallpaper",
            img.to_str().unwrap(),
            "--save-default",
        ])
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "setup failed: {text}");
    assert!(
        text.contains("Selected:"),
        "setup output missing selection: {text}"
    );
    assert!(
        text.contains("Default saved to"),
        "setup did not save default: {text}"
    );
    let config = fs::read_to_string(s.root.join(".config/omawall/config.toml")).unwrap();
    assert!(
        config.contains(&format!("wallpaper = \"{}\"", img.display())),
        "config missing default wallpaper: {config}"
    );
    wait("setup wallpaper presenting", || {
        let st = s.ok(&["status"]);
        st.lines().any(|l| {
            l.starts_with(FIRST)
                && l.contains("frames=")
                && !l.contains("frames=0 ")
                && !l.contains("error=")
        })
    });
    s.ok(&["stop"]);
}

#[test]
#[ignore = "requires private headless Sway and ffmpeg with libx265; grim enables pixel assertions"]
fn hdr_sources_tonemapped_on_sdr_output() {
    let s = Session::new();
    // HDR fixtures: x265-params carry the colour description into the stream
    // (plain -color_* encoder options are dropped by this ffmpeg build).
    for (name, trc) in [("pq.mp4", "smpte2084"), ("hlg.mp4", "arib-std-b67")] {
        let out = s
            .command("ffmpeg")
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=30:duration=3",
                "-pix_fmt",
                "yuv420p10le",
                "-c:v",
                "libx265",
                "-preset",
                "ultrafast",
                "-crf",
                "20",
                "-x265-params",
                &format!("colorprim=bt2020:transfer={trc}:colormatrix=bt2020nc"),
                name,
            ])
            .output()
            .unwrap();
        assert!(out.status.success(), "fixture {name}: {out:?}");
    }
    s.ok(&["start"]);
    let frames = || {
        s.ok(&["status"])
            .split("frames=")
            .nth(1)
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default()
    };
    for (name, expect) in [
        ("pq.mp4", "hdr=pq-tonemapped"),
        ("hlg.mp4", "hdr=hlg-tonemapped"),
    ] {
        s.ok(&["set", name]);
        wait("hdr tonemapped", || {
            s.ok(&["status"]).lines().any(|line| {
                line.starts_with(FIRST) && line.contains(expect) && !line.contains("error=")
            })
        });
        let before = frames();
        wait("frames advance", || frames() > before);
        if std::path::Path::new("/usr/bin/grim").is_file() {
            wait("tonemapped pixels present", || {
                let out = s.command("grim").args(["-o", FIRST, "-"]).output().unwrap();
                assert!(out.status.success(), "{out:?}");
                let frame = image::load_from_memory(&out.stdout).unwrap().into_rgb8();
                frame.pixels().any(|p| p.0.iter().sum::<u8>() > 30)
            });
        }
    }
    // Adaptive profile: accepted, plays at full rate initially, and the
    // effective cap is reported. (Step-down itself is unit-tested; forcing
    // sustained lateness reliably in this harness is not practical.)
    {
        let file = fs::File::create(s.root.join("anim.gif")).unwrap();
        let mut encoder = image::codecs::gif::GifEncoder::new(file);
        for c in [80, 160] {
            let img = image::RgbaImage::from_pixel(20, 20, image::Rgba([c, c, c, 255]));
            encoder
                .encode_frame(image::Frame::from_parts(
                    img,
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(50, 1),
                ))
                .unwrap();
        }
    }
    s.ok(&["set", "anim.gif"]);
    s.ok(&["profile", "adaptive"]);
    wait("adaptive playing at full", || {
        s.ok(&["status"]).lines().any(|line| {
            line.starts_with(FIRST)
                && line.contains("adaptive_fps=full")
                && !line.contains("error=")
        })
    });
    let before = frames();
    wait("adaptive frames advance", || frames() > before);
    // SDR sources still report the plain SDR path.
    RgbImage::from_pixel(32, 32, Rgb([255, 0, 0]))
        .save(s.root.join("red.png"))
        .unwrap();
    s.ok(&["set", "red.png"]);
    wait("sdr path", || {
        s.ok(&["status"]).lines().any(|line| {
            line.starts_with(FIRST) && line.contains("hdr=sdr") && !line.contains("error=")
        })
    });
    s.ok(&["stop"]);
}

#[test]
#[ignore = "requires private headless Sway and ffmpeg; verifies the NVDEC gate without touching any GPU"]
fn nvdec_never_attempted_when_hardware_acceleration_off() {
    let s = Session::new();
    let out = s
        .command("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30:duration=3",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "sdr.mp4",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "fixture: {out:?}");
    // use_nvdec alone must never enable the CUDA path: hardware_acceleration
    // gates it, so this plays in software on any host, GPU untouched.
    let config = s.root.join(".config/omawall/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "hardware_acceleration = false\nuse_nvdec = true\nwallpaper = '~/sdr.mp4'\n",
    )
    .unwrap();
    s.ok(&["start"]);
    wait("software backend, nvdec gated off", || {
        s.ok(&["status"]).lines().any(|line| {
            line.starts_with(FIRST)
                && line.contains("software hdr=sdr")
                && !line.contains("nvdec=")
                && !line.contains("error=")
        })
    });
    s.ok(&["stop"]);
}

#[test]
#[ignore = "requires private headless Sway and ffmpeg; with an NVIDIA GPU + libcuda present this exercises the live NVDEC path (may power on the dGPU)"]
fn nvdec_opt_in_decodes_when_available() {
    let s = Session::new();
    let out = s
        .command("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30:duration=6",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "clip.mp4",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "fixture: {out:?}");
    let nvidia_present = fs::read_dir("/sys/class/drm")
        .map(|entries| {
            entries.flatten().any(|e| {
                e.file_name().to_string_lossy().starts_with("renderD")
                    && fs::read_to_string(e.path().join("device/vendor"))
                        .is_ok_and(|v| v.trim() == "0x10de")
            })
        })
        .unwrap_or(false);
    let config = s.root.join(".config/omawall/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "hardware_acceleration = true\nuse_nvdec = true\nwallpaper = '~/clip.mp4'\n",
    )
    .unwrap();
    s.ok(&["start"]);
    let frames = || {
        s.ok(&["status"])
            .split("frames=")
            .nth(1)
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default()
    };
    wait("playing with nvdec opt-in", || frames() > 5);
    let line = s
        .ok(&["status"])
        .lines()
        .find(|l| l.starts_with(FIRST))
        .unwrap_or_default()
        .to_string();
    assert!(!line.contains("error="), "status line: {line}");
    if nvidia_present {
        // Live path: CUDA decode must be what produced the frames.
        assert!(
            line.contains(" nvdec hdr="),
            "expected nvdec backend: {line}"
        );
    }
    let before = frames();
    wait("frames advance", || frames() > before);
    s.ok(&["stop"]);
}

#[test]
#[ignore = "requires private headless Sway and ffmpeg; verifies audio opt-in degrades gracefully with no sound server"]
fn audio_opt_in_never_breaks_video() {
    let s = Session::new();
    let out = s
        .command("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30:duration=4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=44100",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-shortest",
            "av.mp4",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "fixture: {out:?}");
    // Optional sandbox sound server (pipewire + pipewire-pulse in the private
    // runtime dir): when available we assert the real audio=on path;
    // otherwise the graceful audio=error path is asserted instead.
    let pulse_ok = std::path::Path::new("/usr/bin/pipewire").is_file()
        && std::path::Path::new("/usr/bin/pipewire-pulse").is_file();
    let mut pw_stack: Vec<Child> = Vec::new();
    if pulse_ok {
        for bin in ["pipewire", "pipewire-pulse"] {
            pw_stack.push(
                s.command(bin)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            sleep(Duration::from_secs(2));
        }
        wait("sandbox pulse socket", || {
            s.root.join("pulse/native").exists()
        });
    }
    let config = s.root.join(".config/omawall/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        "hardware_acceleration = false\naudio = true\nwallpaper = '~/av.mp4'\n",
    )
    .unwrap();
    s.ok(&["start"]);
    let frames = || {
        s.ok(&["status"])
            .split("frames=")
            .nth(1)
            .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
            .unwrap_or_default()
    };
    // With the sandbox sound server the thread reports on; without one it
    // reports error. Either way video must keep playing cleanly.
    wait("audio state reported, video playing", || {
        frames() > 5
            && s.ok(&["status"]).lines().any(|line| {
                line.starts_with(FIRST)
                    && (line.contains("audio=on") || (!pulse_ok && line.contains("audio=error")))
                    && !line.contains("error=")
            })
    });
    s.ok(&["pause"]);
    wait("paused audio reported", || {
        s.ok(&["status"]).lines().any(|line| {
            line.starts_with(FIRST)
                && (line.contains("audio=paused") || (!pulse_ok && line.contains("audio=error")))
        })
    });
    s.ok(&["resume"]);
    let before = frames();
    wait("video resumes after pause", || frames() > before);
    s.ok(&["stop"]);
    wait("daemon shutdown", || {
        !s.root.join("omawall/control").exists()
    });
    for child in &mut pw_stack {
        let _ = child.kill();
        let _ = child.wait();
    }
}

#[test]
#[ignore = "requires private headless Sway"]
fn autostart_enable_writes_unit_and_preserves_existing() {
    let s = Session::new();
    let unit = s.root.join(".config/systemd/user/omawall.service");
    let assert_enable_outcome = |out: &Output| {
        let text = String::from_utf8_lossy(&out.stderr).to_string()
            + &String::from_utf8_lossy(&out.stdout);
        if out.status.success() {
            assert!(
                text.contains("autostart enabled via systemd user service"),
                "got: {text}"
            );
        } else {
            assert!(text.contains("systemctl enable failed"), "got: {text}");
        }
    };
    // Fresh enable: writes the embedded template. On a systemd-booted host
    // without a user manager in the sandbox, systemctl --user --now fails
    // cleanly with guidance; in a non-systemd container (Docker CI),
    // systemctl enables offline and exits 0.
    let out = s.cli(&["autostart", "enable"]);
    assert_enable_outcome(&out);
    let written = fs::read_to_string(&unit).expect("unit file written");
    assert!(written.contains("ExecStart="), "unit content: {written}");
    assert!(written.contains("omawall run"));
    // Status reports the installed user unit without needing a manager.
    let st = s.ok(&["autostart", "status"]);
    assert!(st.contains("installed=yes (user unit)"), "status: {st}");
    // Doctor carries the autostart line too.
    let doctor = s.ok(&["doctor"]);
    assert!(doctor.contains("autostart: installed=yes"), "{doctor}");
    // A user-edited unit is preserved on re-enable (never overwritten).
    fs::write(&unit, "# user edit\n").unwrap();
    let out = s.cli(&["autostart", "enable"]);
    assert_enable_outcome(&out);
    assert_eq!(fs::read_to_string(&unit).unwrap(), "# user edit\n");
    // Usage errors are clean failures, not panics.
    assert!(!s.cli(&["autostart"]).status.success());
    assert!(!s.cli(&["autostart", "bogus"]).status.success());
}

#[test]
#[ignore = "requires private headless Sway"]
fn gui_maps_toplevel_in_private_sway() {
    let s = Session::new();
    let mut gui = s.command(BIN).arg("gui").spawn().unwrap();
    wait("omawall gui window", || {
        assert!(
            gui.try_wait().unwrap().is_none(),
            "omawall gui exited early"
        );
        let out = s
            .command("swaymsg")
            .args(["-t", "get_tree"])
            .output()
            .unwrap();
        let tree = String::from_utf8_lossy(&out.stdout);
        tree.contains("\"app_id\": \"omawall\"") && tree.contains("\"name\": \"Omawall\"")
    });
    let _ = s
        .command("swaymsg")
        .args(["[app_id=\"omawall\"] kill"])
        .output();
    wait("omawall gui exit", || gui.try_wait().unwrap().is_some());
    assert!(gui.wait().unwrap().success());
}
