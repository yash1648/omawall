use super::{
    HdrKind, OutputInfo, Policy, WakeEvents,
    nsgl::{Context as GlContext, Window as GlWindow},
};
use crate::ipc::Server;
use anyhow::{Context, Result, anyhow, ensure};
use objc2::{AnyThread, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSEventMask, NSScreen,
    NSWindow, NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSDate, NSDefaultRunLoopMode, NSNumber, NSRunLoop, ns_string,
};
use std::{
    ffi::c_void,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    rc::Rc,
    sync::atomic::{AtomicI32, Ordering},
    time::{Duration, Instant},
};

// CGWindowLevelKey::kCGDesktopWindowLevelKey = 2 (from <CoreGraphics/CGWindowLevel.h>).
const K_CG_DESKTOP_WINDOW_LEVEL_KEY: i32 = 2;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

static SIGNAL_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

extern "C" fn handle_signal(_sig: libc::c_int) {
    let fd = SIGNAL_WRITE_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let byte = 1u8;
        // SAFETY: `libc::write` is async-signal-safe; `fd` is a valid open pipe
        // write end whenever `SIGNAL_WRITE_FD >= 0`.
        unsafe {
            libc::write(fd, (&byte as *const u8).cast::<c_void>(), 1);
        }
    }
}

pub struct Signals {
    read_fd: OwnedFd,
    _write_fd: OwnedFd,
}

impl Signals {
    pub fn new() -> Result<Self> {
        let mut fds = [0i32; 2];
        // SAFETY: `fds` points to 2 valid `c_int` slots.
        ensure!(unsafe { libc::pipe(fds.as_mut_ptr()) } == 0, "pipe failed");
        // SAFETY: `fds[0]` and `fds[1]` are freshly created valid pipe descriptors.
        let (read_fd, write_fd) = unsafe {
            for fd in fds {
                let flags = libc::fcntl(fd, libc::F_GETFD);
                libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                let fl = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
            }
            (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1]))
        };

        SIGNAL_WRITE_FD.store(write_fd.as_raw_fd(), Ordering::Release);

        // SAFETY: `sa` is zeroed and configured with an async-signal-safe handler.
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = handle_signal as *const () as usize;
            libc::sigemptyset(&mut sa.sa_mask);
            sa.sa_flags = libc::SA_RESTART;
            ensure!(
                libc::sigaction(libc::SIGINT, &sa, std::ptr::null_mut()) == 0,
                "sigaction SIGINT failed"
            );
            ensure!(
                libc::sigaction(libc::SIGTERM, &sa, std::ptr::null_mut()) == 0,
                "sigaction SIGTERM failed"
            );
        }

        Ok(Self {
            read_fd,
            _write_fd: write_fd,
        })
    }

    pub fn wait_timeout(&self, timeout: Duration) -> Result<bool> {
        let mut stop = [watch(self.read_fd.as_raw_fd())];
        poll_fds(&mut stop, Some(Instant::now() + timeout))?;
        Ok(stop[0].revents != 0)
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        SIGNAL_WRITE_FD.store(-1, Ordering::Release);
    }
}

fn watch(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

fn poll_fds(fds: &mut [libc::pollfd], deadline: Option<Instant>) -> Result<()> {
    let ms = match deadline {
        Some(t) => t
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(i32::MAX as u128) as i32,
        None => -1,
    };
    // SAFETY: `fds` points to `fds.len()` valid `pollfd` entries.
    let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, ms) };
    if n < 0 {
        let e = std::io::Error::last_os_error();
        if e.kind() != std::io::ErrorKind::Interrupted {
            return Err(e.into());
        }
    }
    Ok(())
}

pub struct Display {
    mtm: MainThreadMarker,
    app: Retained<NSApplication>,
    pub outputs: Vec<OutputInfo>,
}

impl Display {
    pub fn connect() -> Result<Self> {
        let mtm =
            MainThreadMarker::new().context("Display::connect must run on the main thread")?;
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Prohibited);
        app.finishLaunching();

