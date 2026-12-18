#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use image::{
    AnimationDecoder, DynamicImage, Frame, Frames, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, webp::WebPDecoder},
};

const MAX_PIXELS: u64 = 8192 * 4320;
const MAX_FILE_BYTES: u64 = 512 << 20;

pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub pts: Duration,
    pub animated: bool,
}

pub struct Images {
    path: PathBuf,
    frames: Frames<'static>,
    animated: bool,
    pts: Duration,
}

fn bounded<D: ImageDecoder>(mut decoder: D, limits: Limits) -> Result<D> {
    decoder.set_limits(limits)?;
    let (w, h) = decoder.dimensions();
    ensure!(
        (1..=MAX_PIXELS).contains(&(u64::from(w) * u64::from(h))),
        "invalid or oversized image: {w}x{h}"
    );
    Ok(decoder)
}

fn still(decoder: impl ImageDecoder) -> Result<Frames<'static>> {
    let rgba = DynamicImage::from_decoder(decoder)?.into_rgba8();
    Ok(Frames::new(Box::new(std::iter::once(Ok(Frame::new(rgba))))))
}

impl Images {
    pub fn open(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        #[cfg(not(unix))]
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file() && metadata.len() <= MAX_FILE_BYTES,
            "expected a regular image file up to 512 MiB"
        );
        let reader = ImageReader::new(BufReader::new(file)).with_guessed_format()?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        // GIF compositing may need the previous canvas, a subframe and the output.
        limits.max_alloc = Some(MAX_PIXELS * 4 * 3);
        let (frames, animated) = match reader.format() {
            Some(ImageFormat::Gif) => {
                let decoder = bounded(GifDecoder::new(reader.into_inner())?, limits)?;
                (decoder.into_frames(), true)
            }
            Some(ImageFormat::WebP) => {
                let decoder = bounded(WebPDecoder::new(reader.into_inner())?, limits)?;
                if decoder.has_animation() {
                    (decoder.into_frames(), true)
                } else {
                    (still(decoder)?, false)
                }
            }
            Some(ImageFormat::Png | ImageFormat::Jpeg) => {
                let mut reader = reader;
                reader.limits(limits.clone());
                (still(bounded(reader.into_decoder()?, limits)?)?, false)
            }
            _ => bail!("unsupported image format"),
        };
        Ok(Self {
            path: path.to_owned(),
            frames,
            animated,
            pts: Duration::ZERO,
        })
    }

    pub fn next_frame(&mut self) -> Result<Picture> {
        let frame = match self.frames.next() {
            Some(frame) => frame?,
            None => {
                // Restart only once: an empty animation must not spin forever.
                let mut next = Self::open(&self.path)?;
                next.pts = self.pts;
                *self = next;
                self.frames.next().context("image contains no frames")??
            }
        };
        let pts = self.pts;
        if self.animated {
            let delay = Duration::from(frame.delay());
            // Zero delays have no usable clock. Preserve every positive source delay.
            self.pts = pts
                .checked_add(if delay.is_zero() {
                    Duration::from_millis(10)
                } else {
                    delay
                })
                .context("image timestamp overflow")?;
        }
        let buffer = frame.into_buffer();
        let (width, height) = buffer.dimensions();
        Ok(Picture {
            width,
            height,
            rgba: buffer.into_raw(),
            pts,
            animated: self.animated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Cursor, Write},
    };

    fn fixture(name: &str, bytes: &[u8], check: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
        let path = std::env::temp_dir().join(format!("omawall-{}-{name}", std::process::id()));
        File::create_new(&path)?.write_all(bytes)?;
        let result = check(&path);
        fs::remove_file(path)?;
        result
    }

    #[test]
    fn still_formats_by_signature() -> Result<()> {
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            let mut data = Cursor::new(Vec::new());
            DynamicImage::new_rgb8(3, 2).write_to(&mut data, format)?;
            fixture("still", data.get_ref(), |path| {
                let pic = Images::open(path)?.next_frame()?;
                assert!(!pic.animated);
                assert_eq!((pic.width, pic.height, pic.pts), (3, 2, Duration::ZERO));
                assert_eq!(pic.rgba, [0, 0, 0, 255].repeat(6));
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn animation_timing_across_loops() -> Result<()> {
        // Both fixtures are 1x1, red then blue. GIF: 30/70 ms. WebP: 30/30 ms.
        let gif = b"GIF89a\x01\0\x01\0\xf0\0\0\xff\0\0\0\0\0\
            !\xf9\x04\0\x03\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0\
            !\xf9\x04\0\x07\0\0\0,\0\0\0\0\x01\0\x01\0\x80\0\0\xff\0\0\0\x02\x02D\x01\0;";
        let webp = b"RIFF\x84\0\0\0WEBPVP8X\n\0\0\0\x02\0\0\0\0\0\0\0\0\0ANIM\x06\0\0\0\xff\xff\xff\xff\0\0\
            ANMF(\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1e\0\0\x02VP8L\x0f\0\0\0/\0\0\0\0\x07\x10\xfd\x8f\xfe\x07\"\xa2\xff\x01\0\
            ANMF(\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\x1e\0\0\0VP8L\x0f\0\0\0/\0\0\0\0\x07\x10\xd1\xff\xfe\x07\"\xa2\xff\x01\0";
        for (data, cycle) in [(gif.as_slice(), 100), (webp.as_slice(), 60)] {
            fixture("anim", data, |path| {
                let mut images = Images::open(path)?;
                for (ms, red) in [(0, 255), (30, 0), (cycle, 255), (cycle + 30, 0)] {
                    let pic = images.next_frame()?;
                    assert!(pic.animated);
                    assert_eq!(pic.pts, Duration::from_millis(ms));
                    assert_eq!(pic.rgba[0], red);
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    #[test]
    fn rejects_bad_headers_and_excessive_canvases() -> Result<()> {
        for bytes in [
            b"bad".as_slice(),
            b"GIF89a\x00\x20\x00\x20\0\0\0;",
            b"GIF89a\x01\x00\x01\x00\0\0\0;",
        ] {
            fixture("bad", bytes, |path| {
                assert!(
                    Images::open(path)
                        .and_then(|mut images| images.next_frame())
                        .is_err()
                );
                Ok(())
            })?;
        }
        Ok(())
    }
}
