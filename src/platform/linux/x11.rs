//! Native X11 display, RandR/Xinerama output discovery, EGL_PLATFORM_X11_KHR, and EWMH policy.

use anyhow::{Result, bail, ensure};
use std::{
    collections::HashSet,
    ffi::{CStr, c_char, c_int, c_long, c_short, c_uchar, c_uint, c_ulong, c_void},
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
};

pub(crate) type XDisplay = *mut c_void;
pub(crate) type XWindow = c_ulong;
pub(crate) type XAtom = c_ulong;
pub(crate) type XColormap = c_ulong;
pub(crate) type XDrawable = c_ulong;
pub(crate) type Xgc = *mut c_void;
type RROutput = c_ulong;
type RRCrtc = c_ulong;
type EglHandle = *mut c_void;

const EGL_PLATFORM_X11_KHR: u32 = 0x31D5;
const EGL_NONE: i32 = 0x3038;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_WINDOW_BIT: i32 = 4;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_OPENGL_ES3_BIT: i32 = 0x40;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_ALPHA_SIZE: i32 = 0x3021;
const EGL_NATIVE_VISUAL_ID: i32 = 0x302E;
const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;

pub(crate) const XA_ATOM: XAtom = 4;
pub(crate) const XA_CARDINAL: XAtom = 6;
pub(crate) const XA_STRING: XAtom = 31;
pub(crate) const PROP_MODE_REPLACE: c_int = 0;
pub(crate) const INPUT_OUTPUT: c_uint = 1;
pub(crate) const ALLOC_NONE: c_int = 0;
pub(crate) const CW_BORDER_PIXEL: c_ulong = 1 << 3;
pub(crate) const CW_EVENT_MASK: c_ulong = 1 << 11;
pub(crate) const CW_COLORMAP: c_ulong = 1 << 13;
pub(crate) const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
pub(crate) const PROPERTY_CHANGE_MASK: c_long = 1 << 22;
pub(crate) const EXPOSURE_MASK: c_long = 1 << 15;
pub(crate) const KEY_PRESS_MASK: c_long = 1 << 0;
pub(crate) const BUTTON_PRESS_MASK: c_long = 1 << 2;
pub(crate) const POINTER_MOTION_MASK: c_long = 1 << 6;
pub(crate) const LEAVE_WINDOW_MASK: c_long = 1 << 5;

pub(crate) const KEY_PRESS: c_int = 2;
pub(crate) const BUTTON_PRESS: c_int = 4;
pub(crate) const MOTION_NOTIFY: c_int = 6;
pub(crate) const LEAVE_NOTIFY: c_int = 8;
pub(crate) const EXPOSE: c_int = 12;
pub(crate) const DESTROY_NOTIFY: c_int = 17;
pub(crate) const UNMAP_NOTIFY: c_int = 18;
pub(crate) const MAP_NOTIFY: c_int = 19;
pub(crate) const CONFIGURE_NOTIFY: c_int = 22;
pub(crate) const PROPERTY_NOTIFY: c_int = 28;
pub(crate) const CLIENT_MESSAGE: c_int = 33;

const IS_VIEWABLE: c_int = 2;
const RR_CONNECTED: c_int = 0;
const RR_SCREEN_CHANGE_NOTIFY_MASK: c_int = 1 << 0;
const RR_CRTC_CHANGE_NOTIFY_MASK: c_int = 1 << 1;
const RR_OUTPUT_CHANGE_NOTIFY_MASK: c_int = 1 << 2;
const RR_SCREEN_CHANGE_NOTIFY: c_int = 0;
const RR_NOTIFY: c_int = 1;
const VISUAL_ID_MASK: c_long = 0x1;
pub(crate) const ZPIXMAP: c_int = 2;
pub(crate) const P_MIN_SIZE: c_long = 1 << 4;

#[link(name = "EGL")]
unsafe extern "C" {
    fn eglGetPlatformDisplay(platform: u32, native: EglHandle, attrs: *const isize) -> EglHandle;
    fn eglInitialize(d: EglHandle, major: *mut i32, minor: *mut i32) -> u32;
    fn eglChooseConfig(
        d: EglHandle,
        attrs: *const i32,
        config: *mut EglHandle,
        n: i32,
        count: *mut i32,
    ) -> u32;
    fn eglGetConfigAttrib(d: EglHandle, config: EglHandle, attribute: i32, value: *mut i32) -> u32;
    fn eglCreateContext(
        d: EglHandle,
        c: EglHandle,
        share: EglHandle,
        attrs: *const i32,
    ) -> EglHandle;
    fn eglCreateWindowSurface(
        d: EglHandle,
        c: EglHandle,
        w: *const c_void,
        attrs: *const i32,
    ) -> EglHandle;
    fn eglMakeCurrent(d: EglHandle, draw: EglHandle, read: EglHandle, context: EglHandle) -> u32;
    fn eglSwapInterval(d: EglHandle, n: i32) -> u32;
    fn eglSwapBuffers(d: EglHandle, s: EglHandle) -> u32;
    fn eglDestroySurface(d: EglHandle, s: EglHandle) -> u32;
    fn eglDestroyContext(d: EglHandle, c: EglHandle) -> u32;
    fn eglTerminate(d: EglHandle) -> u32;
    fn eglGetError() -> u32;
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) union XEvent {
    pub kind: c_int,
    pub any: XAnyEvent,
    pub key: XKeyEvent,
    pub button: XButtonEvent,
    pub motion: XMotionEvent,
    pub expose: XExposeEvent,
    pub configure: XConfigureEvent,
    pub property: XPropertyEvent,
    pub client: XClientMessageEvent,
    pub pad: [c_long; 24],
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XAnyEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XKeyEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
    pub root: XWindow,
    pub subwindow: XWindow,
    pub time: c_ulong,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub state: c_uint,
    pub keycode: c_uint,
    pub same_screen: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XButtonEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
    pub root: XWindow,
    pub subwindow: XWindow,
    pub time: c_ulong,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub state: c_uint,
    pub button: c_uint,
    pub same_screen: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XMotionEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
    pub root: XWindow,
    pub subwindow: XWindow,
    pub time: c_ulong,
    pub x: c_int,
    pub y: c_int,
    pub x_root: c_int,
    pub y_root: c_int,
    pub state: c_uint,
    pub is_hint: c_char,
    pub same_screen: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XExposeEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub count: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XConfigureEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub event: XWindow,
    pub window: XWindow,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub border_width: c_int,
    pub above: XWindow,
    pub override_redirect: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XPropertyEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
    pub atom: XAtom,
    pub time: c_ulong,
    pub state: c_int,
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) union XClientMessageData {
    pub b: [c_char; 20],
    pub s: [c_short; 10],
    pub l: [c_long; 5],
}

