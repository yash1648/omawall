//! Native Wayland xdg-shell + wl_shm GUI for Omawall (zero GUI toolkit dependencies).

mod canvas;
mod font;
mod keys;
mod thumb;

use crate::{
    config::{self, Config, Profile},
    ipc,
};
use anyhow::{Context, Result};
use canvas::{Canvas, Rect, ShmBuffers};
use font::{GLYPH_H, text_width};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    time::{Duration, Instant, UNIX_EPOCH},
};
use thumb::{THUMB_H, THUMB_W, ThumbLoader};
use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_pointer::{self, WlPointer},
        wl_registry,
        wl_seat::{self, WlSeat},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::{self, WlSurface},
    },
};
use wayland_protocols::xdg::shell::client::{
    xdg_surface::{self, XdgSurface},
    xdg_toplevel::{self, XdgToplevel},
    xdg_wm_base::{self, XdgWmBase},
};

// Palette (Omarchy dark)
const BG: u32 = 0xff0d_1017;
const SIDEBAR_BG: u32 = 0xff11_1520;
const SURFACE_TOP: u32 = 0xff18_1c28;
const SURFACE: u32 = 0xff14_1822;
const SURFACE_HOVER: u32 = 0xff21_2738;
const CARD: u32 = 0xff18_1d2a;
const INPUT_BG: u32 = 0xff0f_131c;
const BORDER: u32 = 0xff26_2d40;
const BORDER_SUBTLE: u32 = 0xff1e_2434;
const THUMB_OUTLINE: u32 = 0x22ff_ffff;
const ACCENT: u32 = 0xff7a_a2f7;
const ACCENT_DIM: u32 = 0xff23_3152;
const GREEN: u32 = 0xff9e_ce6a;
const GREEN_DIM: u32 = 0xff1d_3322;
const RED: u32 = 0xfff7_768e;
const RED_DIM: u32 = 0xff3b_1e28;
const AMBER: u32 = 0xffe0_af68;
const AMBER_DIM: u32 = 0xff39_2d1a;
const TEXT: u32 = 0xffd0_daf5;
const MUTED: u32 = 0xff7a_84a3;
const BADGE_BG: u32 = 0xd00d_1017;

