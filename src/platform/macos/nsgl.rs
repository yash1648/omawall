use anyhow::{Context as _, Result, bail, ensure};
use objc2::{
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject},
};
use objc2_app_kit::{NSView, NSWindow};
use std::{
    ffi::{CString, c_void},
    rc::Rc,
};

#[link(name = "OpenGL", kind = "framework")]
unsafe extern "C" {}

// NSOpenGLPixelFormatAttribute constants from <AppKit/NSOpenGL.h>.
const NS_OPENGL_PFA_DOUBLE_BUFFER: u32 = 5;
const NS_OPENGL_PFA_COLOR_SIZE: u32 = 8;
const NS_OPENGL_PFA_ALPHA_SIZE: u32 = 11;
const NS_OPENGL_PFA_ACCELERATED: u32 = 73;
const NS_OPENGL_PFA_ALLOW_OFFLINE_RENDERERS: u32 = 96;
const NS_OPENGL_PFA_OPENGL_PROFILE: u32 = 99;
const NS_OPENGL_PROFILE_VERSION_3_2_CORE: u32 = 0x3200;
const NS_OPENGL_PROFILE_VERSION_4_1_CORE: u32 = 0x4100;

// NSOpenGLContextParameterSwapInterval from <AppKit/NSOpenGL.h>.
const NS_OPENGL_CP_SWAP_INTERVAL: isize = 222;

pub fn proc_address(name: &str) -> *const c_void {
    CString::new(name).map_or(std::ptr::null(), |s| {
        // SAFETY: `s` is a valid NUL-terminated C string; RTLD_DEFAULT searches
        // loaded frameworks including OpenGL.framework.
        unsafe { libc::dlsym(libc::RTLD_DEFAULT, s.as_ptr()) }
    })
}

pub struct Context {
    pixel_format: Retained<AnyObject>,
    share_ctx: Retained<AnyObject>,
}

impl Context {
    pub fn new() -> Result<Rc<Self>> {
        let pf_cls = AnyClass::get(c"NSOpenGLPixelFormat")
            .context("NSOpenGLPixelFormat class unavailable")?;
        let ctx_cls =
            AnyClass::get(c"NSOpenGLContext").context("NSOpenGLContext class unavailable")?;

        let pixel_format = Self::choose_pixel_format(pf_cls)?;

        // SAFETY: `ctx_cls` is NSOpenGLContext and `pixel_format` is a valid
        // NSOpenGLPixelFormat instance; initWithFormat:shareContext: returns an
        // owned instance or nil on failure.
        let share_ptr: *mut AnyObject = unsafe {
            let alloc: *mut AnyObject = msg_send![ctx_cls, alloc];
            msg_send![alloc, initWithFormat: &*pixel_format, shareContext: std::ptr::null::<AnyObject>()]
        };
        // SAFETY: `share_ptr` is newly allocated with +1 retain count if non-null.
        let share_ctx = unsafe { Retained::from_raw(share_ptr) }
            .context("failed to create root NSOpenGLContext")?;

        Ok(Rc::new(Self {
            pixel_format,
            share_ctx,
        }))
    }

    fn choose_pixel_format(pf_cls: &AnyClass) -> Result<Retained<AnyObject>> {
        for profile in [
            NS_OPENGL_PROFILE_VERSION_4_1_CORE,
            NS_OPENGL_PROFILE_VERSION_3_2_CORE,
        ] {
            let attrs: [u32; 11] = [
                NS_OPENGL_PFA_OPENGL_PROFILE,
                profile,
                NS_OPENGL_PFA_ACCELERATED,
                NS_OPENGL_PFA_DOUBLE_BUFFER,
                NS_OPENGL_PFA_ALLOW_OFFLINE_RENDERERS,
                NS_OPENGL_PFA_COLOR_SIZE,
                24,
                NS_OPENGL_PFA_ALPHA_SIZE,
                8,
                0,
                0,
            ];
            // SAFETY: `attrs` is 0-terminated and lives across initWithAttributes:.
            let ptr: *mut AnyObject = unsafe {
                let alloc: *mut AnyObject = msg_send![pf_cls, alloc];
                msg_send![alloc, initWithAttributes: attrs.as_ptr()]
            };
            // SAFETY: `ptr` is +1 retained if non-null.
            if let Some(pf) = unsafe { Retained::from_raw(ptr) } {
                return Ok(pf);
            }
        }
        bail!("NSOpenGLPixelFormat initialization failed for 4.1/3.2 Core profiles")
    }