#[repr(C)]
#[derive(Copy, Clone)]
pub(crate) struct XClientMessageEvent {
    pub kind: c_int,
    pub serial: c_ulong,
    pub send_event: c_int,
    pub display: XDisplay,
    pub window: XWindow,
    pub message_type: XAtom,
    pub format: c_int,
    pub data: XClientMessageData,
}

#[repr(C)]
pub(crate) struct XSetWindowAttributes {
    pub background_pixmap: c_ulong,
    pub background_pixel: c_ulong,
    pub border_pixmap: c_ulong,
    pub border_pixel: c_ulong,
    pub bit_gravity: c_int,
    pub win_gravity: c_int,
    pub backing_store: c_int,
    pub backing_planes: c_ulong,
    pub backing_pixel: c_ulong,
    pub save_under: c_int,
    pub event_mask: c_long,
    pub do_not_propagate_mask: c_long,
    pub override_redirect: c_int,
    pub colormap: XColormap,
    pub cursor: c_ulong,
}

#[repr(C)]
pub(crate) struct XWindowAttributes {
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub border_width: c_int,
    pub depth: c_int,
    pub visual: *mut c_void,
    pub root: XWindow,
    pub class: c_int,
    pub bit_gravity: c_int,
    pub win_gravity: c_int,
    pub backing_store: c_int,
    pub backing_planes: c_ulong,
    pub backing_pixel: c_ulong,
    pub save_under: c_int,
    pub colormap: XColormap,
    pub map_installed: c_int,
    pub map_state: c_int,
    pub all_event_masks: c_long,
    pub your_event_mask: c_long,
    pub do_not_propagate_mask: c_long,
    pub override_redirect: c_int,
    pub screen: *mut c_void,
}

#[repr(C)]
pub(crate) struct XVisualInfo {
    pub visual: *mut c_void,
    pub visualid: c_ulong,
    pub screen: c_int,
    pub depth: c_int,
    pub class: c_int,
    pub red_mask: c_ulong,
    pub green_mask: c_ulong,
    pub blue_mask: c_ulong,
    pub colormap_size: c_int,
    pub bits_per_rgb: c_int,
}

#[repr(C)]
pub(crate) struct XSizeHints {
    pub flags: c_long,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub min_width: c_int,
    pub min_height: c_int,
    pub max_width: c_int,
    pub max_height: c_int,
    pub width_inc: c_int,
    pub height_inc: c_int,
    pub min_aspect: [c_int; 2],
    pub max_aspect: [c_int; 2],
    pub base_width: c_int,
    pub base_height: c_int,
    pub win_gravity: c_int,
}

#[repr(C)]
pub(crate) struct XImage {
    pub width: c_int,
    pub height: c_int,
    pub xoffset: c_int,
    pub format: c_int,
    pub data: *mut c_char,
    pub byte_order: c_int,
    pub bitmap_unit: c_int,
    pub bitmap_bit_order: c_int,
    pub bitmap_pad: c_int,
    pub depth: c_int,
    pub bytes_per_line: c_int,
    pub bits_per_pixel: c_int,
    pub red_mask: c_ulong,
    pub green_mask: c_ulong,
    pub blue_mask: c_ulong,
    pub obdata: *mut c_void,
    pub f: [*mut c_void; 6],
}

#[repr(C)]
pub(crate) struct XRRScreenResources {
    timestamp: c_ulong,
    config_timestamp: c_ulong,
    ncrtc: c_int,
    crtcs: *mut RRCrtc,
    noutput: c_int,
    outputs: *mut RROutput,
    nmode: c_int,
    modes: *mut c_void,
}

#[repr(C)]
pub(crate) struct XRROutputInfo {
    timestamp: c_ulong,
    crtc: RRCrtc,
    name: *mut c_char,
    name_len: c_int,
    mm_width: c_ulong,
    mm_height: c_ulong,
    connection: c_int,
    subpixel_order: c_int,
    ncrtc: c_int,
    crtcs: *mut RRCrtc,
    nclone: c_int,
    clones: *mut RROutput,
    nmode: c_int,
    npreferred: c_int,
    modes: *mut c_ulong,
}

#[repr(C)]
pub(crate) struct XRRCrtcInfo {
    timestamp: c_ulong,
    x: c_int,
    y: c_int,
    width: c_uint,
    height: c_uint,
    mode: c_ulong,
    rotation: c_int,
    noutput: c_int,
    outputs: *mut RROutput,
    rotations: c_int,
    npossible: c_int,
    possible: *mut RROutput,
}

#[repr(C)]
pub(crate) struct XineramaScreenInfo {
    screen_number: c_int,
    x_org: c_short,
    y_org: c_short,
    width: c_short,
    height: c_short,
}

type ErrorHandler = unsafe extern "C" fn(XDisplay, *mut c_void) -> c_int;

unsafe extern "C" fn ignore_x11_error(_dpy: XDisplay, _err: *mut c_void) -> c_int {
    0
}

pub(crate) struct RandrLib {
    pub query_extension: unsafe extern "C" fn(XDisplay, *mut c_int, *mut c_int) -> c_int,
    pub select_input: unsafe extern "C" fn(XDisplay, XWindow, c_int),
    pub get_screen_resources_current:
        unsafe extern "C" fn(XDisplay, XWindow) -> *mut XRRScreenResources,
    pub free_screen_resources: unsafe extern "C" fn(*mut XRRScreenResources),
    pub get_output_info:
        unsafe extern "C" fn(XDisplay, *mut XRRScreenResources, RROutput) -> *mut XRROutputInfo,
    pub free_output_info: unsafe extern "C" fn(*mut XRROutputInfo),
    pub get_crtc_info:
        unsafe extern "C" fn(XDisplay, *mut XRRScreenResources, RRCrtc) -> *mut XRRCrtcInfo,
    pub free_crtc_info: unsafe extern "C" fn(*mut XRRCrtcInfo),
}