const SIDEBAR_W: i32 = 228;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Wallpapers,
    Settings,
    Telemetry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaKind {
    Video,
    Image,
    Animated,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MediaFilter {
    All,
    Video,
    Image,
    Animated,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortBy {
    Name,
    Newest,
    Largest,
    VideosFirst,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InputFocus {
    None,
    Search,
    AddFolder,
}

#[derive(Clone)]
struct WallpaperItem {
    path: PathBuf,
    name: String,
    name_lower: String,
    ext: String,
    kind: MediaKind,
    folder: PathBuf,
    folder_label: String,
    size_bytes: u64,
    mtime_secs: u64,
}

#[derive(Clone)]
enum HitAction {
    Tab(Tab),
    StartOrRestart,
    Stop,
    TogglePause,
    ToggleHandoff,
    ToggleAutostart,
    SelectMonitor(Option<String>),
    SetWallpaper(PathBuf),
    ToggleSaveOnPick,
    RefreshWallpapers,
    FocusSearch,
    ClearSearch,
    FilterMedia(MediaFilter),
    FilterFolder(Option<PathBuf>),
    SetSort(SortBy),
    ResetFilters,
    StartAddFolder,
    SubmitAddFolder,
    CancelAddFolder,
    RemoveCustomFolder(PathBuf),
    SetProfile(Profile),
    SetMaxFps(Option<u32>),
    ToggleFullscreenPause,
    ToggleBatteryPause,
    ToggleAudio,
    ToggleHdr,
    ToggleAutoHandoff,
    SaveConfig,
}

#[derive(Clone, Default)]
struct EngineStatus {
    running: bool,
    pid: Option<u32>,
    profile: String,
    paused: bool,
    handoff: bool,
    blocked_by: Option<String>,
    outputs: Vec<OutputTelemetry>,
}

#[derive(Clone)]
struct OutputTelemetry {
    name: String,
    mode: String,
    fields: String,
}

struct App {
    _compositor: WlCompositor,
    shm: WlShm,
    surface: WlSurface,
    _xdg_surface: XdgSurface,
    _toplevel: XdgToplevel,
    _seat: Option<WlSeat>,
    pointer: Option<WlPointer>,
    keyboard: Option<WlKeyboard>,
    buffers: Option<ShmBuffers>,
    canvas: Canvas,
    configured: bool,
    dirty: bool,
    quit: bool,
    width: i32,
    height: i32,
    pending_w: i32,
    pending_h: i32,
    mouse_x: i32,
    mouse_y: i32,
    shift: bool,
    scroll_y: i32,
    max_scroll: i32,
    sidebar_scroll: i32,

    tab: Tab,
    config: Config,
    status: EngineStatus,
    autostart_enabled: bool,
    monitors: Vec<String>,
    selected_monitor: Option<String>,
    save_on_pick: bool,

    custom_dirs: Vec<PathBuf>,
    all_items: Vec<WallpaperItem>,
    thumbs: HashMap<PathBuf, Option<Vec<u32>>>,
    loader: ThumbLoader,

    search: String,
    focus: InputFocus,
    folder_input: String,
    media_filter: MediaFilter,
    folder_filter: Option<PathBuf>,
    sort_by: SortBy,

    hits: Vec<(Rect, HitAction)>,
    toast: String,
    toast_is_err: bool,
    last_poll: Instant,
}

impl App {
    fn refresh_wallpapers(&mut self) {
        let mut paths = crate::candidates().unwrap_or_default();
        let mut seen: HashSet<PathBuf> = paths
            .iter()
            .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()))
            .collect();

        for dir in &self.custom_dirs {
            collect_dir_media(dir, 4, &mut seen, &mut paths);
        }

        if let Some(cur) = &self.config.wallpaper {
            let p = PathBuf::from(cur);
            if p.is_file() {
                let k = p.canonicalize().unwrap_or_else(|_| p.clone());
                if seen.insert(k) {
                    paths.insert(0, p);
                }
            }
        }

        let mut items = Vec::with_capacity(paths.len());
        for p in paths {
            if !self.thumbs.contains_key(&p) {
                self.loader.request(p.clone());
            }
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_uppercase)
                .unwrap_or_else(|| "FILE".into());
            let kind = match ext.as_str() {
                "MP4" | "MKV" | "WEBM" | "M4V" => MediaKind::Video,
                "GIF" => MediaKind::Animated,
                _ => MediaKind::Image,
            };
            let folder = p.parent().map(Path::to_path_buf).unwrap_or_default();
            let folder_label = folder
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "/".into());
            let meta = fs::metadata(&p).ok();
            let size_bytes = meta.as_ref().map_or(0, |m| m.len());
            let mtime_secs = meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            items.push(WallpaperItem {
                path: p,
                name_lower: name.to_ascii_lowercase(),
                name,
                ext,
                kind,
                folder,
                folder_label,
                size_bytes,
                mtime_secs,
            });
        }
        self.all_items = items;
        self.dirty = true;
    }

    fn filtered_items(&self) -> Vec<&WallpaperItem> {
        let q = self.search.trim().to_ascii_lowercase();
        let mut out: Vec<&WallpaperItem> = self
            .all_items
            .iter()
            .filter(|it| match self.media_filter {
                MediaFilter::All => true,
                MediaFilter::Video => it.kind == MediaKind::Video,
                MediaFilter::Image => it.kind == MediaKind::Image,
                MediaFilter::Animated => it.kind == MediaKind::Animated,
            })
            .filter(|it| self.folder_filter.as_ref().is_none_or(|f| &it.folder == f))
            .filter(|it| {
                q.is_empty()
                    || it.name_lower.contains(&q)
                    || it.folder_label.to_ascii_lowercase().contains(&q)
            })
            .collect();

        match self.sort_by {
            SortBy::Name => out.sort_by(|a, b| a.name_lower.cmp(&b.name_lower)),
            SortBy::Newest => out.sort_by_key(|a| std::cmp::Reverse(a.mtime_secs)),
            SortBy::Largest => out.sort_by_key(|a| std::cmp::Reverse(a.size_bytes)),
            SortBy::VideosFirst => out.sort_by(|a, b| {
                let rank = |k: MediaKind| match k {
                    MediaKind::Video => 0,
                    MediaKind::Animated => 1,
                    MediaKind::Image => 2,
                };
                rank(a.kind)
                    .cmp(&rank(b.kind))
                    .then_with(|| a.name_lower.cmp(&b.name_lower))
            }),
        }
        out
    }

    fn refresh_status(&mut self) {
        self.autostart_enabled = crate::autostart_status().contains("enabled=enabled");
        let mut st = EngineStatus::default();
        if let Ok(reply) = ipc::call(&["status".into()]) {
            st.running = true;
            for (idx, line) in reply.lines().enumerate() {
                if idx == 0 {
                    for tok in line.split_whitespace() {
                        if let Some(v) = tok.strip_prefix("pid=") {
                            st.pid = v.parse().ok();
                        } else if let Some(v) = tok.strip_prefix("profile=") {
                            st.profile = v.to_string();
                        } else if let Some(v) = tok.strip_prefix("paused=") {
                            st.paused = v == "true";
                        } else if let Some(v) = tok.strip_prefix("handoff=") {
                            st.handoff = v == "true";
                        } else if let Some(v) = tok.strip_prefix("blocked_by=") {
                            st.blocked_by = Some(v.to_string());
                        }
                    }
                } else {
                    let mut parts = line.splitn(3, ' ');
                    let name = parts.next().unwrap_or("").to_string();
                    let mode = parts.next().unwrap_or("").to_string();
                    let fields = parts.next().unwrap_or("").to_string();
                    if !name.is_empty() {
                        st.outputs.push(OutputTelemetry { name, mode, fields });
                    }
                }
            }
            self.monitors = st.outputs.iter().map(|o| o.name.clone()).collect();
        } else if let Ok(raw) = ipc::call(&["list-monitors".into()]) {
            self.monitors = raw.lines().map(|l| l.trim().to_string()).collect();
        } else if let Ok(d) = crate::display::Display::connect() {
            self.monitors = d.outputs.iter().map(|o| o.name.clone()).collect();
        }
        if let Some(sel) = &self.selected_monitor
            && !self.monitors.iter().any(|m| m == sel)
        {
            self.selected_monitor = None;
        }
        self.status = st;
        self.last_poll = Instant::now();
        self.dirty = true;
    }

    fn set_toast(&mut self, msg: impl Into<String>, is_err: bool) {
        self.toast = msg.into();
        self.toast_is_err = is_err;
        self.dirty = true;
    }

    fn handle_action(&mut self, action: HitAction) {
        match action {
            HitAction::Tab(t) => {
                self.tab = t;
                self.focus = InputFocus::None;
                self.dirty = true;
            }
            HitAction::StartOrRestart => {
                let was_running = self.status.running;
                let res = if was_running {
                    crate::restart()
                } else {
                    crate::start()
                };
                match res {
                    Ok(()) => self.set_toast(
                        if was_running {
                            "Engine restarted"
                        } else {
                            "Engine started"
                        },
                        false,
                    ),
                    Err(e) => self.set_toast(format!("Start failed: {e:#}"), true),
                }
                self.refresh_status();
            }
            HitAction::Stop => match ipc::call(&["stop".into()]) {
                Ok(m) => {
                    self.set_toast(format!("Stopped: {m}"), false);
                    self.refresh_status();
                }
                Err(e) => self.set_toast(format!("{e:#}"), true),
            },
            HitAction::TogglePause => {
                let cmd = if self.status.paused {
                    "resume"
                } else {
                    "pause"
                };
                match ipc::call(&[cmd.into()]) {
                    Ok(m) => {
                        self.set_toast(m, false);
                        self.refresh_status();
                    }
                    Err(e) => self.set_toast(format!("{e:#}"), true),
                }
            }
            HitAction::ToggleHandoff => {
                let cmd = if self.status.handoff {
                    "restore"
                } else {
                    "handoff"
                };
                match ipc::call(&[cmd.into()]) {
                    Ok(m) => {
                        let note = if cmd == "restore" {
                            "Restored stock background & exited engine".to_string()
                        } else {
                            format!("Handoff active: {m}")
                        };
                        self.set_toast(note, false);
                        self.refresh_status();
                    }
                    Err(e) => self.set_toast(format!("{e:#}"), true),
                }
            }
            HitAction::ToggleAutostart => {
                let sub = if self.autostart_enabled {
                    "disable"
                } else {
                    "enable"
                };
                match crate::autostart_cmd(&[sub.into()]) {
                    Ok(m) => {
                        self.set_toast(m, false);
                        self.refresh_status();
                    }
                    Err(e) => self.set_toast(format!("{e:#}"), true),
                }
            }
            HitAction::SelectMonitor(m) => {
                self.selected_monitor = m;
                self.dirty = true;
            }
            HitAction::ToggleSaveOnPick => {
                self.save_on_pick = !self.save_on_pick;
                self.dirty = true;
            }
            HitAction::RefreshWallpapers => {
                self.refresh_wallpapers();
                self.set_toast(
                    format!("Indexed {} wallpapers", self.all_items.len()),
                    false,
                );
            }
            HitAction::FocusSearch => {
                self.focus = InputFocus::Search;
                self.dirty = true;
            }
            HitAction::ClearSearch => {
                self.search.clear();
                self.scroll_y = 0;
                self.dirty = true;
            }
            HitAction::FilterMedia(f) => {
                self.media_filter = f;
                self.scroll_y = 0;
                self.dirty = true;
            }
            HitAction::FilterFolder(f) => {
                self.folder_filter = f;
                self.scroll_y = 0;
                self.dirty = true;
            }
            HitAction::SetSort(s) => {
                self.sort_by = s;
                self.scroll_y = 0;
                self.dirty = true;
            }
            HitAction::ResetFilters => {
                self.search.clear();
                self.media_filter = MediaFilter::All;
                self.folder_filter = None;
                self.sort_by = SortBy::Name;
                self.scroll_y = 0;
                self.dirty = true;
            }
            HitAction::StartAddFolder => {
                self.focus = InputFocus::AddFolder;
                if self.folder_input.is_empty() {
                    self.folder_input = "~/".into();
                }
                self.dirty = true;
            }
            HitAction::CancelAddFolder => {
                self.focus = InputFocus::None;
                self.folder_input.clear();
                self.dirty = true;
            }
            HitAction::SubmitAddFolder => self.add_custom_folder(),
            HitAction::RemoveCustomFolder(dir) => {
                self.custom_dirs.retain(|d| d != &dir);
                if self.folder_filter.as_ref() == Some(&dir) {
                    self.folder_filter = None;
                }
                let _ = save_custom_dirs(&self.custom_dirs);
                self.refresh_wallpapers();
                self.set_toast(format!("Removed {}", dir.display()), false);
            }
            HitAction::SetWallpaper(path) => {
                self.focus = InputFocus::None;
                let s = path.to_string_lossy().into_owned();
                if self.save_on_pick || !self.status.running {
                    if let Err(e) = crate::save_default_wallpaper(&s) {
                        self.set_toast(format!("Save default failed: {e:#}"), true);
                        return;
                    }
                    self.config.wallpaper = Some(s.clone());
                }
                if !self.status.running {
                    match crate::start() {
                        Ok(()) => self.set_toast(
                            format!(
                                "Started with {}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            ),
                            false,
                        ),
                        Err(e) => self.set_toast(format!("Start failed: {e:#}"), true),
                    }
                    self.refresh_status();
                    return;
                }
                let mut args = vec!["set".to_string(), s.clone()];
                if let Some(m) = &self.selected_monitor {
                    args.push("--monitor".into());
                    args.push(m.clone());
                }
                match ipc::call(&args) {
                    Ok(msg) => {
                        self.config.wallpaper = Some(s);
                        self.set_toast(
                            format!(
                                "Applied {}: {msg}",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            ),
                            false,
                        );
                        self.refresh_status();
                    }
                    Err(e) => self.set_toast(format!("{e:#}"), true),
                }
            }
            HitAction::SetProfile(p) => {
                self.config.profile = p;
                let arg = profile_name(p);
                if self.status.running {
                    match ipc::call(&["profile".into(), arg.into()]) {
                        Ok(m) => {
                            self.set_toast(format!("Profile: {m}"), false);
                            self.refresh_status();
                        }
                        Err(e) => self.set_toast(format!("{e:#}"), true),
                    }
                } else {
                    self.set_toast(format!("Profile set to {arg} (save to persist)"), false);
                }
                self.dirty = true;
            }
            HitAction::SetMaxFps(fps) => {
                self.config.max_fps = fps;
                self.config.profile = Profile::Custom;
                if self.status.running
                    && let Some(n) = fps
                {
                    match ipc::call(&["set-fps".into(), n.to_string()]) {
                        Ok(m) => {
                            self.set_toast(format!("FPS: {m}"), false);
                            self.refresh_status();
                        }
                        Err(e) => self.set_toast(format!("{e:#}"), true),
                    }
                } else {
                    self.set_toast("FPS updated (save to config.toml to persist)", false);
                }
                self.dirty = true;
            }
            HitAction::ToggleFullscreenPause => {
                self.config.pause_on_fullscreen = !self.config.pause_on_fullscreen;
                self.dirty = true;
            }
            HitAction::ToggleBatteryPause => {
                self.config.pause_on_battery = !self.config.pause_on_battery;
                self.dirty = true;
            }
            HitAction::ToggleAudio => {
                self.config.audio = !self.config.audio;
                self.dirty = true;
            }
            HitAction::ToggleHdr => {
                self.config.hdr_passthrough = !self.config.hdr_passthrough;
                self.dirty = true;
            }
            HitAction::ToggleAutoHandoff => {
                self.config.auto_handoff = !self.config.auto_handoff;
                self.dirty = true;
            }
            HitAction::SaveConfig => match persist_config(&self.config) {
                Ok(loc) => {
                    if self.status.running {
                        let _ = ipc::call(&["reload".into()]);
                        self.refresh_status();
                    }
                    self.set_toast(format!("Saved {}", loc.display()), false);
                }
                Err(e) => self.set_toast(format!("Save failed: {e:#}"), true),
            },
        }
    }

    fn add_custom_folder(&mut self) {
        let raw = self.folder_input.trim();
        let expanded = expand_tilde(raw);
        if !expanded.is_dir() {
            self.set_toast(format!("Not a directory: {}", expanded.display()), true);
            return;
        }
        let canon = expanded.canonicalize().unwrap_or(expanded);
        if !self.custom_dirs.contains(&canon) {
            self.custom_dirs.push(canon.clone());
            if let Err(e) = save_custom_dirs(&self.custom_dirs) {
                self.set_toast(format!("Save folder failed: {e:#}"), true);
            }
        }
        self.folder_filter = Some(canon.clone());
        self.focus = InputFocus::None;
        self.folder_input.clear();
        self.scroll_y = 0;
        self.refresh_wallpapers();
        self.set_toast(format!("Added folder {}", canon.display()), false);
    }

    fn draw_button(
        &mut self,
        r: Rect,
        label: &str,
        bg: u32,
        fg: u32,
        border: u32,
        action: HitAction,
    ) {
        let hovered = r.contains(self.mouse_x, self.mouse_y);
        let fill = if hovered { brighten(bg, 14) } else { bg };
        self.canvas.fill_rounded_rect(r, 7, fill);
        self.canvas.stroke_rounded_rect(r, 7, border);
        let tw = text_width(label, 1);
        let tx = r.x + (r.w - tw).max(0) / 2;
        let ty = r.y + (r.h - GLYPH_H).max(0) / 2;
        self.canvas
            .draw_text_clipped(tx, ty, r.w - 10, label, fg, 1);
        self.hits.push((r, action));
    }

    fn render(&mut self) {
        self.hits.clear();
        let w = self.width;
        let h = self.height;
        self.canvas.resize(w, h);
        self.canvas.clear(BG);

        let content_top = 104;
        let content_bot = h - 34;
        match self.tab {
            Tab::Wallpapers => self.render_wallpapers(content_top, content_bot),
            Tab::Settings => self.render_settings(content_top),
            Tab::Telemetry => self.render_telemetry(content_top),
        }

        // Header bar (height 58)
        self.canvas
            .fill_gradient_v(Rect::new(0, 0, w, 58), SURFACE_TOP, SURFACE);
        self.canvas.fill_rect(Rect::new(0, 57, w, 1), BORDER);
        self.canvas.draw_text(18, 13, "OMAWALL", TEXT, 2);
        let ver = concat!("v", env!("CARGO_PKG_VERSION"));
        self.canvas.draw_text(142, 22, ver, MUTED, 1);

        let (st_label, st_bg, st_fg) = if self.status.running {
            if self.status.paused {
                ("PAUSED", AMBER_DIM, AMBER)
            } else if self.status.handoff {
                ("ACTIVE", GREEN_DIM, GREEN)
            } else if self.status.blocked_by.is_some() {
                ("STAGED", AMBER_DIM, AMBER)
            } else {
                ("RUNNING", GREEN_DIM, GREEN)
            }
        } else {
            ("STOPPED", RED_DIM, RED)
        };
        let pill_w = text_width(st_label, 1) + 32;
        let pill_r = Rect::new(204, 15, pill_w, 28);
        self.canvas.fill_rounded_rect(pill_r, 14, st_bg);
        self.canvas
            .fill_circle(pill_r.x + 13, pill_r.y + 14, 4, st_fg);
        self.canvas
            .draw_text(pill_r.x + 22, pill_r.y + 6, st_label, st_fg, 1);

        // Header controls (right-aligned)
        let mut rx = w - 16;
        let auto_lbl = if self.autostart_enabled {
            "Autostart: ON"
        } else {
            "Autostart: OFF"
        };
        let aw = text_width(auto_lbl, 1) + 20;
        rx -= aw;
        self.draw_button(
            Rect::new(rx, 14, aw, 30),
            auto_lbl,
            if self.autostart_enabled {
                ACCENT_DIM
            } else {
                CARD
            },
            if self.autostart_enabled {
                ACCENT
            } else {
                MUTED
            },
            if self.autostart_enabled {
                ACCENT
            } else {
                BORDER
            },
            HitAction::ToggleAutostart,
        );
        rx -= 8;

        let handoff_lbl = if self.status.handoff {
            "Restore"
        } else {
            "Handoff"
        };
        let hw = text_width(handoff_lbl, 1) + 20;
        rx -= hw;
        self.draw_button(
            Rect::new(rx, 14, hw, 30),
            handoff_lbl,
            if self.status.handoff { AMBER_DIM } else { CARD },
            if self.status.handoff { AMBER } else { TEXT },
            BORDER,
            HitAction::ToggleHandoff,
        );
        rx -= 8;

        let pause_lbl = if self.status.paused {
            "Resume"
        } else {
            "Pause"
        };
        let pw = text_width(pause_lbl, 1) + 20;
        rx -= pw;
        self.draw_button(
            Rect::new(rx, 14, pw, 30),
            pause_lbl,
            CARD,
            TEXT,
            BORDER,
            HitAction::TogglePause,
        );
        rx -= 8;

        if self.status.running {
            let sw = 56;
            rx -= sw;
            self.draw_button(
                Rect::new(rx, 14, sw, 30),
                "Stop",
                RED_DIM,
                RED,
                BORDER,
                HitAction::Stop,
            );
            rx -= 8;
        }
        let start_lbl = if self.status.running {
            "Restart"
        } else {
            "Start"
        };
        let stw = text_width(start_lbl, 1) + 20;
        rx -= stw;
        self.draw_button(
            Rect::new(rx, 14, stw, 30),
            start_lbl,
            ACCENT_DIM,
            ACCENT,
            ACCENT,
            HitAction::StartOrRestart,
        );

        // Tabs + Monitor target bar (y = 58..104)
        self.canvas.fill_rect(Rect::new(0, 58, w, 46), SURFACE);
        self.canvas.fill_rect(Rect::new(0, 103, w, 1), BORDER);
        let mut tx = 18;
        for (tab, label) in [
            (Tab::Wallpapers, "Wallpapers"),
            (Tab::Settings, "Settings & Profile"),
            (Tab::Telemetry, "Monitors & Telemetry"),
        ] {
            let bw = text_width(label, 1) + 24;
            let active = self.tab == tab;
            self.draw_button(
                Rect::new(tx, 66, bw, 30),
                label,
                if active { ACCENT_DIM } else { CARD },
                if active { ACCENT } else { MUTED },
                if active { ACCENT } else { BORDER_SUBTLE },
                HitAction::Tab(tab),
            );
            tx += bw + 8;
        }

        let mut mx = w - 18;
        for mon in self.monitors.clone().into_iter().rev() {
            let bw = text_width(&mon, 1) + 18;
            mx -= bw;
            let active = self.selected_monitor.as_deref() == Some(mon.as_str());
            self.draw_button(
                Rect::new(mx, 66, bw, 30),
                &mon,
                if active { GREEN_DIM } else { CARD },
                if active { GREEN } else { MUTED },
                if active { GREEN } else { BORDER_SUBTLE },
                HitAction::SelectMonitor(Some(mon.clone())),
            );
            mx -= 6;
        }
        let all_w = 52;
        mx -= all_w;
        let all_active = self.selected_monitor.is_none();
        self.draw_button(
            Rect::new(mx, 66, all_w, 30),
            "All",
            if all_active { GREEN_DIM } else { CARD },
            if all_active { GREEN } else { MUTED },
            if all_active { GREEN } else { BORDER_SUBTLE },
            HitAction::SelectMonitor(None),
        );

        // Footer toast bar
        self.canvas
            .fill_rect(Rect::new(0, content_bot, w, 34), SURFACE);
        self.canvas
            .fill_rect(Rect::new(0, content_bot, w, 1), BORDER);
        let msg = if self.toast.is_empty() {
            "Ready - click a wallpaper to apply | / search | 1-3 tabs | Esc quit"
        } else {
            &self.toast
        };
        let fg = if self.toast_is_err { RED } else { MUTED };
        self.canvas
            .draw_text_clipped(18, content_bot + 9, w - 36, msg, fg, 1);
    }

    fn render_wallpapers(&mut self, top: i32, bot: i32) {
        let w = self.width;
        let main_x = SIDEBAR_W;
        let main_w = (w - main_x).max(200);
        let toolbar_h = 52;
        let grid_top = top + toolbar_h;

        // 1. Draw wallpaper grid first (clipped hit rects to [grid_top, bot))
        let filtered: Vec<WallpaperItem> = self.filtered_items().into_iter().cloned().collect();
        let pad = 18;
        let gap = 16;
        let card_w = THUMB_W + 16;
        let card_h = THUMB_H + 54;
        let cols = ((main_w - pad * 2 + gap) / (card_w + gap)).max(1);
        let rows = ((filtered.len() as i32) + cols - 1) / cols;
        let total_h = rows * (card_h + gap);
        let view_h = (bot - grid_top).max(1);
        self.max_scroll = (total_h - view_h + 20).max(0);
        self.scroll_y = self.scroll_y.clamp(0, self.max_scroll);

        if filtered.is_empty() {
            self.canvas.draw_text(
                main_x + 28,
                grid_top + 40,
                "No wallpapers match the current filters.",
                MUTED,
                1,
            );
            self.draw_button(
                Rect::new(main_x + 28, grid_top + 72, 130, 32),
                "Reset Filters",
                ACCENT_DIM,
                ACCENT,
                ACCENT,
                HitAction::ResetFilters,
            );
        } else {
            let current = self.config.wallpaper.as_deref();
            for (idx, it) in filtered.iter().enumerate() {
                let col = (idx as i32) % cols;
                let row = (idx as i32) / cols;
                let cx = main_x + pad + col * (card_w + gap);
                let cy = grid_top + row * (card_h + gap) - self.scroll_y;
                if cy + card_h <= grid_top || cy >= bot {
                    continue;
                }
                let r = Rect::new(cx, cy, card_w, card_h);
                let hit_y0 = cy.max(grid_top);
                let hit_y1 = (cy + card_h).min(bot);
                let hit_r = Rect::new(cx, hit_y0, card_w, hit_y1 - hit_y0);
                let is_cur = current.is_some_and(|c| c == it.path.to_string_lossy().as_ref());
                let hovered = hit_r.contains(self.mouse_x, self.mouse_y);
                let bg = if hovered { SURFACE_HOVER } else { CARD };
                let border = if is_cur {
                    GREEN
                } else if hovered {
                    ACCENT
                } else {
                    BORDER
                };
                // Subtle drop shadow under card
                self.canvas.fill_rounded_rect(
                    Rect::new(cx + 1, cy + 3, card_w, card_h),
                    12,
                    0x4500_0000,
                );
                self.canvas.fill_rounded_rect(r, 12, bg);
                self.canvas.stroke_rounded_rect(r, 12, border);

                let thumb_r = Rect::new(cx + 8, cy + 8, THUMB_W, THUMB_H);
                match self.thumbs.get(&it.path) {
                    Some(Some(px)) => {
                        self.canvas.blit_argb_rounded(
                            thumb_r,
                            THUMB_W,
                            THUMB_H,
                            px,
                            7,
                            THUMB_OUTLINE,
                        );
                    }
                    Some(None) => {
                        self.canvas.fill_rounded_rect(thumb_r, 7, SURFACE);
                        self.canvas.draw_text(
                            thumb_r.x + 68,
                            thumb_r.y + 54,
                            "No preview",
                            MUTED,
                            1,
                        );
                    }
                    None => {
                        self.canvas.fill_rounded_rect(thumb_r, 7, SURFACE);
                        self.canvas.draw_text(
                            thumb_r.x + 68,
                            thumb_r.y + 54,
                            "Loading...",
                            MUTED,
                            1,
                        );
                    }
                }

                // Top-right media extension pill on thumbnail
                let bw = text_width(&it.ext, 1) + 12;
                let br = Rect::new(thumb_r.x + THUMB_W - bw - 6, thumb_r.y + 6, bw, 20);
                let badge_fg = match it.kind {
                    MediaKind::Video => ACCENT,
                    MediaKind::Animated => AMBER,
                    MediaKind::Image => TEXT,
                };
                self.canvas.fill_rounded_rect(br, 5, BADGE_BG);
                self.canvas
                    .draw_text(br.x + 6, br.y + 2, &it.ext, badge_fg, 1);

                // Top-left ACTIVE pill if current
                if is_cur {
                    let ar = Rect::new(thumb_r.x + 6, thumb_r.y + 6, 58, 20);
                    self.canvas.fill_rounded_rect(ar, 5, GREEN_DIM);
                    self.canvas
                        .draw_text(ar.x + 6, ar.y + 2, "ACTIVE", GREEN, 1);
                }

                self.canvas.draw_text_clipped(
                    cx + 10,
                    cy + THUMB_H + 14,
                    card_w - 20,
                    &it.name,
                    TEXT,
                    1,
                );
                let sub = format!("{}  |  {}", it.folder_label, format_size(it.size_bytes));
                self.canvas.draw_text_clipped(
                    cx + 10,
                    cy + THUMB_H + 32,
                    card_w - 20,
                    &sub,
                    MUTED,
                    1,
                );

                self.hits
                    .push((hit_r, HitAction::SetWallpaper(it.path.clone())));
            }

            // Sleek scrollbar if scrollable
            if self.max_scroll > 0 {
                let track_h = (bot - grid_top - 16).max(20);
                let thumb_h = ((view_h * track_h) / total_h.max(1)).clamp(28, track_h);
                let thumb_y =
                    grid_top + 8 + ((self.scroll_y * (track_h - thumb_h)) / self.max_scroll.max(1));
                self.canvas
                    .fill_rounded_rect(Rect::new(w - 8, thumb_y, 4, thumb_h), 2, BORDER);
            }
        }

        // 2. Top Search + Count Toolbar (masks scrolled cards above grid_top)
        self.canvas
            .fill_rect(Rect::new(main_x, top, main_w, toolbar_h), BG);
        self.canvas
            .fill_rect(Rect::new(main_x, grid_top - 1, main_w, 1), BORDER_SUBTLE);

        let search_w = (main_w - 310).clamp(160, 380);
        let search_r = Rect::new(main_x + 18, top + 11, search_w, 30);
        let search_focused = self.focus == InputFocus::Search;
        self.canvas.fill_rounded_rect(search_r, 7, INPUT_BG);
        self.canvas
            .stroke_rounded_rect(search_r, 7, if search_focused { ACCENT } else { BORDER });
        let search_txt = if self.search.is_empty() && !search_focused {
            "Search wallpapers (/)"
        } else {
            &self.search
        };
        self.canvas.draw_text_clipped(
            search_r.x + 10,
            search_r.y + 7,
            search_w - 34,
            search_txt,
            if self.search.is_empty() && !search_focused {
                MUTED
            } else {
                TEXT
            },
            1,
        );
        if search_focused {
            let cx =
                (search_r.x + 10 + text_width(&self.search, 1)).min(search_r.x + search_w - 26);
            self.canvas
                .fill_rect(Rect::new(cx, search_r.y + 7, 2, 16), ACCENT);
        }
        self.hits.push((search_r, HitAction::FocusSearch));
        if !self.search.is_empty() {
            self.draw_button(
                Rect::new(search_r.x + search_w - 24, search_r.y + 4, 20, 22),
                "x",
                CARD,
                MUTED,
                BORDER_SUBTLE,
                HitAction::ClearSearch,
            );
        }

        let count_lbl = format!("{} / {}", filtered.len(), self.all_items.len());
        self.canvas
            .draw_text(search_r.x + search_w + 14, top + 18, &count_lbl, MUTED, 1);

        self.draw_button(
            Rect::new(w - 102, top + 11, 84, 30),
            "Refresh",
            CARD,
            TEXT,
            BORDER,
            HitAction::RefreshWallpapers,
        );

        // 3. Left Sidebar (Sources, Media Type, Sort, Custom Folders)
        self.render_sidebar(top, bot);
    }

    fn render_sidebar(&mut self, top: i32, bot: i32) {
        self.canvas
            .fill_rect(Rect::new(0, top, SIDEBAR_W, bot - top), SIDEBAR_BG);
        self.canvas
            .fill_rect(Rect::new(SIDEBAR_W - 1, top, 1, bot - top), BORDER);

        let mut y = top + 14 - self.sidebar_scroll;
        let sw = SIDEBAR_W - 24;

        // Save on click toggle
        let save_lbl = if self.save_on_pick {
            "[x] Save default"
        } else {
            "[ ] Save default"
        };
        self.draw_button(
            Rect::new(12, y, sw, 28),
            save_lbl,
            if self.save_on_pick { ACCENT_DIM } else { CARD },
            if self.save_on_pick { ACCENT } else { TEXT },
            if self.save_on_pick {
                ACCENT
            } else {
                BORDER_SUBTLE
            },
            HitAction::ToggleSaveOnPick,
        );
        y += 40;

        // Media Type Filter
        self.canvas.draw_text(14, y, "MEDIA TYPE", MUTED, 1);
        y += 22;
        let total = self.all_items.len();
        let n_vid = self
            .all_items
            .iter()
            .filter(|i| i.kind == MediaKind::Video)
            .count();
        let n_img = self
            .all_items
            .iter()
            .filter(|i| i.kind == MediaKind::Image)
            .count();
        let n_anim = self
            .all_items
            .iter()
            .filter(|i| i.kind == MediaKind::Animated)
            .count();
        for (mf, lbl, cnt) in [
            (MediaFilter::All, "All", total),
            (MediaFilter::Video, "Videos", n_vid),
            (MediaFilter::Image, "Images", n_img),
            (MediaFilter::Animated, "Animated", n_anim),
        ] {
            let active = self.media_filter == mf;
            let text = format!("{lbl} ({cnt})");
            self.draw_button(
                Rect::new(12, y, sw, 26),
                &text,
                if active { ACCENT_DIM } else { SURFACE },
                if active { ACCENT } else { TEXT },
                if active { ACCENT } else { BORDER_SUBTLE },
                HitAction::FilterMedia(mf),
            );
            y += 30;
        }

        y += 8;
        self.canvas.draw_text(14, y, "SORT BY", MUTED, 1);
        y += 22;
        for (sb, lbl) in [
            (SortBy::Name, "Name (A-Z)"),
            (SortBy::Newest, "Newest"),
            (SortBy::Largest, "Largest"),
            (SortBy::VideosFirst, "Videos First"),
        ] {
            let active = self.sort_by == sb;
            self.draw_button(
                Rect::new(12, y, sw, 26),
                lbl,
                if active { ACCENT_DIM } else { SURFACE },
                if active { ACCENT } else { TEXT },
                if active { ACCENT } else { BORDER_SUBTLE },
                HitAction::SetSort(sb),
            );
            y += 30;
        }

        y += 8;
        self.canvas.draw_text(14, y, "FOLDERS", MUTED, 1);
        self.draw_button(
            Rect::new(SIDEBAR_W - 72, y - 4, 60, 22),
            "+ Add",
            ACCENT_DIM,
            ACCENT,
            ACCENT,
            HitAction::StartAddFolder,
        );
        y += 24;

        if self.focus == InputFocus::AddFolder {
            let ir = Rect::new(12, y, sw, 28);
            self.canvas.fill_rounded_rect(ir, 6, INPUT_BG);
            self.canvas.stroke_rounded_rect(ir, 6, ACCENT);
            self.canvas
                .draw_text_clipped(ir.x + 8, ir.y + 6, sw - 16, &self.folder_input, TEXT, 1);
            let cx = (ir.x + 8 + text_width(&self.folder_input, 1)).min(ir.x + sw - 8);
            self.canvas
                .fill_rect(Rect::new(cx, ir.y + 6, 2, 16), ACCENT);
            y += 32;
            let hw = (sw - 6) / 2;
            self.draw_button(
                Rect::new(12, y, hw, 24),
                "Add",
                GREEN_DIM,
                GREEN,
                GREEN,
                HitAction::SubmitAddFolder,
            );
            self.draw_button(
                Rect::new(12 + hw + 6, y, hw, 24),
                "Cancel",
                CARD,
                MUTED,
                BORDER,
                HitAction::CancelAddFolder,
            );
            y += 32;
        }

        // All folders button
        let all_f_active = self.folder_filter.is_none();
        self.draw_button(
            Rect::new(12, y, sw, 26),
            "All Folders",
            if all_f_active { GREEN_DIM } else { SURFACE },
            if all_f_active { GREEN } else { TEXT },
            if all_f_active { GREEN } else { BORDER_SUBTLE },
            HitAction::FilterFolder(None),
        );
        y += 30;

        // Unique folders from indexed items + custom dirs
        let mut folder_counts: BTreeMap<PathBuf, (String, usize)> = BTreeMap::new();
        for it in &self.all_items {
            folder_counts
                .entry(it.folder.clone())
                .and_modify(|e| e.1 += 1)
                .or_insert((it.folder_label.clone(), 1));
        }
        for cd in &self.custom_dirs {
            let lbl = cd
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| cd.to_string_lossy().into_owned());
            folder_counts.entry(cd.clone()).or_insert((lbl, 0));
        }
        let custom_set: HashSet<PathBuf> = self.custom_dirs.iter().cloned().collect();
        for (f_path, (lbl, cnt)) in folder_counts {
            if y + 26 > bot - 8 {
                break;
            }
            let is_custom = custom_set.contains(&f_path);
            let active = self.folder_filter.as_ref() == Some(&f_path);
            let btn_w = if is_custom { sw - 28 } else { sw };
            let text = format!("{lbl} ({cnt})");
            self.draw_button(
                Rect::new(12, y, btn_w, 26),
                &text,
                if active { GREEN_DIM } else { SURFACE },
                if active { GREEN } else { TEXT },
                if active { GREEN } else { BORDER_SUBTLE },
                HitAction::FilterFolder(Some(f_path.clone())),
            );
            if is_custom {
                self.draw_button(
                    Rect::new(12 + btn_w + 4, y, 24, 26),
                    "x",
                    RED_DIM,
                    RED,
                    BORDER_SUBTLE,
                    HitAction::RemoveCustomFolder(f_path),
                );
            }
            y += 30;
        }
    }

    fn render_settings(&mut self, top: i32) {
        let mut y = top + 22;
        let max_x = self.width - 24;
        self.canvas.draw_text(24, y, "Performance Profile", TEXT, 1);
        y += 26;
        let mut x = 24;
        for (p, lbl) in [
            (Profile::Quality, "Quality"),
            (Profile::Balanced, "Balanced"),
            (Profile::Performance, "Performance"),
            (Profile::UltraSaver, "Ultra-Saver"),
            (Profile::Adaptive, "Adaptive"),
            (Profile::Custom, "Custom"),
        ] {
            let bw = text_width(lbl, 1) + 22;
            if x + bw > max_x {
                x = 24;
                y += 38;
            }
            let active = self.config.profile == p;
            self.draw_button(
                Rect::new(x, y, bw, 32),
                lbl,
                if active { ACCENT_DIM } else { CARD },
                if active { ACCENT } else { TEXT },
                if active { ACCENT } else { BORDER },
                HitAction::SetProfile(p),
            );
            x += bw + 8;
        }

        y += 52;
        self.canvas.draw_text(24, y, "Max FPS Limit", TEXT, 1);
        y += 26;
        x = 24;
        for (fps, lbl) in [
            (None, "Uncapped"),
            (Some(24), "24"),
            (Some(30), "30"),
            (Some(60), "60"),
            (Some(120), "120"),
            (Some(144), "144"),
        ] {
            let bw = text_width(lbl, 1) + 22;
            if x + bw > max_x {
                x = 24;
                y += 38;
            }
            let active = self.config.max_fps == fps;
            self.draw_button(
                Rect::new(x, y, bw, 32),
                lbl,
                if active { ACCENT_DIM } else { CARD },
                if active { ACCENT } else { TEXT },
                if active { ACCENT } else { BORDER },
                HitAction::SetMaxFps(fps),
            );
            x += bw + 8;
        }

        y += 54;
        self.canvas.draw_text(24, y, "Behavior & Features", TEXT, 1);
        y += 28;
        for (on, lbl, act) in [
            (
                self.config.pause_on_fullscreen,
                "Pause on fullscreen",
                HitAction::ToggleFullscreenPause,
            ),
            (
                self.config.pause_on_battery,
                "Pause on battery",
                HitAction::ToggleBatteryPause,
            ),
            (
                self.config.audio,
                "Enable audio playback (opt-in)",
                HitAction::ToggleAudio,
            ),
            (
                self.config.hdr_passthrough,
                "HDR passthrough (10-bit PQ/HLG)",
                HitAction::ToggleHdr,
            ),
            (
                self.config.auto_handoff,
                "Auto handoff on startup",
                HitAction::ToggleAutoHandoff,
            ),
        ] {
            let text = format!("{}  {lbl}", if on { "[ON ]" } else { "[OFF]" });
            let bw = text_width(&text, 1) + 24;
            self.draw_button(
                Rect::new(24, y, bw.max(330), 32),
                &text,
                if on { GREEN_DIM } else { CARD },
                if on { GREEN } else { MUTED },
                if on { GREEN } else { BORDER },
                act,
            );
            y += 40;
        }

        y += 14;
        self.draw_button(
            Rect::new(24, y, 236, 36),
            "Save to config.toml & Reload",
            ACCENT_DIM,
            ACCENT,
            ACCENT,
            HitAction::SaveConfig,
        );
    }

    fn render_telemetry(&mut self, top: i32) {
        let mut y = top + 20;
        let w = self.width;
        let sys_r = Rect::new(24, y, w - 48, 96);
        self.canvas.fill_rounded_rect(sys_r, 10, CARD);
        self.canvas.stroke_rounded_rect(sys_r, 10, BORDER);
        self.canvas
            .draw_text(40, y + 12, "Engine & Hardware", ACCENT, 1);
        let line1 = format!(
            "PID: {}   Profile: {}   Autostart: {}   Procedural: {}",
            self.status
                .pid
                .map_or_else(|| "stopped".into(), |p| p.to_string()),
            if self.status.profile.is_empty() {
                format!("{:?}", self.config.profile)
            } else {
                self.status.profile.clone()
            },
            if self.autostart_enabled {
                "enabled"
            } else {
                "disabled"
            },
            cfg!(feature = "procedural")
        );
        self.canvas
            .draw_text_clipped(40, y + 38, w - 80, &line1, TEXT, 1);
        let line2 = format!(
            "AMD: {:?}   NVIDIA: {:?} (nvdec={})   Default: {}",
            config::amd_node(),
            config::nvidia_node(),
            self.config.nvdec_enabled(),
            self.config.wallpaper.as_deref().unwrap_or("none")
        );
        self.canvas
            .draw_text_clipped(40, y + 62, w - 80, &line2, MUTED, 1);

        y += 114;
        self.canvas.draw_text(24, y, "Outputs", TEXT, 1);
        y += 26;
        if self.status.outputs.is_empty() {
            self.canvas.draw_text(
                24,
                y,
                "No live output telemetry (start engine to view).",
                MUTED,
                1,
            );
            return;
        }
        let outputs = self.status.outputs.clone();
        for o in outputs {
            let r = Rect::new(24, y, w - 48, 72);
            self.canvas.fill_rounded_rect(r, 10, CARD);
            self.canvas.stroke_rounded_rect(r, 10, BORDER);
            self.canvas
                .draw_text(40, y + 12, &format!("{}  ({})", o.name, o.mode), GREEN, 1);
            self.canvas
                .draw_text_clipped(40, y + 38, w - 80, &o.fields, TEXT, 1);
            y += 84;
        }
    }

    fn present(&mut self, qh: &QueueHandle<Self>) -> Result<()> {
        if !self.configured || !self.dirty {
            return Ok(());
        }
        if self
            .buffers
            .as_ref()
            .is_none_or(|b| b.width != self.width || b.height != self.height)
        {
            self.buffers = Some(ShmBuffers::create(&self.shm, qh, self.width, self.height)?);
        }
        self.render();
        let Some(buffers) = self.buffers.as_mut() else {
            return Ok(());
        };
        if let Some(buf) = buffers.write_and_pick(&self.canvas) {
            self.surface.attach(Some(buf), 0, 0);
            self.surface.damage_buffer(0, 0, self.width, self.height);
            self.surface.commit();
            self.dirty = false;
        }
        Ok(())
    }
}

