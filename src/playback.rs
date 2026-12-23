use crate::{
    config::Config,
    decoder::{Decoder, Frame},
    display::HdrKind,
    images::{Images, Picture},
    render::{Renderer, hdr_kind},
};
use anyhow::{Context, Result, ensure};
use std::{
    path::Path,
    time::{Duration, Instant},
};

enum Reader {
    Image(Images),
    Video(Box<Decoder>),
    Still,
    #[cfg(feature = "procedural")]
    Shader(Box<crate::procedural::Procedural>, Duration),
}
enum Sample {
    Image(Picture),
    Video(Frame),
    #[cfg(feature = "procedural")]
    Shader(Duration),
}
impl Sample {
    fn pts(&self) -> Duration {
        match self {
            Self::Image(i) => i.pts,
            Self::Video(f) => f.pts,
            #[cfg(feature = "procedural")]
            Self::Shader(t) => *t,
        }
    }
}
impl Reader {
    fn next(&mut self) -> Result<Option<Sample>> {
        Ok(match self {
            Self::Image(i) => Some(Sample::Image(i.next_frame()?)),
            Self::Video(v) => Some(Sample::Video(v.next_frame()?)),
            Self::Still => None,
            #[cfg(feature = "procedural")]
            Self::Shader(_, t) => {
                let pts = *t;
                *t += Duration::from_nanos(33_333_333);
                Some(Sample::Shader(pts))
            }
        })
    }
}