pub(crate) struct XineramaLib {
    pub is_active: unsafe extern "C" fn(XDisplay) -> c_int,
    pub query_screens: unsafe extern "C" fn(XDisplay, *mut c_int) -> *mut XineramaScreenInfo,
}

pub(crate) struct X11Lib {
    pub open_display: unsafe extern "C" fn(*const c_char) -> XDisplay,
    pub close_display: unsafe extern "C" fn(XDisplay) -> c_int,
    pub connection_number: unsafe extern "C" fn(XDisplay) -> c_int,
    pub default_screen: unsafe extern "C" fn(XDisplay) -> c_int,
    pub default_root_window: unsafe extern "C" fn(XDisplay) -> XWindow,
    pub default_visual: unsafe extern "C" fn(XDisplay, c_int) -> *mut c_void,
    pub default_depth: unsafe extern "C" fn(XDisplay, c_int) -> c_int,
    pub display_width: unsafe extern "C" fn(XDisplay, c_int) -> c_int,
    pub display_height: unsafe extern "C" fn(XDisplay, c_int) -> c_int,
    pub create_window: unsafe extern "C" fn(
        XDisplay,
        XWindow,
        c_int,
        c_int,
        c_uint,
        c_uint,
        c_uint,
        c_int,
        c_uint,
        *mut c_void,
        c_ulong,
        *mut XSetWindowAttributes,
    ) -> XWindow,
    pub create_simple_window: unsafe extern "C" fn(
        XDisplay,
        XWindow,
        c_int,
        c_int,
        c_uint,
        c_uint,
        c_uint,
        c_ulong,
        c_ulong,
    ) -> XWindow,
    pub destroy_window: unsafe extern "C" fn(XDisplay, XWindow) -> c_int,
    pub map_window: unsafe extern "C" fn(XDisplay, XWindow) -> c_int,
    pub unmap_window: unsafe extern "C" fn(XDisplay, XWindow) -> c_int,
    pub lower_window: unsafe extern "C" fn(XDisplay, XWindow) -> c_int,
    pub resize_window: unsafe extern "C" fn(XDisplay, XWindow, c_uint, c_uint) -> c_int,
    pub select_input: unsafe extern "C" fn(XDisplay, XWindow, c_long) -> c_int,
    pub flush: unsafe extern "C" fn(XDisplay) -> c_int,
    pub pending: unsafe extern "C" fn(XDisplay) -> c_int,
    pub next_event: unsafe extern "C" fn(XDisplay, *mut XEvent) -> c_int,
    pub intern_atom: unsafe extern "C" fn(XDisplay, *const c_char, c_int) -> XAtom,
    pub change_property: unsafe extern "C" fn(
        XDisplay,
        XWindow,
        XAtom,
        XAtom,
        c_int,
        c_int,
        *const c_uchar,
        c_int,
    ) -> c_int,
    pub get_window_property: unsafe extern "C" fn(
        XDisplay,
        XWindow,
        XAtom,
        c_long,
        c_long,
        c_int,
        XAtom,
        *mut XAtom,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut c_uchar,
    ) -> c_int,
    pub get_window_attributes:
        unsafe extern "C" fn(XDisplay, XWindow, *mut XWindowAttributes) -> c_int,
    pub translate_coordinates: unsafe extern "C" fn(
        XDisplay,
        XWindow,
        XWindow,
        c_int,
        c_int,
        *mut c_int,
        *mut c_int,
        *mut XWindow,
    ) -> c_int,
    pub get_visual_info:
        unsafe extern "C" fn(XDisplay, c_long, *mut XVisualInfo, *mut c_int) -> *mut XVisualInfo,
    pub create_colormap: unsafe extern "C" fn(XDisplay, XWindow, *mut c_void, c_int) -> XColormap,
    pub free_colormap: unsafe extern "C" fn(XDisplay, XColormap) -> c_int,
    pub free: unsafe extern "C" fn(*mut c_void) -> c_int,
    pub store_name: unsafe extern "C" fn(XDisplay, XWindow, *const c_char) -> c_int,
    pub set_wm_normal_hints: unsafe extern "C" fn(XDisplay, XWindow, *mut XSizeHints),
    pub set_wm_protocols: unsafe extern "C" fn(XDisplay, XWindow, *mut XAtom, c_int) -> c_int,
    pub create_gc: unsafe extern "C" fn(XDisplay, XDrawable, c_ulong, *mut c_void) -> Xgc,
    pub free_gc: unsafe extern "C" fn(XDisplay, Xgc) -> c_int,
    pub create_image: unsafe extern "C" fn(
        XDisplay,
        *mut c_void,
        c_uint,
        c_int,
        c_int,
        *mut c_char,
        c_uint,
        c_uint,
        c_int,
        c_int,
    ) -> *mut XImage,
    pub put_image: unsafe extern "C" fn(
        XDisplay,
        XDrawable,
        Xgc,
        *mut XImage,
        c_int,
        c_int,
        c_int,
        c_int,
        c_uint,
        c_uint,
    ) -> c_int,
    pub destroy_image: unsafe extern "C" fn(*mut XImage) -> c_int,
    pub lookup_string: unsafe extern "C" fn(
        *mut XKeyEvent,
        *mut c_char,
        c_int,
        *mut c_ulong,
        *mut c_void,
    ) -> c_int,
    pub randr: Option<RandrLib>,
    pub xinerama: Option<XineramaLib>,
}

// SAFETY: X11Lib holds function pointers to process-wide loaded shared libraries.
unsafe impl Send for X11Lib {}
// SAFETY: X11Lib holds function pointers to process-wide loaded shared libraries.
unsafe impl Sync for X11Lib {}

unsafe fn dlopen_any(names: &[&CStr]) -> *mut c_void {
    for name in names {
        // SAFETY: name is a static NUL-terminated library name.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
        if !handle.is_null() {
            return handle;
        }
    }
    null_mut()
}

unsafe fn sym<T: Copy>(handle: *mut c_void, name: &CStr) -> Result<T> {
    // SAFETY: handle is a valid dlopen handle and name is NUL-terminated.
    let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
    ensure!(
        !ptr.is_null(),
        "missing X11 symbol {}",
        name.to_string_lossy()
    );
    // SAFETY: caller ensures T matches the C function pointer signature.
    Ok(unsafe { std::mem::transmute_copy(&ptr) })
}