fn profile_name(p: Profile) -> &'static str {
    match p {
        Profile::Quality => "quality",
        Profile::Balanced => "balanced",
        Profile::Performance => "performance",
        Profile::UltraSaver => "ultra-saver",
        Profile::Adaptive => "adaptive",
        Profile::Custom => "custom",
    }
}

fn format_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", (bytes as f64) / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn expand_tilde(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(raw)
}

fn custom_dirs_file() -> Option<PathBuf> {
    config::xdg("XDG_CONFIG_HOME", ".config")
        .ok()
        .map(|d| d.join("omawall/gui-folders.txt"))
}

fn load_custom_dirs() -> Vec<PathBuf> {
    let Some(p) = custom_dirs_file() else {
        return Vec::new();
    };
    let Ok(text) = fs::read_to_string(p) else {
        return Vec::new();
    };
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .filter(|d| d.is_dir())
        .collect()
}

fn save_custom_dirs(dirs: &[PathBuf]) -> Result<()> {
    let Some(p) = custom_dirs_file() else {
        return Ok(());
    };
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let body: String = dirs.iter().map(|d| format!("{}\n", d.display())).collect();
    fs::write(p, body)?;
    Ok(())
}

fn collect_dir_media(dir: &Path, depth: u8, seen: &mut HashSet<PathBuf>, out: &mut Vec<PathBuf>) {
    if depth == 0 || out.len() >= 512 {
        return;
    }
    let Ok(entries) = dir.read_dir() else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            !p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
        })
        .collect();
    paths.sort();
    for p in paths {
        if out.len() >= 512 {
            return;
        }
        if p.is_dir() {
            collect_dir_media(&p, depth - 1, seen, out);
        } else if p.is_file() && crate::is_media(&p) {
            let key = p.canonicalize().unwrap_or_else(|_| p.clone());
            if seen.insert(key) {
                out.push(p);
            }
        }
    }
}

