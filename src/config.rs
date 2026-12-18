use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    #[default]
    Quality,
    Balanced,
    Performance,
    UltraSaver,
    /// Opt-in: engine steps the presentation FPS cap down only under
    /// sustained measured lateness (see engine::Adaptive). Quality and
    /// Performance never adapt.
    Adaptive,
    Custom,
}

#[derive(Clone, Default, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Monitor {
    pub wallpaper: Option<String>,
    pub max_fps: Option<u32>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub profile: Profile,
    pub wallpaper: Option<String>,
    pub monitors: BTreeMap<String, Monitor>,
    pub max_fps: Option<u32>,
    pub speed: f64,
    pub scaling: String,
    pub hardware_acceleration: bool,
    /// Explicit NVDEC opt-in. When on (and hardware acceleration is on), the
    /// decoder tries FFmpeg CUDA/NVDEC first and falls back to VA-API then
    /// software. Never probed or attempted in auto/AMD mode: creating a CUDA
    /// context is what may power on the discrete GPU.
    pub use_nvdec: bool,
    /// Opt-in wallpaper audio (default off): decode the audio track and play
    /// it through the system sound server (PulseAudio/PipeWire-pulse),
    /// PTS-synced to the video. Failures never affect video playback.
    pub audio: bool,
    /// Remembered handoff consent: when true, startup automatically hands
    /// off from Omarchy's stock background (if it is the owner and every
    /// output has a source). Set by `omawall handoff`, cleared by `restore`.
    pub auto_handoff: bool,
    /// Allow HDR passthrough on HDR-capable outputs; when false (or when the
    /// output/compositor cannot), HDR sources are tone-mapped to SDR.
    pub hdr_passthrough: bool,
    pub pause_on_fullscreen: bool,
    pub pause_on_battery: bool,
    pub battery_fps: Option<u32>,
    /// Seconds of continuous pause before releasing decoder/GPU resources.
    /// `0` disables idle release (resources are retained for instant resume).
    pub idle_release_secs: u64,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            profile: Profile::Quality,
            wallpaper: None,
            monitors: BTreeMap::new(),
            max_fps: None,
            speed: 1.,
            scaling: "fill".into(),
            hardware_acceleration: true,
            use_nvdec: false,
            audio: false,
            auto_handoff: false,
            hdr_passthrough: true,
            pause_on_fullscreen: true,
            pause_on_battery: false,
            battery_fps: None,
            idle_release_secs: 30,
        }
    }
}
pub fn xdg(key: &str, fallback: &str) -> Result<PathBuf> {
    if let Some(p) = env::var_os(key)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(p);
    }
    Ok(PathBuf::from(env::var_os("HOME").context("HOME unset")?).join(fallback))
}
pub fn config_dir() -> Result<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        return Ok(PathBuf::from(
            env::var_os("APPDATA").context("APPDATA unset")?,
        ));
    }
    #[cfg(target_os = "macos")]
    {
        return Ok(PathBuf::from(env::var_os("HOME").context("HOME unset")?)
            .join("Library/Application Support"));
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        xdg("XDG_CONFIG_HOME", ".config")
    }
}
pub fn location() -> Result<PathBuf> {
    Ok(config_dir()?.join("omawall/config.toml"))
}
fn home_dir() -> Result<PathBuf> {
    #[cfg(target_os = "windows")]
    if let Some(p) = env::var_os("USERPROFILE") {
        return Ok(PathBuf::from(p));
    }
    Ok(PathBuf::from(env::var_os("HOME").context("HOME unset")?))
}
pub fn normalize(s: &str) -> Result<String> {
    ensure!(
        !s.is_empty() && !s.chars().any(char::is_control),
        "invalid media path"
    );
    if matches!(s, "gradient" | "particles" | "waves" | "noise") || s.ends_with(".owshader") {
        ensure!(
            cfg!(feature = "procedural"),
            "build with --features procedural"
        );
        if !s.ends_with(".owshader") {
            return Ok(s.into());
        }
    }
    let path = if let Some(p) = s.strip_prefix("~/") {
        home_dir()?.join(p)
    } else {
        PathBuf::from(s)
    };
    ensure!(
        path.is_absolute(),
        "config requires absolute paths or ~/..."
    );
    ensure!(path.is_file(), "not a regular file: {}", path.display());
    Ok(path.to_str().context("path must be UTF-8")?.into())
}
impl Config {
    pub fn load() -> Result<Self> {
        let path = location()?;
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        ensure!(path.is_file(), "config is not a file");
        let mut text = String::new();
        fs::File::open(path)?
            .take(65537)
            .read_to_string(&mut text)?;
        ensure!(text.len() <= 65536, "config exceeds 64 KiB");
        let mut c: Self = toml::from_str(&text)?;
        c.validate()?;
        Ok(c)
    }
    pub fn validate(&mut self) -> Result<()> {
        ensure!(
            (0.1..=4.).contains(&self.speed),
            "speed must be 0.1 through 4"
        );
        ensure!(
            matches!(self.scaling.as_str(), "fill" | "fit" | "stretch" | "center"),
            "invalid scaling"
        );
        ensure!(
            self.idle_release_secs <= 86_400,
            "idle_release_secs must be at most 86400"
        );
        ensure!(
            self.monitors.len() <= 32
                && self
                    .monitors
                    .keys()
                    .all(|k| !k.is_empty() && k.len() <= 128),
            "invalid monitors"
        );
        for n in [self.max_fps, self.battery_fps]
            .into_iter()
            .chain(self.monitors.values().map(|m| m.max_fps))
            .flatten()
        {
            ensure!((1..=480).contains(&n), "fps must be 1 through 480")
        }
        for p in self.wallpaper.iter_mut().chain(
            self.monitors
                .values_mut()
                .filter_map(|m| m.wallpaper.as_mut()),
        ) {
            *p = normalize(p)?
        }
        Ok(())
    }
    /// NVDEC is attempted only when the user explicitly opted in *and*
    /// hardware acceleration is enabled. Auto mode never touches CUDA.
    pub fn nvdec_enabled(&self) -> bool {
        self.hardware_acceleration && self.use_nvdec
    }
    pub fn source(&self, name: &str) -> Option<&str> {
        self.monitors
            .get(name)
            .and_then(|m| m.wallpaper.as_deref())
            .or(self.wallpaper.as_deref())
    }
    pub fn cap(&self, name: &str, battery: bool) -> Option<u32> {
        if matches!(self.profile, Profile::Quality | Profile::Performance) {
            return None;
        }
        let base = self
            .monitors
            .get(name)
            .and_then(|m| m.max_fps)
            .or(self.max_fps)
            .or((self.profile == Profile::UltraSaver).then_some(15));
        if battery {
            base.into_iter().chain(self.battery_fps).min()
        } else {
            base
        }
    }
}
/// The single NVIDIA render node, if exactly one exists, discovered by
/// reading sysfs vendor files only — the device is never opened, so this
/// cannot power the GPU on. Used for reporting; decoding never keys off it.
#[cfg(target_os = "linux")]
pub fn nvidia_node() -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut candidates = entries
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().starts_with(b"renderD"))
        .filter(|e| {
            fs::read_to_string(e.path().join("device/vendor")).is_ok_and(|s| s.trim() == "0x10de")
        })
        .map(|e| Path::new("/dev/dri").join(e.file_name()));
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}
#[cfg(not(target_os = "linux"))]
pub fn nvidia_node() -> Option<PathBuf> {
    None
}
/// Replace (or insert) a top-level key with `line`. Insertions go before
/// the first table section so the key stays top-level.
pub fn set_key_in_text(text: &str, key: &str, line: String) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut done = false;
    let mut inserted = false;
    for l in text.lines() {
        let is_section = l.trim_start().starts_with('[');
        if !done && is_section && !inserted {
            out.push(line.clone());
            inserted = true;
            done = true;
        }
        if !done && !is_section && l.split('=').next().is_some_and(|k| k.trim() == key) {
            out.push(line.clone());
            done = true;
            inserted = true;
        } else {
            out.push(l.to_string());
        }
    }
    if !inserted {
        out.push(line);
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// Replace (or insert) a top-level boolean key. Insertions go before the
/// first table section so the key stays top-level.
pub fn set_bool_in_text(text: &str, key: &str, value: bool) -> String {
    set_key_in_text(text, key, format!("{key} = {value}"))
}

fn read_optional_config(path: &Path) -> Result<String> {
    match fs::read_to_string(path) {
        Ok(s) => Ok(s),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

/// Atomically update `loc` via tmp+rename, propagating read errors other than
/// `NotFound` so an unreadable or non-UTF-8 config is never clobbered.
pub fn update_config_file_at(loc: &Path, update: impl FnOnce(&str) -> String) -> Result<()> {
    if let Some(parent) = loc.parent() {
        fs::create_dir_all(parent)?;
    }
    let text = read_optional_config(loc)?;
    let updated = update(&text);
    let tmp = loc.with_extension("toml.tmp");
    fs::write(&tmp, updated)?;
    fs::rename(&tmp, loc)?;
    Ok(())
}

/// Persist auto_handoff consent to config.toml (atomic tmp+rename). Only
/// called from the engine after an explicit handoff/restore succeeds.
pub fn persist_auto_handoff(value: bool) -> Result<()> {
    let loc = location()?;
    update_config_file_at(&loc, |text| set_bool_in_text(text, "auto_handoff", value))
}

#[cfg(target_os = "linux")]
pub fn amd_node() -> Option<PathBuf> {
    let entries = fs::read_dir("/sys/class/drm").ok()?;
    let mut candidates = entries
        .flatten()
        .filter(|e| e.file_name().as_encoded_bytes().starts_with(b"renderD"))
        .filter(|e| {
            fs::read_to_string(e.path().join("device/vendor")).is_ok_and(|s| s.trim() == "0x1002")
        })
        .map(|e| Path::new("/dev/dri").join(e.file_name()));
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}
#[cfg(not(target_os = "linux"))]
pub fn amd_node() -> Option<PathBuf> {
    None
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quality_is_uncapped() {
        let mut c: Config = toml::from_str("battery_fps=15\n[monitors.DP-1]\nmax_fps=30").unwrap();
        assert_eq!(c.cap("DP-1", true), None);
        c.profile = Profile::Balanced;
        assert_eq!(c.cap("DP-1", true), Some(15));
        assert_eq!(c.cap("DP-1", false), Some(30));
        // Adaptive: configured caps act as ceilings (battery applies);
        // the adaptive level cap is applied on top by the engine.
        c.profile = Profile::Adaptive;
        assert_eq!(c.cap("DP-1", true), Some(15));
        assert_eq!(c.cap("DP-1", false), Some(30));
    }
    #[test]
    fn set_bool_in_text_top_level_only() {
        // Replaces existing top-level key, leaves monitor tables untouched.
        let text =
            "speed = 1.0\nauto_handoff = false\n\n[monitors.\"DP-1\"]\nwallpaper = \"/x.mp4\"\n";
        let out = set_bool_in_text(text, "auto_handoff", true);
        assert!(out.contains("auto_handoff = true"), "{out}");
        assert!(!out.contains("auto_handoff = false"), "{out}");
        assert!(out.contains("[monitors.\"DP-1\"]"), "{out}");
        // Appends before the first table when absent.
        let out = set_bool_in_text("speed = 1.0\n\n[monitors.\"DP-1\"]\n", "auto_handoff", true);
        let top = out.split("[monitors").next().unwrap();
        assert!(top.contains("auto_handoff = true"), "{out}");
        // Empty config gets just the key.
        assert_eq!(
            set_bool_in_text("", "auto_handoff", false),
            "auto_handoff = false\n"
        );
    }
    #[test]
    fn nvdec_is_opt_in_only() {
        // Default off; requires both the explicit opt-in and hardware accel.
        let mut c = Config::default();
        assert!(!c.use_nvdec && !c.nvdec_enabled());
        c.use_nvdec = true;
        assert!(c.nvdec_enabled());
        c.hardware_acceleration = false;
        assert!(!c.nvdec_enabled());
        let parsed: Config = toml::from_str("use_nvdec=true").unwrap();
        assert!(parsed.nvdec_enabled());
        let plain: Config = toml::from_str("profile=\"quality\"").unwrap();
        assert!(!plain.use_nvdec && !plain.nvdec_enabled());
    }
    #[test]
    fn update_config_file_preserves_unreadable_and_creates_missing() -> Result<()> {
        let dir = env::temp_dir().join(format!("omawall-cfg-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let loc = dir.join("config.toml");

        // Missing file is created cleanly.
        update_config_file_at(&loc, |t| set_bool_in_text(t, "auto_handoff", true))?;
        assert_eq!(fs::read_to_string(&loc)?, "auto_handoff = true\n");

        // Non-UTF-8 file returns Err and is NOT overwritten.
        let bad = [0xff, 0xfe, 0xfd];
        fs::write(&loc, bad)?;
        assert!(
            update_config_file_at(&loc, |t| set_bool_in_text(t, "auto_handoff", false)).is_err()
        );
        assert_eq!(fs::read(&loc)?, bad);

        fs::remove_dir_all(&dir)?;
        Ok(())
    }
    #[test]
    fn invalid_settings() {
        assert_eq!(Config::default().idle_release_secs, 30);
        for text in [
            "idle_release_secs=86401",
            "speed=nan",
            "max_fps=0",
            "scaling='bad'",
            "wallpaper='/dev/null'",
            "bogus=true",
        ] {
            assert!(toml::from_str::<Config>(text).map_or(true, |mut c| c.validate().is_err()))
        }
    }
}