impl X11Lib {
    fn load() -> Result<Self> {
        // SAFETY: loading standard X11 shared libraries with verified C signatures.
        unsafe {
            let x11 = dlopen_any(&[c"libX11.so.6", c"libX11.so"]);
            ensure!(!x11.is_null(), "libX11.so.6 not available");

            let set_error_handler: unsafe extern "C" fn(ErrorHandler) -> *mut c_void =
                sym(x11, c"XSetErrorHandler")?;
            set_error_handler(ignore_x11_error);

            let randr_handle = dlopen_any(&[c"libXrandr.so.2", c"libXrandr.so"]);
            let randr = if !randr_handle.is_null() {
                (|| -> Result<RandrLib> {
                    Ok(RandrLib {
                        query_extension: sym(randr_handle, c"XRRQueryExtension")?,
                        select_input: sym(randr_handle, c"XRRSelectInput")?,
                        get_screen_resources_current: sym(
                            randr_handle,
                            c"XRRGetScreenResourcesCurrent",
                        )?,
                        free_screen_resources: sym(randr_handle, c"XRRFreeScreenResources")?,
                        get_output_info: sym(randr_handle, c"XRRGetOutputInfo")?,
                        free_output_info: sym(randr_handle, c"XRRFreeOutputInfo")?,
                        get_crtc_info: sym(randr_handle, c"XRRGetCrtcInfo")?,
                        free_crtc_info: sym(randr_handle, c"XRRFreeCrtcInfo")?,
                    })
                })()
                .ok()
            } else {
                None
            };

            let xin_handle = dlopen_any(&[c"libXinerama.so.1", c"libXinerama.so"]);
            let xinerama = if !xin_handle.is_null() {
                (|| -> Result<XineramaLib> {
                    Ok(XineramaLib {
                        is_active: sym(xin_handle, c"XineramaIsActive")?,
                        query_screens: sym(xin_handle, c"XineramaQueryScreens")?,
                    })
                })()
                .ok()
            } else {
                None
            };

            Ok(Self {
                open_display: sym(x11, c"XOpenDisplay")?,
                close_display: sym(x11, c"XCloseDisplay")?,
                connection_number: sym(x11, c"XConnectionNumber")?,
                default_screen: sym(x11, c"XDefaultScreen")?,
                default_root_window: sym(x11, c"XDefaultRootWindow")?,
                default_visual: sym(x11, c"XDefaultVisual")?,
                default_depth: sym(x11, c"XDefaultDepth")?,
                display_width: sym(x11, c"XDisplayWidth")?,
                display_height: sym(x11, c"XDisplayHeight")?,
                create_window: sym(x11, c"XCreateWindow")?,
                create_simple_window: sym(x11, c"XCreateSimpleWindow")?,
                destroy_window: sym(x11, c"XDestroyWindow")?,
                map_window: sym(x11, c"XMapWindow")?,
                unmap_window: sym(x11, c"XUnmapWindow")?,
                lower_window: sym(x11, c"XLowerWindow")?,
                resize_window: sym(x11, c"XResizeWindow")?,
                select_input: sym(x11, c"XSelectInput")?,
                flush: sym(x11, c"XFlush")?,
                pending: sym(x11, c"XPending")?,
                next_event: sym(x11, c"XNextEvent")?,
                intern_atom: sym(x11, c"XInternAtom")?,
                change_property: sym(x11, c"XChangeProperty")?,
                get_window_property: sym(x11, c"XGetWindowProperty")?,
                get_window_attributes: sym(x11, c"XGetWindowAttributes")?,
                translate_coordinates: sym(x11, c"XTranslateCoordinates")?,
                get_visual_info: sym(x11, c"XGetVisualInfo")?,
                create_colormap: sym(x11, c"XCreateColormap")?,
                free_colormap: sym(x11, c"XFreeColormap")?,
                free: sym(x11, c"XFree")?,
                store_name: sym(x11, c"XStoreName")?,
                set_wm_normal_hints: sym(x11, c"XSetWMNormalHints")?,
                set_wm_protocols: sym(x11, c"XSetWMProtocols")?,
                create_gc: sym(x11, c"XCreateGC")?,
                free_gc: sym(x11, c"XFreeGC")?,
                create_image: sym(x11, c"XCreateImage")?,
                put_image: sym(x11, c"XPutImage")?,
                destroy_image: sym(x11, c"XDestroyImage")?,
                lookup_string: sym(x11, c"XLookupString")?,
                randr,
                xinerama,
            })
        }
    }
}

pub(crate) fn lib() -> Result<&'static X11Lib> {
    static LIB: OnceLock<std::result::Result<X11Lib, String>> = OnceLock::new();
    match LIB.get_or_init(|| X11Lib::load().map_err(|e| format!("{e:#}"))) {
        Ok(l) => Ok(l),
        Err(e) => bail!("{e}"),
    }
}

#[derive(Clone, Debug)]
pub struct Output {
    pub id: u32,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub powered: bool,
    pub ready: bool,
}