fn brighten(c: u32, delta: u8) -> u32 {
    let a = c & 0xff00_0000;
    let r = ((c >> 16) & 0xff).saturating_add(delta as u32).min(255);
    let g = ((c >> 8) & 0xff).saturating_add(delta as u32).min(255);
    let b = (c & 0xff).saturating_add(delta as u32).min(255);
    a | (r << 16) | (g << 8) | b
}

fn persist_config(c: &Config) -> Result<PathBuf> {
    let loc = config::location()?;
    let prof = profile_name(c.profile);
    config::update_config_file_at(&loc, |text| {
        let mut s = config::set_key_in_text(text, "profile", format!("profile = \"{prof}\""));
        if let Some(fps) = c.max_fps {
            s = config::set_key_in_text(&s, "max_fps", format!("max_fps = {fps}"));
        }
        s = config::set_bool_in_text(&s, "pause_on_fullscreen", c.pause_on_fullscreen);
        s = config::set_bool_in_text(&s, "pause_on_battery", c.pause_on_battery);
        s = config::set_bool_in_text(&s, "audio", c.audio);
        s = config::set_bool_in_text(&s, "hdr_passthrough", c.hdr_passthrough);
        s = config::set_bool_in_text(&s, "auto_handoff", c.auto_handoff);
        s
    })?;
    Ok(loc)
}

