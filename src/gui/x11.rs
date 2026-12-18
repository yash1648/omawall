//! Native X11 GUI host (`XCreateImage` / `XPutImage`) for Omawall's portable `App`.

use super::{
    app::{App, GuiHost, HostEvent, Key},
    thumb::ThumbLoader,
};
use crate::platform::linux::x11::{
    self, BUTTON_PRESS, BUTTON_PRESS_MASK, CLIENT_MESSAGE, CONFIGURE_NOTIFY, EXPOSE, EXPOSURE_MASK,
    KEY_PRESS, KEY_PRESS_MASK, LEAVE_NOTIFY, LEAVE_WINDOW_MASK, MOTION_NOTIFY, P_MIN_SIZE,
    POINTER_MOTION_MASK, PROP_MODE_REPLACE, STRUCTURE_NOTIFY_MASK, X11Lib, XA_STRING, XDisplay,
    XEvent, XSizeHints, XWindow, Xgc, ZPIXMAP,
};
use anyhow::{Result, ensure};
use std::{
    ffi::{c_char, c_int, c_ulong, c_void},
    ptr::{null, null_mut},
    time::Duration,
};

const INIT_W: i32 = 1080;
const INIT_H: i32 = 700;
const MIN_W: i32 = 820;
const MIN_H: i32 = 560;

const XK_BACKSPACE: c_ulong = 0xFF08;
const XK_RETURN: c_ulong = 0xFF0D;
const XK_ESCAPE: c_ulong = 0xFF1B;
const XK_UP: c_ulong = 0xFF52;
const XK_DOWN: c_ulong = 0xFF54;
const XK_PAGE_UP: c_ulong = 0xFF55;
const XK_PAGE_DOWN: c_ulong = 0xFF56;
const XK_KP_ENTER: c_ulong = 0xFF8D;

struct X11Host;

impl GuiHost for X11Host {
    fn fallback_monitors(&self) -> Vec<String> {
        x11::Display::connect()
            .map(|d| d.outputs.iter().map(|o| o.name.clone()).collect())
            .unwrap_or_default()
    }
}

struct WindowGuard {
    x11: &'static X11Lib,
    dpy: XDisplay,
    win: XWindow,
    gc: Xgc,
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        // SAFETY: dpy, win, and gc are owned by this guard and destroyed in reverse order.
        unsafe {
            (self.x11.free_gc)(self.dpy, self.gc);
            (self.x11.destroy_window)(self.dpy, self.win);
            (self.x11.close_display)(self.dpy);
        }
    }
}