#[derive(Default)]
struct Clock {
    origin: Option<Instant>,
    pause: Option<Instant>,
    last_pts: Option<Duration>,
    // Position a reloaded source was resumed at; due times count from here.
    epoch: Duration,
}
impl Clock {
    fn pause(&mut self, now: Instant, stop: bool) {
        if stop {
            self.pause.get_or_insert(now);
        } else if let Some(since) = self.pause.take()
            && let Some(base) = &mut self.origin
        {
            *base += now - since
        }
    }
    fn due(&self, pts: Duration, speed: f64) -> Result<Option<Instant>> {
        let offset =
            Duration::try_from_secs_f64(pts.saturating_sub(self.epoch).as_secs_f64() / speed)?;
        self.origin
            .map(|base| base.checked_add(offset).context("invalid PTS"))
            .transpose()
    }
    fn skip(&self, t: Duration, cap: Option<u32>, speed: f64) -> bool {
        self.last_pts.zip(cap).is_some_and(|(prev, hz)| {
            t.saturating_sub(prev).as_secs_f64() + 0.000_001 < speed / f64::from(hz)
        })
    }
}
/// A decoded frame retained so several outputs sharing one source can each
/// upload it to their own renderer. Dropped once every member has presented
/// the current generation, or replaced by the next advance.
enum Retained {
    Video(Frame),
    Image(Picture),
}
pub struct Playback {
    reader: Reader,
    pending: Option<Sample>,
    current: Option<Retained>,
    generation: u64,
    clock: Clock,
    /// True after unload(): decoder and pending/displayed frames are dropped
    /// and position is retained in the clock until reload().
    pub released: bool,
    pub backend: &'static str,
    audio: bool,
    pub size: (u32, u32),
    pub late: u64,
    pub skipped: u64,
}
impl Playback {
    pub fn open(
        spec: &str,
        node: Option<&Path>,
        hwaccel: bool,
        nvdec: bool,
        audio: bool,
    ) -> Result<Self> {
        let path = Path::new(spec);
        let ext = path
            .extension()
            .and_then(|x| x.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let (mut reader, backend) = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" | "gif" => {
                (Reader::Image(Images::open(path)?), "image")
            }
            "mp4" | "mkv" | "webm" | "m4v" => {
                let decoder = Decoder::open(path, node, hwaccel, nvdec, audio)?;
                let name = if decoder.nvdec() {
                    "nvdec"
                } else if decoder.hardware() {
                    #[cfg(target_os = "linux")]
                    {
                        "vaapi-dmabuf"
                    }
                    #[cfg(target_os = "windows")]
                    {
                        "d3d11va"
                    }
                    #[cfg(target_os = "macos")]
                    {
                        "videotoolbox"
                    }
                    #[cfg(not(any(
                        target_os = "linux",
                        target_os = "windows",
                        target_os = "macos"
                    )))]
                    {
                        "hardware"
                    }
                } else {
                    "software"
                };
                (Reader::Video(Box::new(decoder)), name)
            }
            #[cfg(feature = "procedural")]
            "owshader" | "" => (
                Reader::Shader(
                    Box::new(crate::procedural::Procedural::new(spec)?),
                    Duration::ZERO,
                ),
                "gles",
            ),
            _ => anyhow::bail!("unsupported media extension"),
        };
        let pending = reader.next()?;
        Ok(Self {
            reader,
            pending,
            current: None,
            generation: 0,
            clock: Clock::default(),
            released: false,
            backend,
            audio,
            size: (0, 0),
            late: 0,
            skipped: 0,
        })
    }
    pub fn pause(&mut self, now: Instant, stop: bool) {
        self.clock.pause(now, stop);
        if let Reader::Video(d) = &mut self.reader {
            d.audio_set_paused(stop);
        }
    }
    pub fn audio_state(&self) -> &'static str {
        match &self.reader {
            Reader::Video(d) => d.audio_state(),
            _ => "off",
        }
    }
    pub fn frame_transfer(&self) -> &'static str {
        match self.backend {
            "vaapi-dmabuf" => "zero-copy-dmabuf",
            "d3d11va" | "videotoolbox" | "nvdec" => "gpu-to-cpu-upload",
            "gles" => "gpu-shader",
            _ => "cpu-upload",
        }
    }
    /// Drop the decoder, pending and displayed frames. Playback position
    /// (clock.last_pts) is retained so reload() can resume in place.
    /// Callers must make the GL context current first (shader drop needs it).
    pub fn unload(&mut self) {
        self.reader = Reader::Still;
        self.pending = None;
        self.current = None;
        self.released = true;
    }
    /// HDR transfer of the current (or next pending) video frame, if any.
    /// Images and procedural sources always report SDR.
    pub fn transfer(&self) -> Option<HdrKind> {
        let frame = match &self.current {
            Some(Retained::Video(f)) => Some(f.raw()),
            _ => match &self.pending {
                Some(Sample::Video(f)) => Some(f.raw()),
                _ => None,
            },
        };
        frame.and_then(|f| hdr_kind(f.color_trc))
    }
    /// Generation of the retained frame; increments on every advance.
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn has_current(&self) -> bool {
        self.current.is_some()
    }
    /// True when a still image finished presenting and its retained copy was
    /// dropped: a member that never presented it (or whose textures were
    /// released) can no longer be served from this player and must reopen.
    pub fn finished(&self) -> bool {
        matches!(self.reader, Reader::Still) && self.pending.is_none() && self.current.is_none()
    }
    /// Release the retained frame (all members presented it, or replaced).
    pub fn drop_current(&mut self) {
        self.current = None;
    }
    /// Reopen the source after unload() and resume at the retained position:
    /// video seeks to the nearest keyframe at-or-before it, animations are
    /// fast-forwarded frame by frame (bounded), stills restart trivially.
    pub fn reload(
        &mut self,
        spec: &str,
        node: Option<&Path>,
        hwaccel: bool,
        nvdec: bool,
        audio: bool,
    ) -> Result<()> {
        let pos = self.clock.last_pts.unwrap_or_default();
        let mut fresh = Self::open(spec, node, hwaccel, nvdec, audio)?;
        let mut epoch = pos;
        match &mut fresh.reader {
            Reader::Video(decoder) => {
                fresh.pending = None;
                decoder.seek_to(pos)?;
                fresh.pending = fresh.reader.next()?;
                if let Some(sample) = &fresh.pending {
                    epoch = sample.pts();
                }
            }
            Reader::Image(_) => {
                let mut steps = 0;
                while fresh.pending.as_ref().is_some_and(|s| s.pts() < pos) {
                    steps += 1;
                    ensure!(steps <= 1_000_000, "animation resume position too far");
                    fresh.pending = fresh.reader.next()?;
                }
                if let Some(sample) = &fresh.pending {
                    epoch = sample.pts();
                }
            }
            #[cfg(feature = "procedural")]
            Reader::Shader(_, t) => {
                *t = pos;
                fresh.pending = Some(Sample::Shader(pos));
                *t += Duration::from_nanos(33_333_333);
            }
            Reader::Still => {}
        }
        fresh.clock.epoch = epoch;
        fresh.released = false;
        *self = fresh;
        Ok(())
    }
    pub fn deadline(&self, speed: f64) -> Result<Option<Instant>> {
        match &self.pending {
            Some(sample) => Ok(Some(
                self.clock
                    .due(sample.pts(), speed)?
                    .unwrap_or_else(Instant::now),
            )),
            None => Ok(None),
        }
    }
    /// Present to one output's renderer. With `advance`, consume the pending
    /// frame into the retained slot (new generation) and upload it; without,
    /// re-upload the retained frame if present (shared-source members joining
    /// mid-stream, resize redraws) or just draw what the renderer holds.
    pub fn present(
        &mut self,
        renderer: &mut Renderer,
        w: u32,
        h: u32,
        c: &Config,
        advance: bool,
    ) -> Result<()> {
        if advance {
            let sample = self.pending.take().context("missing frame")?;
            let pts = sample.pts();
            if let Some(d) = self.clock.due(pts, c.speed)?
                && d.elapsed() > Duration::from_millis(8)
            {
                self.late += 1
            }
            match sample {
                Sample::Video(f) => {
                    let raw = f.raw();
                    self.size = (raw.width as u32, raw.height as u32);
                    self.current = Some(Retained::Video(f));
                }
                Sample::Image(i) => {
                    self.size = (i.width, i.height);
                    if !i.animated {
                        self.reader = Reader::Still;
                    }
                    self.current = Some(Retained::Image(i));
                }
                #[cfg(feature = "procedural")]
                Sample::Shader(_) => {
                    self.size = (w, h);
                    self.current = None;
                }
            }
            self.generation += 1;
            self.clock.last_pts = Some(pts);
        }
        match &self.current {
            Some(Retained::Video(f)) => renderer.upload_video(f.raw())?,
            Some(Retained::Image(i)) => renderer.upload_image(i.width, i.height, &i.rgba)?,
            None => {}
        }
        #[cfg(feature = "procedural")]
        if let Reader::Shader(shader, _) = &self.reader {
            return shader.draw(w, h, self.clock.last_pts.unwrap_or_default().as_secs_f32());
        }
        // Publish the presented source-time position for audio sync.
        if self.audio
            && let (Some(pos), Reader::Video(d)) = (self.clock.last_pts, &mut self.reader)
        {
            d.audio_set_position(pos);
        }
        renderer.draw(w, h, &c.scaling)
    }
    pub fn advance(&mut self, cap: Option<u32>, speed: f64) -> Result<()> {
        self.clock.origin.get_or_insert_with(Instant::now);
        for _ in 0..2048 {
            self.pending = self.reader.next()?;
            let Some(frame) = &self.pending else {
                return Ok(());
            };
            ensure!(
                Some(frame.pts()) > self.clock.last_pts,
                "non-monotonic timestamp"
            );
            if !self.clock.skip(frame.pts(), cap, speed) {
                return Ok(());
            }
            self.skipped += 1;
        }
        anyhow::bail!("excessive frame density")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variable_pts_and_resume() {
        let now = Instant::now();
        let mut clock = Clock {
            origin: Some(now),
            ..Default::default()
        };
        clock.pause(now, true);
        clock.pause(now + Duration::from_secs(5), false);
        assert_eq!(
            clock.due(Duration::from_millis(83), 1.).unwrap(),
            Some(now + Duration::from_millis(5083))
        );
    }
    #[test]
    fn no_quality_skips() {
        let c = Clock {
            last_pts: Some(Duration::ZERO),
            ..Default::default()
        };
        assert!(!c.skip(Duration::from_nanos(1), None, 1.));
        assert!(c.skip(Duration::from_millis(16), Some(30), 1.));
    }
    #[test]
    fn reload_preserves_animation_position_and_epoch() -> Result<()> {
        let gif = b"GIF89a\x01\0\x01\0\xf0\0\0\xff\0\0\0\0\0\
            !\xf9\x04\0\x03\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0\
            !\xf9\x04\0\x07\0\0\0,\0\0\0\0\x01\0\x01\0\x80\0\0\xff\0\0\0\x02\x02D\x01\0;";
        let path = std::env::temp_dir().join(format!("omawall-reload-{}.gif", std::process::id()));
        std::fs::write(&path, gif)?;
        let spec = path.to_string_lossy().into_owned();
        let res = (|| -> Result<()> {
            let mut pb = Playback::open(&spec, None, false, false, false)?;
            // Simulate having presented frame 0 (pts=0) and frame 1 (pts=30ms).
            pb.clock.last_pts = Some(Duration::from_millis(25));
            pb.unload();
            assert!(pb.released);
            pb.reload(&spec, None, false, false, false)?;
            assert!(!pb.released);
            // Fast-forward landed on frame 1 (pts=30ms >= 25ms) and aligned epoch to 30ms.
            let pending_pts = pb.pending.as_ref().map(Sample::pts);
            assert_eq!(pending_pts, Some(Duration::from_millis(30)));
            assert_eq!(pb.clock.epoch, Duration::from_millis(30));
            Ok(())
        })();
        let _ = std::fs::remove_file(&path);
        res
    }
}
