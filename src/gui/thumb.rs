//! Background thumbnail generator + disk cache for images and videos.

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
use crate::config;
use crate::{av::*, decoder::Decoder};
use anyhow::Result;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::{
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::UNIX_EPOCH,
};

pub const THUMB_W: i32 = 220;
pub const THUMB_H: i32 = 124;
const CACHE_MAGIC: &[u8; 8] = b"OMATHB01";

pub struct ThumbLoader {
    tx: mpsc::Sender<PathBuf>,
    rx: mpsc::Receiver<(PathBuf, Option<Vec<u32>>)>,
    #[cfg(target_os = "linux")]
    wake_read: OwnedFd,
    _worker: thread::JoinHandle<()>,
}

impl ThumbLoader {
    pub fn spawn() -> Result<Self> {
        #[cfg(target_os = "linux")]
        let (wake_read, wake_write) = {
            let mut fds = [0i32; 2];
            // SAFETY: valid 2-element array for pipe2.
            anyhow::ensure!(
                unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) } == 0,
                "pipe2 failed"
            );
            // SAFETY: pipe2 returned two valid owned fds.
            unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
        };

        let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = mpsc::channel::<(PathBuf, Option<Vec<u32>>)>();
        let cache_dir = thumb_cache_dir();

        let worker = thread::spawn(move || {
            while let Ok(path) = req_rx.recv() {
                let pixels = load_or_generate(&path, cache_dir.as_deref());
                if res_tx.send((path, pixels)).is_ok() {
                    #[cfg(target_os = "linux")]
                    {
                        let b = [1u8; 1];
                        // SAFETY: wake_write is a valid nonblocking pipe fd.
                        unsafe {
                            libc::write(wake_write.as_raw_fd(), b.as_ptr().cast(), 1);
                        }
                    }
                }
            }
        });

        Ok(Self {
            tx: req_tx,
            rx: res_rx,
            #[cfg(target_os = "linux")]
            wake_read,
            _worker: worker,
        })
    }

    #[cfg(target_os = "linux")]
    pub fn wake_fd(&self) -> RawFd {
        self.wake_read.as_raw_fd()
    }

    pub fn request(&self, path: PathBuf) {
        let _ = self.tx.send(path);
    }

    pub fn drain(&self) -> Vec<(PathBuf, Option<Vec<u32>>)> {
        #[cfg(target_os = "linux")]
        {
            let mut buf = [0u8; 64];
            // SAFETY: wake_read is a valid nonblocking pipe fd.
            while unsafe {
                libc::read(
                    self.wake_read.as_raw_fd(),
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                )
            } > 0
            {}
        }
        let mut out = Vec::new();
        while let Ok(item) = self.rx.try_recv() {
            out.push(item);
        }
        out
    }
}

fn thumb_cache_dir() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        std::env::var_os("LOCALAPPDATA")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(|d| PathBuf::from(d).join("omawall").join("thumbs"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(|d| PathBuf::from(d).join("Library/Caches/omawall/thumbs"))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        config::xdg("XDG_CACHE_HOME", ".cache")
            .ok()
            .map(|d| d.join("omawall/thumbs"))
    }
}

fn cache_path(cache_dir: &Path, path: &Path) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    mtime.hash(&mut h);
    Some(cache_dir.join(format!("{:016x}.bin", h.finish())))
}

fn load_or_generate(path: &Path, cache_dir: Option<&Path>) -> Option<Vec<u32>> {
    let expected_bytes = (THUMB_W as usize) * (THUMB_H as usize) * 4;
    if let Some(dir) = cache_dir
        && let Some(cp) = cache_path(dir, path)
        && let Ok(bytes) = fs::read(&cp)
        && bytes.len() == CACHE_MAGIC.len() + expected_bytes
        && &bytes[..CACHE_MAGIC.len()] == CACHE_MAGIC
    {
        let mut out = vec![0u32; (THUMB_W as usize) * (THUMB_H as usize)];
        for (i, chunk) in bytes[CACHE_MAGIC.len()..]
            .as_chunks::<4>()
            .0
            .iter()
            .enumerate()
        {
            out[i] = u32::from_le_bytes(*chunk);
        }
        return Some(out);
    }

    let pixels = if is_video(path) {
        decode_video_thumb(path)?
    } else {
        decode_image_thumb(path)?
    };

    if let Some(dir) = cache_dir
        && let Some(cp) = cache_path(dir, path)
        && fs::create_dir_all(dir).is_ok()
    {
        let mut data = Vec::with_capacity(CACHE_MAGIC.len() + expected_bytes);
        data.extend_from_slice(CACHE_MAGIC);
        for &px in &pixels {
            data.extend_from_slice(&px.to_le_bytes());
        }
        let tmp = cp.with_extension("tmp");
        if fs::write(&tmp, &data).is_ok() {
            let _ = fs::rename(&tmp, &cp);
        }
    }
    Some(pixels)
}

fn is_video(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("mp4" | "mkv" | "webm" | "m4v")
    )
}

fn decode_image_thumb(path: &Path) -> Option<Vec<u32>> {
    let img = image::open(path).ok()?.to_rgba8();
    let (sw, sh) = img.dimensions();
    if sw == 0 || sh == 0 {
        return None;
    }
    let raw = img.into_raw();
    Some(scale_cover_rgba(&raw, sw as i32, sh as i32))
}

