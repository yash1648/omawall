use crate::{
    config::{self, Config, Profile},
    ipc::Server,
    platform::{self, Display, GlContext, GlWindow, HdrKind, Policy, Signals},
    playback::Playback,
    render::Renderer,
};
use anyhow::{Result, bail, ensure};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

/// Identical video/image sources share one decoder across outputs; anything
/// else (procedural shaders) stays per-screen.
#[derive(Clone, PartialEq, Eq, Hash)]
enum GroupKey {
    Shared(String, Option<PathBuf>, bool, bool, bool),
    Own(u32, String, Option<PathBuf>, bool, bool, bool),
}
struct Group {
    player: Playback,
    presented: HashMap<u32, u64>,
    adaptive: Adaptive,
}

/// Opt-in Adaptive profile state machine, per shared-source group. Steps the
/// presentation FPS cap down only under sustained measured lateness
/// (>=10% of a 60-frame window started >8 ms past its PTS deadline) and back
/// up only after three consecutive clean windows, so the level cannot flap.
/// Scope: presentation-rate adaptation only — skipped frames are still
/// decoded, so decode CPU does not drop; render/submit load does.
#[derive(Default)]
struct Adaptive {
    level: usize,
    presents: u64,
    late: u64,
    clean: u32,
    seen_late: u64,
}
const ADAPTIVE_CAPS: [Option<u32>; 4] = [None, Some(60), Some(30), Some(15)];
impl Adaptive {
    fn cap(&self) -> Option<u32> {
        ADAPTIVE_CAPS[self.level]
    }
    fn label(&self) -> String {
        self.cap().map_or_else(|| "full".into(), |v| v.to_string())
    }
    /// Feed the player's cumulative late counter after an advancing present.
    fn observe_total(&mut self, total_late: u64) {
        let was_late = total_late > self.seen_late;
        self.seen_late = total_late;
        self.presents += 1;
        self.late += u64::from(was_late);
        if self.presents >= 60 {
            if self.late * 10 >= self.presents {
                self.level = (self.level + 1).min(ADAPTIVE_CAPS.len() - 1);
                self.clean = 0;
            } else if self.late == 0 {
                self.clean += 1;
                if self.clean >= 3 && self.level > 0 {
                    self.level -= 1;
                    self.clean = 0;
                }
            } else {
                self.clean = 0;
            }
            self.presents = 0;
            self.late = 0;
        }
    }
}
fn min_cap(a: Option<u32>, b: Option<u32>) -> Option<u32> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