pub fn run() -> Result<()> {
    let conn = Connection::connect_to_env().context("cannot connect to Wayland display")?;
    let (globals, mut queue) = registry_queue_init::<App>(&conn)?;
    let qh = queue.handle();

    let compositor: WlCompositor = globals.bind(&qh, 4..=6, ()).context("wl_compositor")?;
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).context("wl_shm")?;
    let wm_base: XdgWmBase = globals.bind(&qh, 1..=6, ()).context("xdg_wm_base")?;
    let seat: Option<WlSeat> = globals.bind(&qh, 1..=9, ()).ok();

    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title("Omawall".into());
    toplevel.set_app_id("omawall".into());
    toplevel.set_min_size(820, 560);
    surface.commit();

    let loader = ThumbLoader::spawn()?;
    let mut app = App {
        _compositor: compositor,
        shm,
        surface,
        _xdg_surface: xdg_surface,
        _toplevel: toplevel,
        _seat: seat,
        pointer: None,
        keyboard: None,
        buffers: None,
        canvas: Canvas::new(1080, 700),
        configured: false,
        dirty: true,
        quit: false,
        width: 1080,
        height: 700,
        pending_w: 1080,
        pending_h: 700,
        mouse_x: -1,
        mouse_y: -1,
        shift: false,
        scroll_y: 0,
        max_scroll: 0,
        sidebar_scroll: 0,
        tab: Tab::Wallpapers,
        config: Config::load().unwrap_or_default(),
        status: EngineStatus::default(),
        autostart_enabled: false,
        monitors: Vec::new(),
        selected_monitor: None,
        save_on_pick: true,
        custom_dirs: load_custom_dirs(),
        all_items: Vec::new(),
        thumbs: HashMap::new(),
        loader,
        search: String::new(),
        focus: InputFocus::None,
        folder_input: String::new(),
        media_filter: MediaFilter::All,
        folder_filter: None,
        sort_by: SortBy::Name,
        hits: Vec::new(),
        toast: String::new(),
        toast_is_err: false,
        last_poll: Instant::now(),
    };
    app.refresh_wallpapers();
    app.refresh_status();

    let _ = wm_base;

    while !app.quit {
        for (p, px) in app.loader.drain() {
            app.thumbs.insert(p, px);
            app.dirty = true;
        }
        queue.dispatch_pending(&mut app)?;
        app.present(&qh)?;
        conn.flush()?;

        if app.last_poll.elapsed() >= Duration::from_secs(2) {
            app.refresh_status();
            app.present(&qh)?;
            conn.flush()?;
        }

        if let Some(guard) = conn.prepare_read() {
            let mut fds = [
                libc::pollfd {
                    fd: guard.connection_fd().as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: app.loader.wake_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: fds points to 2 valid pollfd entries; timeout 1000ms.
            let n = unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
            if n > 0 && fds[0].revents & libc::POLLIN != 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
    }
    Ok(())
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for App {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlCompositor, ()> for App {
    fn event(
        _: &mut Self,
        _: &WlCompositor,
        _: wayland_client::protocol::wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlShm, ()> for App {
    fn event(
        _: &mut Self,
        _: &WlShm,
        _: wl_shm::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlShmPool, ()> for App {
    fn event(
        _: &mut Self,
        _: &WlShmPool,
        _: wayland_client::protocol::wl_shm_pool::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlBuffer, usize> for App {
    fn event(
        app: &mut Self,
        _: &WlBuffer,
        event: wl_buffer::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_buffer::Event::Release = event
            && let Some(b) = app.buffers.as_mut()
            && let Some(slot) = b.slots.get_mut(*idx)
        {
            slot.busy = false;
        }
    }
}
impl Dispatch<WlSurface, ()> for App {
    fn event(
        _: &mut Self,
        _: &WlSurface,
        _: wl_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlSeat, ()> for App {
    fn event(
        app: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) {
                if app.pointer.is_none() {
                    app.pointer = Some(seat.get_pointer(qh, ()));
                }
            } else if let Some(p) = app.pointer.take() {
                p.release();
            }
            if caps.contains(wl_seat::Capability::Keyboard) {
                if app.keyboard.is_none() {
                    app.keyboard = Some(seat.get_keyboard(qh, ()));
                }
            } else if let Some(k) = app.keyboard.take() {
                k.release();
            }
        }
    }
}
impl Dispatch<WlPointer, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            }
            | wl_pointer::Event::Enter {
                surface_x,
                surface_y,
                ..
            } => {
                app.mouse_x = surface_x as i32;
                app.mouse_y = surface_y as i32;
                app.dirty = true;
            }
            wl_pointer::Event::Leave { .. } => {
                app.mouse_x = -1;
                app.mouse_y = -1;
                app.dirty = true;
            }
            wl_pointer::Event::Button {
                button: 0x110,
                state: WEnum::Value(wl_pointer::ButtonState::Pressed),
                ..
            } => {
                if let Some((_, act)) = app
                    .hits
                    .iter()
                    .rev()
                    .find(|(r, _)| r.contains(app.mouse_x, app.mouse_y))
                    .cloned()
                {
                    app.handle_action(act);
                } else {
                    app.focus = InputFocus::None;
                    app.dirty = true;
                }
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } if app.tab == Tab::Wallpapers => {
                app.scroll_y = (app.scroll_y + (value * 3.0) as i32).clamp(0, app.max_scroll);
                app.dirty = true;
            }
            _ => {}
        }
    }
}
impl Dispatch<WlKeyboard, ()> for App {
    fn event(
        app: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                app.shift = (mods_depressed & 1) != 0;
            }
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(wl_keyboard::KeyState::Pressed),
                ..
            } => {
                if key == 42 || key == 54 {
                    app.shift = true;
                    return;
                }
                match app.focus {
                    InputFocus::Search => match key {
                        1 | 28 => {
                            app.focus = InputFocus::None;
                            app.dirty = true;
                        }
                        14 => {
                            app.search.pop();
                            app.scroll_y = 0;
                            app.dirty = true;
                        }
                        _ => {
                            if let Some(ch) = keys::evdev_to_char(key, app.shift) {
                                app.search.push(ch);
                                app.scroll_y = 0;
                                app.dirty = true;
                            }
                        }
                    },
                    InputFocus::AddFolder => match key {
                        1 => {
                            app.focus = InputFocus::None;
                            app.folder_input.clear();
                            app.dirty = true;
                        }
                        28 => app.add_custom_folder(),
                        14 => {
                            app.folder_input.pop();
                            app.dirty = true;
                        }
                        _ => {
                            if let Some(ch) = keys::evdev_to_char(key, app.shift) {
                                app.folder_input.push(ch);
                                app.dirty = true;
                            }
                        }
                    },
                    InputFocus::None => match key {
                        1 | 16 => app.quit = true,
                        2 => {
                            app.tab = Tab::Wallpapers;
                            app.dirty = true;
                        }
                        3 => {
                            app.tab = Tab::Settings;
                            app.dirty = true;
                        }
                        4 => {
                            app.tab = Tab::Telemetry;
                            app.dirty = true;
                        }
                        53 => {
                            app.tab = Tab::Wallpapers;
                            app.focus = InputFocus::Search;
                            app.dirty = true;
                        }
                        103 | 104 => {
                            app.scroll_y = (app.scroll_y - 90).clamp(0, app.max_scroll);
                            app.dirty = true;
                        }
                        108 | 109 => {
                            app.scroll_y = (app.scroll_y + 90).clamp(0, app.max_scroll);
                            app.dirty = true;
                        }
                        _ => {}
                    },
                }
            }
            wl_keyboard::Event::Key {
                key: 42 | 54,
                state: WEnum::Value(wl_keyboard::KeyState::Released),
                ..
            } => {
                app.shift = false;
            }
            _ => {}
        }
    }
}
impl Dispatch<XdgWmBase, ()> for App {
    fn event(
        _: &mut Self,
        wm: &XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}
impl Dispatch<XdgSurface, ()> for App {
    fn event(
        app: &mut Self,
        xdg: &XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg.ack_configure(serial);
            app.width = app.pending_w.max(820);
            app.height = app.pending_h.max(560);
            app.configured = true;
            app.dirty = true;
        }
    }
}
impl Dispatch<XdgToplevel, ()> for App {
    fn event(
        app: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure { width, height, .. } => {
                if width > 0 {
                    app.pending_w = width;
                }
                if height > 0 {
                    app.pending_h = height;
                }
            }
            xdg_toplevel::Event::Close => app.quit = true,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_helpers_and_keys() {
        assert_eq!(keys::evdev_to_char(30, false), Some('a'));
        assert_eq!(keys::evdev_to_char(30, true), Some('A'));
        assert_eq!(keys::evdev_to_char(53, false), Some('/'));
        assert_eq!(keys::evdev_to_char(41, true), Some('~'));
        assert_eq!(keys::evdev_to_char(52, false), Some('.'));
        assert_eq!(keys::evdev_to_char(12, false), Some('-'));
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(4096), "4 KB");
        assert_eq!(format_size(3 * 1024 * 1024), "3.0 MB");
        let tilde = expand_tilde("~/Pictures");
        assert!(tilde.ends_with("Pictures"));
    }
}