    pub fn ten_bit(&self) -> bool {
        false
    }

    pub fn window(
        self: &Rc<Self>,
        ns_window: Retained<NSWindow>,
        view: Retained<NSView>,
    ) -> Result<Window> {
        let ctx_cls =
            AnyClass::get(c"NSOpenGLContext").context("NSOpenGLContext class unavailable")?;
        // SAFETY: `self.pixel_format` and `self.share_ctx` are live Objective-C
        // objects for the lifetime of `self`.
        let gl_ptr: *mut AnyObject = unsafe {
            let alloc: *mut AnyObject = msg_send![ctx_cls, alloc];
            msg_send![alloc, initWithFormat: &*self.pixel_format, shareContext: &*self.share_ctx]
        };
        // SAFETY: `gl_ptr` is +1 retained if non-null.
        let gl_ctx =
            unsafe { Retained::from_raw(gl_ptr) }.context("failed to create NSOpenGLContext")?;

        // SAFETY: `view` is the window's contentView and `gl_ctx` is valid.
        unsafe {
            let _: () = msg_send![&*view, setWantsBestResolutionOpenGLSurface: true];
            let _: () = msg_send![&*gl_ctx, setView: &*view];
            let swap_interval: i32 = 0;
            let _: () = msg_send![
                &*gl_ctx,
                setValues: &swap_interval as *const i32,
                forParameter: NS_OPENGL_CP_SWAP_INTERVAL
            ];
            let _: () = msg_send![&*gl_ctx, makeCurrentContext];
        }

        let win = Window {
            _context: self.clone(),
            gl_ctx,
            ns_window,
            _view: view,
        };
        win.bind()?;
        Ok(win)
    }
}

pub struct Window {
    _context: Rc<Context>,
    gl_ctx: Retained<AnyObject>,
    ns_window: Retained<NSWindow>,
    _view: Retained<NSView>,
}

impl Window {
    pub fn resize(&self, _w: u32, _h: u32) {
        // SAFETY: `gl_ctx` is a valid NSOpenGLContext bound to `_view`.
        unsafe {
            let _: () = msg_send![&*self.gl_ctx, update];
        }
    }

    pub fn bind(&self) -> Result<()> {
        // SAFETY: `gl_ctx` is a valid NSOpenGLContext on the main thread.
        unsafe {
            let _: () = msg_send![&*self.gl_ctx, makeCurrentContext];
            let cur: *mut AnyObject = msg_send![
                AnyClass::get(c"NSOpenGLContext").context("NSOpenGLContext")?,
                currentContext
            ];
            ensure!(
                cur == (&*self.gl_ctx as *const AnyObject as *mut AnyObject),
                "NSOpenGLContext makeCurrentContext failed"
            );
        }
        Ok(())
    }

    pub fn swap(&self) -> Result<()> {
        // SAFETY: `gl_ctx` is current and bound to `_view`.
        unsafe {
            let _: () = msg_send![&*self.gl_ctx, flushBuffer];
        }
        Ok(())
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: Detach current context and drawable before closing the NSWindow.
        unsafe {
            if let Some(cls) = AnyClass::get(c"NSOpenGLContext") {
                let _: () = msg_send![cls, clearCurrentContext];
            }
            let _: () = msg_send![&*self.gl_ctx, clearDrawable];
        }
        self.ns_window.close();
    }
}
