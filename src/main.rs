#[allow(warnings, clippy::all)]
mod av {
    include!(concat!(env!("OUT_DIR"), "/av.rs"));
}
mod audio;
mod config;
mod decoder;
mod display;
mod egl;
mod engine;
mod images;
mod ipc;
mod metrics;
mod playback;
mod policy;
#[cfg(feature = "procedural")]
mod procedural;
mod render;
use anyhow::{Context, Result, ensure};
use std::{
    env,
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

fn is_media(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif" | "mp4" | "mkv" | "webm" | "m4v")
    )
}

/// Wallpaper files worth offering in setup: the current Omarchy theme
/// backgrounds first, then the usual Pictures locations. Deduped, capped.
fn candidates() -> Result<Vec<PathBuf>> {
    let mut dirs = vec![
        config::xdg("XDG_STATE_HOME", ".local/state")?.join("omarchy/current/theme/backgrounds"),
    ];
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join("Pictures/Wallpapers"));
        dirs.push(home.join("Wallpapers"));
        dirs.push(home.join("Pictures"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for dir in dirs {
        let Ok(entries) = dir.read_dir() else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file() && is_media(p))
            .collect();
        found.sort();
        for p in found {
            let key = p.canonicalize().unwrap_or(p.clone());
            if seen.insert(key) {
                out.push(p);
                if out.len() >= 256 {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

fn prompt_line(prompt: &str) -> Option<String> {
    print!("{prompt}");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(0) | Err(_) => None,
        _ => Some(line.trim().to_string()),
    }
}

fn confirm(prompt: &str, default_yes: bool) -> bool {
    let suffix = if default_yes { "[Y/n]" } else { "[y/N]" };
    match prompt_line(&format!("{prompt} {suffix} ")) {
        Some(a) if a.is_empty() => default_yes,
        Some(a) => a.eq_ignore_ascii_case("y") || a.eq_ignore_ascii_case("yes"),
        None => false,
    }
}

/// Replace (or append) the top-level `wallpaper =` key in config text.
/// Keys inside `[section]` tables are left untouched.
fn set_default_in_text(text: &str, path: &str) -> String {
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    let line = format!("wallpaper = \"{escaped}\"");
    let mut done = false;
    let mut out: Vec<String> = Vec::new();
    for l in text.lines() {
        let is_section = l.trim_start().starts_with('[');
        if !done && !is_section && l.split('=').next().is_some_and(|k| k.trim() == "wallpaper") {
            out.push(line.clone());
            done = true;
        } else {
            out.push(l.to_string());
        }
        if is_section {
            done = true;
        }
    }
    if !done {
        out.push(line);
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

fn save_default_wallpaper(path: &str) -> Result<PathBuf> {
    let loc = config::location()?;
    if let Some(parent) = loc.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = std::fs::read_to_string(&loc).unwrap_or_default();
    let updated = set_default_in_text(&text, path);
    let tmp = loc.with_extension("toml.tmp");
    std::fs::write(&tmp, updated)?;
    std::fs::rename(&tmp, &loc)?;
    Ok(loc)
}

fn enable_autostart() -> Result<String> {
    let unit = Command::new("systemctl")
        .args(["--user", "cat", "omawall.service"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if !matches!(unit, Ok(s) if s.success()) {
        return Ok(
            "systemd user unit 'omawall.service' is not installed; either install the Arch package \
             (provides the unit) or add `exec-once = omawall run` to your Hyprland config."
                .to_string(),
        );
    }
    let status = Command::new("systemctl")
        .args(["--user", "enable", "--now", "omawall.service"])
        .status()?;
    ensure!(status.success(), "systemctl enable failed");
    Ok("autostart enabled via systemd user service".to_string())
}

/// First-run onboarding: pick a wallpaper, start the engine if needed,
/// optionally save it as the default, enable autostart, and (only on
/// request) hand off from Omarchy's stock background.
fn setup(args: &[String]) -> Result<()> {
    let mut wallpaper: Option<String> = None;
    let mut monitor: Option<String> = None;
    let mut autostart = false;
    let mut handoff = false;
    let mut save_default = false;
    let mut non_interactive = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => {
                println!(
                    "usage: omawall setup [--wallpaper PATH] [--monitor NAME] [--save-default] [--autostart] [--handoff] [--non-interactive]"
                );
                return Ok(());
            }
            "--wallpaper" => {
                i += 1;
                wallpaper = Some(args.get(i).context("--wallpaper needs a path?")?.clone());
            }
            "--monitor" => {
                i += 1;
                monitor = Some(args.get(i).context("--monitor needs a name?")?.clone());
            }
            "--autostart" => autostart = true,
            "--handoff" => handoff = true,
            "--save-default" => save_default = true,
            "--non-interactive" | "-y" | "--yes" => non_interactive = true,
            other => anyhow::bail!("unknown setup option: {other}"),
        }
        i += 1;
    }
    let tty = std::io::stdin().is_terminal() && !non_interactive;

    let chosen: PathBuf = if let Some(w) = wallpaper {
        Path::new(&w)
            .canonicalize()
            .with_context(|| format!("wallpaper not found: {w}"))?
    } else {
        let found = candidates()?;
        ensure!(
            !found.is_empty(),
            "no wallpapers found in Omarchy theme backgrounds or ~/Pictures — place one there or pass --wallpaper PATH"
        );
        if tty {
            println!("Wallpapers found:");
            for (n, p) in found.iter().take(50).enumerate() {
                let tag = if n == 0 { " (current theme first)" } else { "" };
                println!("  {:>2}. {}{tag}", n + 1, p.display());
            }
            if found.len() > 50 {
                println!("  …and {} more (use --wallpaper PATH)", found.len() - 50);
            }
            let pick = prompt_line("Pick a number [q to quit]: ").context("setup cancelled")?;
            if pick.eq_ignore_ascii_case("q") || pick.is_empty() {
                anyhow::bail!("setup cancelled");
            }
            let n: usize = pick.parse().context("not a number")?;
            found
                .get(n - 1)
                .with_context(|| format!("no wallpaper #{n}"))?
                .clone()
        } else {
            anyhow::bail!(
                "not a terminal: pass --wallpaper PATH ({} candidates found)",
                found.len()
            )
        }
    };
    let chosen_str = chosen
        .to_str()
        .with_context(|| "wallpaper path is not valid UTF-8")?
        .to_string();
    println!("Selected: {}", chosen.display());

    if ipc::call(&["pid".to_string()]).is_err() {
        start()?;
        println!("Started the omawall engine.");
    }
    let mut set_args = vec!["set".to_string(), chosen_str.clone()];
    if let Some(m) = &monitor {
        set_args.push("--monitor".to_string());
        set_args.push(m.clone());
    }
    println!("{}", ipc::call(&set_args)?);

    if save_default || (tty && confirm("Save as your default wallpaper?", true)) {
        let loc = save_default_wallpaper(&chosen_str)?;
        println!("Default saved to {}", loc.display());
    }

    if autostart || (tty && confirm("Enable autostart on login?", false)) {
        println!("{}", enable_autostart()?);
    }

    let status = ipc::call(&["status".to_string()])?;
    if status.contains("blocked_by=") {
        println!(
            "Omarchy's stock wallpaper still owns the desktop, so yours is staged, not shown."
        );
        if handoff || (tty && confirm("Hand off the desktop to Omawall now?", false)) {
            println!("{}", ipc::call(&["handoff".to_string()])?);
            println!("Handed off. Use `omawall restore` to give the desktop back.");
        } else {
            println!("Run `omawall handoff` whenever you're ready to switch.");
        }
    }

    println!("\n{}", ipc::call(&["status".to_string()])?);
    println!(
        "\nUseful: `omawall pause` · `omawall resume` · `omawall stop` · `omawall benchmark 10`"
    );
    Ok(())
}

fn picker() -> Result<String> {
    let dir =
        config::xdg("XDG_STATE_HOME", ".local/state")?.join("omarchy/current/theme/backgrounds");
    let mut names = Vec::new();
    for item in dir.read_dir()?.take(256) {
        let item = item?;
        let name = item.file_name().into_string().unwrap_or_default();
        if !name.starts_with('-') && !name.chars().any(char::is_control) && item.path().is_file() {
            names.push(name)
        }
    }
    ensure!(!names.is_empty(), "no backgrounds");
    names.sort();
    let out = Command::new("/usr/share/omarchy/bin/omarchy-menu-select")
        .arg("Wallpaper")
        .args(&names)
        .output()?;
    let answer = std::str::from_utf8(&out.stdout)?.trim_end();
    ensure!(
        out.status.success() && names.iter().any(|n| n == answer),
        "selection cancelled"
    );
    Ok(dir
        .join(answer)
        .to_str()
        .context("invalid filename")?
        .into())
}
fn start() -> Result<()> {
    ensure!(ipc::call(&["pid".into()]).is_err(), "already running");
    let mut child = Command::new(env::current_exe()?)
        .arg("run")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    for _ in 0..100 {
        if let Some(exit) = child.try_wait()? {
            anyhow::bail!("startup failed ({exit}); use omawall run for details")
        }
        if ipc::call(&["pid".into()]).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    anyhow::bail!("startup not confirmed")
}
fn main() -> Result<()> {
    let mut args: Vec<_> = env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None | Some("help" | "-h" | "--help") => println!(
            "omawall setup [--wallpaper PATH] [--monitor NAME] [--save-default] [--autostart] [--handoff] [--non-interactive]\n  run | start | stop | restart | status | list-monitors | doctor | version\n  set FILE [--monitor NAME] | picker | theme | pause | resume | toggle | reload\n  profile quality|balanced|performance|ultra-saver|adaptive|custom | set-fps N\n  benchmark [SECONDS] | handoff | restore"
        ),
        Some("version" | "--version") => println!("omawall {}", env!("CARGO_PKG_VERSION")),
        Some("doctor") => {
            let c = config::Config::load()?;
            println!(
                "config={} profile={:?} AMD={:?} WAYLAND_DISPLAY={:?} procedural={}",
                config::location()?.display(),
                c.profile,
                config::amd_node(),
                env::var_os("WAYLAND_DISPLAY"),
                cfg!(feature = "procedural")
            );
            let d = display::Display::connect()?;
            println!("layer-shell: available, outputs={}", d.outputs.len());
            println!("{}", d.cm_summary());
            println!(
                "nvidia: {:?} nvdec={}",
                config::nvidia_node(),
                if c.nvdec_enabled() {
                    "on (opt-in)"
                } else {
                    "off"
                }
            );
            println!(
                "active background: {:?}",
                policy::Policy::new().background_owner()?
            );
        }
        Some("run") => {
            let mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
            if config::amd_node().is_some()
                && Path::new(mesa).is_file()
                && env::var_os("__EGL_VENDOR_LIBRARY_FILENAMES").is_none()
            {
                use std::os::unix::process::CommandExt;
                return Err(Command::new(env::current_exe()?)
                    .arg("run")
                    .env("__EGL_VENDOR_LIBRARY_FILENAMES", mesa)
                    .env_remove("DRI_PRIME")
                    .env_remove("__NV_PRIME_RENDER_OFFLOAD")
                    .exec()
                    .into());
            }
            engine::run()?
        }
        Some("start") => start()?,
        Some("setup") => setup(&args[1..])?,
        Some("restart") => {
            ipc::call(&["stop".into()])?;
            for _ in 0..100 {
                if ipc::call(&["pid".into()]).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            start()?
        }
        Some("benchmark") => {
            let seconds = args.get(1).map(|v| v.parse()).transpose()?.unwrap_or(10);
            ensure!((1..=86400).contains(&seconds), "invalid seconds");
            let pid = ipc::call(&["pid".into()])?.parse()?;
            let status = ["status".into()];
            println!("{}", ipc::call(&status)?);
            println!("{}", metrics::sample(pid, seconds)?);
            println!("{}", ipc::call(&status)?);
        }
        _ => {
            match args[0].as_str() {
                "picker" => args = vec!["set".into(), picker()?],
                "theme" => {
                    args = vec![
                        "set".into(),
                        config::xdg("XDG_STATE_HOME", ".local/state")?
                            .join("omarchy/current/background")
                            .canonicalize()?
                            .to_str()
                            .context("invalid theme path")?
                            .into(),
                    ]
                }
                "set"
                    if args.len() > 1
                        && !matches!(
                            args[1].as_str(),
                            "gradient" | "waves" | "particles" | "noise"
                        ) =>
                {
                    args[1] = Path::new(&args[1])
                        .canonicalize()?
                        .to_str()
                        .context("invalid path")?
                        .into()
                }
                _ => (),
            }
            println!("{}", ipc::call(&args)?)
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_extensions() {
        for ok in ["a.png", "b.JPG", "c.mp4", "d.WebM", "e.gif"] {
            assert!(is_media(Path::new(ok)), "{ok}");
        }
        for bad in ["a.txt", "noext", "b.mkv.backup"] {
            assert!(!is_media(Path::new(bad)), "{bad}");
        }
    }

    #[test]
    fn default_wallpaper_replaces_top_level_only() {
        let text = "speed = 1.0\nwallpaper = \"/old.mp4\"\n\n[monitors.\"DP-1\"]\nwallpaper = \"/other.mp4\"\n";
        let out = set_default_in_text(text, "/new/clip.mp4");
        assert!(out.contains("wallpaper = \"/new/clip.mp4\""));
        assert!(out.contains("[monitors.\"DP-1\"]\nwallpaper = \"/other.mp4\""));
        assert_eq!(out.matches("/new/clip.mp4").count(), 1);
    }

    #[test]
    fn default_wallpaper_appends_and_escapes() {
        let out = set_default_in_text("", "/weird \"quoted\"/a.mp4");
        assert!(out.contains("wallpaper = \"/weird \\\"quoted\\\"/a.mp4\"\n"));
        let out = set_default_in_text("speed = 2.0\n", "/a.mp4");
        assert!(out.starts_with("speed = 2.0\nwallpaper = \"/a.mp4\"\n"));
    }
}
