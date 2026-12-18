use crate::av::*;
use anyhow::{Context, Result, bail, ensure};
use std::{
    ffi::{CStr, CString},
    fs::File,
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    path::Path,
    ptr::{null, null_mut},
    time::Duration,
};

// FFERRTAG and AV_NOPTS_VALUE are C macros that bindgen cannot expand.
const EOF: i32 = -i32::from_le_bytes(*b"EOF ");
const NO_PTS: i64 = i64::MIN;
const MAX_PIXELS: i64 = 8192 * 4320;
const VAAPI: AVPixelFormat = AVPixelFormat_AV_PIX_FMT_VAAPI;
const CUDA: AVPixelFormat = AVPixelFormat_AV_PIX_FMT_CUDA;

fn check(code: i32, operation: &str) -> Result<()> {
    if code < 0 {
        let mut text = [0; 128];
        // SAFETY: av_strerror always terminates its output within the supplied buffer.
        let message = unsafe {
            av_strerror(code, text.as_mut_ptr(), text.len());
            CStr::from_ptr(text.as_ptr())
        };
        bail!("{operation}: {} ({code})", message.to_string_lossy());
    }
    Ok(())
}

pub struct Frame {
    ptr: *mut AVFrame,
    pub pts: Duration,
}

impl Frame {
    fn new() -> Result<Self> {
        // SAFETY: a successful allocation transfers sole ownership to Frame.
        let ptr = unsafe { av_frame_alloc() };
        ensure!(!ptr.is_null(), "allocating video frame");
        Ok(Self {
            ptr,
            pts: Duration::ZERO,
        })
    }

    pub fn raw(&self) -> &AVFrame {
        // SAFETY: ptr stays allocated and immutable for the lifetime of this borrow.
        unsafe { &*self.ptr }
    }

    fn map_prime(self) -> Result<Self> {
        ensure!(self.raw().format == VAAPI, "decoder did not select VAAPI");
        let mut mapped = Self::new()?;
        // SAFETY: the destination is empty. A successful map retains its own
        // surface reference and releases the exported fds when mapped is freed.
        unsafe {
            (*mapped.ptr).format = AVPixelFormat_AV_PIX_FMT_DRM_PRIME;
            check(
                av_hwframe_map(mapped.ptr, self.ptr, AV_HWFRAME_MAP_READ as i32),
                "exporting DRM PRIME",
            )?;
            check(
                av_frame_copy_props(mapped.ptr, self.ptr),
                "copying video metadata",
            )?;
            (*mapped.ptr).width = self.raw().width;
            (*mapped.ptr).height = self.raw().height;
        }
        mapped.pts = self.pts;
        Ok(mapped)
    }

    /// Download an NVDEC (CUDA) hardware frame to system memory. The format
    /// becomes the hwframes context's software format (NV12/P010), which the
    /// existing software upload path already handles. No zero-copy claim:
    /// this is a GPU->system copy, still offloading decode from the CPU.
    fn download_cuda(self) -> Result<Self> {
        ensure!(self.raw().format == CUDA, "decoder did not select CUDA");
        let mut copy = Self::new()?;
        // SAFETY: the destination is empty. Transfer allocates its planes
        // and copies its format/dimensions; copy_props then carries the
        // color metadata and timestamps over.
        unsafe {
            check(
                av_hwframe_transfer_data(copy.ptr, self.ptr, 0),
                "downloading CUDA frame to system memory",
            )?;
            let (format, width, height) =
                ((*copy.ptr).format, (*copy.ptr).width, (*copy.ptr).height);
            check(
                av_frame_copy_props(copy.ptr, self.ptr),
                "copying video metadata",
            )?;
            (*copy.ptr).format = format;
            (*copy.ptr).width = width;
            (*copy.ptr).height = height;
        }
        copy.pts = self.pts;
        Ok(copy)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: Frame uniquely owns this allocation, including its buffer refs.
        unsafe { av_frame_free(&mut self.ptr) }
    }
}

unsafe extern "C" fn choose_vaapi(
    _: *mut AVCodecContext,
    mut formats: *const AVPixelFormat,
) -> AVPixelFormat {
    // SAFETY: get_format receives an AV_PIX_FMT_NONE-terminated list from libavcodec.
    unsafe {
        while *formats != AVPixelFormat_AV_PIX_FMT_NONE {
            if *formats == VAAPI {
                return VAAPI;
            }
            formats = formats.add(1);
        }
    }
    AVPixelFormat_AV_PIX_FMT_NONE
}

