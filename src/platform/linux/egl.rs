use anyhow::{Result, ensure};
use std::{
    ffi::{CString, c_char, c_void},
    ptr::null_mut,
    rc::Rc,
};
use wayland_client::{Proxy, protocol::wl_surface::WlSurface};
use wayland_egl::WlEglSurface;

type Handle = *mut c_void;
#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetPlatformDisplay(platform: u32, native: Handle, attrs: *const isize) -> Handle;
    fn eglInitialize(d: Handle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(
        d: Handle,
        attrs: *const i32,
        config: *mut Handle,
        n: i32,
        count: *mut i32,
    ) -> u32;
    fn eglCreateContext(d: Handle, c: Handle, share: Handle, attrs: *const i32) -> Handle;
    fn eglCreateWindowSurface(d: Handle, c: Handle, w: *const c_void, attrs: *const i32) -> Handle;
    fn eglMakeCurrent(d: Handle, draw: Handle, read: Handle, context: Handle) -> u32;
    fn eglSwapInterval(d: Handle, n: i32) -> u32;
    fn eglSwapBuffers(d: Handle, s: Handle) -> u32;
    fn eglDestroySurface(d: Handle, s: Handle) -> u32;
    fn eglDestroyContext(d: Handle, c: Handle) -> u32;
    fn eglTerminate(d: Handle) -> u32;
    fn eglGetProcAddress(name: *const c_char) -> *const c_void;
    fn eglGetError() -> u32;
}

pub fn proc_address(name: &str) -> *const c_void {
    CString::new(name).map_or(std::ptr::null(), |s| {
        // SAFETY: name is NUL terminated and valid for this lookup.
        unsafe { eglGetProcAddress(s.as_ptr()) }
    })
}
fn check(ok: bool, op: &str) -> Result<()> {
    // SAFETY: EGL error state is local to the calling thread.
    ensure!(ok, "{op}: EGL {:#x}", unsafe { eglGetError() });
    Ok(())
}
pub struct Context {
    d: Handle,
    config: Handle,
    ctx: Handle,
    /// True when a 10-bit-per-channel EGL config was selected (HDR capable).
    pub ten_bit: bool,
}
impl Context {
    pub fn new(raw: Handle) -> Result<Rc<Self>> {
        // SAFETY: display is the live system wl_display owned by the event loop.
        // Attribute lists end in EGL_NONE and output pointers reference stack storage.
        unsafe {
            let d = eglGetPlatformDisplay(0x31d8, raw, std::ptr::null());
            check(!d.is_null(), "Wayland display")?;
            check(eglInitialize(d, null_mut(), null_mut()) != 0, "initialize")?;
            let mut this = Self {
                d,
                config: null_mut(),
                ctx: null_mut(),
                ten_bit: false,
            };
            let mut count = 0;
            // Prefer a 10-bit config (ARGB2101010 buffers) for HDR passthrough;
            // fall back to 8-bit where the driver/compositor cannot do 10-bit.
            let attrs10 = [
                0x3033, 4, 0x3040, 0x40, 0x3024, 10, 0x3023, 10, 0x3022, 10, 0x3021, 2, 0x3038,
            ];
            if eglChooseConfig(d, attrs10.as_ptr(), &mut this.config, 1, &mut count) != 0
                && count == 1
            {
                this.ten_bit = true;
            } else {
                let attrs = [
                    0x3033, 4, 0x3040, 0x40, 0x3024, 8, 0x3023, 8, 0x3022, 8, 0x3038,
                ];
                check(
                    eglChooseConfig(d, attrs.as_ptr(), &mut this.config, 1, &mut count) != 0
                        && count == 1,
                    "ES3 config",
                )?;
            }
            this.ctx = eglCreateContext(d, this.config, null_mut(), [0x3098, 3, 0x3038].as_ptr());
            check(!this.ctx.is_null(), "ES3 context")?;
            Ok(Rc::new(this))
        }
    }
    pub fn ten_bit(&self) -> bool {
        self.ten_bit
    }
    pub fn window(self: &Rc<Self>, s: &WlSurface, w: u32, h: u32) -> Result<Window> {
        let native = WlEglSurface::new(s.id(), w as i32, h as i32)?;
        // SAFETY: native window remains owned until the EGL surface is destroyed.
        let surface =
            unsafe { eglCreateWindowSurface(self.d, self.config, native.ptr(), std::ptr::null()) };
        check(!surface.is_null(), "window")?;
        let window = Window {
            context: self.clone(),
            surface,
            native,
        };
        window.bind()?;
        // SAFETY: surface is current. Wayland callbacks provide backpressure.
        unsafe { eglSwapInterval(self.d, 0) };
        Ok(window)
    }
}
pub struct Window {
    context: Rc<Context>,
    surface: Handle,
    native: WlEglSurface,
}
impl Window {
    pub fn resize(&self, w: u32, h: u32) {
        self.native.resize(w as i32, h as i32, 0, 0)
    }
    pub fn bind(&self) -> Result<()> {
        // SAFETY: surface and context belong to this display and thread.
        check(
            unsafe { eglMakeCurrent(self.context.d, self.surface, self.surface, self.context.ctx) }
                != 0,
            "make current",
        )
    }
    pub fn swap(&self) -> Result<()> {
        // SAFETY: called after bind on this window.
        check(
            unsafe { eglSwapBuffers(self.context.d, self.surface) } != 0,
            "swap",
        )
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: releasing the current binding before dropping the native window.
        unsafe {
            eglMakeCurrent(self.context.d, null_mut(), null_mut(), null_mut());
            eglDestroySurface(self.context.d, self.surface);
        }
    }
}
impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: final owner; all EGL windows have been destroyed.
        unsafe {
            if !self.ctx.is_null() {
                eglDestroyContext(self.d, self.ctx);
            }
            eglTerminate(self.d);
        }
    }
}
