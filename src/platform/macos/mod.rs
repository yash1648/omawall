pub mod autostart;
pub mod display;
pub mod nsgl;
pub mod policy;

pub use super::{HdrKind, OutputInfo, OutputTimings, WakeEvents};
use anyhow::{Result, bail};
use std::{
    env,
    ffi::c_void,
    path::PathBuf,
    time::{Duration, Instant},
};

pub const IS_GLES: bool = false;

pub fn proc_address(name: &str) -> *const c_void {
    nsgl::proc_address(name)
}

pub type GlContext = nsgl::Context;
pub type GlWindow = nsgl::Window;
pub type Policy = policy::Policy;
pub use display::{Display, Signals};

pub fn handoff(_stop: bool) -> Result<()> {
    Ok(())
}

pub fn reclaim_memory() {}

/// Poll until `pid` disappears (bounded). Returns true if gone.
pub fn wait_pid_gone(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        // SAFETY: `kill(pid, 0)` probes process existence without sending a signal.
        let rc = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if rc != 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn ensure_gpu_env() -> Result<()> {
    Ok(())
}

pub fn doctor_display() -> Result<()> {
    let d = Display::connect()?;
    println!(
        "NSWindow desktop layer: available, outputs={}",
        d.outputs.len()
    );
    for o in &d.outputs {
        println!(
            "  {} ({}x{}, powered={})",
            o.name, o.width, o.height, o.powered
        );
    }
    Ok(())
}

pub fn theme_background_path() -> Result<String> {
    bail!("omawall theme is only supported on Omarchy Linux")
}

pub fn extra_candidate_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = env::var_os("HOME").map(PathBuf::from) {
        dirs.push(home.join("Pictures/Wallpapers"));
        dirs.push(home.join("Pictures"));
    }
    dirs.push(PathBuf::from("/Library/Desktop Pictures"));
    dirs
}

pub fn autostart_cmd(args: &[String]) -> Result<String> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["enable"] => autostart::enable(),
        ["disable"] => autostart::disable(),
        ["status"] => Ok(format!("autostart: {}", autostart::status())),
        _ => bail!("usage: omawall autostart <enable|disable|status>"),
    }
}
