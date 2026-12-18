use crate::{
    config::{self, Config, Profile},
    display::Display,
    egl::{Context, Window},
    ipc::Server,
    playback::Playback,
    policy::Policy,
    render::Renderer,
};
use anyhow::{Result, bail, ensure};
use std::{
    collections::HashMap,
    fmt::Write,
    os::fd::AsRawFd,
    path::PathBuf,
    process::Command,
    rc::Rc,
    time::{Duration, Instant},
};

struct Screen {
    media: Option<Playback>,
    renderer: Renderer,
    window: Window,
    dimensions: (u32, u32),
    count: u64,
    total_us: u128,
    error: Option<String>,
    paused: bool,
    paused_since: Option<Instant>,
    released: bool,
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.window.bind();
    }
}
impl Screen {
    fn new(window: Window, dimensions: (u32, u32)) -> Result<Self> {
        Ok(Self {
            media: None,
            renderer: Renderer::new()?,
            window,
            dimensions,
            count: 0,
            total_us: 0,
            error: None,
            paused: false,
            paused_since: None,
            released: false,
        })
    }
    fn reset(&mut self) {
        let _ = self.window.bind();
        self.media = None;
        self.error = None;
        self.count = 0;
        self.total_us = 0;
        self.paused_since = None;
        self.released = false;
    }
}
struct Session {
    screens: HashMap<u32, Screen>,
    context: Option<Rc<Context>>,
    display: Display,
    policy: Policy,
    node: Option<PathBuf>,
    errors: HashMap<u32, String>,
    owner: Option<String>,
}
struct Settings {
    config: Config,
    paused: bool,
    quit: bool,
    handoff: bool,
}
fn shell(stop: bool) -> Result<()> {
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
impl Drop for Settings {
    fn drop(&mut self) {
        if self.handoff
            && let Err(e) = shell(false)
        {
            eprintln!("restore: {e}")
        }
    }
}
impl Session {
    fn connect() -> Result<Self> {
        let policy = Policy::new();
        let owner = policy.background_owner()?;
        Ok(Self {
            screens: HashMap::new(),
            context: None,
            display: Display::connect()?,
            policy,
            owner,
            node: config::amd_node(),
            errors: HashMap::new(),
        })
    }
    fn update(&mut self, s: &mut Settings) -> Result<Option<Instant>> {
        self.display.dispatch()?;
        if self.owner.is_some() && !s.handoff {
            return Ok(None);
        }
        self.screens
            .retain(|id, _| self.display.outputs.iter().any(|o| o.id == *id));
        self.errors
            .retain(|id, _| self.display.outputs.iter().any(|o| o.id == *id));
        let mut next: Option<Instant> = None;
        for i in 0..self.display.outputs.len() {
            let o = &self.display.outputs[i];
            let id = o.id;
            let (w, h) = (o.width, o.height);
            if w == 0 || h == 0 || self.errors.contains_key(&id) {
                continue;
            }
            let c = &s.config;
            let Some(path) = c.source(&o.name) else {
                if self.screens.remove(&id).is_some() {
                    self.display.unmap(id);
                }
                continue;
            };
            let battery = self.policy.on_battery();
            let paused = s.paused
                || !o.powered
                || self.policy.suspended()
                || (c.pause_on_fullscreen && self.policy.covered(&o.name))
                || (battery && c.pause_on_battery);
            let now = Instant::now();
            let mut release_deadline: Option<Instant> = None;
            if let Some(screen) = self.screens.get_mut(&id) {
                screen.paused = paused;
                if paused {
                    screen.paused_since.get_or_insert(now);
                } else {
                    screen.paused_since = None;
                }
                if let Some(media) = &mut screen.media {
                    media.pause(now, paused);
                    let idle = Duration::from_secs(c.idle_release_secs);
                    if paused && c.idle_release_secs > 0 && !media.released {
                        release_deadline = screen.paused_since.and_then(|t| t.checked_add(idle));
                        if screen
                            .paused_since
                            .is_some_and(|t| now.duration_since(t) >= idle)
                            && screen.window.bind().is_ok()
                        {
                            screen.renderer.release();
                            media.unload();
                            screen.released = true;
                            // SAFETY: glibc releases free pages, never live buffers.
                            unsafe {
                                libc::malloc_trim(0);
                            }
                        }
                    }
                }
            }
            if let Some(t) = release_deadline {
                next = Some(next.map_or(t, |prev| prev.min(t)));
            }
            if paused || !o.ready {
                continue;
            }
            match self.present(i, path, c, battery) {
                Ok(Some(t)) => next = Some(next.map_or(t, |prev| prev.min(t))),
                Ok(None) => (),
                Err(e) => {
                    eprintln!("output {id}: {e:#}");
                    self.errors.insert(id, format!("{e:#}"));
                    if let Some(screen) = self.screens.get_mut(&id) {
                        screen.reset();
                    }
                }
            }
        }
        self.display.flush()?;
        if s.handoff
            && (!self.errors.is_empty()
                || self
                    .display
                    .outputs
                    .iter()
                    .any(|o| s.config.source(&o.name).is_none()))
        {
            for (id, screen) in self.screens.drain() {
                drop(screen);
                self.display.unmap(id);
            }
            self.display.flush()?;
            shell(false)?;
            s.handoff = false;
        }
        if self.screens.is_empty() {
            self.context = None;
        }
        Ok(next)
    }
    fn present(
        &mut self,
        i: usize,
        path: &str,
        c: &Config,
        battery: bool,
    ) -> Result<Option<Instant>> {
        let o = &self.display.outputs[i];
        let (id, w, h) = (o.id, o.width, o.height);
        let cap = c.cap(&o.name, battery);
        if let std::collections::hash_map::Entry::Vacant(slot) = self.screens.entry(id) {
            if self.context.is_none() {
                self.context = Some(Context::new(self.display.raw())?)
            }
            let Some(ctx) = &self.context else {
                bail!("EGL unavailable")
            };
            slot.insert(Screen::new(ctx.window(&o.surface, w, h)?, (w, h))?);
        }
        let Some(screen) = self.screens.get_mut(&id) else {
            bail!("missing output")
        };
        if screen.media.is_none() {
            screen.window.bind()?;
            let node = if c.hardware_acceleration {
                self.node.as_deref()
            } else {
                None
            };
            screen.media = Some(Playback::open(path, node)?);
        }
        let Some(media) = &mut screen.media else {
            bail!("missing source")
        };
        if media.released {
            screen.window.bind()?;
            let node = if c.hardware_acceleration {
                self.node.as_deref()
            } else {
                None
            };
            media.reload(path, node)?;
            screen.released = false;
        }
        let due = media.deadline(c.speed)?;
        let advance = due.is_some_and(|t| t <= Instant::now());
        let resize = screen.dimensions != (w, h);
        if !advance && !resize {
            return Ok(due);
        }
        let start = Instant::now();
        screen.window.bind()?;
        if resize {
            screen.window.resize(w, h);
            screen.dimensions = (w, h)
        }
        if let Err(e) = media.draw(&mut screen.renderer, w, h, c, advance) {
            if media.backend != "vaapi-dmabuf" || screen.count != 0 {
                return Err(e);
            }
            let reason = format!("DMA-BUF import unavailable: {e:#}; software decode");
            eprintln!("{reason}");
            screen.error = Some(reason);
            *media = Playback::open(path, None)?;
            media.draw(&mut screen.renderer, w, h, c, true)?;
        }
        self.display.request_frame(id);
        screen.window.swap()?;
        screen.total_us += start.elapsed().as_micros();
        screen.count += 1;
        if advance {
            media.advance(cap, c.speed)?
        }
        if screen.count == 1 {
            // SAFETY: glibc releases free pages, never live buffers. Only trim at source changes.
            unsafe {
                libc::malloc_trim(0);
            }
        }
        Ok(None)
    }
    fn status(&self, s: &Settings) -> String {
        let mut result = format!(
            "pid={} profile={:?} paused={} battery={} handoff={}",
            std::process::id(),
            s.config.profile,
            s.paused,
            self.policy.on_battery(),
            s.handoff
        );
        if let Some(owner) = &self.owner
            && !s.handoff
        {
            let _ = write!(result, " blocked_by={owner}");
        }
        for o in &self.display.outputs {
            let _ = write!(
                result,
                "\n{} {}x{} power={} ",
                o.name, o.width, o.height, o.powered
            );
            if let Some(error) = self.errors.get(&o.id) {
                let _ = write!(result, "error={error}");
            } else if let Some(t) = self.screens.get(&o.id)
                && let Some(m) = &t.media
            {
                let _ = write!(
                    result,
                    "{} source={}x{} frames={} late_8ms={} skipped={} submit_us={} paused={} released={} {}",
                    m.backend,
                    m.size.0,
                    m.size.1,
                    t.count,
                    m.late,
                    m.skipped,
                    t.total_us / u128::from(t.count.max(1)),
                    t.paused,
                    t.released,
                    t.error.as_deref().unwrap_or("")
                );
                if let Some(t) = &o.timings {
                    let _ = write!(
                        result,
                        "presented_total={} discarded_total={} last_interval_us={}",
                        t.presented, t.discarded, t.interval_us
                    );
                }
            } else {
                result.push_str("idle")
            }
        }
        result
    }
    fn command(&mut self, s: &mut Settings, args: Vec<String>) -> Result<String> {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let mut c = s.config.clone();
        let mut reset = false;
        match args.as_slice() {
            ["status"] | ["list-monitors"] => return Ok(self.status(s)),
            ["pid"] => return Ok(std::process::id().to_string()),
            ["stop"] => s.quit = true,
            ["pause"] => s.paused = true,
            ["resume"] => s.paused = false,
            ["toggle"] => s.paused = !s.paused,
            ["reload"] => {
                c = Config::load()?;
                reset = true;
            }
            ["set", path] => {
                c.wallpaper = Some((*path).into());
                for m in c.monitors.values_mut() {
                    m.wallpaper = None
                }
                reset = true;
            }
            ["set", path, "--monitor", name] => {
                ensure!(
                    self.display.outputs.iter().any(|o| o.name == *name),
                    "unknown monitor"
                );
                c.monitors.entry((*name).into()).or_default().wallpaper = Some((*path).into());
            }
            ["profile", p] => {
                c.profile = match *p {
                    "balanced" => Profile::Balanced,
                    "ultra-saver" => Profile::UltraSaver,
                    "quality" => Profile::Quality,
                    "performance" => Profile::Performance,
                    "custom" => Profile::Custom,
                    _ => bail!("invalid profile"),
                }
            }
            ["set-fps", fps] => {
                c.profile = Profile::Custom;
                c.max_fps = Some(fps.parse()?);
            }
            ["handoff"] => {
                self.owner = self.policy.background_owner()?;
                ensure!(
                    !s.handoff
                        && self.owner.as_deref() == Some("omarchy-background")
                        && !self.display.outputs.is_empty()
                        && self
                            .display
                            .outputs
                            .iter()
                            .all(|o| s.config.source(&o.name).is_some()),
                    "requires Omarchy's still background alone and media configured on every output"
                );
                self.errors.clear();
                shell(true)?;
                s.handoff = true;
            }
            ["restore"] => {
                if s.handoff {
                    shell(false)?;
                    s.handoff = false;
                }
                s.quit = true;
            }
            _ => bail!("unknown command or invalid arguments"),
        }
        if matches!(
            args.first(),
            Some(&"set" | &"set-fps" | &"reload" | &"profile")
        ) {
            c.validate()?;
            for o in &self.display.outputs {
                if reset
                    || s.config.source(&o.name) != c.source(&o.name)
                    || matches!(args.as_slice(),["set",_,"--monitor",name] if *name==o.name)
                {
                    self.errors.remove(&o.id);
                    if let Some(screen) = self.screens.get_mut(&o.id) {
                        screen.reset()
                    }
                }
            }
            s.config = c;
        }
        Ok("OK".into())
    }
}
fn poll(fds: &mut [libc::pollfd], deadline: Option<Instant>) -> Result<()> {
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
fn watch(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}
fn signals() -> Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;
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
        Ok(std::os::fd::OwnedFd::from_raw_fd(fd))
    }
}
pub fn run() -> Result<()> {
    let signals = signals()?;
    let server = Server::bind()?;
    let mut settings = Settings {
        config: Config::load()?,
        paused: false,
        quit: false,
        handoff: false,
    };
    let mut session = Session::connect()?;
    let mut fds = Vec::with_capacity(8);
    while !settings.quit {
        let deadline = match session.update(&mut settings) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("Wayland disconnected: {e:#}");
                drop(session);
                if settings.handoff {
                    shell(false)?;
                    settings.handoff = false;
                }
                loop {
                    let mut stop = [watch(signals.as_raw_fd())];
                    poll(&mut stop, Some(Instant::now() + Duration::from_secs(2)))?;
                    if stop[0].revents != 0 {
                        return Ok(());
                    }
                    if let Ok(new) = Session::connect() {
                        session = new;
                        break;
                    }
                }
                continue;
            }
        };
        fds.clear();
        fds.extend([
            watch(signals.as_raw_fd()),
            watch(server.listener.as_raw_fd()),
            watch(session.display.fd()),
        ]);
        fds.extend(session.policy.fds().map(watch));
        poll(&mut fds, deadline)?;
        if fds[0].revents != 0 {
            break;
        }
        if fds[1].revents != 0
            && let Err(e) = server.handle(|args| session.command(&mut settings, args))
        {
            eprintln!("IPC: {e}")
        }
        for fd in &fds[3..] {
            if fd.revents != 0 {
                session.policy.dispatch(fd.fd)
            }
        }
    }
    Ok(())
}