        let outputs = enumerate_screens(mtm);
        Ok(Self { mtm, app, outputs })
    }

    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.outputs.clone()
    }

    pub fn create_gl_context(&self) -> Result<Rc<GlContext>> {
        GlContext::new()
    }

    pub fn create_window(
        &self,
        ctx: &Rc<GlContext>,
        id: u32,
        _w: u32,
        _h: u32,
    ) -> Result<GlWindow> {
        let screen = find_screen(self.mtm, id).ok_or_else(|| anyhow!("missing output {id}"))?;
        let frame = screen.frame();
        let style = NSWindowStyleMask::Borderless;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                self.mtm.alloc::<NSWindow>(),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        // SAFETY: `window` is owned by `Retained<NSWindow>` in `GlWindow`;
        // disabling `releasedWhenClosed` prevents double-release on close.
        unsafe { window.setReleasedWhenClosed(false) };

        // SAFETY: `CGWindowLevelForKey` takes a valid `CGWindowLevelKey`.
        let level = unsafe { CGWindowLevelForKey(K_CG_DESKTOP_WINDOW_LEVEL_KEY) } as isize - 1;
        window.setLevel(level);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setIgnoresMouseEvents(true);
        window.setOpaque(true);
        window.setHasShadow(false);
        window.setHidesOnDeactivate(false);
        window.setCanHide(false);
        window.orderFrontRegardless();

        let view = window
            .contentView()
            .context("NSWindow missing contentView")?;
        ctx.window(window, view)
    }

    pub fn dispatch(&mut self) -> Result<()> {
        pump_app_events(&self.app);
        self.outputs = enumerate_screens(self.mtm);
        Ok(())
    }

    pub fn flush(&self) -> Result<()> {
        Ok(())
    }

    pub fn request_frame(&mut self, _id: u32) {}

    pub fn surface_hdr(&mut self, _id: u32, _kind: Option<HdrKind>) -> bool {
        false
    }

    pub fn unmap(&mut self, _id: u32) {}

    pub fn wait_events(
        &mut self,
        signals: &Signals,
        ipc: &Server,
        _policy: &mut Policy,
        deadline: Option<Instant>,
    ) -> Result<WakeEvents> {
        let slice_cap = Duration::from_millis(150);
        loop {
            let now = Instant::now();
            let slice_deadline = match deadline {
                Some(d) if d <= now => {
                    return Ok(WakeEvents::default());
                }
                Some(d) => d.min(now + slice_cap),
                None => now + slice_cap,
            };

            let mut fds = [
                watch(signals.read_fd.as_raw_fd()),
                watch(ipc.listener.as_raw_fd()),
            ];
            poll_fds(&mut fds, Some(slice_deadline))?;

            let quit = fds[0].revents != 0;
            let ipc_ready = fds[1].revents != 0;
            if quit || ipc_ready {
                return Ok(WakeEvents {
                    quit,
                    ipc: ipc_ready,
                });
            }

            pump_app_events(&self.app);

            if let Some(d) = deadline
                && Instant::now() >= d
            {
                return Ok(WakeEvents::default());
            }
        }
    }
}

fn pump_app_events(app: &NSApplication) {
    // SAFETY: `NSDefaultRunLoopMode` is a constant global `NSString` reference,
    // and `app` is on the main thread.
    unsafe {
        let run_loop = NSRunLoop::currentRunLoop();
        let past = NSDate::distantPast();
        run_loop.runMode_beforeDate(NSDefaultRunLoopMode, &past);
        while let Some(ev) = app.nextEventMatchingMask_untilDate_inMode_dequeue(
            NSEventMask::Any,
            None,
            NSDefaultRunLoopMode,
            true,
        ) {
            app.sendEvent(&ev);
        }
    }
}

fn screen_id(screen: &NSScreen, fallback: u32) -> u32 {
    let desc = screen.deviceDescription();
    let key = ns_string!("NSScreenNumber");
    // SAFETY: `NSScreenNumber` in `deviceDescription` is an `NSNumber` display ID.
    unsafe {
        let num: *const NSNumber = msg_send![&*desc, objectForKey: key];
        if num.is_null() {
            fallback
        } else {
            (*num).unsignedIntValue()
        }
    }
}

fn find_screen(mtm: MainThreadMarker, target_id: u32) -> Option<Retained<NSScreen>> {
    let screens = NSScreen::screens(mtm);
    for i in 0..screens.len() {
        let s = screens.objectAtIndex(i);
        if screen_id(&s, i as u32) == target_id {
            return Some(s);
        }
    }
    None
}

pub(super) fn enumerate_screens(mtm: MainThreadMarker) -> Vec<OutputInfo> {
    let screens = NSScreen::screens(mtm);
    let mut out = Vec::with_capacity(screens.len());
    for i in 0..screens.len() {
        let s = screens.objectAtIndex(i);
        let id = screen_id(&s, i as u32);
        let frame = s.frame();
        let scale = s.backingScaleFactor().max(1.0);
        let width = (frame.size.width * scale).round().max(1.0) as u32;
        let height = (frame.size.height * scale).round().max(1.0) as u32;
        // SAFETY: `CGDisplayIsAsleep` accepts any `CGDirectDisplayID`.
        let powered = unsafe { CGDisplayIsAsleep(id) == 0 };
        out.push(OutputInfo {
            id,
            name: format!("display-{id}"),
            width,
            height,
            powered,
            ready: true,
            timings: None,
        });
    }
    out
}
