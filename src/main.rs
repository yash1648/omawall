#[allow(warnings, clippy::all)]
mod av {
    include!(concat!(env!("OUT_DIR"), "/av.rs"));
}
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
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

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
            "omawall run | start | stop | restart | status | list-monitors | doctor | version\n  set FILE [--monitor NAME] | picker | theme | pause | resume | toggle | reload\n  profile quality|balanced|performance|ultra-saver|custom | set-fps N\n  benchmark [SECONDS] | handoff | restore"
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