unsafe extern "C" fn choose_cuda(
    _: *mut AVCodecContext,
    mut formats: *const AVPixelFormat,
) -> AVPixelFormat {
    // SAFETY: get_format receives an AV_PIX_FMT_NONE-terminated list from libavcodec.
    unsafe {
        while *formats != AVPixelFormat_AV_PIX_FMT_NONE {
            if *formats == CUDA {
                return CUDA;
            }
            formats = formats.add(1);
        }
    }
    AVPixelFormat_AV_PIX_FMT_NONE
}

unsafe extern "C" fn deny_open(
    _: *mut AVFormatContext,
    _: *mut *mut AVIOContext,
    _: *const libc::c_char,
    _: i32,
    _: *mut *mut AVDictionary,
) -> i32 {
    -libc::EACCES
}

fn supported(format: AVPixelFormat) -> bool {
    [
        AVPixelFormat_AV_PIX_FMT_YUV420P,
        AVPixelFormat_AV_PIX_FMT_YUV420P10LE,
        AVPixelFormat_AV_PIX_FMT_NV12,
        AVPixelFormat_AV_PIX_FMT_P010LE,
        AVPixelFormat_AV_PIX_FMT_YUV444P,
        AVPixelFormat_AV_PIX_FMT_YUV422P,
        AVPixelFormat_AV_PIX_FMT_YUVJ420P,
        AVPixelFormat_AV_PIX_FMT_YUVJ444P,
        AVPixelFormat_AV_PIX_FMT_YUVJ422P,
    ]
    .contains(&format)
}

#[derive(Default)]
struct Timeline {
    base: Duration,
    origin: Option<i64>,
    last: Option<Duration>,
    next: Duration,
}

impl Timeline {
    fn stamp(
        &mut self,
        pts: i64,
        duration: i64,
        tb: AVRational,
        nominal: Duration,
    ) -> Result<Duration> {
        let seconds = |ticks: i64| {
            Duration::try_from_secs_f64(ticks as f64 * f64::from(tb.num) / f64::from(tb.den))
                .context("invalid frame time")
        };
        let mut stamp = self.next;
        if pts != NO_PTS {
            let start = *self.origin.get_or_insert(pts);
            if let Some(delta) = pts.checked_sub(start).filter(|n| *n >= 0) {
                let candidate = self
                    .base
                    .checked_add(seconds(delta)?)
                    .context("PTS overflow")?;
                if self.last.is_none_or(|last| candidate > last) {
                    stamp = candidate;
                }
            }
        }
        let step = if duration > 0 {
            seconds(duration)?
        } else {
            nominal
        };
        self.next = stamp
            .checked_add(step.max(Duration::from_nanos(1)))
            .context("frame duration overflow")?;
        self.last = Some(stamp);
        Ok(stamp)
    }

    fn restart(&mut self) -> Result<()> {
        ensure!(self.last.is_some(), "video has no decodable frames");
        *self = Self {
            base: self.next,
            next: self.next,
            ..Self::default()
        };
        Ok(())
    }
}

pub struct Decoder {
    format: *mut AVFormatContext,
    io: *mut AVIOContext,
    codec: *mut AVCodecContext,
    packet: *mut AVPacket,
    stream: i32,
    start: i64,
    nominal: Duration,
    timeline: Timeline,
    first: Option<Frame>,
    hardware: bool,
    /// True once a CUDA/NVDEC frame was actually produced and downloaded.
    nvdec_active: bool,
}

/// Which hardware path (if any) an init attempt should configure.
enum HwInit<'a> {
    None,
    Vaapi(&'a Path),
    Cuda,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: all fields are uniquely owned or null, including on partial
        // initialization. Custom IO remains caller-owned after close_input.
        unsafe {
            av_packet_free(&mut self.packet);
            avcodec_free_context(&mut self.codec);
            avformat_close_input(&mut self.format);
            avio_closep(&mut self.io);
        }
    }
}

impl Decoder {
    pub fn open(path: &Path, device: Option<&Path>, nvdec: bool) -> Result<Self> {
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        let info = file.metadata()?;
        ensure!(
            info.is_file() && (1..=32_u64 << 30).contains(&info.len()),
            "expected a nonempty local video up to 32 GiB"
        );
        // Explicit opt-in only: this is the one place a CUDA context may be
        // created (which can power on the discrete GPU). Auto/AMD mode never
        // reaches it. Any failure falls back through VA-API to software.
        if nvdec {
            match Self::init(&file, HwInit::Cuda) {
                Ok(decoder) => return Ok(decoder),
                Err(err) => eprintln!("NVDEC: {err:#}; retrying without NVDEC"),
            }
        }
        if let Some(node) = device {
            match Self::init(&file, HwInit::Vaapi(node)) {
                Ok(decoder) => return Ok(decoder),
                Err(err) => eprintln!("VAAPI {}: {err:#}; retrying in software", node.display()),
            }
        }
        Self::init(&file, HwInit::None)
    }

