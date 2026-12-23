use crate::{
    audio::{Chunk, Shared},
    av::*,
};
use anyhow::{Context, Result, bail, ensure};
#[cfg(unix)]
use std::os::{fd::AsRawFd, unix::fs::OpenOptionsExt};
use std::{
    ffi::{CStr, CString, c_char},
    fs::File,
    path::Path,
    ptr::{null, null_mut},
    sync::Arc,
    time::Duration,
};

// FFERRTAG and AV_NOPTS_VALUE are C macros that bindgen cannot expand.
const EOF: i32 = -i32::from_le_bytes(*b"EOF ");
const NO_PTS: i64 = i64::MIN;
const MAX_PIXELS: i64 = 8192 * 4320;
#[cfg(target_os = "linux")]
const VAAPI: AVPixelFormat = AVPixelFormat_AV_PIX_FMT_VAAPI;
#[cfg(any(target_os = "linux", target_os = "windows"))]
const CUDA: AVPixelFormat = AVPixelFormat_AV_PIX_FMT_CUDA;
#[cfg(target_os = "windows")]
const D3D11: AVPixelFormat = AVPixelFormat_AV_PIX_FMT_D3D11;
#[cfg(target_os = "macos")]
const VIDEOTOOLBOX: AVPixelFormat = AVPixelFormat_AV_PIX_FMT_VIDEOTOOLBOX;
#[cfg(unix)]
const EAGAIN: i32 = libc::EAGAIN;
#[cfg(not(unix))]
const EAGAIN: i32 = 11;
#[cfg(unix)]
const EACCES: i32 = libc::EACCES;
#[cfg(not(unix))]
const EACCES: i32 = 13;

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

    #[cfg(target_os = "linux")]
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

    /// Download a hardware-decoded frame (CUDA/NVDEC, D3D11VA, or VideoToolbox)
    /// to system memory. The format becomes the hwframes context's software
    /// format (NV12/P010), which the existing software upload path handles.
    /// This offloads decode from the CPU without claiming zero-copy GPU import.
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    fn download_hwframe(self, expected: AVPixelFormat, label: &str) -> Result<Self> {
        ensure!(
            self.raw().format == expected,
            "decoder did not select {label}"
        );
        let mut copy = Self::new()?;
        // SAFETY: the destination is empty. Transfer allocates its planes
        // and copies its format/dimensions; copy_props then carries the
        // color metadata and timestamps over.
        unsafe {
            check(
                av_hwframe_transfer_data(copy.ptr, self.ptr, 0),
                &format!("downloading {label} frame to system memory"),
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

#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
unsafe fn pick_pix_fmt(mut formats: *const AVPixelFormat, target: AVPixelFormat) -> AVPixelFormat {
    // SAFETY: get_format receives an AV_PIX_FMT_NONE-terminated list from libavcodec.
    unsafe {
        while *formats != AVPixelFormat_AV_PIX_FMT_NONE {
            if *formats == target {
                return target;
            }
            formats = formats.add(1);
        }
    }
    AVPixelFormat_AV_PIX_FMT_NONE
}

#[cfg(target_os = "linux")]
unsafe extern "C" fn choose_vaapi(
    _: *mut AVCodecContext,
    formats: *const AVPixelFormat,
) -> AVPixelFormat {
    unsafe { pick_pix_fmt(formats, VAAPI) }
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
unsafe extern "C" fn choose_cuda(
    _: *mut AVCodecContext,
    formats: *const AVPixelFormat,
) -> AVPixelFormat {
    unsafe { pick_pix_fmt(formats, CUDA) }
}

#[cfg(target_os = "windows")]
unsafe extern "C" fn choose_d3d11(
    _: *mut AVCodecContext,
    formats: *const AVPixelFormat,
) -> AVPixelFormat {
    unsafe { pick_pix_fmt(formats, D3D11) }
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn choose_videotoolbox(
    _: *mut AVCodecContext,
    formats: *const AVPixelFormat,
) -> AVPixelFormat {
    unsafe { pick_pix_fmt(formats, VIDEOTOOLBOX) }
}

unsafe extern "C" fn deny_open(
    _: *mut AVFormatContext,
    _: *mut *mut AVIOContext,
    _: *const c_char,
    _: i32,
    _: *mut *mut AVDictionary,
) -> i32 {
    -EACCES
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

/// Resampler + output-thread state for the opt-in audio path. The thread
/// only ever touches `shared`; dropping this joins it before any FFmpeg
/// audio context is freed (order is safe either way: no shared FFmpeg refs).
struct AudioOut {
    shared: Arc<Shared>,
    handle: Option<std::thread::JoinHandle<()>>,
    swr: *mut SwrContext,
    swr_key: (i32, i32, i32),
}
impl Drop for AudioOut {
    fn drop(&mut self) {
        self.shared.stop();
        if let Some(handle) = self.handle.take() {
            // The thread may be blocked in a server write that only unblocks
            // when the server consumes or dies; joining inline could hang
            // decoder teardown (and daemon shutdown) indefinitely. Hand the
            // handle to a detached reaper instead: the thread owns only its
            // Arc<Shared> (no FFmpeg/GL refs), so outliving the decoder is
            // memory-safe, and process exit cleans up the rest.
            std::thread::spawn(move || {
                let _ = handle.join();
            });
        }
        if !self.swr.is_null() {
            // SAFETY: swr was allocated by swr_alloc_set_opts2 and is only
            // touched on this (decoder) thread.
            unsafe {
                swr_free(&mut self.swr);
            }
        }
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
    audio_codec: *mut AVCodecContext,
    audio_stream: i32,
    audio_tb: AVRational,
    audio_timeline: Timeline,
    audio_out: Option<AudioOut>,
    audio_wanted: bool,
    audio_failed: bool,
}

/// Which hardware path (if any) an init attempt should configure.
enum HwInit<'a> {
    None,
    #[cfg(target_os = "linux")]
    Vaapi(&'a Path),
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    Cuda,
    #[cfg(target_os = "windows")]
    D3D11va,
    #[cfg(target_os = "macos")]
    VideoToolbox,
    #[allow(dead_code)]
    #[cfg(not(target_os = "linux"))]
    Phantom(std::marker::PhantomData<&'a Path>),
}

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: all fields are uniquely owned or null, including on partial
        // initialization. Custom IO remains caller-owned after close_input.
        unsafe {
            av_packet_free(&mut self.packet);
            avcodec_free_context(&mut self.audio_codec);
            avcodec_free_context(&mut self.codec);
            avformat_close_input(&mut self.format);
            avio_closep(&mut self.io);
        }
        // audio_out (field) drops after this body: thread joined there.
    }
}

impl Decoder {
    pub fn open(
        path: &Path,
        device: Option<&Path>,
        hwaccel: bool,
        nvdec: bool,
        audio: bool,
    ) -> Result<Self> {
        #[cfg(unix)]
        let file = File::options()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .with_context(|| format!("opening {}", path.display()))?;
        #[cfg(not(unix))]
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let info = file.metadata()?;
        ensure!(
            info.is_file() && (1..=32_u64 << 30).contains(&info.len()),
            "expected a nonempty local video up to 32 GiB"
        );
        // Explicit opt-in only: this is the one place a CUDA context may be
        // created (which can power on the discrete GPU). Auto/AMD mode never
        // reaches it. Any failure falls back through platform hwaccel to software.
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if hwaccel && nvdec {
            match Self::init(path, &file, HwInit::Cuda, audio) {
                Ok(decoder) => return Ok(decoder),
                Err(err) => eprintln!("NVDEC: {err:#}; retrying without NVDEC"),
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "windows")))]
        let _ = nvdec;
        #[cfg(target_os = "linux")]
        if hwaccel && let Some(node) = device {
            match Self::init(path, &file, HwInit::Vaapi(node), audio) {
                Ok(decoder) => return Ok(decoder),
                Err(err) => eprintln!("VAAPI {}: {err:#}; retrying in software", node.display()),
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = device;
        #[cfg(target_os = "windows")]
        if hwaccel {
            match Self::init(path, &file, HwInit::D3D11va, audio) {
                Ok(decoder) => return Ok(decoder),
                Err(err) => eprintln!("D3D11VA: {err:#}; retrying in software"),
            }
        }
        #[cfg(target_os = "macos")]
        if hwaccel {
            match Self::init(path, &file, HwInit::VideoToolbox, audio) {
                Ok(decoder) => return Ok(decoder),
                Err(err) => eprintln!("VideoToolbox: {err:#}; retrying in software"),
            }
        }
        Self::init(path, &file, HwInit::None, audio)
    }

    fn init(path: &Path, file: &File, hw: HwInit<'_>, audio: bool) -> Result<Self> {
        #[cfg(target_os = "linux")]
        let url = CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))?;
        #[cfg(all(unix, not(target_os = "linux")))]
        let url = {
            let _ = path;
            CString::new(format!("/dev/fd/{}", file.as_raw_fd()))?
        };
        #[cfg(not(unix))]
        let url = {
            let _ = file;
            CString::new(path.to_str().context("video path must be UTF-8")?)?
        };
        #[cfg(target_os = "linux")]
        let _ = path;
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
            audio_codec: null_mut(),
            audio_stream: -1,
            audio_tb: AVRational { num: 1, den: 1 },
            audio_timeline: Timeline::default(),
            audio_out: None,
            audio_wanted: audio,
            audio_failed: false,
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
                #[cfg(target_os = "linux")]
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
                #[cfg(any(target_os = "linux", target_os = "windows"))]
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
                #[cfg(target_os = "windows")]
                HwInit::D3D11va => {
                    check(
                        av_hwdevice_ctx_create(
                            &mut (*d.codec).hw_device_ctx,
                            AVHWDeviceType_AV_HWDEVICE_TYPE_D3D11VA,
                            null(),
                            null_mut(),
                            0,
                        ),
                        "opening D3D11VA device",
                    )?;
                    (*d.codec).get_format = Some(choose_d3d11);
                }
                #[cfg(target_os = "macos")]
                HwInit::VideoToolbox => {
                    check(
                        av_hwdevice_ctx_create(
                            &mut (*d.codec).hw_device_ctx,
                            AVHWDeviceType_AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                            null(),
                            null_mut(),
                            0,
                        ),
                        "opening VideoToolbox device",
                    )?;
                    (*d.codec).get_format = Some(choose_videotoolbox);
                }
                HwInit::None => {}
                #[cfg(not(target_os = "linux"))]
                HwInit::Phantom(_) => {}
            }
            check(
                avcodec_open2(d.codec, decoder, null_mut()),
                "opening video codec",
            )?;
            if audio {
                d.setup_audio();
            }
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

    /// Best-effort audio setup: failures are contained (muted + reported via
    /// audio_state) and never fail video init.
    fn setup_audio(&mut self) {
        // SAFETY: format context is fully initialized; stream pointers stay
        // valid for the context lifetime. Allocations go straight into self
        // fields so Drop frees them on any later error.
        unsafe {
            let mut adecoder = null();
            let idx = av_find_best_stream(
                self.format,
                AVMediaType_AVMEDIA_TYPE_AUDIO,
                -1,
                -1,
                &mut adecoder,
                0,
            );
            if idx < 0 || adecoder.is_null() {
                return; // no audio track: audio_state stays "off"
            }
            self.audio_stream = idx;
            let astream = *(*self.format).streams.add(idx as usize);
            self.audio_tb = (*astream).time_base;
            self.audio_codec = avcodec_alloc_context3(adecoder);
            if self.audio_codec.is_null()
                || avcodec_parameters_to_context(self.audio_codec, (*astream).codecpar) < 0
                || avcodec_open2(self.audio_codec, adecoder, null_mut()) < 0
            {
                eprintln!("audio: codec setup failed; continuing muted");
                self.audio_failed = true;
                self.audio_stream = -1;
                return;
            }
            let shared = Shared::new();
            let handle = crate::audio::spawn(Arc::clone(&shared));
            self.audio_out = Some(AudioOut {
                shared,
                handle: Some(handle),
                swr: null_mut(),
                swr_key: (0, 0, 0),
            });
        }
    }

    pub fn audio_state(&self) -> &'static str {
        if !self.audio_wanted {
            return "off";
        }
        if self.audio_failed {
            return "error";
        }
        self.audio_out.as_ref().map_or("off", |o| o.shared.state())
    }
    pub fn audio_set_paused(&mut self, paused: bool) {
        if let Some(o) = &self.audio_out {
            o.shared.set_paused(paused);
        }
    }
    pub fn audio_set_position(&mut self, position: Duration) {
        if let Some(o) = &self.audio_out {
            o.shared.set_position(position);
        }
    }

    /// Contain all audio errors: log, mark failed, drop the output thread.
    /// Video decoding is never failed by audio.
    fn pump_audio(&mut self, packet: *mut AVPacket) {
        if self.audio_out.is_none() || self.audio_codec.is_null() {
            return;
        }
        if let Err(e) = self.pump_audio_inner(packet) {
            eprintln!("audio: {e:#}; continuing muted");
            self.audio_failed = true;
            self.audio_stream = -1;
            self.audio_out = None; // joins the thread
        }
    }
    fn pump_audio_inner(&mut self, packet: *mut AVPacket) -> Result<()> {
        // SAFETY: audio_codec is open (setup_audio succeeded); packet is a
        // live demuxer packet or null for flush. send_packet refs the data,
        // so the caller may unref right after.
        unsafe {
            let sent = avcodec_send_packet(self.audio_codec, packet);
            if sent < 0 && sent != -EAGAIN {
                bail!("sending audio packet ({sent})");
            }
            let frame = Frame::new()?;
            loop {
                let got = avcodec_receive_frame(self.audio_codec, frame.ptr);
                if got == -EAGAIN || got == EOF {
                    break;
                }
                check(got, "decoding audio")?;
                self.encode_audio_frame(frame.raw())?;
                av_frame_unref(frame.ptr);
            }
        }
        Ok(())
    }
    fn encode_audio_frame(&mut self, f: &AVFrame) -> Result<()> {
        let Some(out) = &mut self.audio_out else {
            return Ok(());
        };
        if out.shared.bytes() >= crate::audio::MAX_QUEUE_BYTES {
            return Ok(()); // backpressure: drop silently, video unaffected
        }
        let key = (f.format, f.sample_rate, f.ch_layout.nb_channels);
        // SAFETY: f is a live decoded frame owned by pump_audio_inner; its
        // planes remain valid for the duration of swr_convert.
        unsafe {
            if out.swr.is_null() || out.swr_key != key {
                if !out.swr.is_null() {
                    swr_free(&mut out.swr);
                }
                let mut layout = std::mem::zeroed::<AVChannelLayout>();
                av_channel_layout_default(&mut layout, 2);
                check(
                    swr_alloc_set_opts2(
                        &mut out.swr,
                        &layout,
                        AVSampleFormat_AV_SAMPLE_FMT_S16,
                        48_000,
                        &f.ch_layout,
                        f.format,
                        f.sample_rate,
                        0,
                        null_mut(),
                    ),
                    "allocating audio resampler",
                )?;
                ensure!(!out.swr.is_null(), "allocating audio resampler");
                check(swr_init(out.swr), "initializing audio resampler")?;
                out.swr_key = key;
            }
            let estimate = swr_get_out_samples(out.swr, f.nb_samples).max(0) as usize;
            let mut data = vec![0u8; estimate * 4];
            let out_ptr = data.as_mut_ptr();
            let in_ptr = if f.extended_data.is_null() {
                f.data.as_ptr()
            } else {
                f.extended_data
            };
            let converted = swr_convert(
                out.swr,
                std::ptr::addr_of!(out_ptr),
                estimate as i32,
                in_ptr.cast::<*const u8>(),
                f.nb_samples,
            );
            ensure!(converted >= 0, "resampling audio failed ({converted})");
            data.truncate(converted as usize * 4);
            let pts_ticks = if f.best_effort_timestamp != NO_PTS {
                f.best_effort_timestamp
            } else {
                f.pts
            };
            let nominal =
                Duration::from_secs_f64(f.nb_samples.max(1) as f64 / f.sample_rate.max(1) as f64);
            let pts = self
                .audio_timeline
                .stamp(pts_ticks, f.duration, self.audio_tb, nominal)?;
            out.shared.push(Chunk { pts, data });
        }
        Ok(())
    }
    fn flush_audio_at(&mut self, base: Duration) {
        // SAFETY: audio_codec is open when audio_out exists.
        unsafe {
            if !self.audio_codec.is_null() {
                avcodec_flush_buffers(self.audio_codec);
            }
        }
        self.audio_timeline = Timeline {
            base,
            next: base,
            ..Default::default()
        };
        if let Some(o) = &self.audio_out {
            o.shared.clear();
        }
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
        self.flush_audio_at(pos);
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
                        let cont = self.timeline.next;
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
                        self.flush_audio_at(cont);
                    }
                    code if code == -EAGAIN => {
                        let read = av_read_frame(self.format, self.packet);
                        if read == EOF {
                            check(avcodec_send_packet(self.codec, null()), "draining video")?;
                            self.pump_audio(null_mut());
                            continue;
                        }
                        check(read, "reading video packet")?;
                        let sent = if (*self.packet).stream_index == self.stream {
                            avcodec_send_packet(self.codec, self.packet)
                        } else {
                            0
                        };
                        if self.audio_stream >= 0
                            && (*self.packet).stream_index == self.audio_stream
                        {
                            // send_packet refs the packet data; the unref
                            // below (and on the video path) is still required.
                            self.pump_audio(self.packet);
                        }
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
        #[cfg(any(target_os = "linux", target_os = "windows"))]
        if frame.raw().format == CUDA {
            self.nvdec_active = true;
            let frame = frame.download_hwframe(CUDA, "CUDA")?;
            ensure!(
                supported(frame.raw().format),
                "unsupported NVDEC download format {}",
                frame.raw().format
            );
            return Ok(frame);
        }
        #[cfg(target_os = "windows")]
        if frame.raw().format == D3D11 {
            let frame = frame.download_hwframe(D3D11, "D3D11VA")?;
            ensure!(
                supported(frame.raw().format),
                "unsupported D3D11VA download format {}",
                frame.raw().format
            );
            return Ok(frame);
        }
        #[cfg(target_os = "macos")]
        if frame.raw().format == VIDEOTOOLBOX {
            let frame = frame.download_hwframe(VIDEOTOOLBOX, "VideoToolbox")?;
            ensure!(
                supported(frame.raw().format),
                "unsupported VideoToolbox download format {}",
                frame.raw().format
            );
            return Ok(frame);
        }
        #[cfg(target_os = "linux")]
        if self.hardware {
            return frame.map_prime();
        }
        ensure!(
            supported(frame.raw().format),
            "unsupported software pixel format {}",
            frame.raw().format
        );
        Ok(frame)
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
        assert!(Decoder::open(Path::new("/dev/null"), None, false, false, false).is_err());
        assert!(!supported(AVPixelFormat_AV_PIX_FMT_RGB24));
        assert!(supported(AVPixelFormat_AV_PIX_FMT_P010LE));
    }
}
