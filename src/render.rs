//! The owning GL/GLES context must be current for all calls, including drop.
use crate::{av::*, platform::HdrKind};
use anyhow::{Result, anyhow, bail, ensure};
use glow::{self as gl, HasContext};
#[cfg(target_os = "linux")]
use std::ptr;
use std::{borrow::Cow, ffi::c_void};

// Raw upload avoids constructing &[u8] over uninitialized FFmpeg row padding.
type SubImage = unsafe extern "C" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);
#[cfg(target_os = "linux")]
type ImageTarget = unsafe extern "C" fn(u32, *mut c_void);

/// Identity of one imported plane: dma-buf (dev, inode) plus shape params.
/// The cache holds a dup'd fd per entry, which keeps the inode allocated,
/// so a key can never alias a different buffer while cached.
#[cfg(target_os = "linux")]
type PlaneKey = (u64, u64, isize, isize, u32, u64, i32, i32);
#[cfg(target_os = "linux")]
struct PlaneImage {
    key: PlaneKey,
    image: *mut c_void,
    fd: i32,
    /// Texture targeted from `image` once at creation; steady-state frames
    /// only bind it instead of re-targeting (which recreates driver
    /// resources per frame in Mesa).
    texture: gl::Texture,
}
#[cfg(target_os = "linux")]
const MAX_CACHED_IMAGES: usize = 16;

fn shader_source(raw: &str, is_gles: bool) -> Cow<'_, str> {
    if is_gles {
        Cow::Borrowed(raw)
    } else {
        Cow::Owned(
            raw.replacen("#version 300 es", "#version 330 core", 1)
                .replace("precision highp float;\n", "")
                .replace("highp ", ""),
        )
    }
}

pub struct Renderer {
    gl: gl::Context,
    program: gl::Program,
    vao: Option<gl::VertexArray>,
    textures: Vec<gl::Texture>,
    storage: [(i32, i32, u32); 3],
    source: (f32, f32),
    sub_image: SubImage,
    uniforms: [Option<gl::UniformLocation>; 6],
    /// Effective HDR handling, set by the engine when the output/compositor
    /// can carry an HDR image description on 10-bit buffers.
    hdr_passthrough: bool,
    ten_bit: bool,
    /// What the last upload did, for `status`: sdr | pq-tonemapped |
    /// hlg-tonemapped | pq-passthrough | hlg-passthrough.
    pub transfer: &'static str,
    #[cfg(target_os = "linux")]
    image_target: Option<ImageTarget>,
    #[cfg(target_os = "linux")]
    cached_images: [Vec<PlaneImage>; 2],
    // Indexed by plane (0..=2): plane() software uploads invalidate their
    // slot; only planes 0-1 ever carry dmabuf cache entries.
    #[cfg(target_os = "linux")]
    bound_images: [Option<PlaneKey>; 3],
    #[cfg(target_os = "linux")]
    ext_dma_buf: Option<bool>,
    #[cfg(target_os = "linux")]
    ext_modifiers: Option<bool>,
    #[cfg(target_os = "linux")]
    gl_image_ext: Option<bool>,
}

/// Classify a frame transfer characteristic. PQ/HLG sources are HDR;
/// everything else (including unspecified) takes the SDR path as before.
#[allow(non_upper_case_globals)]
pub fn hdr_kind(trc: AVColorTransferCharacteristic) -> Option<HdrKind> {
    match trc {
        AVColorTransferCharacteristic_AVCOL_TRC_SMPTE2084 => Some(HdrKind::Pq),
        AVColorTransferCharacteristic_AVCOL_TRC_ARIB_STD_B67 => Some(HdrKind::Hlg),
        _ => None,
    }
}

/// Linear-light scale mapping HDR signal to SDR reference white
/// (203 cd/m²). PQ linear is normalized to 10000 cd/m², HLG to ~1000.
const PQ_SCALE: f32 = 10000. / 203.;
const HLG_SCALE: f32 = 1000. / 203.;

