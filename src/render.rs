//! The owning GLES context must be current for all calls, including drop.
use crate::{av::*, display::HdrKind, egl::proc_address};
use anyhow::{Result, anyhow, bail, ensure};
use glow::{self as gl, HasContext};
use libc::c_void;
use std::ptr;

// Raw upload avoids constructing &[u8] over uninitialized FFmpeg row padding.
type SubImage = unsafe extern "C" fn(u32, i32, i32, i32, i32, i32, u32, u32, *const c_void);

pub struct Renderer {
    gl: gl::Context,
    program: gl::Program,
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
    fn bind(&self) {
        // SAFETY: several outputs can take turns using one current context.
        unsafe {
            self.gl.use_program(Some(self.program));
            for (i, &t) in self.textures.iter().enumerate() {
                self.gl.active_texture(gl::TEXTURE0 + i as u32);
                self.gl.bind_texture(gl::TEXTURE_2D, Some(t));
            }
        }
    }
    pub fn new() -> Result<Self> {
        let sub = proc_address("glTexSubImage2D");
        ensure!(!sub.is_null(), "missing glTexSubImage2D");
        // SAFETY: loader and function ABI match the current GLES3 context.
        unsafe {
            let gl = gl::Context::from_loader_function(proc_address);
            let program = gl.create_program().map_err(|e| anyhow!(e))?;
            let mut this = Self {
                gl,
                program,
                textures: Vec::with_capacity(3),
                storage: Default::default(),
                source: (0., 0.),
                sub_image: std::mem::transmute::<*const c_void, SubImage>(sub),
                uniforms: [None; 6],
                hdr_passthrough: false,
                ten_bit: false,
                transfer: "sdr",
            };
            let g = &this.gl;
            for (kind, src) in [
                (gl::VERTEX_SHADER, include_str!("../shaders/wall.vert")),
                (gl::FRAGMENT_SHADER, include_str!("../shaders/wall.frag")),
            ] {
                let shader = g.create_shader(kind).map_err(|e| anyhow!(e))?;
                g.attach_shader(program, shader);
                g.delete_shader(shader);
                g.shader_source(shader, src);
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
        let (layout, ten, divisor) = if fmt == AVPixelFormat_AV_PIX_FMT_DRM_PRIME {
            ensure!(
                !f.data[0].is_null() && !f.buf[0].is_null(),
                "missing DRM descriptor"
            );
            // SAFETY: FFmpeg DRM_PRIME frames store a live descriptor at data[0].
            let d = unsafe { &*f.data[0].cast::<AVDRMFrameDescriptor>() };
            let ten = self.import(d, [(w, h), half])?;
            (2, ten, if ten { 65535. / 64. } else { 255. })
        } else {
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
            (
                layout,
                bytes == 2,
                if layout == 4 { 255. / 64. } else { 255. },
            )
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

type Handle = *mut c_void;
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
        let target = proc_address("glEGLImageTargetTexture2DOES");
        ensure!(
            !target.is_null() && self.gl.supported_extensions().contains("GL_OES_EGL_image"),
            "missing GL_OES_EGL_image"
        );
        // SAFETY: current context supplies a live display, the extension
        // function has the OES ABI and eglQueryString returns a C string.
        unsafe {
            let display = eglGetCurrentDisplay();
            let extensions = eglQueryString(display, 0x3055);
            ensure!(!extensions.is_null(), "cannot query EGL extensions");
            let extensions = std::ffi::CStr::from_ptr(extensions).to_str()?;
            let has = |ext| extensions.split_ascii_whitespace().any(|s| s == ext);
            ensure!(
                has("EGL_EXT_image_dma_buf_import"),
                "EGL DMA-BUF import unavailable"
            );
            let target: unsafe extern "C" fn(u32, Handle) = std::mem::transmute(target);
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
                if modifier == 0x00ff_ffff_ffff_ffff
                    || (modifier == 0 && !has("EGL_EXT_image_dma_buf_import_modifiers"))
                {
                    attrs[12] = 0x3038;
                } else {
                    ensure!(
                        has("EGL_EXT_image_dma_buf_import_modifiers"),
                        "unsupported DRM modifier {modifier:#x}"
                    );
                }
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
                self.storage[i] = Default::default();
                self.gl.active_texture(gl::TEXTURE0 + i as u32);
                target(gl::TEXTURE_2D, image);
                // The GL sibling retains the storage after destroying the image.
                eglDestroyImage(display, image);
                self.check()?;
            }
        }
        Ok(ten)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: owner makes this context current for drop, even on init error.
        unsafe {
            self.gl.use_program(None);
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