fn scale_cover_rgba(rgba: &[u8], sw: i32, sh: i32) -> Vec<u32> {
    let tw = THUMB_W;
    let th = THUMB_H;
    let mut out = vec![0xff000000; (tw as usize) * (th as usize)];
    // Cover-crop: preserve aspect ratio, center-crop overflow.
    let (crop_w, crop_h) = if (sw as i64) * (th as i64) > (tw as i64) * (sh as i64) {
        (((sh as i64) * (tw as i64) / (th as i64)) as i32, sh)
    } else {
        (sw, ((sw as i64) * (th as i64) / (tw as i64)) as i32)
    };
    let ox = (sw - crop_w) / 2;
    let oy = (sh - crop_h) / 2;
    for y in 0..th {
        let sy = (oy + (y * crop_h) / th).clamp(0, sh - 1);
        for x in 0..tw {
            let sx = (ox + (x * crop_w) / tw).clamp(0, sw - 1);
            let idx = ((sy * sw + sx) as usize) * 4;
            let r = rgba[idx] as u32;
            let g = rgba[idx + 1] as u32;
            let b = rgba[idx + 2] as u32;
            out[(y * tw + x) as usize] = 0xff000000 | (r << 16) | (g << 8) | b;
        }
    }
    out
}

fn decode_video_thumb(path: &Path) -> Option<Vec<u32>> {
    let mut dec = Decoder::open(path, None, false, false, false).ok()?;
    let frame = dec.next_frame().ok()?;
    let raw = frame.raw();
    let sw = raw.width;
    let sh = raw.height;
    if sw <= 0 || sh <= 0 {
        return None;
    }
    let fmt = raw.format;
    let tw = THUMB_W;
    let th = THUMB_H;
    let (crop_w, crop_h) = if (sw as i64) * (th as i64) > (tw as i64) * (sh as i64) {
        (((sh as i64) * (tw as i64) / (th as i64)) as i32, sh)
    } else {
        (sw, ((sw as i64) * (th as i64) / (tw as i64)) as i32)
    };
    let ox = (sw - crop_w) / 2;
    let oy = (sh - crop_h) / 2;

    let mut out = vec![0xff000000; (tw as usize) * (th as usize)];
    let is_yuv420 =
        fmt == AVPixelFormat_AV_PIX_FMT_YUV420P || fmt == AVPixelFormat_AV_PIX_FMT_YUVJ420P;
    let is_nv12 = fmt == AVPixelFormat_AV_PIX_FMT_NV12;
    let is_p10 = fmt == AVPixelFormat_AV_PIX_FMT_YUV420P10LE;
    if !is_yuv420 && !is_nv12 && !is_p10 {
        return None;
    }
    let y_ptr = raw.data[0];
    let u_ptr = raw.data[1];
    let v_ptr = raw.data[2];
    if y_ptr.is_null() || u_ptr.is_null() || ((is_yuv420 || is_p10) && v_ptr.is_null()) {
        return None;
    }
    let y_stride = raw.linesize[0] as isize;
    let u_stride = raw.linesize[1] as isize;
    let v_stride = raw.linesize[2] as isize;

    for y in 0..th {
        let sy = (oy + (y * crop_h) / th).clamp(0, sh - 1) as isize;
        for x in 0..tw {
            let sx = (ox + (x * crop_w) / tw).clamp(0, sw - 1) as isize;
            // SAFETY: sx in 0..sw, sy in 0..sh; pointers and strides belong to live AVFrame.
            let (yv, uv, vv) = unsafe {
                let cx = sx / 2;
                let cy = sy / 2;
                if is_yuv420 {
                    (
                        *y_ptr.offset(sy * y_stride + sx) as i32,
                        *u_ptr.offset(cy * u_stride + cx) as i32,
                        *v_ptr.offset(cy * v_stride + cx) as i32,
                    )
                } else if is_p10 {
                    let yp = y_ptr.offset(sy * y_stride).cast::<u16>();
                    let up = u_ptr.offset(cy * u_stride).cast::<u16>();
                    let vp = v_ptr.offset(cy * v_stride).cast::<u16>();
                    (
                        (*yp.offset(sx) >> 2) as i32,
                        (*up.offset(cx) >> 2) as i32,
                        (*vp.offset(cx) >> 2) as i32,
                    )
                } else {
                    (
                        *y_ptr.offset(sy * y_stride + sx) as i32,
                        *u_ptr.offset(cy * u_stride + cx * 2) as i32,
                        *u_ptr.offset(cy * u_stride + cx * 2 + 1) as i32,
                    )
                }
            };
            let c = yv - 16;
            let d = uv - 128;
            let e = vv - 128;
            let r = ((298 * c + 409 * e + 128) >> 8).clamp(0, 255) as u32;
            let g = ((298 * c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u32;
            let b = ((298 * c + 516 * d + 128) >> 8).clamp(0, 255) as u32;
            out[(y * tw + x) as usize] = 0xff000000 | (r << 16) | (g << 8) | b;
        }
    }
    Some(out)
}