fn scale((w, h): (f32, f32), width: u32, height: u32, mode: &str) -> Result<(f32, f32)> {
    ensure!(
        width > 0 && height > 0 && w > 0. && h > 0.,
        "empty source or viewport"
    );
    let (x, y) = (width as f32 / w, height as f32 / h);
    let ratio = match mode {
        "stretch" => return Ok((1., 1.)),
        "fill" => x.max(y),
        "fit" => x.min(y),
        "center" => 1.,
        _ => bail!("unsupported scaling: {mode}"),
    };
    Ok((ratio / x, ratio / y))
}

#[allow(non_upper_case_globals)]
fn conversion(
    space: AVColorSpace,
    height: i32,
    full: bool,
    ten: bool,
    divisor: f32,
) -> Result<([f32; 9], [f32; 3])> {
    let (kr, kb) = match space {
        AVColorSpace_AVCOL_SPC_BT709 => (0.2126, 0.0722),
        AVColorSpace_AVCOL_SPC_BT2020_NCL => (0.2627, 0.0593),
        AVColorSpace_AVCOL_SPC_FCC => (0.30, 0.11),
        AVColorSpace_AVCOL_SPC_SMPTE240M => (0.212, 0.087),
        AVColorSpace_AVCOL_SPC_UNSPECIFIED if height > 576 => (0.2126, 0.0722),
        AVColorSpace_AVCOL_SPC_UNSPECIFIED
        | AVColorSpace_AVCOL_SPC_BT470BG
        | AVColorSpace_AVCOL_SPC_SMPTE170M => (0.299, 0.114),
        _ => bail!("unsupported YUV matrix {space}"),
    };
    let kg = 1. - kr - kb;
    let s = if ten { 4. } else { 1. };
    let max = 256. * s - 1.;
    let (black, y, c) = if full {
        (0., divisor / max, divisor / max)
    } else {
        (16. * s, divisor / (219. * s), divisor / (224. * s))
    };
    let u = 2. * (1. - kb) * c;
    let v = 2. * (1. - kr) * c;
    Ok((
        [y, y, y, 0., -kb * u / kg, u, v, -kr * v / kg, 0.],
        [black / divisor, 128. * s / divisor, 128. * s / divisor],
    ))
}

impl Renderer {
    #[cfg(target_os = "linux")]
    fn texture_for_plane(&self, i: usize, fallback: gl::Texture) -> gl::Texture {
        self.bound_images
            .get(i)
            .and_then(|bound| *bound)
            .and_then(|key| self.cached_images.get(i)?.iter().find(|e| e.key == key))
            .map_or(fallback, |e| e.texture)
    }
    #[cfg(not(target_os = "linux"))]
    fn texture_for_plane(&self, _i: usize, fallback: gl::Texture) -> gl::Texture {
        fallback
    }
    fn bind(&self) {
        // SAFETY: several outputs can take turns using one current context.
        unsafe {
            self.gl.use_program(Some(self.program));
            if let Some(vao) = self.vao {
                self.gl.bind_vertex_array(Some(vao));
            }
            for (i, &t) in self.textures.iter().enumerate() {
                self.gl.active_texture(gl::TEXTURE0 + i as u32);
                self.gl
                    .bind_texture(gl::TEXTURE_2D, Some(self.texture_for_plane(i, t)));
            }
        }
    }
    pub fn new(proc_address: fn(&str) -> *const c_void, is_gles: bool) -> Result<Self> {
        let sub = proc_address("glTexSubImage2D");
        ensure!(!sub.is_null(), "missing glTexSubImage2D");
        #[cfg(target_os = "linux")]
        let image_target = {
            let target_addr = proc_address("glEGLImageTargetTexture2DOES");
            if target_addr.is_null() {
                None
            } else {
                // SAFETY: resolved from the live EGL dispatch for this symbol.
                Some(unsafe { std::mem::transmute::<*const c_void, ImageTarget>(target_addr) })
            }
        };
        // SAFETY: loader and function ABI match the current GL/GLES3 context.
        unsafe {
            let gl = gl::Context::from_loader_function(proc_address);
            let program = gl.create_program().map_err(|e| anyhow!(e))?;
            let vao = if is_gles {
                None
            } else {
                let v = gl.create_vertex_array().map_err(|e| anyhow!(e))?;
                gl.bind_vertex_array(Some(v));
                Some(v)
            };
            let mut this = Self {
                gl,
                program,
                vao,
                textures: Vec::with_capacity(3),
                storage: Default::default(),
                source: (0., 0.),
                sub_image: std::mem::transmute::<*const c_void, SubImage>(sub),
                uniforms: [None; 6],
                hdr_passthrough: false,
                ten_bit: false,
                transfer: "sdr",
                #[cfg(target_os = "linux")]
                image_target,
                #[cfg(target_os = "linux")]
                cached_images: std::array::from_fn(|_| Vec::new()),
                #[cfg(target_os = "linux")]
                bound_images: [None, None, None],
                #[cfg(target_os = "linux")]
                ext_dma_buf: None,
                #[cfg(target_os = "linux")]
                ext_modifiers: None,
                #[cfg(target_os = "linux")]
                gl_image_ext: None,
            };
            let g = &this.gl;
            for (kind, src) in [
                (gl::VERTEX_SHADER, include_str!("../shaders/wall.vert")),
                (gl::FRAGMENT_SHADER, include_str!("../shaders/wall.frag")),
            ] {
                let shader = g.create_shader(kind).map_err(|e| anyhow!(e))?;
                g.attach_shader(program, shader);
                g.delete_shader(shader);
                let src = shader_source(src, is_gles);
                g.shader_source(shader, &src);
                g.compile_shader(shader);
                ensure!(
                    g.get_shader_compile_status(shader),
                    "shader: {}",
                    g.get_shader_info_log(shader)
                );
            }
            g.link_program(program);
            ensure!(
                g.get_program_link_status(program),
                "link: {}",
                g.get_program_info_log(program)
            );
            g.use_program(Some(program));
            this.uniforms = [
                "layoutId",
                "conversion",
                "offset",
                "scale",
                "tonemapId",
                "tonemapScale",
            ]
            .map(|name| g.get_uniform_location(program, name));
            g.pixel_store_i32(gl::UNPACK_ALIGNMENT, 1);
            this.ensure_textures()?;
            this.check()?;
            Ok(this)
        }
    }

