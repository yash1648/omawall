pub mod autostart;
pub mod egl;
pub mod policy;
pub mod wayland;
pub mod x11;

use super::{HdrKind, OutputInfo, OutputTimings, WakeEvents};
use crate::{config, ipc::Server};
use anyhow::{Result, bail, ensure};
use std::{
    env,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

pub const IS_GLES: bool = true;

pub fn proc_address(name: &str) -> *const std::ffi::c_void {
    egl::proc_address(name)
}

pub fn is_wayland() -> bool {
    env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

pub fn is_x11() -> bool {
    !is_wayland() && env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
}

pub enum GlContext {
    Wayland(Rc<egl::Context>),
    X11(Rc<x11::EglContext>),
}

impl GlContext {
    pub fn ten_bit(&self) -> bool {
        match self {
            Self::Wayland(c) => c.ten_bit(),
            Self::X11(c) => c.ten_bit(),
        }
    }
}

pub enum GlWindow {
    Wayland(egl::Window),
    X11(x11::EglWindow),
}

impl GlWindow {
    pub fn resize(&self, w: u32, h: u32) {
        match self {
            Self::Wayland(win) => win.resize(w, h),
            Self::X11(win) => win.resize(w, h),
        }
    }

    pub fn bind(&self) -> Result<()> {
        match self {
            Self::Wayland(win) => win.bind(),
            Self::X11(win) => win.bind(),
        }
    }

    pub fn swap(&self) -> Result<()> {
        match self {
            Self::Wayland(win) => win.swap(),
            Self::X11(win) => win.swap(),
        }
    }
}

pub type Policy = policy::Policy;

pub struct Signals {
    fd: OwnedFd,
}

impl Signals {
    pub fn new() -> Result<Self> {
        // SAFETY: mask initialized before use; signals blocked before library worker creation.
        unsafe {
            let mut set = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            for sig in [libc::SIGINT, libc::SIGTERM] {
                libc::sigaddset(&mut set, sig);
            }
            ensure!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) == 0,
                "signal mask"
            );
            let fd = libc::signalfd(-1, &set, libc::SFD_CLOEXEC);
            ensure!(fd >= 0, "signalfd failed");
            Ok(Self {
                fd: OwnedFd::from_raw_fd(fd),
            })
        }
    }

    pub fn wait_timeout(&self, timeout: Duration) -> Result<bool> {
        let mut stop = [watch(self.fd.as_raw_fd())];
        poll_fds(&mut stop, Some(Instant::now() + timeout))?;
        Ok(stop[0].revents != 0)
    }
}

fn watch(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

fn poll_fds(fds: &mut [libc::pollfd], deadline: Option<Instant>) -> Result<()> {
    let timeout = deadline.map(|t| {
        let d = t.saturating_duration_since(Instant::now());
        libc::timespec {
            tv_sec: d.as_secs().min(i32::MAX as u64) as _,
            tv_nsec: d.subsec_nanos().into(),
        }
    });
    // SAFETY: ppoll uses the supplied slice and optional relative timeout only during this call.
    let n = unsafe {
        libc::ppoll(
            fds.as_mut_ptr(),
            fds.len() as _,
            timeout
                .as_ref()
                .map_or(std::ptr::null(), std::ptr::from_ref),
            std::ptr::null(),
        )
    };
    if n < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e.into());
        }
    }
    Ok(())
}

enum DisplayBackend {
    Wayland(Box<wayland::Display>),
    X11(x11::Display),
}

pub struct Display {
    inner: DisplayBackend,
    fds: Vec<libc::pollfd>,
}

impl Display {
    pub fn connect() -> Result<Self> {
        let inner = if is_wayland() {
            DisplayBackend::Wayland(Box::new(wayland::Display::connect()?))
        } else if is_x11() {
            DisplayBackend::X11(x11::Display::connect()?)
        } else {
            bail!("neither WAYLAND_DISPLAY nor DISPLAY is set");
        };
        Ok(Self {
            inner,
            fds: Vec::with_capacity(8),
        })
    }

    pub fn outputs(&self) -> Vec<OutputInfo> {
        match &self.inner {
            DisplayBackend::Wayland(d) => d
                .outputs
                .iter()
                .map(|o| OutputInfo {
                    id: o.id,
                    name: o.name.clone(),
                    width: o.width,
                    height: o.height,
                    powered: o.powered,
                    ready: o.ready,
                    timings: o.timings.as_ref().map(|t| OutputTimings {
                        presented: t.presented,
                        discarded: t.discarded,
                        interval_us: t.interval_us,
                    }),
                })
                .collect(),
            DisplayBackend::X11(d) => d
                .outputs
                .iter()
                .map(|o| OutputInfo {
                    id: o.id,
                    name: o.name.clone(),
                    width: o.width,
                    height: o.height,
                    powered: o.powered,
                    ready: o.ready,
                    timings: None,
                })
                .collect(),
        }
    }

