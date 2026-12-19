//! Native AppKit NSWindow + CGContext host for Omawall's portable `App`.

use super::{
    app::{App, GuiHost, HostEvent, Key},
    thumb::ThumbLoader,
};
use anyhow::{Context, Result};
use objc2::{DefinedClass, define_class, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEventMask, NSEventType,
    NSGraphicsContext, NSScreen, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSDate, NSDefaultRunLoopMode, NSNumber, NSPoint, NSRect, NSRunLoop, NSSize,
    ns_string,
};
use std::{cell::RefCell, ffi::c_void, rc::Rc, time::Duration};

type CGColorSpaceRef = *const c_void;
type CGDataProviderRef = *const c_void;
type CGImageRef = *const c_void;
type CGContextRef = *const c_void;

// kCGBitmapByteOrder32Little (2 << 12 = 8192) | kCGImageAlphaNoneSkipFirst (6)
const K_CG_BITMAP_ARGB8888_LE: u32 = (2 << 12) | 6;
const K_CG_RENDERING_INTENT_DEFAULT: i32 = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGColorSpaceCreateDeviceRGB() -> CGColorSpaceRef;
    fn CGColorSpaceRelease(space: CGColorSpaceRef);
    fn CGDataProviderCreateWithData(
        info: *mut c_void,
        data: *const c_void,
        size: usize,
        release_data: Option<unsafe extern "C" fn(*mut c_void, *const c_void, usize)>,
    ) -> CGDataProviderRef;
    fn CGDataProviderRelease(provider: CGDataProviderRef);
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: CGColorSpaceRef,
        bitmap_info: u32,
        provider: CGDataProviderRef,
        decode: *const f64,
        should_interpolate: bool,
        intent: i32,
    ) -> CGImageRef;
    fn CGImageRelease(image: CGImageRef);
    fn CGContextDrawImage(c: CGContextRef, rect: CGRect, image: CGImageRef);
}

struct MacHost {
    mtm: MainThreadMarker,
}

impl GuiHost for MacHost {
    fn fallback_monitors(&self) -> Vec<String> {
        let screens = NSScreen::screens(self.mtm);
        let mut out = Vec::with_capacity(screens.len());
        for i in 0..screens.len() {
            let s = screens.objectAtIndex(i);
            let desc = s.deviceDescription();
            let key = ns_string!("NSScreenNumber");
            // SAFETY: `NSScreenNumber` is an `NSNumber` display ID.
            let id: u32 = unsafe {
                let num: *const NSNumber = msg_send![&*desc, objectForKey: key];
                if num.is_null() {
                    i as u32
                } else {
                    (*num).unsignedIntValue()
                }
            };
            out.push(format!("display-{id}"));
        }
        out
    }
}

struct FrameBuffer {
    width: i32,
    height: i32,
    pixels: Vec<u32>,
}

struct CanvasViewIvars {
    frame: Rc<RefCell<FrameBuffer>>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[name = "OmawallCanvasView"]
    #[ivars = CanvasViewIvars]
    struct CanvasView;

    impl CanvasView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            false
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let buf = self.ivars().frame.borrow();
            if buf.width <= 0 || buf.height <= 0 || buf.pixels.is_empty() {
                return;
            }
            let Some(gc) = NSGraphicsContext::currentContext() else {
                return;
            };
            // SAFETY: `NSGraphicsContext::CGContext` returns the valid CoreGraphics
            // context for the current `drawRect:` invocation.
            let cg_ctx: CGContextRef = unsafe { msg_send![&*gc, CGContext] };
            if cg_ctx.is_null() {
                return;
            }
            let w = buf.width as usize;
            let h = buf.height as usize;
            let byte_len = buf.pixels.len() * 4;
            let bounds = self.bounds();
            // SAFETY: `buf.pixels` remains borrowed and alive until after
            // `CGContextDrawImage` finishes and all temporary CoreGraphics objects
            // are released.
            unsafe {
                let space = CGColorSpaceCreateDeviceRGB();
                if space.is_null() {
                    return;
                }
                let provider = CGDataProviderCreateWithData(
                    std::ptr::null_mut(),
                    buf.pixels.as_ptr().cast::<c_void>(),
                    byte_len,
                    None,
                );
                if provider.is_null() {
                    CGColorSpaceRelease(space);
                    return;
                }
                let image = CGImageCreate(
                    w,
                    h,
                    8,
                    32,
                    w * 4,
                    space,
                    K_CG_BITMAP_ARGB8888_LE,
                    provider,
                    std::ptr::null(),
                    false,
                    K_CG_RENDERING_INTENT_DEFAULT,
                );
                if !image.is_null() {
                    CGContextDrawImage(
                        cg_ctx,
                        CGRect {
                            x: bounds.origin.x,
                            y: bounds.origin.y,
                            width: bounds.size.width,
                            height: bounds.size.height,
                        },
                        image,
                    );
                    CGImageRelease(image);
                }
                CGDataProviderRelease(provider);
                CGColorSpaceRelease(space);
            }
        }
    }
);

impl CanvasView {
    fn new(mtm: MainThreadMarker, rect: NSRect, frame: Rc<RefCell<FrameBuffer>>) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(CanvasViewIvars { frame });
        // SAFETY: `NSView::initWithFrame:` is the designated initializer.
        unsafe { msg_send![super(this), initWithFrame: rect] }
    }
}