    pub fn set_hdr_passthrough(&mut self, on: bool) {
        self.hdr_passthrough = on;
    }
    pub fn set_ten_bit(&mut self, on: bool) {
        self.ten_bit = on;
    }
    pub fn ten_bit(&self) -> bool {
        self.ten_bit
    }

    /// Create the three plane textures if release() dropped them.
    /// The owning context must be current.
    fn ensure_textures(&mut self) -> Result<()> {
        if !self.textures.is_empty() {
            return Ok(());
        }
        // SAFETY: current context owns the program and texture names.
        unsafe {
            let g = &self.gl;
            g.use_program(Some(self.program));
            for (i, name) in ["plane0", "plane1", "plane2"].iter().enumerate() {
                let tex = g.create_texture().map_err(|e| anyhow!(e))?;
                self.textures.push(tex);
                g.active_texture(gl::TEXTURE0 + i as u32);
                g.bind_texture(gl::TEXTURE_2D, Some(tex));
                for (param, value) in [
                    (gl::TEXTURE_MIN_FILTER, gl::LINEAR),
                    (gl::TEXTURE_MAG_FILTER, gl::LINEAR),
                    (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
                    (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
                ] {
                    g.tex_parameter_i32(gl::TEXTURE_2D, param, value as i32);
                }
                g.uniform_1_i32(
                    g.get_uniform_location(self.program, name).as_ref(),
                    i as i32,
                );
            }
        }
        self.storage = Default::default();
        self.check()
    }

    /// Delete all plane textures and forget their storage, for idle release.
    /// The next upload recreates them via ensure_textures().
    /// The owning context must be current.
    pub fn release(&mut self) {
        #[cfg(target_os = "linux")]
        self.clear_cached_images();
        // SAFETY: current context owns these texture names.
        unsafe {
            for t in self.textures.drain(..) {
                self.gl.delete_texture(t);
            }
            self.gl.use_program(None);
        }
        self.storage = Default::default();
        self.source = (0., 0.);
    }

    /// Destroy cached EGLImages and close their pinned fds. Context must be
    /// current (same contract as release()/Drop).
    #[cfg(target_os = "linux")]
    fn clear_cached_images(&mut self) {
        if self.cached_images.iter().all(|v| v.is_empty()) {
            return;
        }
        // SAFETY: current display/context; handles are owned by the cache.
        unsafe {
            let display = eglGetCurrentDisplay();
            for plane in &mut self.cached_images {
                for entry in plane.drain(..) {
                    self.gl.delete_texture(entry.texture);
                    if !entry.image.is_null() {
                        eglDestroyImage(display, entry.image);
                    }
                    libc::close(entry.fd);
                }
            }
        }
        self.bound_images = [None, None, None];
    }

    fn check(&self) -> Result<()> {
        // SAFETY: renderer context is current.
        let err = unsafe { self.gl.get_error() };
        ensure!(err == gl::NO_ERROR, "GLES error {err:#x}");
        Ok(())
    }

    // SAFETY: data points at h readable rows of w*bpp bytes at signed stride.
    unsafe fn plane(
        &mut self,
        i: usize,
        (w, h): (i32, i32),
        bpp: i32,
        data: *const u8,
        stride: i32,
    ) -> Result<()> {
        ensure!(
            !data.is_null() && stride.unsigned_abs() >= w as u32 * bpp as u32 && stride % bpp == 0,
            "invalid plane {i} stride or pointer"
        );
        let (internal, format) = match bpp {
            1 => (gl::R8, gl::RED),
            2 => (gl::RG8, gl::RG),
            4 => (gl::RGBA8, gl::RGBA),
            _ => bail!("unsupported pixel size"),
        };
        let g = &self.gl;
        // SAFETY: current context owns the bound textures. Negative strides
        // require separate rows because GL_UNPACK_ROW_LENGTH is unsigned.
        unsafe {
            g.active_texture(gl::TEXTURE0 + i as u32);
            if self.storage[i] != (w, h, internal) {
                g.tex_image_2d(
                    gl::TEXTURE_2D,
                    0,
                    internal as i32,
                    w,
                    h,
                    0,
                    format,
                    gl::UNSIGNED_BYTE,
                    gl::PixelUnpackData::Slice(None),
                );
                self.check()?;
                self.storage[i] = (w, h, internal);
            }
            g.pixel_store_i32(gl::UNPACK_ROW_LENGTH, stride.max(0) / bpp);
            let rows = if stride < 0 { 1 } else { h };
            for y in (0..h).step_by(rows as usize) {
                (self.sub_image)(
                    gl::TEXTURE_2D,
                    0,
                    0,
                    y,
                    w,
                    rows,
                    format,
                    gl::UNSIGNED_BYTE,
                    data.offset(y as isize * stride as isize).cast(),
                );
            }
            g.pixel_store_i32(gl::UNPACK_ROW_LENGTH, 0);
        }
        // Software upload overwrote this texture: any cached dmabuf binding
        // for it is no longer what's displayed.
        #[cfg(target_os = "linux")]
        {
            self.bound_images[i] = None;
        }
        self.check()
    }

    pub fn upload_image(&mut self, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
        self.ensure_textures()?;
        self.bind();
        let (w, h) = (i32::try_from(w)?, i32::try_from(h)?);
        ensure!(
            w > 0 && h > 0 && w <= i32::MAX / 4 && rgba.len() == w as usize * h as usize * 4,
            "invalid RGBA image dimensions"
        );
        // SAFETY: exact tightly packed size checked above; held is null or owned.
        unsafe {
            self.plane(0, (w, h), 4, rgba.as_ptr(), 4 * w)?;
            self.gl.uniform_1_i32(self.uniforms[0].as_ref(), 0);
            self.gl.uniform_1_i32(self.uniforms[4].as_ref(), 0);
        }
        self.transfer = "sdr";
        self.source = (w as f32, h as f32);
        self.check()
    }

    /// Accepts live, decoder-owned AVFrames with their backing buffers attached.
    #[allow(non_upper_case_globals)]
    pub fn upload_video(&mut self, f: &AVFrame) -> Result<()> {
        self.ensure_textures()?;
        self.bind();
        let (w, h) = (f.width, f.height);
        ensure!(
            w > 0 && h > 0 && w < i32::MAX / 4 && h < i32::MAX,
            "invalid video dimensions"
        );
        // HDR sources pass through untouched when the engine negotiated an
        // HDR surface description on 10-bit buffers; otherwise tone-map to
        // SDR in the shader. SDR sources are unchanged.
        let hdr = hdr_kind(f.color_trc);
        let (tonemap_id, tonemap_scale) = match hdr {
            Some(HdrKind::Pq) if self.hdr_passthrough => (0, 1.),
            Some(HdrKind::Pq) => (1, PQ_SCALE),
            Some(HdrKind::Hlg) if self.hdr_passthrough => (0, 1.),
            Some(HdrKind::Hlg) => (2, HLG_SCALE),
            None => (0, 1.),
        };
        self.transfer = match (hdr, tonemap_id) {
            (Some(HdrKind::Pq), 0) => "pq-passthrough",
            (Some(HdrKind::Pq), _) => "pq-tonemapped",
            (Some(HdrKind::Hlg), 0) => "hlg-passthrough",
            (Some(HdrKind::Hlg), _) => "hlg-tonemapped",
            (None, _) => "sdr",
        };
        let fmt = f.format;
        let jpeg = matches!(
            fmt,
            AVPixelFormat_AV_PIX_FMT_YUVJ420P
                | AVPixelFormat_AV_PIX_FMT_YUVJ422P
                | AVPixelFormat_AV_PIX_FMT_YUVJ444P
        );
        let full = f.color_range == AVColorRange_AVCOL_RANGE_JPEG
            || (jpeg && f.color_range == AVColorRange_AVCOL_RANGE_UNSPECIFIED);
        let half = ((w + 1) / 2, (h + 1) / 2);
        let (layout, ten, divisor) = {
            #[cfg(target_os = "linux")]
            if fmt == AVPixelFormat_AV_PIX_FMT_DRM_PRIME {
                ensure!(
                    !f.data[0].is_null() && !f.buf[0].is_null(),
                    "missing DRM descriptor"
                );
                // SAFETY: FFmpeg DRM_PRIME frames store a live descriptor at data[0].
                let d = unsafe { &*f.data[0].cast::<AVDRMFrameDescriptor>() };
                let ten = self.import(d, [(w, h), half])?;
                (2, ten, if ten { 65535. / 64. } else { 255. })
            } else {
                self.upload_software_planes(f, fmt, w, h, half)?
            }
            #[cfg(not(target_os = "linux"))]
            {
                self.upload_software_planes(f, fmt, w, h, half)?
            }
        };
        let (matrix, offset) = conversion(f.colorspace, h, full, ten, divisor)?;
        let g = &self.gl;
        // SAFETY: current program owns these uniforms; arrays have exact sizes.
        unsafe {
            g.uniform_1_i32(self.uniforms[0].as_ref(), layout);
            g.uniform_matrix_3_f32_slice(self.uniforms[1].as_ref(), false, &matrix);
            g.uniform_3_f32_slice(self.uniforms[2].as_ref(), &offset);
            g.uniform_1_i32(self.uniforms[4].as_ref(), tonemap_id);
            g.uniform_1_f32(self.uniforms[5].as_ref(), tonemap_scale);
        }
        let sar = f.sample_aspect_ratio;
        let aspect = if sar.num > 0 && sar.den > 0 {
            sar.num as f32 / sar.den as f32
        } else {
            1.
        };
        self.source = (w as f32 * aspect, h as f32);
        self.check()
    }

    #[allow(non_upper_case_globals)]
    fn upload_software_planes(
        &mut self,
        f: &AVFrame,
        fmt: AVPixelFormat,
        w: i32,
        h: i32,
        half: (i32, i32),
    ) -> Result<(i32, bool, f32)> {
        let (layout, chroma) = match fmt {
            AVPixelFormat_AV_PIX_FMT_YUV420P | AVPixelFormat_AV_PIX_FMT_YUVJ420P => (1, half),
            AVPixelFormat_AV_PIX_FMT_YUV422P | AVPixelFormat_AV_PIX_FMT_YUVJ422P => {
                (1, (half.0, h))
            }
            AVPixelFormat_AV_PIX_FMT_YUV444P | AVPixelFormat_AV_PIX_FMT_YUVJ444P => (1, (w, h)),
            AVPixelFormat_AV_PIX_FMT_NV12 => (2, half),
            AVPixelFormat_AV_PIX_FMT_YUV420P10LE => (3, half),
            AVPixelFormat_AV_PIX_FMT_P010LE => (4, half),
            _ => bail!("unsupported software pixel format {}", f.format),
        };
        let bytes = if layout >= 3 { 2 } else { 1 };
        // SAFETY: live FFmpeg frames provide the specified planes for each
        // format, including the final row when the stride is negative.
        unsafe {
            self.plane(0, (w, h), bytes, f.data[0], f.linesize[0])?;
            if layout == 1 || layout == 3 {
                for i in 1..=2 {
                    self.plane(i, chroma, bytes, f.data[i], f.linesize[i])?;
                }
            } else {
                self.plane(1, chroma, bytes * 2, f.data[1], f.linesize[1])?;
            }
        }
        Ok((
            layout,
            bytes == 2,
            if layout == 4 { 255. / 64. } else { 255. },
        ))
    }

    pub fn draw(&mut self, width: u32, height: u32, scaling: &str) -> Result<()> {
        if self.textures.is_empty() {
            // Idle-released: nothing to draw until the next upload recreates
            // textures. The engine reloads sources before presenting again.
            return Ok(());
        }
        self.bind();
        let (x, y) = scale(self.source, width, height, scaling)?;
        let g = &self.gl;
        // SAFETY: GLES3 gl_VertexID generates four vertices without buffers.
        unsafe {
            g.viewport(0, 0, width.try_into()?, height.try_into()?);
            g.uniform_2_f32(self.uniforms[3].as_ref(), x, y);
            if x < 1. || y < 1. {
                g.clear_color(0., 0., 0., 1.);
                g.clear(gl::COLOR_BUFFER_BIT);
            }
            g.draw_arrays(gl::TRIANGLE_STRIP, 0, 4);
        }
        self.check()
    }
}

#[cfg(target_os = "linux")]
type Handle = *mut c_void;
#[cfg(target_os = "linux")]
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetCurrentDisplay() -> Handle;
    fn eglQueryString(display: Handle, name: i32) -> *const libc::c_char;
    fn eglCreateImage(
        display: Handle,
        context: Handle,
        target: u32,
        buffer: Handle,
        attrs: *const isize,
    ) -> Handle;
    fn eglDestroyImage(display: Handle, image: Handle) -> u32;
    fn eglGetError() -> u32;
}

#[cfg(target_os = "linux")]
impl Renderer {
    fn import(&mut self, d: &AVDRMFrameDescriptor, dims: [(i32, i32); 2]) -> Result<bool> {
        const NV12: u32 = u32::from_le_bytes(*b"NV12");
        const P010: u32 = u32::from_le_bytes(*b"P010");
        const R8: u32 = u32::from_le_bytes(*b"R8  ");
        const R16: u32 = u32::from_le_bytes(*b"R16 ");
        const GR88: u32 = u32::from_le_bytes(*b"GR88");
        const GR32: u32 = u32::from_le_bytes(*b"GR32");
        let [a, b, ..] = &d.layers;
        let ten = match (d.nb_layers, a.format, a.nb_planes) {
            (1, NV12, 2) => false,
            (1, P010, 2) => true,
            (2, R8, 1) if b.format == GR88 && b.nb_planes == 1 => false,
            (2, R16, 1) if b.format == GR32 && b.nb_planes == 1 => true,
            _ => bail!("unsupported DRM layers: {:#x}, {:#x}", a.format, b.format),
        };
        let formats = if ten { [R16, GR32] } else { [R8, GR88] };
        let gl_image_ext = *self
            .gl_image_ext
            .get_or_insert_with(|| self.gl.supported_extensions().contains("GL_OES_EGL_image"));
        ensure!(
            self.image_target.is_some() && gl_image_ext,
            "missing GL_OES_EGL_image"
        );
        // SAFETY: current context supplies a live display; eglQueryString
        // returns a C string owned by the EGL library. Extension answers are
        // cached after the first query (they cannot change for a display).
        unsafe {
            let display = eglGetCurrentDisplay();
            if self.ext_dma_buf.is_none() {
                self.ext_dma_buf = Some(false);
                self.ext_modifiers = Some(false);
                let extensions = eglQueryString(display, 0x3055);
                if !extensions.is_null()
                    && let Ok(ext) = std::ffi::CStr::from_ptr(extensions).to_str()
                {
                    let has = |e: &str| ext.split_ascii_whitespace().any(|s| s == e);
                    self.ext_dma_buf = Some(has("EGL_EXT_image_dma_buf_import"));
                    self.ext_modifiers = Some(has("EGL_EXT_image_dma_buf_import_modifiers"));
                }
            }
            ensure!(
                self.ext_dma_buf == Some(true),
                "EGL DMA-BUF import unavailable"
            );
            let modifiers_ok = self.ext_modifiers == Some(true);
            let target = self.image_target.unwrap();
            for (i, (w, h)) in dims.into_iter().enumerate() {
                let p = if d.nb_layers == 1 {
                    &a.planes[i]
                } else {
                    &d.layers[i].planes[0]
                };
                ensure!(
                    p.object_index >= 0
                        && p.object_index < d.nb_objects
                        && d.nb_objects as usize <= d.objects.len(),
                    "invalid DRM object"
                );
                let obj = &d.objects[p.object_index as usize];
                ensure!(
                    p.pitch > 0 && p.offset >= 0 && obj.fd >= 0,
                    "invalid DMA-BUF plane"
                );
                // EGL_WIDTH, HEIGHT, LINUX_DRM_FOURCC, PLANE0_FD/OFFSET/PITCH,
                // optional MODIFIER_LO/HI, EGL_NONE. FDs stay owned by FFmpeg.
                let modifier = obj.format_modifier;
                let mut attrs = [
                    0x3057,
                    w as isize,
                    0x3056,
                    h as isize,
                    0x3271,
                    formats[i] as isize,
                    0x3272,
                    obj.fd as isize,
                    0x3273,
                    p.offset,
                    0x3274,
                    p.pitch,
                    0x3443,
                    modifier as u32 as isize,
                    0x3444,
                    (modifier >> 32) as isize,
                    0x3038,
                ];
                if modifier == 0x00ff_ffff_ffff_ffff || (modifier == 0 && !modifiers_ok) {
                    attrs[12] = 0x3038;
                } else {
                    ensure!(modifiers_ok, "unsupported DRM modifier {modifier:#x}");
                }
                // Cache key: dma-buf identity via fstat (dev+inode) plus shape
                // params, so the same underlying buffer hits across the
                // per-frame dup'd export fds. A dup'd fd is pinned per entry
                // (see PlaneKey) so the inode cannot be recycled under a key.
                let mut stat = std::mem::zeroed::<libc::stat>();
                ensure!(
                    libc::fstat(obj.fd, &mut stat) == 0,
                    "stat DMA-BUF plane {i}"
                );
                let key: PlaneKey = (
                    stat.st_dev,
                    stat.st_ino,
                    p.pitch,
                    p.offset,
                    formats[i],
                    modifier,
                    w,
                    h,
                );
                if self.bound_images[i] == Some(key)
                    && self.cached_images[i].iter().any(|e| e.key == key)
                {
                    self.check()?;
                    continue;
                }
                // One GL texture per cached EGLImage, targeted once at
                // creation: steady-state frames only re-bind it (client-side
                // state), avoiding per-frame driver resource creation in
                // glEGLImageTargetTexture2DOES.
                let (image, texture, cached_now) = match self.cached_images[i]
                    .iter()
                    .find(|e| e.key == key)
                    .map(|e| (e.image, e.texture))
                {
                    Some((image, texture)) => (image, texture, true),
                    None => {
                        let image = eglCreateImage(
                            display,
                            ptr::null_mut(),
                            0x3270,
                            ptr::null_mut(),
                            attrs.as_ptr(),
                        );
                        ensure!(
                            !image.is_null(),
                            "DMA-BUF plane {i} import: EGL {:#x}",
                            eglGetError()
                        );
                        let texture = match self.gl.create_texture() {
                            Ok(t) => t,
                            Err(e) => {
                                eglDestroyImage(display, image);
                                bail!("{e}");
                            }
                        };
                        self.gl.active_texture(gl::TEXTURE0 + i as u32);
                        self.gl.bind_texture(gl::TEXTURE_2D, Some(texture));
                        for (param, value) in [
                            (gl::TEXTURE_MIN_FILTER, gl::LINEAR),
                            (gl::TEXTURE_MAG_FILTER, gl::LINEAR),
                            (gl::TEXTURE_WRAP_S, gl::CLAMP_TO_EDGE),
                            (gl::TEXTURE_WRAP_T, gl::CLAMP_TO_EDGE),
                        ] {
                            self.gl
                                .tex_parameter_i32(gl::TEXTURE_2D, param, value as i32);
                        }
                        target(gl::TEXTURE_2D, image);
                        (image, texture, false)
                    }
                };
                self.gl.active_texture(gl::TEXTURE0 + i as u32);
                self.gl.bind_texture(gl::TEXTURE_2D, Some(texture));
                if cached_now {
                    self.bound_images[i] = Some(key);
                } else {
                    let owned = libc::dup(obj.fd);
                    if owned >= 0 {
                        self.cached_images[i].push(PlaneImage {
                            key,
                            image,
                            fd: owned,
                            texture,
                        });
                        self.bound_images[i] = Some(key);
                        if self.cached_images[i].len() > MAX_CACHED_IMAGES {
                            let old = self.cached_images[i].remove(0);
                            if self.bound_images[i] == Some(old.key) {
                                self.bound_images[i] = None;
                            }
                            self.gl.delete_texture(old.texture);
                            eglDestroyImage(display, old.image);
                            libc::close(old.fd);
                        }
                    } else {
                        // No pin possible: use once, then destroy as before.
                        self.gl.delete_texture(texture);
                        eglDestroyImage(display, image);
                        self.bound_images[i] = None;
                    }
                }
                self.check()?;
            }
        }
        Ok(ten)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        self.clear_cached_images();
        // SAFETY: owner makes this context current for drop, even on init error.
        unsafe {
            self.gl.use_program(None);
            if let Some(vao) = self.vao {
                self.gl.bind_vertex_array(None);
                self.gl.delete_vertex_array(vao);
            }
            for t in self.textures.drain(..) {
                self.gl.delete_texture(t);
            }
            self.gl.delete_program(self.program);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn centered_scaling() -> Result<()> {
        for (mode, expected) in [
            ("fit", (1., 0.5)),
            ("fill", (2., 1.)),
            ("center", (0.5, 0.25)),
            ("stretch", (1., 1.)),
        ] {
            assert_eq!(scale((2., 1.), 4, 4, mode)?, expected);
        }
        Ok(())
    }

    #[test]
    fn hdr_transfer_classification() {
        assert_eq!(
            hdr_kind(AVColorTransferCharacteristic_AVCOL_TRC_SMPTE2084),
            Some(HdrKind::Pq)
        );
        assert_eq!(
            hdr_kind(AVColorTransferCharacteristic_AVCOL_TRC_ARIB_STD_B67),
            Some(HdrKind::Hlg)
        );
        assert_eq!(
            hdr_kind(AVColorTransferCharacteristic_AVCOL_TRC_BT709),
            None
        );
        assert_eq!(
            hdr_kind(AVColorTransferCharacteristic_AVCOL_TRC_UNSPECIFIED),
            None
        );
    }

    #[test]
    fn limited_range_white_and_neutral() -> Result<()> {
        for (ten, divisor) in [
            (false, 255.),
            (true, 255.),
            (true, 255. / 64.),
            (true, 65535. / 64.),
        ] {
            let (m, o) = conversion(AVColorSpace_AVCOL_SPC_BT2020_NCL, 1080, false, ten, divisor)?;
            let step = (if ten { 4. } else { 1. }) / divisor;
            assert!(((235. * step - o[0]) * m[0] - 1.).abs() < 1e-5);
            assert_eq!(o[1], 128. * step);
            assert_eq!(o[2], o[1]);
        }
        Ok(())
    }
}