pub fn run() -> Result<()> {
    let x11 = x11::lib()?;
    // SAFETY: XOpenDisplay(null) connects to $DISPLAY.
    let dpy = unsafe { (x11.open_display)(null()) };
    ensure!(!dpy.is_null(), "cannot connect to X11 display");

    // SAFETY: dpy is a live X11 Display; create and configure the top-level GUI window.
    let (win, gc, visual, depth, wm_delete_window) = unsafe {
        let screen = (x11.default_screen)(dpy);
        let root = (x11.default_root_window)(dpy);
        let visual = (x11.default_visual)(dpy, screen);
        let depth = (x11.default_depth)(dpy, screen);

        let win = (x11.create_simple_window)(
            dpy,
            root,
            0,
            0,
            INIT_W as u32,
            INIT_H as u32,
            0,
            0,
            0x000d_1017,
        );
        if win == 0 {
            (x11.close_display)(dpy);
            anyhow::bail!("XCreateSimpleWindow failed");
        }

        (x11.store_name)(dpy, win, c"Omawall".as_ptr());
        let wm_class = (x11.intern_atom)(dpy, c"WM_CLASS".as_ptr(), 0);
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

        let mut hints: XSizeHints = std::mem::zeroed();
        hints.flags = P_MIN_SIZE;
        hints.min_width = MIN_W;
        hints.min_height = MIN_H;
        (x11.set_wm_normal_hints)(dpy, win, &mut hints);

        let mut wm_delete = (x11.intern_atom)(dpy, c"WM_DELETE_WINDOW".as_ptr(), 0);
        (x11.set_wm_protocols)(dpy, win, &mut wm_delete, 1);

        (x11.select_input)(
            dpy,
            win,
            EXPOSURE_MASK
                | STRUCTURE_NOTIFY_MASK
                | KEY_PRESS_MASK
                | BUTTON_PRESS_MASK
                | POINTER_MOTION_MASK
                | LEAVE_WINDOW_MASK,
        );
        let gc = (x11.create_gc)(dpy, win, 0, null_mut());
        (x11.map_window)(dpy, win);
        (x11.flush)(dpy);
        (win, gc, visual, depth, wm_delete)
    };

    let guard = WindowGuard { x11, dpy, win, gc };
    let loader = ThumbLoader::spawn()?;
    let mut app = App::new(loader, &X11Host);
    app.handle_event(
        HostEvent::Resize {
            width: INIT_W,
            height: INIT_H,
        },
        &X11Host,
    );

    present(&mut app, x11, dpy, win, gc, visual, depth)?;

    while !app.should_quit() {
        app.drain_thumbs();
        dispatch_events(x11, dpy, wm_delete_window, &mut app)?;
        present(&mut app, x11, dpy, win, gc, visual, depth)?;

        if app.last_poll_elapsed() >= Duration::from_secs(2) {
            app.refresh_status(&X11Host);
            present(&mut app, x11, dpy, win, gc, visual, depth)?;
        }

        // SAFETY: dpy and wake_fd are live descriptors for the duration of poll.
        let mut fds = [
            libc::pollfd {
                fd: unsafe { (x11.connection_number)(dpy) },
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: app.loader().wake_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        // SAFETY: fds points to 2 valid pollfd entries; timeout 1000ms.
        unsafe { libc::poll(fds.as_mut_ptr(), 2, 1000) };
    }

    drop(guard);
    Ok(())
}

fn dispatch_events(
    x11: &X11Lib,
    dpy: XDisplay,
    wm_delete_window: c_ulong,
    app: &mut App,
) -> Result<()> {
    // SAFETY: dpy is live and ev is initialized before XNextEvent.
    unsafe {
        while (x11.pending)(dpy) > 0 {
            let mut ev = std::mem::zeroed::<XEvent>();
            (x11.next_event)(dpy, &mut ev);
            match ev.kind {
                CONFIGURE_NOTIFY => {
                    let w = ev.configure.width.max(MIN_W);
                    let h = ev.configure.height.max(MIN_H);
                    if w != app.width() || h != app.height() {
                        app.handle_event(
                            HostEvent::Resize {
                                width: w,
                                height: h,
                            },
                            &X11Host,
                        );
                    }
                }
                EXPOSE => {
                    if ev.expose.count == 0 {
                        app.mark_dirty();
                    }
                }
                MOTION_NOTIFY => {
                    app.handle_event(
                        HostEvent::PointerMove {
                            x: ev.motion.x,
                            y: ev.motion.y,
                        },
                        &X11Host,
                    );
                }
                LEAVE_NOTIFY => {
                    app.handle_event(HostEvent::PointerLeave, &X11Host);
                }
                BUTTON_PRESS => match ev.button.button {
                    1 => {
                        app.handle_event(
                            HostEvent::PointerDown {
                                x: ev.button.x,
                                y: ev.button.y,
                            },
                            &X11Host,
                        );
                    }
                    4 => {
                        app.handle_event(HostEvent::Scroll { delta_y: -45 }, &X11Host);
                    }
                    5 => {
                        app.handle_event(HostEvent::Scroll { delta_y: 45 }, &X11Host);
                    }
                    _ => {}
                },
                KEY_PRESS => {
                    if let Some(key) = translate_key(x11, &mut ev.key) {
                        app.handle_event(HostEvent::KeyDown { key }, &X11Host);
                    }
                }
                CLIENT_MESSAGE if ev.client.data.l[0] as c_ulong == wm_delete_window => {
                    app.handle_event(HostEvent::CloseRequested, &X11Host);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

unsafe fn translate_key(x11: &X11Lib, key_ev: &mut x11::XKeyEvent) -> Option<Key> {
    let mut buf = [0_u8; 16];
    let mut keysym: c_ulong = 0;
    // SAFETY: buf and keysym are valid stack storage for XLookupString.
    let n = unsafe {
        (x11.lookup_string)(
            key_ev,
            buf.as_mut_ptr().cast::<c_char>(),
            buf.len() as c_int,
            &mut keysym,
            null_mut(),
        )
    };
    match keysym {
        XK_ESCAPE => Some(Key::Escape),
        XK_RETURN | XK_KP_ENTER => Some(Key::Enter),
        XK_BACKSPACE => Some(Key::Backspace),
        XK_UP => Some(Key::Up),
        XK_DOWN => Some(Key::Down),
        XK_PAGE_UP => Some(Key::PageUp),
        XK_PAGE_DOWN => Some(Key::PageDown),
        _ if n > 0 => std::str::from_utf8(&buf[..n as usize])
            .ok()
            .and_then(|s| s.chars().next())
            .filter(|c| !c.is_control())
            .map(Key::Char),
        _ => None,
    }
}

fn present(
    app: &mut App,
    x11: &X11Lib,
    dpy: XDisplay,
    win: XWindow,
    gc: Xgc,
    visual: *mut c_void,
    depth: c_int,
) -> Result<()> {
    if !app.is_dirty() {
        return Ok(());
    }
    app.render();
    let canvas = app.canvas();
    let w = canvas.width.max(1);
    let h = canvas.height.max(1);
    // SAFETY: canvas.pixels is at least w*h u32s; data pointer is cleared before XDestroyImage
    // so Xlib never frees Rust's Vec allocation.
    unsafe {
        let img = (x11.create_image)(
            dpy,
            visual,
            depth as u32,
            ZPIXMAP,
            0,
            canvas.pixels.as_ptr().cast_mut().cast::<c_char>(),
            w as u32,
            h as u32,
            32,
            w * 4,
        );
        ensure!(!img.is_null(), "XCreateImage failed");
        (x11.put_image)(dpy, win, gc, img, 0, 0, 0, 0, w as u32, h as u32);
        (*img).data = null_mut();
        (x11.destroy_image)(img);
        (x11.flush)(dpy);
    }
    app.clear_dirty();
    Ok(())
}