pub fn run() -> Result<()> {
    let mtm = MainThreadMarker::new().context("GUI must run on the main thread")?;
    let app_ns = NSApplication::sharedApplication(mtm);
    app_ns.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    app_ns.finishLaunching();

    let host = MacHost { mtm };
    let loader = ThumbLoader::spawn()?;
    let mut app = App::new(loader, &host);

    let init_rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1080.0, 700.0));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Miniaturizable
        | NSWindowStyleMask::Resizable;

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc::<NSWindow>(),
            init_rect,
            style,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: `window` is owned by `Retained<NSWindow>` below.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(ns_string!("Omawall"));
    window.setMinSize(NSSize::new(820.0, 560.0));
    window.setAcceptsMouseMovedEvents(true);
    window.center();

    let frame_buf = Rc::new(RefCell::new(FrameBuffer {
        width: 1080,
        height: 700,
        pixels: Vec::new(),
    }));
    let view = CanvasView::new(mtm, init_rect, frame_buf.clone());
    window.setContentView(Some(&view));
    window.makeKeyAndOrderFront(None);
    // SAFETY: `activateIgnoringOtherApps:` brings the GUI window forward when
    // launched from a terminal.
    unsafe {
        let _: () = msg_send![&*app_ns, activateIgnoringOtherApps: true];
    }

    app.handle_event(
        HostEvent::Resize {
            width: 1080,
            height: 700,
        },
        &host,
    );

    let mut last_w = 1080i32;
    let mut last_h = 700i32;

    while !app.should_quit() {
        app.drain_thumbs();

        let content_size = view.frame().size;
        let cw = (content_size.width.round() as i32).max(820);
        let ch = (content_size.height.round() as i32).max(560);
        if cw != last_w || ch != last_h {
            last_w = cw;
            last_h = ch;
            app.handle_event(
                HostEvent::Resize {
                    width: cw,
                    height: ch,
                },
                &host,
            );
        }

        if app.is_dirty() {
            app.render();
            let canvas = app.canvas();
            {
                let mut fb = frame_buf.borrow_mut();
                fb.width = canvas.width;
                fb.height = canvas.height;
                fb.pixels.clear();
                fb.pixels.extend_from_slice(&canvas.pixels);
            }
            view.setNeedsDisplay(true);
            app.clear_dirty();
        }

        if app.last_poll_elapsed() >= Duration::from_secs(2) {
            app.refresh_status(&host);
        }

        // Wait up to 100ms for the next AppKit event so thumbnail/status updates
        // stay responsive without spinning the CPU.
        let until = NSDate::dateWithTimeIntervalSinceNow(0.1);
        // SAFETY: `NSDefaultRunLoopMode` is a constant global `NSString` reference.
        let first_ev = unsafe {
            app_ns.nextEventMatchingMask_untilDate_inMode_dequeue(
                NSEventMask::Any,
                Some(&until),
                NSDefaultRunLoopMode,
                true,
            )
        };
        if let Some(ev) = first_ev {
            handle_event(&ev, &app_ns, &view, &mut app, &host);
            // SAFETY: Drain any remaining queued events without blocking.
            while let Some(ev) = unsafe {
                app_ns.nextEventMatchingMask_untilDate_inMode_dequeue(
                    NSEventMask::Any,
                    None,
                    NSDefaultRunLoopMode,
                    true,
                )
            } {
                handle_event(&ev, &app_ns, &view, &mut app, &host);
            }
        }

        // SAFETY: Pump run loop briefly for Foundation timers/notifications.
        unsafe {
            let past = NSDate::distantPast();
            NSRunLoop::currentRunLoop().runMode_beforeDate(NSDefaultRunLoopMode, &past);
        }

        if !window.isVisible() {
            app.handle_event(HostEvent::CloseRequested, &host);
        }
    }

    window.close();
    Ok(())
}

fn handle_event(
    ev: &objc2_app_kit::NSEvent,
    app_ns: &NSApplication,
    view: &CanvasView,
    app: &mut App,
    host: &MacHost,
) {
    let view_h = view.frame().size.height;
    let to_top_left = |p: NSPoint| -> (i32, i32) {
        let local = view.convertPoint_fromView(p, None);
        (local.x.round() as i32, (view_h - local.y).round() as i32)
    };

    match ev.r#type() {
        NSEventType::MouseMoved | NSEventType::LeftMouseDragged => {
            let (x, y) = to_top_left(ev.locationInWindow());
            app.handle_event(HostEvent::PointerMove { x, y }, host);
        }
        NSEventType::MouseExited => {
            app.handle_event(HostEvent::PointerLeave, host);
        }
        NSEventType::LeftMouseDown => {
            let (x, y) = to_top_left(ev.locationInWindow());
            app.handle_event(HostEvent::PointerDown { x, y }, host);
            app_ns.sendEvent(ev);
        }
        NSEventType::ScrollWheel => {
            let dy = (-ev.scrollingDeltaY() * 3.0).round() as i32;
            if dy != 0 {
                app.handle_event(HostEvent::Scroll { delta_y: dy }, host);
            }
        }
        NSEventType::KeyDown => {
            if let Some(k) = translate_macos_key(ev) {
                app.handle_event(HostEvent::KeyDown { key: k }, host);
                return;
            }
            app_ns.sendEvent(ev);
        }
        _ => {
            app_ns.sendEvent(ev);
        }
    }
}

fn translate_macos_key(ev: &objc2_app_kit::NSEvent) -> Option<Key> {
    match ev.keyCode() {
        53 => Some(Key::Escape),
        36 | 76 => Some(Key::Enter),
        51 => Some(Key::Backspace),
        126 => Some(Key::Up),
        125 => Some(Key::Down),
        116 => Some(Key::PageUp),
        121 => Some(Key::PageDown),
        _ => {
            let chars = ev.characters()?;
            let s = chars.to_string();
            let c = s.chars().next()?;
            if c.is_control() {
                None
            } else {
                Some(Key::Char(c))
            }
        }
    }
}