fn query_outputs(x11: &X11Lib, dpy: XDisplay, root: XWindow) -> Vec<Output> {
    let mut out = Vec::new();

    if let Some(rr) = &x11.randr {
        // SAFETY: dpy and root are live X11 handles; returned RandR pointers are checked and freed.
        unsafe {
            let res = (rr.get_screen_resources_current)(dpy, root);
            if !res.is_null() {
                let n = (*res).noutput.max(0) as usize;
                let outputs = std::slice::from_raw_parts((*res).outputs, n);
                for &output_id in outputs {
                    let info = (rr.get_output_info)(dpy, res, output_id);
                    if info.is_null() {
                        continue;
                    }
                    if (*info).connection == RR_CONNECTED && (*info).crtc != 0 {
                        let crtc = (rr.get_crtc_info)(dpy, res, (*info).crtc);
                        if !crtc.is_null() {
                            if (*crtc).width > 0 && (*crtc).height > 0 && !(*info).name.is_null() {
                                let name_bytes = std::slice::from_raw_parts(
                                    (*info).name.cast::<u8>(),
                                    (*info).name_len.max(0) as usize,
                                );
                                let name = String::from_utf8_lossy(name_bytes).into_owned();
                                out.push(Output {
                                    id: output_id as u32,
                                    name,
                                    x: (*crtc).x,
                                    y: (*crtc).y,
                                    width: (*crtc).width,
                                    height: (*crtc).height,
                                    powered: true,
                                    ready: true,
                                });
                            }
                            (rr.free_crtc_info)(crtc);
                        }
                    }
                    (rr.free_output_info)(info);
                }
                (rr.free_screen_resources)(res);
            }
        }
    }

    if !out.is_empty() {
        return out;
    }

    if let Some(xin) = &x11.xinerama {
        // SAFETY: dpy is live; XineramaQueryScreens allocation is freed via XFree.
        unsafe {
            if (xin.is_active)(dpy) != 0 {
                let mut count = 0;
                let screens = (xin.query_screens)(dpy, &mut count);
                if !screens.is_null() && count > 0 {
                    for s in std::slice::from_raw_parts(screens, count as usize) {
                        if s.width > 0 && s.height > 0 {
                            out.push(Output {
                                id: (s.screen_number as u32) + 1,
                                name: format!("XINERAMA-{}", s.screen_number),
                                x: s.x_org as i32,
                                y: s.y_org as i32,
                                width: s.width as u32,
                                height: s.height as u32,
                                powered: true,
                                ready: true,
                            });
                        }
                    }
                    (x11.free)(screens.cast());
                }
            }
        }
    }

    if !out.is_empty() {
        return out;
    }

    // SAFETY: dpy is live; fallback to default screen dimensions.
    unsafe {
        let screen = (x11.default_screen)(dpy);
        let w = (x11.display_width)(dpy, screen).max(1) as u32;
        let h = (x11.display_height)(dpy, screen).max(1) as u32;
        out.push(Output {
            id: 1,
            name: "X11-0".into(),
            x: 0,
            y: 0,
            width: w,
            height: h,
            powered: true,
            ready: true,
        });
    }
    out
}

pub struct Display {
    x11: &'static X11Lib,
    dpy: XDisplay,
    root: XWindow,
    rr_event_base: Option<c_int>,
    pub outputs: Vec<Output>,
    pub has_randr: bool,
    pub has_xinerama: bool,
}

impl Display {
    pub fn connect() -> Result<Self> {
        let x11 = lib()?;
        // SAFETY: XOpenDisplay(null) connects using $DISPLAY.
        let dpy = unsafe { (x11.open_display)(null()) };
        ensure!(!dpy.is_null(), "cannot connect to X11 display");
        // SAFETY: dpy is a newly opened X11 Display.
        let root = unsafe { (x11.default_root_window)(dpy) };

        let mut rr_event_base = None;
        if let Some(rr) = &x11.randr {
            let mut ev_base = 0;
            let mut err_base = 0;
            // SAFETY: dpy and root are live; RandR event mask enables output hotplug notifications.
            unsafe {
                if (rr.query_extension)(dpy, &mut ev_base, &mut err_base) != 0 {
                    (rr.select_input)(
                        dpy,
                        root,
                        RR_SCREEN_CHANGE_NOTIFY_MASK
                            | RR_CRTC_CHANGE_NOTIFY_MASK
                            | RR_OUTPUT_CHANGE_NOTIFY_MASK,
                    );
                    rr_event_base = Some(ev_base);
                }
            }
        }
        // SAFETY: select root StructureNotifyMask for screen geometry changes.
        unsafe { (x11.select_input)(dpy, root, STRUCTURE_NOTIFY_MASK) };

        let has_randr = rr_event_base.is_some();
        // SAFETY: dpy is live.
        let has_xinerama = x11
            .xinerama
            .as_ref()
            .is_some_and(|x| unsafe { (x.is_active)(dpy) != 0 });
        let outputs = query_outputs(x11, dpy, root);

        Ok(Self {
            x11,
            dpy,
            root,
            rr_event_base,
            outputs,
            has_randr,
            has_xinerama,
        })
    }

    pub fn fd(&self) -> i32 {
        // SAFETY: dpy is live until Drop.
        unsafe { (self.x11.connection_number)(self.dpy) }
    }

    pub fn dispatch(&mut self) -> Result<()> {
        let mut dirty = false;
        // SAFETY: dpy is live and ev is stack-allocated for XNextEvent.
        unsafe {
            while (self.x11.pending)(self.dpy) > 0 {
                let mut ev = std::mem::zeroed::<XEvent>();
                (self.x11.next_event)(self.dpy, &mut ev);
                let kind = ev.kind;
                if kind == CONFIGURE_NOTIFY
                    || self.rr_event_base.is_some_and(|base| {
                        kind == base + RR_SCREEN_CHANGE_NOTIFY || kind == base + RR_NOTIFY
                    })
                {
                    dirty = true;
                }
            }
        }
        if dirty {
            self.outputs = query_outputs(self.x11, self.dpy, self.root);
        }
        Ok(())
    }

    pub fn flush(&self) -> Result<()> {
        // SAFETY: dpy is live.
        unsafe {
            (self.x11.flush)(self.dpy);
        }
        Ok(())
    }

    pub fn create_gl_context(&self) -> Result<Rc<EglContext>> {
        EglContext::new(self.dpy)
    }

    pub fn create_window(
        &self,
        ctx: &Rc<EglContext>,
        id: u32,
        w: u32,
        h: u32,
    ) -> Result<EglWindow> {
        let o = self
            .outputs
            .iter()
            .find(|o| o.id == id)
            .ok_or_else(|| anyhow::anyhow!("missing X11 output {id}"))?;
        ctx.window(self.x11, self.dpy, self.root, (o.x, o.y, w, h))
    }
}

impl Drop for Display {
    fn drop(&mut self) {
        // SAFETY: dpy is owned by Display and closed once on drop.
        unsafe {
            (self.x11.close_display)(self.dpy);
        }
    }
}

fn check_egl(ok: bool, op: &str) -> Result<()> {
    // SAFETY: EGL error state is local to the calling thread.
    ensure!(ok, "{op}: EGL {:#x}", unsafe { eglGetError() });
    Ok(())
}

pub struct EglContext {
    egl_dpy: EglHandle,
    config: EglHandle,
    ctx: EglHandle,
    visual_id: i32,
    pub ten_bit: bool,
}