struct Screen {
    group: Option<GroupKey>,
    renderer: Renderer,
    window: GlWindow,
    dimensions: (u32, u32),
    count: u64,
    total_us: u128,
    error: Option<String>,
    paused: bool,
    paused_since: Option<Instant>,
    released: bool,
    presented_gen: u64,
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = self.window.bind();
    }
}
impl Screen {
    fn new(window: GlWindow, dimensions: (u32, u32), ten_bit: bool) -> Result<Self> {
        let mut renderer = Renderer::new(platform::proc_address, platform::IS_GLES)?;
        renderer.set_ten_bit(ten_bit);
        Ok(Self {
            group: None,
            renderer,
            window,
            dimensions,
            count: 0,
            total_us: 0,
            error: None,
            paused: false,
            paused_since: None,
            released: false,
            presented_gen: 0,
        })
    }
    fn reset(&mut self) {
        let _ = self.window.bind();
        self.group = None;
        self.error = None;
        self.count = 0;
        self.total_us = 0;
        self.paused_since = None;
        self.released = false;
        self.presented_gen = 0;
    }
}
struct Session {
    groups: HashMap<GroupKey, Group>,
    screens: HashMap<u32, Screen>,
    context: Option<Rc<GlContext>>,
    display: Display,
    policy: Policy,
    node: Option<PathBuf>,
    errors: HashMap<u32, String>,
    owner: Option<String>,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(screen) = self.screens.values().next() {
            let _ = screen.window.bind();
        }
        self.groups.clear();
    }
}
struct Settings {
    config: Config,
    paused: bool,
    quit: bool,
    handoff: bool,
    /// Mirrors `handoff` for the delayed re-assert thread (see run()).
    handoff_live: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for Settings {
    fn drop(&mut self) {
        // Cancel any pending re-assert first, then unsuspend as before.
        self.handoff_live
            .store(false, std::sync::atomic::Ordering::SeqCst);
        if self.handoff
            && let Err(e) = platform::handoff(false)
        {
            eprintln!("restore: {e}")
        }
    }
}

/// A predecessor daemon's teardown can unsuspend the stock background
/// *after* this daemon's startup handoff (restart race), leaving the new
/// daemon believing handoff=true while stock paints over it. Re-assert
/// suspension once after a grace period, unless handoff was since revoked.
fn schedule_suspend_reassert(live: std::sync::Arc<std::sync::atomic::AtomicBool>) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        if live.load(std::sync::atomic::Ordering::SeqCst)
            && let Err(e) = platform::handoff(true)
        {
            eprintln!("handoff re-assert: {e}");
        }
    });
}
impl Session {
    fn connect() -> Result<Self> {
        let policy = Policy::new();
        let owner = policy.background_owner()?;
        Ok(Self {
            screens: HashMap::new(),
            groups: HashMap::new(),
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
        let outputs = self.display.outputs();
        let live_ids: HashSet<u32> = outputs.iter().map(|o| o.id).collect();
        let referenced: HashSet<GroupKey> = self
            .screens
            .iter()
            .filter(|(id, _)| live_ids.contains(id))
            .filter_map(|(_, s)| s.group.clone())
            .collect();
        if self.groups.keys().any(|k| !referenced.contains(k)) {
            if let Some(screen) = self.screens.values().next() {
                let _ = screen.window.bind();
            }
            self.groups.retain(|k, _| referenced.contains(k));
        }
        self.screens.retain(|id, _| live_ids.contains(id));
        self.errors.retain(|id, _| live_ids.contains(id));
        let mut next: Option<Instant> = None;
        for o in &outputs {
            let id = o.id;
            let (w, h) = (o.width, o.height);
            if w == 0 || h == 0 || self.errors.contains_key(&id) {
                continue;
            }
            let c = &s.config;
            let Some(path) = c.source(&o.name) else {
                if let Some(screen) = self.screens.remove(&id) {
                    if let Some(key) = &screen.group
                        && !self.screens.values().any(|s| s.group.as_ref() == Some(key))
                    {
                        let _ = screen.window.bind();
                        self.groups.remove(key);
                    }
                    drop(screen);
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
            if let Some(screen) = self.screens.get_mut(&id) {
                screen.paused = paused;
                if paused {
                    screen.paused_since.get_or_insert(now);
                } else {
                    screen.paused_since = None;
                }
                // Texture-only idle release for this screen; the shared
                // player is unloaded by the group pass below once every
                // member has been paused past the timeout.
                let idle = Duration::from_secs(c.idle_release_secs);
                if paused
                    && c.idle_release_secs > 0
                    && !screen.released
                    && screen
                        .paused_since
                        .is_some_and(|t| now.duration_since(t) >= idle)
                    && screen.window.bind().is_ok()
                {
                    screen.renderer.release();
                    screen.released = true;
                }
            }
            if paused || !o.ready {
                continue;
            }
            match self.present(id, &o.name, (w, h), path, c, battery) {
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
        // Group pass: clock pause/rebase and idle unload are group-wide.
        // A group unloads only when every member has been paused past the
        // timeout; the deadline wakes ppoll exactly then (no polling).
        let now = Instant::now();
        let idle = Duration::from_secs(s.config.idle_release_secs);
        let keys: Vec<GroupKey> = self.groups.keys().cloned().collect();
        for key in keys {
            let members: Vec<u32> = self
                .screens
                .iter()
                .filter(|(_, scr)| scr.group.as_ref() == Some(&key))
                .map(|(mid, _)| *mid)
                .collect();
            if members.is_empty() {
                continue;
            }
            let all_paused = members
                .iter()
                .all(|mid| self.screens.get(mid).is_some_and(|s| s.paused));
            let latest_paused = members
                .iter()
                .filter_map(|mid| self.screens.get(mid).and_then(|s| s.paused_since))
                .max();
            let mut deadline: Option<Instant> = None;
            let mut unload = false;
            if let Some(group) = self.groups.get_mut(&key) {
                group.player.pause(now, all_paused);
                if all_paused
                    && s.config.idle_release_secs > 0
                    && !group.player.released
                    && let Some(t0) = latest_paused
                {
                    deadline = t0.checked_add(idle);
                    unload = deadline.is_some_and(|d| now >= d);
                }
                if unload {
                    group.presented.clear();
                }
            }
            if unload {
                // Bind a member window first: dropping a shader player
                // (Own groups) destroys GL objects.
                if let Some(&mid) = members.first()
                    && let Some(scr) = self.screens.get_mut(&mid)
                {
                    let _ = scr.window.bind();
                }
                if let Some(group) = self.groups.get_mut(&key) {
                    group.player.unload();
                }
                platform::reclaim_memory();
            }
            if let Some(t) = deadline {
                next = Some(next.map_or(t, |prev| prev.min(t)));
            }
        }
        self.display.flush()?;
        if s.handoff
            && (!self.errors.is_empty()
                || outputs.iter().any(|o| s.config.source(&o.name).is_none()))
        {
            if let Some(screen) = self.screens.values().next() {
                let _ = screen.window.bind();
            }
            self.groups.clear();
            for (id, screen) in self.screens.drain() {
                drop(screen);
                self.display.unmap(id);
            }
            self.display.flush()?;
            s.handoff_live
                .store(false, std::sync::atomic::Ordering::SeqCst);
            platform::handoff(false)?;
            s.handoff = false;
        }
        if self.screens.is_empty() {
            self.context = None;
        }
        Ok(next)
    }
    fn present(
        &mut self,
        id: u32,
        name: &str,
        (w, h): (u32, u32),
        path: &str,
        c: &Config,
        battery: bool,
    ) -> Result<Option<Instant>> {
        let cap = c.cap(name, battery);
        if let std::collections::hash_map::Entry::Vacant(slot) = self.screens.entry(id) {
            if self.context.is_none() {
                self.context = Some(self.display.create_gl_context()?)
            }
            let Some(ctx) = &self.context else {
                bail!("GL context unavailable")
            };
            let ten_bit = ctx.ten_bit();
            slot.insert(Screen::new(
                self.display.create_window(ctx, id, w, h)?,
                (w, h),
                ten_bit,
            )?);
        }
        let hwaccel = c.hardware_acceleration;
        let node_owned: Option<PathBuf> = if hwaccel { self.node.clone() } else { None };
        let nvdec_owned = c.nvdec_enabled();
        let audio_owned = c.audio;
        let ext = Path::new(path)
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let key = if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "mp4" | "mkv" | "webm" | "m4v"
        ) {
            GroupKey::Shared(
                path.to_string(),
                node_owned.clone(),
                hwaccel,
                nvdec_owned,
                audio_owned,
            )
        } else {
            GroupKey::Own(
                id,
                path.to_string(),
                node_owned.clone(),
                hwaccel,
                nvdec_owned,
                audio_owned,
            )
        };
        let Some(screen) = self.screens.get_mut(&id) else {
            bail!("missing output")
        };
        if screen.group.as_ref() != Some(&key) {
            screen.window.bind()?;
            if let std::collections::hash_map::Entry::Vacant(slot) = self.groups.entry(key.clone())
            {
                slot.insert(Group {
                    player: Playback::open(
                        path,
                        node_owned.as_deref(),
                        hwaccel,
                        nvdec_owned,
                        audio_owned,
                    )?,
                    presented: HashMap::new(),
                    adaptive: Adaptive::default(),
                });
            }
            screen.group = Some(key.clone());
        }
        let Some(group) = self.groups.get_mut(&key) else {
            bail!("missing source group")
        };
        let media = &mut group.player;
        if media.released {
            screen.window.bind()?;
            media.reload(
                path,
                node_owned.as_deref(),
                hwaccel,
                nvdec_owned,
                audio_owned,
            )?;
            group.presented.clear();
            screen.released = false;
        }
        if media.finished() && (screen.count == 0 || screen.released) {
            // Still image already presented (and dropped) for other members;
            // this screen has no copy. Reopen once to serve it.
            screen.window.bind()?;
            *media = Playback::open(
                path,
                node_owned.as_deref(),
                hwaccel,
                nvdec_owned,
                audio_owned,
            )?;
            group.presented.clear();
        }
        // Point the surface color description at the source's transfer (HDR
        // passthrough) only when the output/compositor/buffers can carry it;
        // otherwise unset it so the compositor does not interpret SDR as HDR.
        let target = hdr_target(
            media.transfer(),
            c.hdr_passthrough,
            screen.renderer.ten_bit(),
        );
        let passthrough = self.display.surface_hdr(id, target) && target.is_some();
        screen.renderer.set_hdr_passthrough(passthrough);
        let due = media.deadline(c.speed)?;
        let advance = due.is_some_and(|t| t <= Instant::now());
        let resize = screen.dimensions != (w, h);
        let new_generation = media.has_current() && media.generation() != screen.presented_gen;
        if !advance && !resize && !new_generation {
            return Ok(due);
        }
        let start = Instant::now();
        screen.window.bind()?;
        if resize {
            screen.window.resize(w, h);
            screen.dimensions = (w, h)
        }
        let mut fell_back = false;
        if let Err(e) = media.present(&mut screen.renderer, w, h, c, advance) {
            if media.backend != "vaapi-dmabuf" || screen.count != 0 {
                return Err(e);
            }
            let reason = format!("DMA-BUF import unavailable: {e:#}; software decode");
            eprintln!("{reason}");
            screen.error = Some(reason);
            *media = Playback::open(path, None, false, false, audio_owned)?;
            fell_back = true;
            media.present(&mut screen.renderer, w, h, c, true)?;
        }
        let frame_gen = media.generation();
        group.presented.insert(id, frame_gen);
        screen.presented_gen = frame_gen;
        if advance || fell_back {
            screen.released = false;
        }
        self.display.request_frame(id);
        screen.window.swap()?;
        screen.total_us += start.elapsed().as_micros();
        screen.count += 1;
        let first_frame = screen.count == 1;
        if fell_back {
            group.presented.clear();
            group.presented.insert(id, media.generation());
            screen.presented_gen = media.generation();
        }
        if advance || fell_back {
            if advance && c.profile == Profile::Adaptive {
                group.adaptive.observe_total(media.late);
            }
            let effective = if c.profile == Profile::Adaptive {
                min_cap(cap, group.adaptive.cap())
            } else {
                cap
            };
            media.advance(effective, c.speed)?
        }
        // Release the retained CPU frame once every member presented this
        // generation; each renderer keeps its own GPU copy meanwhile.
        let gen_after = media.generation();
        let all_presented = self
            .screens
            .iter()
            .filter(|(_, s)| s.group.as_ref() == Some(&key))
            .all(|(mid, _)| group.presented.get(mid) == Some(&gen_after));
        if all_presented {
            media.drop_current();
        }
        if first_frame {
            platform::reclaim_memory();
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
        for o in &self.display.outputs() {
            let _ = write!(
                result,
                "\n{} {}x{} power={} ",
                o.name, o.width, o.height, o.powered
            );
            if let Some(error) = self.errors.get(&o.id) {
                let _ = write!(result, "error={error}");
            } else if let Some(t) = self.screens.get(&o.id)
                && let Some(key) = &t.group
                && let Some(g) = self.groups.get(key)
            {
                let m = &g.player;
                let shared = self
                    .screens
                    .values()
                    .filter(|s| s.group.as_ref() == Some(key))
                    .count();
                let adaptive_fps = if s.config.profile == Profile::Adaptive {
                    g.adaptive.label()
                } else {
                    "off".to_string()
                };
                let renderer = if cfg!(target_os = "linux") {
                    "gles3"
                } else {
                    "gl33"
                };
                let _ = write!(
                    result,
                    "{} hdr={} audio={} source={}x{} frames={} late_8ms={} skipped={} submit_us={} paused={} released={} shared={} adaptive_fps={} renderer={} frame_transfer={} {}",
                    m.backend,
                    t.renderer.transfer,
                    m.audio_state(),
                    m.size.0,
                    m.size.1,
                    t.count,
                    m.late,
                    m.skipped,
                    t.total_us / u128::from(t.count.max(1)),
                    t.paused,
                    m.released,
                    shared,
                    adaptive_fps,
                    renderer,
                    m.frame_transfer(),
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
    fn reset_adaptive(&mut self) {
        for g in self.groups.values_mut() {
            g.adaptive = Adaptive::default();
        }
    }
    fn command(&mut self, s: &mut Settings, args: Vec<String>) -> Result<String> {
        let args: Vec<_> = args.iter().map(String::as_str).collect();
        let mut c = s.config.clone();
        let mut reset = false;
        let outputs = self.display.outputs();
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
                ensure!(outputs.iter().any(|o| o.name == *name), "unknown monitor");
                c.monitors.entry((*name).into()).or_default().wallpaper = Some((*path).into());
            }
            ["profile", p] => {
                c.profile = match *p {
                    "balanced" => Profile::Balanced,
                    "ultra-saver" => Profile::UltraSaver,
                    "quality" => Profile::Quality,
                    "performance" => Profile::Performance,
                    "adaptive" => Profile::Adaptive,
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
                        && !outputs.is_empty()
                        && outputs.iter().all(|o| s.config.source(&o.name).is_some()),
                    "requires Omarchy's still background alone and media configured on every output"
                );
                self.errors.clear();
                platform::handoff(true)?;
                s.handoff = true;
                s.handoff_live
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                schedule_suspend_reassert(std::sync::Arc::clone(&s.handoff_live));
                // Remember consent so autostart/reboots hand off on their own.
                match config::persist_auto_handoff(true) {
                    Ok(()) => s.config.auto_handoff = true,
                    Err(e) => eprintln!("auto_handoff persist: {e}"),
                }
            }
            ["restore"] => {
                if s.handoff {
                    s.handoff_live
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    platform::handoff(false)?;
                    s.handoff = false;
                    match config::persist_auto_handoff(false) {
                        Ok(()) => s.config.auto_handoff = false,
                        Err(e) => eprintln!("auto_handoff persist: {e}"),
                    }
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
            for o in &outputs {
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
            if c.profile == Profile::Adaptive {
                self.reset_adaptive();
            }
            s.config = c;
        }
        Ok("OK".into())
    }
}
fn hdr_target(want: Option<HdrKind>, passthrough: bool, ten_bit: bool) -> Option<HdrKind> {
    (passthrough && ten_bit).then_some(want).flatten()
}

/// Startup auto-handoff fires only with remembered consent, the stock
/// background as sole owner, and a source configured on every output.
fn should_auto_handoff(auto: bool, owner: Option<&str>, all_sourced: bool) -> bool {
    auto && owner == Some("omarchy-background") && all_sourced
}

fn try_auto_handoff(session: &Session, settings: &mut Settings) {
    let outputs = session.display.outputs();
    let all_sourced = !outputs.is_empty()
        && outputs
            .iter()
            .all(|o| settings.config.source(&o.name).is_some());
    if should_auto_handoff(
        settings.config.auto_handoff,
        session.owner.as_deref(),
        all_sourced,
    ) {
        match platform::handoff(true) {
            Ok(()) => {
                settings.handoff = true;
                settings
                    .handoff_live
                    .store(true, std::sync::atomic::Ordering::SeqCst);
                schedule_suspend_reassert(std::sync::Arc::clone(&settings.handoff_live));
            }
            Err(e) => eprintln!("auto-handoff: {e}"),
        }
    }
}

pub fn run() -> Result<()> {
    let signals = Signals::new()?;
    let server = Server::bind()?;
    let mut settings = Settings {
        config: Config::load()?,
        paused: false,
        quit: false,
        handoff: false,
        handoff_live: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
    };
    let mut session = Session::connect()?;
    // Remembered consent from a previous explicit `omawall handoff`: take
    // the desktop over automatically (e.g. autostart at login) instead of
    // staging invisibly behind the stock background.
    try_auto_handoff(&session, &mut settings);
    while !settings.quit {
        let deadline = match session.update(&mut settings) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("Display disconnected: {e:#}");
                drop(session);
                if settings.handoff {
                    settings
                        .handoff_live
                        .store(false, std::sync::atomic::Ordering::SeqCst);
                    if let Err(e) = platform::handoff(false) {
                        eprintln!("restore: {e}");
                    }
                    settings.handoff = false;
                }
                loop {
                    if signals.wait_timeout(Duration::from_secs(2))? {
                        return Ok(());
                    }
                    if let Ok(new) = Session::connect() {
                        session = new;
                        try_auto_handoff(&session, &mut settings);
                        break;
                    }
                }
                continue;
            }
        };
        let wake = session
            .display
            .wait_events(&signals, &server, &mut session.policy, deadline)?;
        if wake.quit {
            break;
        }
        if wake.ipc
            && let Err(e) = server.handle(|args| session.command(&mut settings, args))
        {
            eprintln!("IPC: {e}")
        }
        if session.policy.take_layers_changed()
            && let Ok(owner) = session.policy.background_owner()
        {
            session.owner = owner;
            if !settings.handoff {
                try_auto_handoff(&session, &mut settings);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(a: &mut Adaptive, presents: u64, late_every: u64) {
        // Observe `presents` advancing presents, marking every
        // `late_every`-th (0 = never) as late via the cumulative counter.
        let mut total = a.seen_late;
        for i in 1..=presents {
            if late_every > 0 && i % late_every == 0 {
                total += 1;
            }
            a.observe_total(total);
        }
    }

    #[test]
    fn hdr_target_clears_when_sdr_or_disabled() {
        assert_eq!(hdr_target(Some(HdrKind::Pq), true, true), Some(HdrKind::Pq));
        assert_eq!(
            hdr_target(Some(HdrKind::Hlg), true, true),
            Some(HdrKind::Hlg)
        );
        assert_eq!(hdr_target(None, true, true), None);
        assert_eq!(hdr_target(Some(HdrKind::Pq), false, true), None);
        assert_eq!(hdr_target(Some(HdrKind::Pq), true, false), None);
    }

    #[test]
    fn auto_handoff_gate() {
        assert!(should_auto_handoff(true, Some("omarchy-background"), true));
        assert!(!should_auto_handoff(
            false,
            Some("omarchy-background"),
            true
        ));
        assert!(!should_auto_handoff(true, None, true));
        assert!(!should_auto_handoff(true, Some("owe-background"), true));
        assert!(!should_auto_handoff(
            true,
            Some("omarchy-background"),
            false
        ));
    }

    #[test]
    fn adaptive_steps_down_only_under_sustained_lateness() {
        let mut a = Adaptive::default();
        assert_eq!(a.cap(), None);
        assert_eq!(a.label(), "full");
        // Clean windows never step down.
        feed(&mut a, 180, 0);
        assert_eq!(a.level, 0);
        // 10% late in a window steps down one level per bad window.
        feed(&mut a, 60, 10);
        assert_eq!(a.cap(), Some(60));
        feed(&mut a, 60, 10);
        assert_eq!(a.cap(), Some(30));
        feed(&mut a, 60, 10);
        assert_eq!(a.cap(), Some(15));
        // Floor: further bad windows stay at the lowest cap.
        feed(&mut a, 120, 1);
        assert_eq!(a.cap(), Some(15));
    }

    #[test]
    fn adaptive_steps_up_only_after_three_clean_windows() {
        let mut a = Adaptive::default();
        feed(&mut a, 60, 10);
        feed(&mut a, 60, 10);
        assert_eq!(a.level, 2);
        // One clean window is not enough (hysteresis).
        feed(&mut a, 60, 0);
        assert_eq!(a.level, 2);
        feed(&mut a, 120, 0);
        assert_eq!(a.level, 1);
        // A merely-ok (non-zero but <10%) window resets the clean streak.
        feed(&mut a, 60, 20);
        feed(&mut a, 120, 0);
        assert_eq!(a.level, 1);
        feed(&mut a, 60, 0);
        assert_eq!(a.level, 0);
        assert_eq!(a.label(), "full");
    }

    #[test]
    fn adaptive_min_cap_combines_ceilings() {
        assert_eq!(min_cap(None, None), None);
        assert_eq!(min_cap(Some(30), None), Some(30));
        assert_eq!(min_cap(None, Some(15)), Some(15));
        assert_eq!(min_cap(Some(30), Some(60)), Some(30));
        assert_eq!(min_cap(Some(15), Some(60)), Some(15));
    }
}