    pub fn create_gl_context(&self) -> Result<Rc<GlContext>> {
        match &self.inner {
            DisplayBackend::Wayland(d) => {
                Ok(Rc::new(GlContext::Wayland(egl::Context::new(d.raw())?)))
            }
            DisplayBackend::X11(d) => Ok(Rc::new(GlContext::X11(d.create_gl_context()?))),
        }
    }

    pub fn create_window(&self, ctx: &Rc<GlContext>, id: u32, w: u32, h: u32) -> Result<GlWindow> {
        match (&self.inner, ctx.as_ref()) {
            (DisplayBackend::Wayland(d), GlContext::Wayland(c)) => {
                let o = d
                    .outputs
                    .iter()
                    .find(|o| o.id == id)
                    .ok_or_else(|| anyhow::anyhow!("missing output {id}"))?;
                Ok(GlWindow::Wayland(c.window(&o.surface, w, h)?))
            }
            (DisplayBackend::X11(d), GlContext::X11(c)) => {
                Ok(GlWindow::X11(d.create_window(c, id, w, h)?))
            }
            _ => bail!("display/context backend mismatch"),
        }
    }

    pub fn dispatch(&mut self) -> Result<()> {
        match &mut self.inner {
            DisplayBackend::Wayland(d) => d.dispatch(),
            DisplayBackend::X11(d) => d.dispatch(),
        }
    }

    pub fn flush(&self) -> Result<()> {
        match &self.inner {
            DisplayBackend::Wayland(d) => d.flush(),
            DisplayBackend::X11(d) => d.flush(),
        }
    }

    pub fn request_frame(&mut self, id: u32) {
        if let DisplayBackend::Wayland(d) = &mut self.inner {
            d.request_frame(id);
        }
    }

    pub fn surface_hdr(&mut self, id: u32, kind: Option<HdrKind>) -> bool {
        match &mut self.inner {
            DisplayBackend::Wayland(d) => d.surface_hdr(id, kind),
            DisplayBackend::X11(_) => false,
        }
    }

    pub fn unmap(&mut self, id: u32) {
        if let DisplayBackend::Wayland(d) = &mut self.inner {
            d.unmap(id);
        }
    }

    pub fn wait_events(
        &mut self,
        signals: &Signals,
        ipc: &Server,
        policy: &mut Policy,
        deadline: Option<Instant>,
    ) -> Result<WakeEvents> {
        let display_fd = match &self.inner {
            DisplayBackend::Wayland(d) => d.fd(),
            DisplayBackend::X11(d) => d.fd(),
        };
        self.fds.clear();
        self.fds.extend([
            watch(signals.fd.as_raw_fd()),
            watch(ipc.listener.as_raw_fd()),
            watch(display_fd),
        ]);
        self.fds.extend(policy.fds().map(watch));
        poll_fds(&mut self.fds, deadline)?;
        let quit = self.fds[0].revents != 0;
        let ipc_ready = self.fds[1].revents != 0;
        for fd in &self.fds[3..] {
            if fd.revents != 0 {
                policy.dispatch(fd.fd);
            }
        }
        Ok(WakeEvents {
            quit,
            ipc: ipc_ready,
        })
    }
}

pub fn handoff(stop: bool) -> Result<()> {
    let status = Command::new("/usr/share/omarchy/bin/omarchy-shell")
        .args([
            "background",
            "setSuspended",
            if stop { "true" } else { "false" },
        ])
        .status()?;
    ensure!(status.success(), "Omarchy wallpaper handoff failed");
    Ok(())
}

pub fn reclaim_memory() {
    #[cfg(target_env = "gnu")]
    // SAFETY: glibc releases free pages, never live buffers.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Poll until `/proc/<pid>` disappears (bounded). Returns true if gone.
pub fn wait_pid_gone(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !Path::new(&format!("/proc/{pid}")).exists() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn ensure_gpu_env() -> Result<()> {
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
    Ok(())
}

pub fn doctor_display() -> Result<()> {
    if is_wayland() {
        let d = wayland::Display::connect()?;
        println!("layer-shell: available, outputs={}", d.outputs.len());
        println!("{}", d.cm_summary());
    } else if is_x11() {
        let d = x11::Display::connect()?;
        println!(
            "x11: available, outputs={}, randr={}, xinerama={}",
            d.outputs.len(),
            d.has_randr,
            d.has_xinerama
        );
    } else {
        bail!("neither WAYLAND_DISPLAY nor DISPLAY is set");
    }
    Ok(())
}

pub fn theme_background_path() -> Result<String> {
    config::xdg("XDG_STATE_HOME", ".local/state")?
        .join("omarchy/current/background")
        .canonicalize()?
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("invalid theme path"))
        .map(Into::into)
}

pub fn extra_candidate_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(state) = config::xdg("XDG_STATE_HOME", ".local/state") {
        dirs.push(state.join("omarchy/current/theme/backgrounds"));
    }
    if let Ok(data) = config::xdg("XDG_DATA_HOME", ".local/share") {
        dirs.push(data.join("backgrounds"));
    }
    if let Some(home) = env::var_os("HOME").map(std::path::PathBuf::from) {
        dirs.push(home.join("Pictures/Wallpapers"));
    }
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