impl EglContext {
    fn new(x11_dpy: XDisplay) -> Result<Rc<Self>> {
        // SAFETY: x11_dpy is a live X11 Display owned by the event loop.
        unsafe {
            let egl_dpy = eglGetPlatformDisplay(EGL_PLATFORM_X11_KHR, x11_dpy, null());
            check_egl(!egl_dpy.is_null(), "X11 EGL display")?;
            check_egl(
                eglInitialize(egl_dpy, null_mut(), null_mut()) != 0,
                "initialize",
            )?;

            let mut config = null_mut();
            let mut count = 0;
            let mut ten_bit = false;
            let attrs10 = [
                EGL_SURFACE_TYPE,
                EGL_WINDOW_BIT,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES3_BIT,
                EGL_RED_SIZE,
                10,
                EGL_GREEN_SIZE,
                10,
                EGL_BLUE_SIZE,
                10,
                EGL_ALPHA_SIZE,
                2,
                EGL_NONE,
            ];
            if eglChooseConfig(egl_dpy, attrs10.as_ptr(), &mut config, 1, &mut count) != 0
                && count == 1
            {
                ten_bit = true;
            } else {
                let attrs8 = [
                    EGL_SURFACE_TYPE,
                    EGL_WINDOW_BIT,
                    EGL_RENDERABLE_TYPE,
                    EGL_OPENGL_ES3_BIT,
                    EGL_RED_SIZE,
                    8,
                    EGL_GREEN_SIZE,
                    8,
                    EGL_BLUE_SIZE,
                    8,
                    EGL_NONE,
                ];
                check_egl(
                    eglChooseConfig(egl_dpy, attrs8.as_ptr(), &mut config, 1, &mut count) != 0
                        && count == 1,
                    "ES3 config",
                )?;
            }

            let mut visual_id = 0;
            check_egl(
                eglGetConfigAttrib(egl_dpy, config, EGL_NATIVE_VISUAL_ID, &mut visual_id) != 0,
                "native visual id",
            )?;

            let ctx = eglCreateContext(
                egl_dpy,
                config,
                null_mut(),
                [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE].as_ptr(),
            );
            check_egl(!ctx.is_null(), "ES3 context")?;

            Ok(Rc::new(Self {
                egl_dpy,
                config,
                ctx,
                visual_id,
                ten_bit,
            }))
        }
    }

    pub fn ten_bit(&self) -> bool {
        self.ten_bit
    }

    fn window(
        self: &Rc<Self>,
        x11: &'static X11Lib,
        x11_dpy: XDisplay,
        root: XWindow,
        (x, y, w, h): (i32, i32, u32, u32),
    ) -> Result<EglWindow> {
        // SAFETY: x11_dpy and root are live; visual/colormap/window are cleaned up on Drop.
        unsafe {
            let mut tmpl: XVisualInfo = std::mem::zeroed();
            tmpl.visualid = self.visual_id as c_ulong;
            let mut nitems = 0;
            let vinfo = (x11.get_visual_info)(x11_dpy, VISUAL_ID_MASK, &mut tmpl, &mut nitems);
            ensure!(!vinfo.is_null() && nitems > 0, "matching XVisualInfo");
            let visual = (*vinfo).visual;
            let depth = (*vinfo).depth;
            (x11.free)(vinfo.cast());

            let colormap = (x11.create_colormap)(x11_dpy, root, visual, ALLOC_NONE);
            let mut swa: XSetWindowAttributes = std::mem::zeroed();
            swa.border_pixel = 0;
            swa.colormap = colormap;
            swa.event_mask = EXPOSURE_MASK | STRUCTURE_NOTIFY_MASK;

            let win = (x11.create_window)(
                x11_dpy,
                root,
                x,
                y,
                w.max(1),
                h.max(1),
                0,
                depth,
                INPUT_OUTPUT,
                visual,
                CW_BORDER_PIXEL | CW_COLORMAP | CW_EVENT_MASK,
                &mut swa,
            );
            ensure!(win != 0, "XCreateWindow failed");

            set_desktop_window_hints(x11, x11_dpy, win);
            (x11.lower_window)(x11_dpy, win);
            (x11.map_window)(x11_dpy, win);
            (x11.lower_window)(x11_dpy, win);
            (x11.flush)(x11_dpy);

            let surface = eglCreateWindowSurface(
                self.egl_dpy,
                self.config,
                win as usize as *const c_void,
                null(),
            );
            if surface.is_null() {
                (x11.destroy_window)(x11_dpy, win);
                (x11.free_colormap)(x11_dpy, colormap);
                check_egl(false, "X11 EGL window surface")?;
            }

            let window = EglWindow {
                context: self.clone(),
                x11,
                x11_dpy,
                win,
                colormap,
                surface,
            };
            window.bind()?;
            eglSwapInterval(self.egl_dpy, 0);
            Ok(window)
        }
    }
}

impl Drop for EglContext {
    fn drop(&mut self) {
        // SAFETY: final owner; all EglWindow surfaces are destroyed before context/display.
        unsafe {
            if !self.ctx.is_null() {
                eglDestroyContext(self.egl_dpy, self.ctx);
            }
            eglTerminate(self.egl_dpy);
        }
    }
}

pub struct EglWindow {
    context: Rc<EglContext>,
    x11: &'static X11Lib,
    x11_dpy: XDisplay,
    win: XWindow,
    colormap: XColormap,
    surface: EglHandle,
}

impl EglWindow {
    pub fn resize(&self, w: u32, h: u32) {
        // SAFETY: x11_dpy and win are live until Drop.
        unsafe {
            (self.x11.resize_window)(self.x11_dpy, self.win, w.max(1), h.max(1));
            (self.x11.flush)(self.x11_dpy);
        }
    }

    pub fn bind(&self) -> Result<()> {
        // SAFETY: surface and context belong to this display and thread.
        check_egl(
            unsafe {
                eglMakeCurrent(
                    self.context.egl_dpy,
                    self.surface,
                    self.surface,
                    self.context.ctx,
                )
            } != 0,
            "make current",
        )
    }

    pub fn swap(&self) -> Result<()> {
        // SAFETY: called after bind on this window.
        check_egl(
            unsafe { eglSwapBuffers(self.context.egl_dpy, self.surface) } != 0,
            "swap",
        )
    }
}