    fn init(file: &File, hw: HwInit<'_>) -> Result<Self> {
        let url = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        let mut d = Self {
            format: null_mut(),
            io: null_mut(),
            codec: null_mut(),
            packet: null_mut(),
            stream: -1,
            start: 0,
            nominal: Duration::from_secs_f64(1.0 / 30.0),
            timeline: Timeline::default(),
            first: None,
            hardware: !matches!(&hw, HwInit::None),
            nvdec_active: false,
        };
        // SAFETY: the fd remains live until avio_open acquires its own handle.
        // Each successful allocation goes directly into d for cleanup on error.
        unsafe {
            check(
                avio_open(&mut d.io, url.as_ptr(), AVIO_FLAG_READ as i32),
                "opening local video",
            )?;
            d.format = avformat_alloc_context();
            ensure!(!d.format.is_null(), "allocating demuxer");
            (*d.format).pb = d.io;
            (*d.format).flags |= AVFMT_FLAG_CUSTOM_IO as i32;
            (*d.format).max_streams = 64;
            (*d.format).probesize = 8 << 20;
            (*d.format).max_analyze_duration = 5_000_000;
            // Exclude playlists, network protocols and secondary file opens.
            (*d.format).io_open = Some(deny_open);
            check(av_opt_set(d.format.cast(), c"format_whitelist".as_ptr(),
                c"mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,mpeg,mpegts,ogg,flv,asf,ivf,yuv4mpegpipe,h264,hevc,av1".as_ptr(), 0), "limiting demuxers")?;
            check(
                avformat_open_input(&mut d.format, url.as_ptr(), null(), null_mut()),
                "probing local video",
            )?;
            check(
                avformat_find_stream_info(d.format, null_mut()),
                "reading stream metadata",
            )?;
            let mut decoder = null();
            d.stream = av_find_best_stream(
                d.format,
                AVMediaType_AVMEDIA_TYPE_VIDEO,
                -1,
                -1,
                &mut decoder,
                0,
            );
            check(d.stream, "finding video decoder")?;
            let stream = *(*d.format).streams.add(d.stream as usize);
            let tb = (*stream).time_base;
            ensure!(tb.num > 0 && tb.den > 0, "invalid video time base");
            if (*stream).start_time != NO_PTS {
                d.start = (*stream).start_time;
            }
            let fps = av_guess_frame_rate(d.format, stream, null_mut());
            if fps.num > 0 && fps.den > 0 {
                d.nominal = Duration::from_secs_f64(f64::from(fps.den) / f64::from(fps.num));
            }
            d.packet = av_packet_alloc();
            d.codec = avcodec_alloc_context3(decoder);
            ensure!(
                !d.packet.is_null() && !d.codec.is_null(),
                "allocating video decoder"
            );
            check(
                avcodec_parameters_to_context(d.codec, (*stream).codecpar),
                "reading codec parameters",
            )?;
            (*d.codec).pkt_timebase = tb;
            (*d.codec).max_pixels = MAX_PIXELS;
            (*d.codec).thread_count = if d.hardware { 1 } else { 4 };
            match hw {
                HwInit::Vaapi(node) => {
                    let name = CString::new(node.as_os_str().as_encoded_bytes())?;
                    check(
                        av_hwdevice_ctx_create(
                            &mut (*d.codec).hw_device_ctx,
                            AVHWDeviceType_AV_HWDEVICE_TYPE_VAAPI,
                            name.as_ptr(),
                            null_mut(),
                            0,
                        ),
                        "opening VAAPI node",
                    )?;
                    (*d.codec).get_format = Some(choose_vaapi);
                }
                HwInit::Cuda => {
                    // Null device = FFmpeg's default CUDA device. This call
                    // is only reached on explicit user opt-in.
                    check(
                        av_hwdevice_ctx_create(
                            &mut (*d.codec).hw_device_ctx,
                            AVHWDeviceType_AV_HWDEVICE_TYPE_CUDA,
                            null(),
                            null_mut(),
                            0,
                        ),
                        "opening CUDA device for NVDEC",
                    )?;
                    (*d.codec).get_format = Some(choose_cuda);
                }
                HwInit::None => {}
            }
            check(
                avcodec_open2(d.codec, decoder, null_mut()),
                "opening video codec",
            )?;
        }
        // Device creation alone does not prove support for the stream profile or export.
        d.first = Some(d.decode()?);
        Ok(d)
    }

    pub fn hardware(&self) -> bool {
        self.hardware
    }
    /// True when NVDEC actually produced (and downloaded) frames.
    pub fn nvdec(&self) -> bool {
        self.nvdec_active
    }