impl Drop for EglWindow {
    fn drop(&mut self) {
        // SAFETY: destroy EGL surface before destroying the backing X11 Window and Colormap.
        unsafe {
            eglMakeCurrent(self.context.egl_dpy, null_mut(), null_mut(), null_mut());
            eglDestroySurface(self.context.egl_dpy, self.surface);
            (self.x11.unmap_window)(self.x11_dpy, self.win);
            (self.x11.destroy_window)(self.x11_dpy, self.win);
            (self.x11.free_colormap)(self.x11_dpy, self.colormap);
            (self.x11.flush)(self.x11_dpy);
        }
    }
}

unsafe fn intern(x11: &X11Lib, dpy: XDisplay, name: &CStr) -> XAtom {
    // SAFETY: dpy is live and name is a static NUL-terminated string.
    unsafe { (x11.intern_atom)(dpy, name.as_ptr(), 0) }
}

unsafe fn set_desktop_window_hints(x11: &X11Lib, dpy: XDisplay, win: XWindow) {
    // SAFETY: dpy and win are live; property buffers are valid for the call duration.
    unsafe {
        let wm_type = intern(x11, dpy, c"_NET_WM_WINDOW_TYPE");
        let wm_type_desktop = intern(x11, dpy, c"_NET_WM_WINDOW_TYPE_DESKTOP");
        (x11.change_property)(
            dpy,
            win,
            wm_type,
            XA_ATOM,
            32,
            PROP_MODE_REPLACE,
            (&raw const wm_type_desktop).cast(),
            1,
        );

        let wm_state = intern(x11, dpy, c"_NET_WM_STATE");
        let states = [
            intern(x11, dpy, c"_NET_WM_STATE_BELOW"),
            intern(x11, dpy, c"_NET_WM_STATE_STICKY"),
            intern(x11, dpy, c"_NET_WM_STATE_SKIP_TASKBAR"),
            intern(x11, dpy, c"_NET_WM_STATE_SKIP_PAGER"),
        ];
        (x11.change_property)(
            dpy,
            win,
            wm_state,
            XA_ATOM,
            32,
            PROP_MODE_REPLACE,
            states.as_ptr().cast(),
            states.len() as c_int,
        );

        let wm_desktop = intern(x11, dpy, c"_NET_WM_DESKTOP");
        let all_desktops: c_ulong = 0xFFFF_FFFF;
        (x11.change_property)(
            dpy,
            win,
            wm_desktop,
            XA_CARDINAL,
            32,
            PROP_MODE_REPLACE,
            (&raw const all_desktops).cast(),
            1,
        );

        (x11.store_name)(dpy, win, c"omawall".as_ptr());
        let wm_class = intern(x11, dpy, c"WM_CLASS");
        let class_val = b"omawall\0omawall\0";
        (x11.change_property)(
            dpy,
            win,
            wm_class,
            XA_STRING,
            8,
            PROP_MODE_REPLACE,
            class_val.as_ptr(),
            class_val.len() as c_int,
        );
    }
}

pub(super) struct X11Policy {
    x11: &'static X11Lib,
    dpy: XDisplay,
    root: XWindow,
    rr_event_base: Option<c_int>,
    net_client_list: XAtom,
    net_current_desktop: XAtom,
    net_wm_state: XAtom,
    net_wm_state_fullscreen: XAtom,
    net_wm_state_hidden: XAtom,
    net_wm_desktop: XAtom,
    net_wm_window_type: XAtom,
    net_wm_window_type_desktop: XAtom,
    tracked_windows: HashSet<XWindow>,
    covered: HashSet<String>,
}

impl X11Policy {
    pub(super) fn connect() -> Option<Self> {
        let x11 = lib().ok()?;
        // SAFETY: XOpenDisplay(null) connects to $DISPLAY.
        let dpy = unsafe { (x11.open_display)(null()) };
        if dpy.is_null() {
            return None;
        }
        // SAFETY: dpy is live; intern standard EWMH atoms and select root notifications.
        let mut policy = unsafe {
            let root = (x11.default_root_window)(dpy);
            (x11.select_input)(dpy, root, PROPERTY_CHANGE_MASK | STRUCTURE_NOTIFY_MASK);
            let mut rr_event_base = None;
            if let Some(rr) = &x11.randr {
                let mut ev = 0;
                let mut err = 0;
                if (rr.query_extension)(dpy, &mut ev, &mut err) != 0 {
                    (rr.select_input)(
                        dpy,
                        root,
                        RR_SCREEN_CHANGE_NOTIFY_MASK
                            | RR_CRTC_CHANGE_NOTIFY_MASK
                            | RR_OUTPUT_CHANGE_NOTIFY_MASK,
                    );
                    rr_event_base = Some(ev);
                }
            }
            Self {
                x11,
                dpy,
                root,
                rr_event_base,
                net_client_list: intern(x11, dpy, c"_NET_CLIENT_LIST"),
                net_current_desktop: intern(x11, dpy, c"_NET_CURRENT_DESKTOP"),
                net_wm_state: intern(x11, dpy, c"_NET_WM_STATE"),
                net_wm_state_fullscreen: intern(x11, dpy, c"_NET_WM_STATE_FULLSCREEN"),
                net_wm_state_hidden: intern(x11, dpy, c"_NET_WM_STATE_HIDDEN"),
                net_wm_desktop: intern(x11, dpy, c"_NET_WM_DESKTOP"),
                net_wm_window_type: intern(x11, dpy, c"_NET_WM_WINDOW_TYPE"),
                net_wm_window_type_desktop: intern(x11, dpy, c"_NET_WM_WINDOW_TYPE_DESKTOP"),
                tracked_windows: HashSet::new(),
                covered: HashSet::new(),
            }
        };
        policy.refresh();
        Some(policy)
    }

    pub(super) fn fd(&self) -> i32 {
        // SAFETY: dpy is live.
        unsafe { (self.x11.connection_number)(self.dpy) }
    }

    pub(super) fn covered(&self, name: &str) -> bool {
        self.covered.contains(name)
    }