    /// Seek near `pos` (keyframe at or before it) and rebase the timeline so
    /// the next decoded frame stamps at approximately `pos`. Used to resume
    /// after idle release without decoding from the start of the file.
    pub fn seek_to(&mut self, pos: Duration) -> Result<()> {
        self.first = None;
        // SAFETY: format/codec/stream are initialized by init() and stay valid.
        unsafe {
            let stream = *(*self.format).streams.add(self.stream as usize);
            let tb = (*stream).time_base;
            let ticks = pos.as_secs_f64() * f64::from(tb.den) / f64::from(tb.num);
            let target = self
                .start
                .checked_add(ticks as i64)
                .context("seek target overflow")?;
            check(
                av_seek_frame(
                    self.format,
                    self.stream,
                    target,
                    AVSEEK_FLAG_BACKWARD as i32,
                ),
                "seeking video",
            )?;
            avcodec_flush_buffers(self.codec);
        }
        self.timeline = Timeline {
            base: pos,
            next: pos,
            ..Default::default()
        };
        Ok(())
    }

    pub fn next_frame(&mut self) -> Result<Frame> {
        self.first.take().map_or_else(|| self.decode(), Ok)
    }

    fn decode(&mut self) -> Result<Frame> {
        let mut frame = Frame::new()?;
        // SAFETY: only a fully initialized decoder enters this loop. The packet
        // is unreferenced after every successful read, even if send fails.
        unsafe {
            loop {
                match avcodec_receive_frame(self.codec, frame.ptr) {
                    0 => break,
                    EOF => {
                        self.timeline.restart()?;
                        check(
                            av_seek_frame(
                                self.format,
                                self.stream,
                                self.start,
                                AVSEEK_FLAG_BACKWARD as i32,
                            ),
                            "rewinding video",
                        )?;
                        avcodec_flush_buffers(self.codec);
                    }
                    code if code == -libc::EAGAIN => {
                        let read = av_read_frame(self.format, self.packet);
                        if read == EOF {
                            check(avcodec_send_packet(self.codec, null()), "draining video")?;
                            continue;
                        }
                        check(read, "reading video packet")?;
                        let sent = if (*self.packet).stream_index == self.stream {
                            avcodec_send_packet(self.codec, self.packet)
                        } else {
                            0
                        };
                        av_packet_unref(self.packet);
                        check(sent, "sending video packet")?;
                    }
                    code => check(code, "decoding video")?,
                }
            }
            let raw = frame.raw();
            ensure!(
                raw.width > 0
                    && raw.height > 0
                    && i64::from(raw.width) * i64::from(raw.height) <= MAX_PIXELS,
                "invalid video dimensions"
            );
            let pts = if raw.best_effort_timestamp == NO_PTS {
                raw.pts
            } else {
                raw.best_effort_timestamp
            };
            frame.pts =
                self.timeline
                    .stamp(pts, raw.duration, (*self.codec).pkt_timebase, self.nominal)?;
        }
        if frame.raw().format == CUDA {
            self.nvdec_active = true;
            let frame = frame.download_cuda()?;
            ensure!(
                supported(frame.raw().format),
                "unsupported NVDEC download format {}",
                frame.raw().format
            );
            Ok(frame)
        } else if self.hardware {
            frame.map_prime()
        } else {
            ensure!(
                supported(frame.raw().format),
                "unsupported software pixel format {}",
                frame.raw().format
            );
            Ok(frame)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_frame_times_and_loop_boundary() -> Result<()> {
        let mut clock = Timeline::default();
        let tb = AVRational { num: 1, den: 1000 };
        let ms = Duration::from_millis;
        for offset in [0, 125] {
            for (pts, expected) in [(-40, 0), (0, 40), (60, 100)] {
                assert_eq!(clock.stamp(pts, 25, tb, ms(30))?, ms(offset + expected));
            }
            clock.restart()?;
        }
        assert!(clock.restart().is_err());
        Ok(())
    }

    #[test]
    fn missing_or_repeated_timestamps_still_advance() -> Result<()> {
        let mut clock = Timeline::default();
        let tb = AVRational { num: 1, den: 25 };
        for (i, pts) in [0, NO_PTS, 0, -1].into_iter().enumerate() {
            assert_eq!(
                clock.stamp(pts, 0, tb, Duration::from_millis(40))?,
                Duration::from_millis(i as u64 * 40)
            );
        }
        Ok(())
    }

    #[test]
    fn refuses_non_regular_input_and_rgb() {
        assert!(Decoder::open(Path::new("/dev/null"), None, false).is_err());
        assert!(!supported(AVPixelFormat_AV_PIX_FMT_RGB24));
        assert!(supported(AVPixelFormat_AV_PIX_FMT_P010LE));
    }
}