    pub(super) fn dispatch(&mut self) -> Result<()> {
        let mut dirty = false;
        // SAFETY: dpy is live and ev is stack-allocated for XNextEvent.
        unsafe {
            while (self.x11.pending)(self.dpy) > 0 {
                let mut ev = std::mem::zeroed::<XEvent>();
                (self.x11.next_event)(self.dpy, &mut ev);
                match ev.kind {
                    PROPERTY_NOTIFY => {
                        let atom = ev.property.atom;
                        if atom == self.net_client_list
                            || atom == self.net_current_desktop
                            || atom == self.net_wm_state
                            || atom == self.net_wm_desktop
                        {
                            dirty = true;
                        }
                    }
                    CONFIGURE_NOTIFY | MAP_NOTIFY | UNMAP_NOTIFY | DESTROY_NOTIFY => {
                        if ev.kind == DESTROY_NOTIFY {
                            self.tracked_windows.remove(&ev.any.window);
                        }
                        dirty = true;
                    }
                    k if self.rr_event_base.is_some_and(|b| {
                        k == b + RR_SCREEN_CHANGE_NOTIFY || k == b + RR_NOTIFY
                    }) =>
                    {
                        dirty = true;
                    }
                    _ => {}
                }
            }
        }
        if dirty {
            self.refresh();
        }
        Ok(())
    }

    fn refresh(&mut self) {
        let outputs = query_outputs(self.x11, self.dpy, self.root);
        let current_desktop =
            get_cardinal_prop(self.x11, self.dpy, self.root, self.net_current_desktop);
        let clients = get_ulong_list_prop(
            self.x11,
            self.dpy,
            self.root,
            self.net_client_list,
            33, // XA_WINDOW
        );
        let mut covered = HashSet::new();

        for &win in &clients {
            if self.tracked_windows.insert(win) {
                // SAFETY: transient BadWindow errors are ignored by the installed handler.
                unsafe {
                    (self.x11.select_input)(
                        self.dpy,
                        win,
                        PROPERTY_CHANGE_MASK | STRUCTURE_NOTIFY_MASK,
                    );
                }
            }
            // SAFETY: attr is filled by XGetWindowAttributes when window is still alive.
            let mut attr: XWindowAttributes = unsafe { std::mem::zeroed() };
            if unsafe { (self.x11.get_window_attributes)(self.dpy, win, &mut attr) } == 0
                || attr.map_state != IS_VIEWABLE
            {
                continue;
            }
            let win_types =
                get_ulong_list_prop(self.x11, self.dpy, win, self.net_wm_window_type, XA_ATOM);
            if win_types.contains(&self.net_wm_window_type_desktop) {
                continue;
            }
            let states = get_ulong_list_prop(self.x11, self.dpy, win, self.net_wm_state, XA_ATOM);
            if !states.contains(&self.net_wm_state_fullscreen)
                || states.contains(&self.net_wm_state_hidden)
            {
                continue;
            }
            if let (Some(cur), Some(win_desk)) = (
                current_desktop,
                get_cardinal_prop(self.x11, self.dpy, win, self.net_wm_desktop),
            ) && win_desk != cur
                && win_desk != 0xFFFF_FFFF
            {
                continue;
            }
            let mut rx = 0;
            let mut ry = 0;
            let mut child = 0;
            // SAFETY: dpy, win, root are valid; translates client origin to root coordinates.
            if unsafe {
                (self.x11.translate_coordinates)(
                    self.dpy, win, self.root, 0, 0, &mut rx, &mut ry, &mut child,
                )
            } == 0
            {
                continue;
            }
            let win_rect = (rx, ry, attr.width, attr.height);
            for o in &outputs {
                if rect_covers_output(win_rect, (o.x, o.y, o.width as i32, o.height as i32)) {
                    covered.insert(o.name.clone());
                }
            }
        }
        self.covered = covered;
    }
}

impl Drop for X11Policy {
    fn drop(&mut self) {
        // SAFETY: dpy is owned by X11Policy and closed once on drop.
        unsafe {
            (self.x11.close_display)(self.dpy);
        }
    }
}

fn get_ulong_list_prop(
    x11: &X11Lib,
    dpy: XDisplay,
    win: XWindow,
    prop: XAtom,
    req_type: XAtom,
) -> Vec<c_ulong> {
    let mut actual_type = 0;
    let mut actual_format = 0;
    let mut nitems = 0;
    let mut bytes_after = 0;
    let mut data: *mut c_uchar = null_mut();
    // SAFETY: output pointers are stack locals; returned data is freed via XFree.
    let status = unsafe {
        (x11.get_window_property)(
            dpy,
            win,
            prop,
            0,
            4096,
            0,
            req_type,
            &mut actual_type,
            &mut actual_format,
            &mut nitems,
            &mut bytes_after,
            &mut data,
        )
    };
    if status != 0 || data.is_null() {
        return Vec::new();
    }
    let out = if actual_format == 32 && nitems > 0 {
        // SAFETY: Xlib returns 32-bit properties as an array of c_long/c_ulong.
        unsafe { std::slice::from_raw_parts(data.cast::<c_ulong>(), nitems as usize) }.to_vec()
    } else {
        Vec::new()
    };
    // SAFETY: data was allocated by XGetWindowProperty.
    unsafe { (x11.free)(data.cast()) };
    out
}

fn get_cardinal_prop(x11: &X11Lib, dpy: XDisplay, win: XWindow, prop: XAtom) -> Option<c_ulong> {
    get_ulong_list_prop(x11, dpy, win, prop, XA_CARDINAL)
        .into_iter()
        .next()
}

fn rect_covers_output(win: (i32, i32, i32, i32), out: (i32, i32, i32, i32)) -> bool {
    let (wx, wy, ww, wh) = win;
    let (ox, oy, ow, oh) = out;
    ww > 0
        && wh > 0
        && ow > 0
        && oh > 0
        && wx <= ox + 2
        && wy <= oy + 2
        && wx.saturating_add(ww) >= ox.saturating_add(ow) - 2
        && wy.saturating_add(wh) >= oy.saturating_add(oh) - 2
}

#[cfg(test)]
mod tests {
    use super::rect_covers_output;

    #[test]
    fn fullscreen_coverage_geometry() {
        let out = (1920, 0, 1920, 1080);
        assert!(rect_covers_output((1920, 0, 1920, 1080), out));
        assert!(rect_covers_output((1921, 1, 1918, 1078), out));
        assert!(!rect_covers_output((0, 0, 1920, 1080), out));
        assert!(!rect_covers_output((1920, 0, 960, 1080), out));
        assert!(!rect_covers_output((1920, 0, 0, 0), out));
    }
}
